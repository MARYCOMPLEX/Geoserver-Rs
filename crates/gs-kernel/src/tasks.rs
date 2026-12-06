//! Background task framework with progress, bounded logs, and cooperative cancellation (`KRN-19`).

use crate::error::{GsError, GsResult};
use crate::ids::TaskId;
use chrono::{DateTime, Utc};
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::future::Future;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Maximum log entries retained in memory per background task.
pub const MAX_TASK_LOG_ENTRIES: usize = 200;

/// Lifecycle state of a background task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl TaskStatus {
    /// Returns true if the task has reached a terminal state.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }
}

/// High-level category of a background task.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    TileSeed,
    TileTruncate,
    DataImport,
    RemoteSync,
    LegacyMigration,
    OgcProcess,
    CatalogBackup,
    Custom(String),
}

/// Timestamped task log line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskLogEntry {
    pub timestamp: DateTime<Utc>,
    pub level: String,
    pub message: String,
}

/// Serializable snapshot of a task's current metadata and progress.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskInfo {
    pub id: TaskId,
    pub kind: TaskKind,
    pub title: String,
    pub owner: String,
    pub status: TaskStatus,
    /// Normalized progress ratio in `[0.0, 1.0]`.
    pub progress: f32,
    pub message: Option<String>,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub logs: Vec<TaskLogEntry>,
}

struct TaskRecord {
    info: TaskInfo,
    log_ring: VecDeque<TaskLogEntry>,
    cancel_token: CancellationToken,
}

/// Context passed into an executing background task so it can report progress,
/// emit structured logs, and observe cancellation.
#[derive(Debug, Clone)]
pub struct TaskReporter {
    id: TaskId,
    cancel_token: CancellationToken,
    registry: Arc<BackgroundTaskRegistry>,
}

impl TaskReporter {
    /// Return the task identifier.
    #[must_use]
    pub const fn task_id(&self) -> TaskId {
        self.id
    }

    /// Borrow this task's [`CancellationToken`].
    #[must_use]
    pub fn cancel_token(&self) -> &CancellationToken {
        &self.cancel_token
    }

    /// Returns true if cancellation has been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel_token.is_cancelled()
    }

    /// Return `Err(GsError::Cancelled)` if the task was cancelled.
    pub fn check_cancelled(&self) -> GsResult<()> {
        if self.cancel_token.is_cancelled() {
            Err(GsError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Update normalized progress (`0.0..=1.0`) and optional status message.
    pub fn set_progress(&self, progress: f32, message: Option<String>) {
        if let Some(mut rec) = self.registry.tasks.get_mut(&self.id) {
            rec.info.progress = progress.clamp(0.0, 1.0);
            if message.is_some() {
                rec.info.message = message;
            }
        }
    }

    /// Append a log line to the task's bounded ring buffer.
    pub fn log(&self, level: &str, message: impl Into<String>) {
        if let Some(mut rec) = self.registry.tasks.get_mut(&self.id) {
            if rec.log_ring.len() >= MAX_TASK_LOG_ENTRIES {
                rec.log_ring.pop_front();
            }
            rec.log_ring.push_back(TaskLogEntry {
                timestamp: Utc::now(),
                level: level.to_owned(),
                message: message.into(),
            });
        }
    }
}

/// In-memory coordinator for asynchronous long-running server jobs (`KRN-19`).
pub struct BackgroundTaskRegistry {
    tasks: DashMap<TaskId, TaskRecord>,
    shutdown_token: CancellationToken,
}

impl std::fmt::Debug for BackgroundTaskRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackgroundTaskRegistry")
            .field("active_count", &self.tasks.len())
            .finish()
    }
}

impl BackgroundTaskRegistry {
    /// Create a new task registry linked to a global shutdown token.
    #[must_use]
    pub fn new(shutdown_token: CancellationToken) -> Arc<Self> {
        Arc::new(Self {
            tasks: DashMap::new(),
            shutdown_token,
        })
    }

