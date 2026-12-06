//! PostgreSQL HA Cluster Synchronization (`CLU-01`..`CLU-12`, `B6`).
//!
//! Architecture invariants (`B6`):
//! - PostgreSQL `NOTIFY` payloads carry **only** the integer revision string (`pg_notify('gs_catalog_events', '<rev>')`).
//! - Receiving a notification triggers changelog catch-up from the local `CatalogSnapshot.revision` (`CLU-02`).
//! - Whenever `PgListener` reconnects after a drop, an unconditional catch-up is forced (`CLU-03`).
//! - A periodic reconciliation timer polls `current_revision()` as a safety net (`CLU-04`).
//! - Heartbeats register and refresh the node in `cluster_nodes` (`CLU-05`).
//! - Reconciled changelog entries broadcast granular [`CatalogEvent`]s so local `ResourcePool`
//!   and L1 tile caches invalidate across nodes (`CLU-06`, `CLU-07`).
//! - Singleton tasks / migrations coordinate via `pg_advisory_lock` (`CLU-08`).

use crate::batch::CatalogEngine;
use crate::migrations::CURRENT_SCHEMA_VERSION;
use crate::model::{ChangelogEntry, ClusterNodeInfo};
use crate::repo::postgres::{
    advisory_lock_key_for, PostgresCatalogRepo, PG_CATALOG_NOTIFY_CHANNEL,
};
use crate::repo::CatalogRepository;
use chrono::Utc;
use gs_kernel::{
    CatalogEvent, EventEnvelope, GsError, GsResult, LayerGroupId, LayerId, ResourceId, RuleId,
    StoreId, StyleId, WorkspaceId,
};
use serde::{Deserialize, Serialize};
use sqlx::postgres::PgListener;
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Well-known advisory lock names for cluster-wide singleton jobs (`CLU-08`).
pub const LOCK_SCHEMA_MIGRATION: &str = "geoserver-rs:schema-migration";
pub const LOCK_SCHEDULED_CLEANUP: &str = "geoserver-rs:scheduled-cleanup";
pub const LOCK_TILE_SEED_COORDINATOR: &str = "geoserver-rs:tile-seed-coordinator";

/// Configuration for [`PgClusterSync`] and [`ClusterReconciler`].
#[derive(Debug, Clone)]
pub struct ClusterSyncConfig {
    pub node_id: String,
    pub hostname: String,
    pub address: String,
    pub app_version: String,
    pub channel_name: String,
    pub reconcile_interval: Duration,
    pub heartbeat_interval: Duration,
    pub reconnect_backoff: Duration,
    pub catchup_batch_limit: u64,
    /// When lagging by more than this many changelog entries, fall back to full reload + `CatalogReloaded`.
    pub full_reload_gap_threshold: u64,
}

impl Default for ClusterSyncConfig {
    fn default() -> Self {
        Self {
            node_id: format!("node-{}", uuid::Uuid::now_v7()),
            hostname: "localhost".to_owned(),
            address: "127.0.0.1:8080".to_owned(),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            channel_name: PG_CATALOG_NOTIFY_CHANNEL.to_owned(),
            reconcile_interval: Duration::from_secs(15),
            heartbeat_interval: Duration::from_secs(10),
            reconnect_backoff: Duration::from_secs(2),
            catchup_batch_limit: 500,
            full_reload_gap_threshold: 2_000,
        }
    }
}

/// Summary of a single catch-up / reconciliation pass (`CLU-02`, `CLU-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatchUpSummary {
    pub previous_revision: u64,
    pub new_revision: u64,
    pub changelog_entries_seen: usize,
    pub events_dispatched: usize,
    pub full_reload_performed: bool,
}

/// Parse a revision-only PostgreSQL `NOTIFY` payload (`B6`, `CLU-01`).
///
/// Rejects arbitrary JSON/oversized payloads so notifications remain strictly revision-only.
pub fn parse_revision_notification(payload: &str) -> GsResult<u64> {
    let trimmed = payload.trim();
    if trimmed.is_empty() || trimmed.len() > 24 {
        return Err(GsError::Validation {
            message: format!("invalid revision notification payload '{trimmed}'"),
            locator: Some("pg_notify".to_owned()),
        });
    }
    trimmed.parse::<u64>().map_err(|_| GsError::Validation {
        message: format!("revision notification payload '{trimmed}' is not a valid u64"),
        locator: Some("pg_notify".to_owned()),
    })
}

/// Backend-agnostic changelog catch-up & reconciliation engine (`CLU-02`, `CLU-04`, `CLU-06`, `CLU-07`).
///
/// Works against both [`PostgresCatalogRepo`] in production and [`crate::SqliteCatalogRepo`] in
/// multi-engine integration tests.
pub struct ClusterReconciler {
    engine: Arc<CatalogEngine>,
    repo: Arc<dyn CatalogRepository>,
    config: ClusterSyncConfig,
    started_at: chrono::DateTime<Utc>,
}

