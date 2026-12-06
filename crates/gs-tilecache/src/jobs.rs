//! Resumable background Seed & Truncate task runner integrated with
//! `gs_kernel::BackgroundTaskRegistry` (`TILE-09`, `TILE-10`).

use crate::config::{compute_params_hash, TileCacheKey};
use crate::engine::DefaultTileCacheEngine;
use crate::gridset::TileRange;
use crate::TileCacheEngine;
use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use dashmap::DashMap;
use futures::{stream, StreamExt};
use gs_kernel::{
    BBox2D, GsError, GsResult, LayerId, RequestContext, TaskId, TaskKind, TaskReporter,
};
use gs_render::RenderFormat;
use gs_store_api::TileCoord;
use object_store::path::Path as ObjectPath;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// Seed or truncate job specification (`TILE-09`, `TILE-10`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileJobRequest {
    pub layer_id: LayerId,
    pub gridset_name: String,
    pub style_name: Option<String>,
    pub format: RenderFormat,
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub bbox: Option<BBox2D>,
    pub concurrency: usize,
}

/// Type of background tile cache maintenance job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TileJobKind {
    Seed,
    Truncate,
}

/// Persistent resume checkpoint capturing exact progress of a seed or truncate job (`TILE-09`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileJobCheckpoint {
    pub task_id: TaskId,
    pub kind: TileJobKind,
    pub request: TileJobRequest,
    /// Optional explicit params hash (defaults to `"default"`).
    pub params_hash: String,
    /// Current zoom level being processed.
    pub current_zoom: u8,
    /// Zero-based index of the next metatile (for Seed) or tile batch to process at `current_zoom`.
    pub next_item_index: u64,
    pub completed_units: u64,
    pub total_units: u64,
    pub tiles_processed: u64,
    pub failed_units: u64,
    pub completed: bool,
    pub updated_at: DateTime<Utc>,
}

/// Summary JSON payload recorded into `TaskInfo::result` when a tile job completes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileJobSummary {
    pub task_id: TaskId,
    pub kind: TileJobKind,
    pub layer_id: LayerId,
    pub gridset_name: String,
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub units_completed: u64,
    pub units_total: u64,
    pub tiles_affected: u64,
    pub failed_units: u64,
    pub resumed_from_checkpoint: bool,
}

/// Pluggable persistence backend for resumable job checkpoints (`TILE-09`).
#[async_trait]
pub trait CheckpointStore: Send + Sync + Debug + 'static {
    async fn save(&self, checkpoint: &TileJobCheckpoint) -> GsResult<()>;
    async fn load(&self, task_id: TaskId) -> GsResult<Option<TileJobCheckpoint>>;
    async fn delete(&self, task_id: TaskId) -> GsResult<()>;
    async fn list(&self) -> GsResult<Vec<TileJobCheckpoint>>;
}

/// In-memory checkpoint store (default for single-process & tests).
#[derive(Debug, Default)]
pub struct InMemoryCheckpointStore {
    checkpoints: DashMap<TaskId, TileJobCheckpoint>,
}

impl InMemoryCheckpointStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl CheckpointStore for InMemoryCheckpointStore {
    async fn save(&self, checkpoint: &TileJobCheckpoint) -> GsResult<()> {
        self.checkpoints
            .insert(checkpoint.task_id, checkpoint.clone());
        Ok(())
    }

    async fn load(&self, task_id: TaskId) -> GsResult<Option<TileJobCheckpoint>> {
        Ok(self.checkpoints.get(&task_id).map(|e| e.value().clone()))
    }

    async fn delete(&self, task_id: TaskId) -> GsResult<()> {
        self.checkpoints.remove(&task_id);
        Ok(())
    }

    async fn list(&self) -> GsResult<Vec<TileJobCheckpoint>> {
        Ok(self
            .checkpoints
            .iter()
            .map(|e| e.value().clone())
            .collect())
    }
}

/// Durable `object_store`-backed JSON checkpoint store for surviving process restarts (`TILE-09`).
#[derive(Debug)]
pub struct ObjectStoreCheckpointStore {
    store: Arc<dyn ObjectStore>,
    prefix: String,
}