    /// Spawn a new managed background task on the current Tokio runtime.
    pub fn spawn<F, Fut>(
        self: &Arc<Self>,
        kind: TaskKind,
        title: impl Into<String>,
        owner: impl Into<String>,
        work: F,
    ) -> TaskId
    where
        F: FnOnce(TaskReporter) -> Fut + Send + 'static,
        Fut: Future<Output = GsResult<Value>> + Send + 'static,
    {
        let id = TaskId::new();
        let cancel_token = self.shutdown_token.child_token();
        let now = Utc::now();
        let info = TaskInfo {
            id,
            kind,
            title: title.into(),
            owner: owner.into(),
            status: TaskStatus::Queued,
            progress: 0.0,
            message: None,
            result: None,
            error: None,
            created_at: now,
            started_at: None,
            finished_at: None,
            logs: Vec::new(),
        };

        self.tasks.insert(
            id,
            TaskRecord {
                info,
                log_ring: VecDeque::with_capacity(32),
                cancel_token: cancel_token.clone(),
            },
        );

        let registry = Arc::clone(self);
        let reporter = TaskReporter {
            id,
            cancel_token: cancel_token.clone(),
            registry: Arc::clone(self),
        };

        tokio::spawn(async move {
            if let Some(mut rec) = registry.tasks.get_mut(&id) {
                rec.info.status = TaskStatus::Running;
                rec.info.started_at = Some(Utc::now());
            }

            let outcome = work(reporter).await;

            if let Some(mut rec) = registry.tasks.get_mut(&id) {
                rec.info.finished_at = Some(Utc::now());
                match outcome {
                    Ok(val) => {
                        if rec.cancel_token.is_cancelled() {
                            rec.info.status = TaskStatus::Cancelled;
                        } else {
                            rec.info.status = TaskStatus::Succeeded;
                            rec.info.progress = 1.0;
                            rec.info.result = Some(val);
                        }
                    }
                    Err(GsError::Cancelled) => {
                        rec.info.status = TaskStatus::Cancelled;
                    }
                    Err(err) => {
                        rec.info.status = TaskStatus::Failed;
                        rec.info.error = Some(err.to_string());
                    }
                }
            }
        });

        id
    }

    /// Request cooperative cancellation of a task by ID.
    pub fn cancel(&self, id: TaskId) -> GsResult<()> {
        let mut rec = self
            .tasks
            .get_mut(&id)
            .ok_or_else(|| GsError::not_found("task", id.to_string()))?;
        rec.cancel_token.cancel();
        if rec.info.status == TaskStatus::Queued {
            rec.info.status = TaskStatus::Cancelled;
            rec.info.finished_at = Some(Utc::now());
        }
        Ok(())
    }

    /// Fetch a point-in-time snapshot of a task including its log entries.
    #[must_use]
    pub fn get(&self, id: TaskId) -> Option<TaskInfo> {
        self.tasks.get(&id).map(|rec| {
            let mut info = rec.info.clone();
            info.logs = rec.log_ring.iter().cloned().collect();
            info
        })
    }

    /// List all tracked tasks ordered newest-first.
    #[must_use]
    pub fn list(&self) -> Vec<TaskInfo> {
        let mut items: Vec<TaskInfo> = self
            .tasks
            .iter()
            .map(|entry| {
                let mut info = entry.value().info.clone();
                info.logs = entry.value().log_ring.iter().cloned().collect();
                info
            })
            .collect();
        items.sort_by_key(|b| std::cmp::Reverse(b.created_at));
        items
    }

    /// Remove terminal tasks finished before `cutoff`, returning number pruned.
    pub fn prune_completed_before(&self, cutoff: DateTime<Utc>) -> usize {
        let to_remove: Vec<TaskId> = self
            .tasks
            .iter()
            .filter_map(|e| {
                let info = &e.value().info;
                if info.status.is_terminal()
                    && info.finished_at.is_some_and(|finished| finished < cutoff)
                {
                    Some(*e.key())
                } else {
                    None
                }
            })
            .collect();
        let count = to_remove.len();
        for id in to_remove {
            self.tasks.remove(&id);
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn background_task_completes_with_progress_and_logs() {
        let reg = BackgroundTaskRegistry::new(CancellationToken::new());
        let id = reg.spawn(
            TaskKind::TileSeed,
            "Seed z0..z4",
            "admin",
            |rep| async move {
                rep.log("INFO", "starting tile seed");
                rep.set_progress(0.5, Some("halfway".to_owned()));
                rep.check_cancelled()?;
                Ok(serde_json::json!({ "tiles": 85 }))
            },
        );

        // Wait briefly for task completion
        for _ in 0..50 {
            if let Some(info) = reg.get(id) {
                if info.status.is_terminal() {
                    assert_eq!(info.status, TaskStatus::Succeeded);
                    assert_eq!(info.progress, 1.0);
                    assert_eq!(info.logs.len(), 1);
                    assert_eq!(info.result, Some(serde_json::json!({ "tiles": 85 })));
                    return;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("background task did not complete in time");
    }

    #[tokio::test]
    async fn background_task_respects_cancellation() {
        let reg = BackgroundTaskRegistry::new(CancellationToken::new());
        let id = reg.spawn(
            TaskKind::OgcProcess,
            "Long buffer job",
            "analyst",
            |rep| async move {
                rep.cancel_token().cancelled().await;
                rep.check_cancelled()?;
                Ok(Value::Null)
            },
        );

        reg.cancel(id).unwrap();
        for _ in 0..50 {
            if let Some(info) = reg.get(id) {
                if info.status == TaskStatus::Cancelled {
                    return;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("task was not cancelled");
    }
}