impl std::fmt::Debug for ClusterReconciler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClusterReconciler")
            .field("node_id", &self.config.node_id)
            .field("local_revision", &self.engine.snapshot().revision)
            .finish()
    }
}

impl ClusterReconciler {
    #[must_use]
    pub fn new(
        engine: Arc<CatalogEngine>,
        repo: Arc<dyn CatalogRepository>,
        config: ClusterSyncConfig,
    ) -> Self {
        Self {
            engine,
            repo,
            config,
            started_at: Utc::now(),
        }
    }

    /// Check remote revision and catch up `CatalogEngine` if behind (`CLU-02`, `CLU-03`, `CLU-04`).
    ///
    /// - If `remote_rev <= local_rev`, returns immediately with zero DB snapshot load.
    /// - Reads `catalog_changelog` rows since `local_rev` to emit precise cross-node
    ///   [`CatalogEvent`]s (invalidating `ResourcePool` and L1 tile cache on this node).
    /// - Atomically swaps in a consistent refreshed [`crate::CatalogSnapshot`].
    pub async fn catch_up(&self, hinted_revision: Option<u64>) -> GsResult<CatchUpSummary> {
        let local_rev = self.engine.snapshot().revision;
        let remote_rev = match hinted_revision {
            Some(hint) if hint <= local_rev => {
                // Still check authoritative DB revision only when caller didn't supply a strictly newer hint?
                // When hint <= local_rev we are already at or ahead of the notified revision.
                return Ok(CatchUpSummary {
                    previous_revision: local_rev,
                    new_revision: local_rev,
                    changelog_entries_seen: 0,
                    events_dispatched: 0,
                    full_reload_performed: false,
                });
            }
            _ => self.repo.current_revision().await?,
        };

        if remote_rev <= local_rev {
            return Ok(CatchUpSummary {
                previous_revision: local_rev,
                new_revision: local_rev,
                changelog_entries_seen: 0,
                events_dispatched: 0,
                full_reload_performed: false,
            });
        }

        let gap = remote_rev.saturating_sub(local_rev);
        let old_snap = self.engine.snapshot();
        let entries = if gap <= self.config.full_reload_gap_threshold {
            self.repo
                .fetch_changelog_since(local_rev, self.config.catchup_batch_limit.max(gap))
                .await?
        } else {
            Vec::new()
        };

        let fresh = self.repo.load_full_snapshot().await?;
        let new_rev = fresh.revision;
        let fresh_arc = Arc::new(fresh.clone());
        self.engine.swap_snapshot(fresh);

        // Emit granular invalidation events from changelog entries so ResourcePool & TileCache
        // invalidate affected entries precisely; fall back to CatalogReloaded when gap is huge.
        let mut events_dispatched = 0usize;
        if entries.is_empty() || gap > self.config.full_reload_gap_threshold {
            self.engine.events().publish(EventEnvelope::new(
                new_rev,
                format!("cluster:{}", self.config.node_id),
                CatalogEvent::CatalogReloaded { revision: new_rev },
            ));
            events_dispatched += 1;
        } else {
            for entry in &entries {
                if let Some(ev) = changelog_entry_to_event(entry, &old_snap, &fresh_arc) {
                    self.engine.events().publish(EventEnvelope::new(
                        entry.revision,
                        entry.actor.clone(),
                        ev,
                    ));
                    events_dispatched += 1;
                }
            }
        }

        Ok(CatchUpSummary {
            previous_revision: local_rev,
            new_revision: new_rev,
            changelog_entries_seen: entries.len(),
            events_dispatched,
            full_reload_performed: true,
        })
    }

    /// Upsert this node's liveness heartbeat into `cluster_nodes` (`CLU-05`).
    pub async fn send_heartbeat(&self) -> GsResult<ClusterNodeInfo> {
        let info = ClusterNodeInfo {
            node_id: self.config.node_id.clone(),
            hostname: self.config.hostname.clone(),
            address: self.config.address.clone(),
            app_version: self.config.app_version.clone(),
            schema_version: CURRENT_SCHEMA_VERSION,
            last_revision: self.engine.snapshot().revision,
            status: "ONLINE".to_owned(),
            started_at: self.started_at,
            last_heartbeat: Utc::now(),
        };
        self.repo.upsert_cluster_node(&info).await?;
        Ok(info)
    }

    /// List all cluster nodes registered in persistence (`CLU-05`).
    pub async fn list_nodes(&self) -> GsResult<Vec<ClusterNodeInfo>> {
        self.repo.list_cluster_nodes().await
    }
}