impl ObjectStoreCheckpointStore {
    #[must_use]
    pub fn new(store: Arc<dyn ObjectStore>, prefix: impl Into<String>) -> Self {
        Self {
            store,
            prefix: prefix.into().trim_matches('/').to_owned(),
        }
    }

    fn checkpoint_path(&self, task_id: TaskId) -> ObjectPath {
        if self.prefix.is_empty() {
            ObjectPath::from(format!("_checkpoints/{task_id}.json"))
        } else {
            ObjectPath::from(format!("{}/_checkpoints/{task_id}.json", self.prefix))
        }
    }

    fn checkpoints_prefix(&self) -> ObjectPath {
        if self.prefix.is_empty() {
            ObjectPath::from("_checkpoints")
        } else {
            ObjectPath::from(format!("{}/_checkpoints", self.prefix))
        }
    }
}

#[async_trait]
impl CheckpointStore for ObjectStoreCheckpointStore {
    async fn save(&self, checkpoint: &TileJobCheckpoint) -> GsResult<()> {
        let data = serde_json::to_vec_pretty(checkpoint).map_err(|e| {
            GsError::internal(format!("failed to serialize tile job checkpoint: {e}"))
        })?;
        let path = self.checkpoint_path(checkpoint.task_id);
        self.store
            .put(&path, PutPayload::from_bytes(Bytes::from(data)))
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed to persist checkpoint '{path}': {e}"),
            })?;
        Ok(())
    }

    async fn load(&self, task_id: TaskId) -> GsResult<Option<TileJobCheckpoint>> {
        let path = self.checkpoint_path(task_id);
        let res = match self.store.get(&path).await {
            Ok(r) => r,
            Err(object_store::Error::NotFound { .. }) => return Ok(None),
            Err(e) => {
                return Err(GsError::Store {
                    message: format!("failed to load checkpoint '{path}': {e}"),
                });
            }
        };
        let bytes = res.bytes().await.map_err(|e| GsError::Store {
            message: format!("failed to read checkpoint '{path}': {e}"),
        })?;
        let cp: TileJobCheckpoint = serde_json::from_slice(&bytes).map_err(|e| GsError::Store {
            message: format!("failed to decode checkpoint '{path}': {e}"),
        })?;
        Ok(Some(cp))
    }

    async fn delete(&self, task_id: TaskId) -> GsResult<()> {
        let path = self.checkpoint_path(task_id);
        match self.store.delete(&path).await {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(e) => Err(GsError::Store {
                message: format!("failed to delete checkpoint '{path}': {e}"),
            }),
        }
    }

    async fn list(&self) -> GsResult<Vec<TileJobCheckpoint>> {
        let prefix = self.checkpoints_prefix();
        let mut s = self.store.list(Some(&prefix));
        let mut out = Vec::new();
        while let Some(item) = s.next().await {
            let meta = item.map_err(|e| GsError::Store {
                message: format!("failed to list checkpoints: {e}"),
            })?;
            if let Ok(res) = self.store.get(&meta.location).await {
                if let Ok(bytes) = res.bytes().await {
                    if let Ok(cp) = serde_json::from_slice::<TileJobCheckpoint>(&bytes) {
                        out.push(cp);
                    }
                }
            }
        }
        Ok(out)
    }
}

/// Validate a [`TileJobRequest`] against the engine's gridset registry and compute per-zoom [`TileRange`]s.
pub(crate) fn plan_job_ranges(
    engine: &DefaultTileCacheEngine,
    req: &TileJobRequest,
) -> GsResult<Vec<TileRange>> {
    if req.min_zoom > req.max_zoom {
        return Err(GsError::invalid_param(
            "zoom_range",
            format!(
                "min_zoom ({}) cannot exceed max_zoom ({})",
                req.min_zoom, req.max_zoom
            ),
        ));
    }
    let gridset = engine.gridsets().get(&req.gridset_name).ok_or_else(|| {
        GsError::not_found("gridset", req.gridset_name.clone())
    })?;
    let extent = req.bbox.unwrap_or(gridset.extent);
    let mut ranges = Vec::new();
    for z in req.min_zoom..=req.max_zoom {
        if gridset.matrix_by_zoom(z).is_none() {
            return Err(GsError::invalid_param(
                "zoom_range",
                format!(
                    "zoom level {z} is not defined in gridset '{}'",
                    gridset.name
                ),
            ));
        }
        if let Some(range) = gridset.bbox_to_tile_range(z, extent)? {
            ranges.push(range);
        }
    }
    Ok(ranges)
}