/// Convert a [`ChangelogEntry`] into a granular [`CatalogEvent`] for cross-node invalidation (`CLU-06`, `CLU-07`).
fn changelog_entry_to_event(
    entry: &ChangelogEntry,
    old_snap: &crate::snapshot::CatalogSnapshot,
    new_snap: &crate::snapshot::CatalogSnapshot,
) -> Option<CatalogEvent> {
    match entry.entity_type.as_str() {
        "workspace" => {
            let workspace_id = WorkspaceId::parse_str(&entry.entity_id).ok()?;
            Some(CatalogEvent::WorkspaceChanged {
                op: entry.op,
                workspace_id,
            })
        }
        "store" => {
            let store_id = StoreId::parse_str(&entry.entity_id).ok()?;
            let workspace_id = new_snap
                .stores_by_id
                .get(&store_id)
                .or_else(|| old_snap.stores_by_id.get(&store_id))
                .map(|s| s.workspace_id)
                .unwrap_or_else(WorkspaceId::nil);
            Some(CatalogEvent::StoreChanged {
                op: entry.op,
                workspace_id,
                store_id,
            })
        }
        "resource" => {
            let resource_id = ResourceId::parse_str(&entry.entity_id).ok()?;
            let res = new_snap
                .resources_by_id
                .get(&resource_id)
                .or_else(|| old_snap.resources_by_id.get(&resource_id));
            Some(CatalogEvent::ResourceChanged {
                op: entry.op,
                workspace_id: res.map_or_else(WorkspaceId::nil, |r| r.workspace_id),
                store_id: res.map_or_else(StoreId::nil, |r| r.store_id),
                resource_id,
            })
        }
        "layer" => {
            let layer_id = LayerId::parse_str(&entry.entity_id).ok()?;
            let workspace_id = new_snap
                .layers_by_id
                .get(&layer_id)
                .or_else(|| old_snap.layers_by_id.get(&layer_id))
                .map(|l| l.workspace_id)
                .unwrap_or_else(WorkspaceId::nil);
            Some(CatalogEvent::LayerChanged {
                op: entry.op,
                workspace_id,
                layer_id,
            })
        }
        "layer_group" => {
            let layer_group_id = LayerGroupId::parse_str(&entry.entity_id).ok()?;
            let workspace_id = new_snap
                .layer_groups_by_id
                .get(&layer_group_id)
                .or_else(|| old_snap.layer_groups_by_id.get(&layer_group_id))
                .and_then(|g| g.workspace_id);
            Some(CatalogEvent::LayerGroupChanged {
                op: entry.op,
                workspace_id,
                layer_group_id,
            })
        }
        "style" => {
            let style_id = StyleId::parse_str(&entry.entity_id).ok()?;
            let workspace_id = new_snap
                .styles_by_id
                .get(&style_id)
                .or_else(|| old_snap.styles_by_id.get(&style_id))
                .and_then(|s| s.workspace_id);
            Some(CatalogEvent::StyleChanged {
                op: entry.op,
                workspace_id,
                style_id,
            })
        }
        "acl_rule" => {
            let rule_id = RuleId::parse_str(&entry.entity_id).ok()?;
            Some(CatalogEvent::AclRuleChanged {
                op: entry.op,
                rule_id,
            })
        }
        "service_config" => Some(CatalogEvent::ServiceConfigChanged {
            workspace_id: None,
            service_type: entry.entity_id.clone(),
        }),
        _ => Some(CatalogEvent::CatalogReloaded {
            revision: entry.revision,
        }),
    }
}

/// PostgreSQL `LISTEN`/`NOTIFY` cluster synchronizer with automatic reconnect catch-up,
/// periodic reconciliation, heartbeats, and advisory lock coordination (`CLU-01`..`CLU-08`, `B6`).
pub struct PgClusterSync {
    pg_repo: Arc<PostgresCatalogRepo>,
    reconciler: Arc<ClusterReconciler>,
    config: ClusterSyncConfig,
}

impl std::fmt::Debug for PgClusterSync {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PgClusterSync")
            .field("node_id", &self.config.node_id)
            .field("channel", &self.config.channel_name)
            .finish()
    }
}

impl PgClusterSync {
    /// Create a PostgreSQL cluster synchronizer bound to `engine` and `pg_repo`.
    #[must_use]
    pub fn new(
        engine: Arc<CatalogEngine>,
        pg_repo: Arc<PostgresCatalogRepo>,
        config: ClusterSyncConfig,
    ) -> Arc<Self> {
        let repo_dyn: Arc<dyn CatalogRepository> = pg_repo.clone();
        let reconciler = Arc::new(ClusterReconciler::new(engine, repo_dyn, config.clone()));
        Arc::new(Self {
            pg_repo,
            reconciler,
            config,
        })
    }

    /// Borrow the underlying [`ClusterReconciler`].
    #[must_use]
    pub fn reconciler(&self) -> &Arc<ClusterReconciler> {
        &self.reconciler
    }

    /// Acquire a named PostgreSQL advisory lock (`CLU-08`).
    pub async fn try_advisory_lock(&self, lock_name: &str) -> GsResult<bool> {
        self.pg_repo.try_advisory_lock(lock_name).await
    }

    /// Release a named PostgreSQL advisory lock (`CLU-08`).
    pub async fn release_advisory_lock(&self, lock_name: &str) -> GsResult<bool> {
        self.pg_repo.release_advisory_lock(lock_name).await
    }

    /// Compute the deterministic 64-bit advisory lock key for a logical job name.
    #[must_use]
    pub fn advisory_lock_key(lock_name: &str) -> i64 {
        advisory_lock_key_for(lock_name)
    }

    /// Spawn the background PostgreSQL `LISTEN` + reconnect catch-up + periodic reconcile +
    /// heartbeat loop until `cancel` is triggered (`CLU-01`..`CLU-05`).
    pub fn spawn(self: Arc<Self>, cancel: CancellationToken) -> JoinHandle<()> {
        tokio::spawn(async move {
            self.run_loop(cancel).await;
        })
    }

    /// Run the synchronization loop until `cancel` is signalled.
    pub async fn run_loop(&self, cancel: CancellationToken) {
        let mut reconcile_tick = tokio::time::interval(self.config.reconcile_interval);
        let mut heartbeat_tick = tokio::time::interval(self.config.heartbeat_interval);
        let pool: PgPool = self.pg_repo.primary_pool().clone();

        loop {
            if cancel.is_cancelled() {
                break;
            }

            // Connect PgListener and subscribe to the revision-only channel (`CLU-01`)
            let listener_res = connect_pg_listener(&pool, &self.config.channel_name).await;
            let mut listener = match listener_res {
                Ok(l) => {
                    // Forced catch-up immediately after every connect / reconnect (`CLU-03`)
                    if let Err(e) = self.reconciler.catch_up(None).await {
                        tracing::warn!(node = %self.config.node_id, error = %e, "cluster forced catch-up after connect failed");
                    }
                    if let Err(e) = self.reconciler.send_heartbeat().await {
                        tracing::warn!(node = %self.config.node_id, error = %e, "cluster initial heartbeat failed");
                    }
                    l
                }
                Err(e) => {
                    tracing::warn!(node = %self.config.node_id, error = %e, "PgListener connect failed; backing off before retry");
                    tokio::select! {
                        () = cancel.cancelled() => break,
                        () = tokio::time::sleep(self.config.reconnect_backoff) => continue,
                    }
                }
            };

            // Inner active event loop
            loop {
                tokio::select! {
                    () = cancel.cancelled() => return,
                    _ = reconcile_tick.tick() => {
                        // Periodic revision reconciliation safety net (`CLU-04`)
                        if let Err(e) = self.reconciler.catch_up(None).await {
                            tracing::warn!(node = %self.config.node_id, error = %e, "periodic cluster reconciliation failed");
                        }
                    }
                    _ = heartbeat_tick.tick() => {
                        if let Err(e) = self.reconciler.send_heartbeat().await {
                            tracing::warn!(node = %self.config.node_id, error = %e, "cluster heartbeat update failed");
                        }
                    }
                    notif = listener.try_recv() => {
                        match notif {
                            Ok(Some(msg)) => {
                                match parse_revision_notification(msg.payload()) {
                                    Ok(rev) => {
                                        if let Err(e) = self.reconciler.catch_up(Some(rev)).await {
                                            tracing::warn!(node = %self.config.node_id, revision = rev, error = %e, "cluster catch-up on notify failed");
                                        }
                                    }
                                    Err(e) => {
                                        tracing::warn!(node = %self.config.node_id, error = %e, "ignoring malformed pg_notify payload");
                                    }
                                }
                            }
                            Ok(None) => {
                                // PgListener detected connection loss & reconnected internally:
                                // force an immediate catch-up so notifications missed while disconnected are never lost (`CLU-03`).
                                tracing::info!(node = %self.config.node_id, "PgListener reconnected; forcing immediate changelog catch-up");
                                if let Err(e) = self.reconciler.catch_up(None).await {
                                    tracing::warn!(node = %self.config.node_id, error = %e, "cluster catch-up after reconnect failed");
                                }
                            }
                            Err(e) => {
                                tracing::warn!(node = %self.config.node_id, error = %e, "PgListener receive error; re-establishing listener");
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
}

async fn connect_pg_listener(pool: &PgPool, channel: &str) -> GsResult<PgListener> {
    let mut listener = PgListener::connect_with(pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("PgListener failed to connect: {e}"),
        })?;
    listener.listen(channel).await.map_err(|e| GsError::Store {
        message: format!("PgListener failed to LISTEN on '{channel}': {e}"),
    })?;
    Ok(listener)
}