/// Spawn a new or resumed background tile seed task on `engine.tasks()` (`TILE-09`).
pub(crate) fn spawn_seed_task(
    engine: DefaultTileCacheEngine,
    ctx: &RequestContext,
    req: TileJobRequest,
    resume_checkpoint: Option<TileJobCheckpoint>,
) -> GsResult<TaskId> {
    let ranges = plan_job_ranges(&engine, &req)?;
    let layer_cfg = engine.layer_config(req.layer_id);
    let (meta_w, meta_h, _) = layer_cfg.effective_metatile_for_format(req.format);
    let style_name = req
        .style_name
        .clone()
        .unwrap_or_else(|| "default".to_owned());
    let params_hash = resume_checkpoint
        .as_ref()
        .map(|cp| cp.params_hash.clone())
        .unwrap_or_else(|| compute_params_hash(&BTreeMap::new(), None));
    let total_units: u64 = ranges
        .iter()
        .map(|r| r.metatile_count(meta_w, meta_h))
        .sum();
    let concurrency = req.concurrency.clamp(1, 64);
    let title = format!(
        "Seed layer {} ({} z{}..=z{})",
        req.layer_id, req.gridset_name, req.min_zoom, req.max_zoom
    );
    let owner = ctx.principal.username.clone();
    let base_ctx = ctx.clone();
    let resumed = resume_checkpoint.is_some();

    let tasks = Arc::clone(engine.tasks());
    let task_id = tasks.spawn(
        TaskKind::TileSeed,
        title,
        owner,
        move |reporter: TaskReporter| async move {
            let task_id = reporter.task_id();
            reporter.log(
                "INFO",
                format!(
                    "starting seed job (gridset={}, z={}..={}, metatiles={}, concurrency={}, resumed={})",
                    req.gridset_name, req.min_zoom, req.max_zoom, total_units, concurrency, resumed
                ),
            );

            let resume_zoom = resume_checkpoint
                .as_ref()
                .map(|cp| cp.current_zoom)
                .unwrap_or(req.min_zoom);
            let resume_index = resume_checkpoint
                .as_ref()
                .map(|cp| cp.next_item_index)
                .unwrap_or(0);
            let completed_units = Arc::new(AtomicU64::new(
                resume_checkpoint.as_ref().map(|cp| cp.completed_units).unwrap_or(0),
            ));
            let tiles_processed = Arc::new(AtomicU64::new(
                resume_checkpoint.as_ref().map(|cp| cp.tiles_processed).unwrap_or(0),
            ));
            let failed_units = Arc::new(AtomicU64::new(
                resume_checkpoint.as_ref().map(|cp| cp.failed_units).unwrap_or(0),
            ));

            // Build a child request context bound to the background task cancellation token.
            let task_ctx = base_ctx.with_cancel_token(reporter.cancel_token().clone());
            let sem = Arc::new(Semaphore::new(concurrency));

            for range in &ranges {
                if range.z < resume_zoom {
                    continue;
                }
                reporter.check_cancelled()?;

                let origins = range.metatile_origins(meta_w, meta_h);
                let start_idx = if range.z == resume_zoom {
                    resume_index as usize
                } else {
                    0
                };

                // Process in bounded checkpoint waves so cancellation preserves exact resumable position.
                let wave_size = (concurrency * 2).max(4);
                let mut cursor = start_idx;
                while cursor < origins.len() {
                    if reporter.is_cancelled() {
                        let cp = TileJobCheckpoint {
                            task_id,
                            kind: TileJobKind::Seed,
                            request: req.clone(),
                            params_hash: params_hash.clone(),
                            current_zoom: range.z,
                            next_item_index: cursor as u64,
                            completed_units: completed_units.load(Ordering::Relaxed),
                            total_units,
                            tiles_processed: tiles_processed.load(Ordering::Relaxed),
                            failed_units: failed_units.load(Ordering::Relaxed),
                            completed: false,
                            updated_at: Utc::now(),
                        };
                        let _ = engine.checkpoints().save(&cp).await;
                        reporter.log(
                            "WARN",
                            format!(
                                "seed job cancelled at zoom {} metatile index {}; checkpoint saved",
                                range.z, cursor
                            ),
                        );
                        return Err(GsError::Cancelled);
                    }

                    let end = (cursor + wave_size).min(origins.len());
                    let wave: Vec<TileCoord> = origins[cursor..end].to_vec();

                    let results: Vec<GsResult<u64>> = stream::iter(wave.into_iter().map(|origin| {
                        let eng = engine.clone();
                        let ctx_clone = task_ctx.clone();
                        let sem_clone = Arc::clone(&sem);
                        let style_clone = style_name.clone();
                        let gridset_clone = req.gridset_name.clone();
                        let params_clone = params_hash.clone();
                        let layer_id = req.layer_id;
                        let format = req.format;
                        async move {
                            let _permit = sem_clone
                                .acquire_owned()
                                .await
                                .map_err(|_| GsError::Cancelled)?;
                            ctx_clone.check_cancelled()?;
                            let key = TileCacheKey::new(
                                layer_id,
                                style_clone,
                                gridset_clone,
                                origin,
                                format,
                                params_clone,
                            );
                            let _ = eng.get_or_render_tile(&ctx_clone, &key).await?;
                            Ok(u64::from(meta_w) * u64::from(meta_h))
                        }
                    }))
                    .buffer_unordered(concurrency)
                    .collect()
                    .await;

                    let mut saw_cancel = false;
                    for res in results {
                        match res {
                            Ok(tiles) => {
                                completed_units.fetch_add(1, Ordering::Relaxed);
                                tiles_processed.fetch_add(tiles, Ordering::Relaxed);
                            }
                            Err(GsError::Cancelled) => {
                                saw_cancel = true;
                            }
                            Err(err) => {
                                failed_units.fetch_add(1, Ordering::Relaxed);
                                reporter.log("ERROR", format!("seed metatile failed: {err}"));
                            }
                        }
                    }

                    if saw_cancel || reporter.is_cancelled() {
                        let cp = TileJobCheckpoint {
                            task_id,
                            kind: TileJobKind::Seed,
                            request: req.clone(),
                            params_hash: params_hash.clone(),
                            current_zoom: range.z,
                            next_item_index: cursor as u64,
                            completed_units: completed_units.load(Ordering::Relaxed),
                            total_units,
                            tiles_processed: tiles_processed.load(Ordering::Relaxed),
                            failed_units: failed_units.load(Ordering::Relaxed),
                            completed: false,
                            updated_at: Utc::now(),
                        };
                        let _ = engine.checkpoints().save(&cp).await;
                        return Err(GsError::Cancelled);
                    }

                    cursor = end;
                    let done = completed_units.load(Ordering::Relaxed);
                    let progress = if total_units == 0 {
                        1.0
                    } else {
                        (done as f32 / total_units as f32).clamp(0.0, 1.0)
                    };
                    reporter.set_progress(
                        progress,
                        Some(format!(
                            "z{}: {done}/{total_units} metatiles seeded",
                            range.z
                        )),
                    );

                    // Save resumable checkpoint after each wave.
                    let cp = TileJobCheckpoint {
                        task_id,
                        kind: TileJobKind::Seed,
                        request: req.clone(),
                        params_hash: params_hash.clone(),
                        current_zoom: range.z,
                        next_item_index: cursor as u64,
                        completed_units: done,
                        total_units,
                        tiles_processed: tiles_processed.load(Ordering::Relaxed),
                        failed_units: failed_units.load(Ordering::Relaxed),
                        completed: false,
                        updated_at: Utc::now(),
                    };
                    let _ = engine.checkpoints().save(&cp).await;
                }
            }

            let final_done = completed_units.load(Ordering::Relaxed);
            let final_tiles = tiles_processed.load(Ordering::Relaxed);
            let final_failed = failed_units.load(Ordering::Relaxed);
            let final_cp = TileJobCheckpoint {
                task_id,
                kind: TileJobKind::Seed,
                request: req.clone(),
                params_hash,
                current_zoom: req.max_zoom,
                next_item_index: 0,
                completed_units: final_done,
                total_units,
                tiles_processed: final_tiles,
                failed_units: final_failed,
                completed: true,
                updated_at: Utc::now(),
            };
            let _ = engine.checkpoints().save(&final_cp).await;

            reporter.log(
                "INFO",
                format!(
                    "seed job finished: {final_done}/{total_units} metatiles, ~{final_tiles} tiles, {final_failed} failures"
                ),
            );
            let summary = TileJobSummary {
                task_id,
                kind: TileJobKind::Seed,
                layer_id: req.layer_id,
                gridset_name: req.gridset_name,
                min_zoom: req.min_zoom,
                max_zoom: req.max_zoom,
                units_completed: final_done,
                units_total: total_units,
                tiles_affected: final_tiles,
                failed_units: final_failed,
                resumed_from_checkpoint: resumed,
            };
            serde_json::to_value(summary)
                .map_err(|e| GsError::internal(format!("failed to encode seed summary: {e}")))
        },
    );

    Ok(task_id)
}

/// Spawn a background tile truncate task on `engine.tasks()` (`TILE-10`).
pub(crate) fn spawn_truncate_task(
    engine: DefaultTileCacheEngine,
    ctx: &RequestContext,
    req: TileJobRequest,
) -> GsResult<TaskId> {
    let ranges = plan_job_ranges(&engine, &req)?;
    let total_zooms = ranges.len() as u64;
    let title = format!(
        "Truncate layer {} ({} z{}..=z{})",
        req.layer_id, req.gridset_name, req.min_zoom, req.max_zoom
    );
    let owner = ctx.principal.username.clone();

    let tasks = Arc::clone(engine.tasks());
    let task_id = tasks.spawn(
        TaskKind::TileTruncate,
        title,
        owner,
        move |reporter: TaskReporter| async move {
            let task_id = reporter.task_id();
            reporter.log(
                "INFO",
                format!(
                    "starting truncate job (gridset={}, z={}..={}, style={:?})",
                    req.gridset_name, req.min_zoom, req.max_zoom, req.style_name
                ),
            );

            let mut total_deleted = 0u64;
            for (idx, range) in ranges.iter().enumerate() {
                reporter.check_cancelled()?;
                let deleted = engine
                    .truncate_tile_range(
                        req.layer_id,
                        &req.gridset_name,
                        req.style_name.as_deref(),
                        Some(req.format),
                        *range,
                    )
                    .await?;
                total_deleted += deleted;

                let done = (idx + 1) as u64;
                let progress = if total_zooms == 0 {
                    1.0
                } else {
                    (done as f32 / total_zooms as f32).clamp(0.0, 1.0)
                };
                reporter.set_progress(
                    progress,
                    Some(format!(
                        "z{}: truncated {deleted} tiles ({total_deleted} total)",
                        range.z
                    )),
                );
            }

            reporter.log(
                "INFO",
                format!("truncate job finished: {total_deleted} tiles removed"),
            );
            let summary = TileJobSummary {
                task_id,
                kind: TileJobKind::Truncate,
                layer_id: req.layer_id,
                gridset_name: req.gridset_name,
                min_zoom: req.min_zoom,
                max_zoom: req.max_zoom,
                units_completed: total_zooms,
                units_total: total_zooms,
                tiles_affected: total_deleted,
                failed_units: 0,
                resumed_from_checkpoint: false,
            };
            serde_json::to_value(summary).map_err(|e| {
                GsError::internal(format!("failed to encode truncate summary: {e}"))
            })
        },
    );

    Ok(task_id)
}
