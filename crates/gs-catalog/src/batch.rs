//! Batch transaction API (`CAT-25`), optimistic concurrency checks (`CAT-26`), and the
//! lock-free RCU [`CatalogEngine`] coordinating `ArcSwap<CatalogSnapshot>`, [`CatalogRepository`],
//! and [`EventBus`] (`CAT-27`, `B6`).

use crate::model::{
    ExpectedVersion, GlobalSettings, LayerGroupInfo, LayerGroupTarget, LayerInfo, ResourceInfo,
    ServiceConfig, ServiceType, StoreInfo, StyleInfo, WorkspaceInfo,
};
use crate::repo::CatalogRepository;
use crate::snapshot::{CascadeDeleteReport, CatalogSnapshot, RenameCascadeReport};
use crate::validation::{
    validate_layer, validate_layer_group, validate_resource, validate_service_config,
    validate_store, validate_style, validate_workspace,
};
use arc_swap::ArcSwap;
use chrono::Utc;
use gs_kernel::{
    CatalogEvent, ChangeOp, EventBus, EventEnvelope, GsError, GsResult, LayerGroupId, LayerId,
    RequestContext, ResourceId, StoreId, StyleId, WorkspaceId,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;

/// Single atomic catalog mutation included in a [`CatalogBatch`] (`CAT-25`).
#[derive(Debug, Clone)]
pub enum CatalogMutation {
    UpsertWorkspace {
        workspace: Box<WorkspaceInfo>,
        expected: ExpectedVersion,
    },
    DeleteWorkspace {
        id: WorkspaceId,
    },
    UpsertStore {
        store: Box<StoreInfo>,
        expected: ExpectedVersion,
    },
    DeleteStore {
        id: StoreId,
    },
    UpsertResource {
        resource: Box<ResourceInfo>,
        expected: ExpectedVersion,
    },
    DeleteResource {
        id: ResourceId,
    },
    UpsertLayer {
        layer: Box<LayerInfo>,
        expected: ExpectedVersion,
    },
    DeleteLayer {
        id: LayerId,
    },
    UpsertLayerGroup {
        group: Box<LayerGroupInfo>,
        expected: ExpectedVersion,
    },
    DeleteLayerGroup {
        id: LayerGroupId,
    },
    UpsertStyle {
        style: Box<StyleInfo>,
        expected: ExpectedVersion,
        version_comment: Option<String>,
    },
    DeleteStyle {
        id: StyleId,
    },
    UpsertServiceConfig {
        config: Box<ServiceConfig>,
        expected: ExpectedVersion,
    },
    DeleteServiceConfig {
        workspace_id: Option<WorkspaceId>,
        service_type: ServiceType,
    },
    UpdateGlobalSettings {
        settings: Box<GlobalSettings>,
        expected: ExpectedVersion,
    },
}

/// Builder for batching `N` catalog mutations into a single DB transaction and **one**
/// `ArcSwap<CatalogSnapshot>` swap (`CAT-25`, `B6`).
#[derive(Debug, Clone, Default)]
pub struct CatalogBatch {
    pub base_revision: Option<u64>,
    pub mutations: Vec<CatalogMutation>,
}

impl CatalogBatch {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Require that the catalog revision equals `rev` before committing (`R15`, `CAT-26`).
    #[must_use]
    pub fn with_base_revision(mut self, rev: u64) -> Self {
        self.base_revision = Some(rev);
        self
    }

    pub fn push(&mut self, mutation: CatalogMutation) -> &mut Self {
        self.mutations.push(mutation);
        self
    }

    pub fn upsert_workspace(&mut self, workspace: WorkspaceInfo) -> &mut Self {
        self.push(CatalogMutation::UpsertWorkspace {
            workspace: Box::new(workspace),
            expected: ExpectedVersion::Any,
        })
    }

    pub fn upsert_workspace_checked(
        &mut self,
        workspace: WorkspaceInfo,
        expected: ExpectedVersion,
    ) -> &mut Self {
        self.push(CatalogMutation::UpsertWorkspace {
            workspace: Box::new(workspace),
            expected,
        })
    }

    pub fn delete_workspace(&mut self, id: WorkspaceId) -> &mut Self {
        self.push(CatalogMutation::DeleteWorkspace { id })
    }

    pub fn upsert_store(&mut self, store: StoreInfo) -> &mut Self {
        self.push(CatalogMutation::UpsertStore {
            store: Box::new(store),
            expected: ExpectedVersion::Any,
        })
    }

    pub fn delete_store(&mut self, id: StoreId) -> &mut Self {
        self.push(CatalogMutation::DeleteStore { id })
    }

    pub fn upsert_resource(&mut self, resource: ResourceInfo) -> &mut Self {
        self.push(CatalogMutation::UpsertResource {
            resource: Box::new(resource),
            expected: ExpectedVersion::Any,
        })
    }

    pub fn delete_resource(&mut self, id: ResourceId) -> &mut Self {
        self.push(CatalogMutation::DeleteResource { id })
    }

    pub fn upsert_layer(&mut self, layer: LayerInfo) -> &mut Self {
        self.push(CatalogMutation::UpsertLayer {
            layer: Box::new(layer),
            expected: ExpectedVersion::Any,
        })
    }

    pub fn upsert_layer_checked(
        &mut self,
        layer: LayerInfo,
        expected: ExpectedVersion,
    ) -> &mut Self {
        self.push(CatalogMutation::UpsertLayer {
            layer: Box::new(layer),
            expected,
        })
    }

    pub fn delete_layer(&mut self, id: LayerId) -> &mut Self {
        self.push(CatalogMutation::DeleteLayer { id })
    }

    pub fn upsert_layer_group(&mut self, group: LayerGroupInfo) -> &mut Self {
        self.push(CatalogMutation::UpsertLayerGroup {
            group: Box::new(group),
            expected: ExpectedVersion::Any,
        })
    }

    pub fn delete_layer_group(&mut self, id: LayerGroupId) -> &mut Self {
        self.push(CatalogMutation::DeleteLayerGroup { id })
    }

    pub fn upsert_style(&mut self, style: StyleInfo, comment: Option<String>) -> &mut Self {
        self.push(CatalogMutation::UpsertStyle {
            style: Box::new(style),
            expected: ExpectedVersion::Any,
            version_comment: comment,
        })
    }

    pub fn delete_style(&mut self, id: StyleId) -> &mut Self {
        self.push(CatalogMutation::DeleteStyle { id })
    }

    pub fn upsert_service_config(&mut self, config: ServiceConfig) -> &mut Self {
        self.push(CatalogMutation::UpsertServiceConfig {
            config: Box::new(config),
            expected: ExpectedVersion::Any,
        })
    }

    pub fn delete_service_config(
        &mut self,
        workspace_id: Option<WorkspaceId>,
        service_type: ServiceType,
    ) -> &mut Self {
        self.push(CatalogMutation::DeleteServiceConfig {
            workspace_id,
            service_type,
        })
    }

    pub fn update_global_settings(&mut self, settings: GlobalSettings) -> &mut Self {
        self.push(CatalogMutation::UpdateGlobalSettings {
            settings: Box::new(settings),
            expected: ExpectedVersion::Any,
        })
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.mutations.is_empty()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.mutations.len()
    }
}

/// Summary returned after committing a [`CatalogBatch`].
#[derive(Debug, Clone)]
pub struct BatchCommitResult {
    pub revision: u64,
    pub applied_count: usize,
    pub events: Vec<CatalogEvent>,
}

/// Lock-free RCU catalog coordinator pairing [`ArcSwap<CatalogSnapshot>`] with [`CatalogRepository`].
///
/// Read paths call [`CatalogEngine::snapshot`] with zero locking (nanosecond atomic load).
/// Write paths serialize through an internal async mutex, validate against a structurally-shared
/// `imbl` staged snapshot, commit a single ACID DB transaction, execute ONE atomic snapshot swap,
/// and publish [`CatalogEvent`]s on [`EventBus`].
pub struct CatalogEngine {
    snapshot: ArcSwap<CatalogSnapshot>,
    repo: Arc<dyn CatalogRepository>,
    events: EventBus,
    write_lock: Mutex<()>,
    swap_count: AtomicU64,
}

impl std::fmt::Debug for CatalogEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogEngine")
            .field("revision", &self.snapshot.load().revision)
            .field("swap_count", &self.swap_count.load(Ordering::Relaxed))
            .finish()
    }
}

impl CatalogEngine {
    /// Construct a catalog engine around an initial snapshot and repository.
    #[must_use]
    pub fn new(
        initial: CatalogSnapshot,
        repo: Arc<dyn CatalogRepository>,
        events: EventBus,
    ) -> Arc<Self> {
        Arc::new(Self {
            snapshot: ArcSwap::from_pointee(initial),
            repo,
            events,
            write_lock: Mutex::new(()),
            swap_count: AtomicU64::new(0),
        })
    }

    /// Bootstrap a [`CatalogEngine`] by loading the initial consistent snapshot from `repo`.
    pub async fn load(repo: Arc<dyn CatalogRepository>, events: EventBus) -> GsResult<Arc<Self>> {
        let initial = repo.load_full_snapshot().await?;
        Ok(Self::new(initial, repo, events))
    }

    /// Lock-free O(1) read of the current consistent [`CatalogSnapshot`].
    #[must_use]
    pub fn snapshot(&self) -> Arc<CatalogSnapshot> {
        self.snapshot.load_full()
    }

    /// Atomically swap in a newer snapshot.
    pub fn swap_snapshot(&self, next: CatalogSnapshot) {
        self.snapshot.store(Arc::new(next));
        self.swap_count.fetch_add(1, Ordering::Relaxed);
    }

    /// Number of atomic snapshot swaps performed since engine startup (useful for batch tests).
    #[must_use]
    pub fn snapshot_swap_count(&self) -> u64 {
        self.swap_count.load(Ordering::Relaxed)
    }

    /// Borrow the underlying persistence repository.
    #[must_use]
    pub fn repository(&self) -> &Arc<dyn CatalogRepository> {
        &self.repo
    }

    /// Borrow the catalog event bus.
    #[must_use]
    pub fn events(&self) -> &EventBus {
        &self.events
    }

    /// Reload the full consistent snapshot from persistence and broadcast [`CatalogEvent::CatalogReloaded`].
    pub async fn reload_from_repository(&self, actor: &str) -> GsResult<u64> {
        let _guard = self.write_lock.lock().await;
        let fresh = self.repo.load_full_snapshot().await?;
        let rev = fresh.revision;
        self.swap_snapshot(fresh);
        self.events.publish(EventEnvelope::new(
            rev,
            actor,
            CatalogEvent::CatalogReloaded { revision: rev },
        ));
        Ok(rev)
    }

    /// Validate and atomically commit `N` catalog mutations in ONE DB transaction and ONE
    /// `ArcSwap<CatalogSnapshot>` swap (`CAT-25`, `CAT-26`, `B6`).
    pub async fn commit_batch(
        &self,
        ctx: &RequestContext,
        batch: CatalogBatch,
    ) -> GsResult<BatchCommitResult> {
        ctx.check_cancelled()?;
        let _guard = self.write_lock.lock().await;

        let current = self.snapshot.load_full();
        if let Some(expected_rev) = batch.base_revision {
            if current.revision != expected_rev {
                return Err(GsError::PreconditionFailed {
                    message: format!(
                        "catalog revision conflict: expected base_revision={expected_rev}, current={}",
                        current.revision
                    ),
                });
            }
        }
        if batch.mutations.is_empty() {
            return Ok(BatchCommitResult {
                revision: current.revision,
                applied_count: 0,
                events: Vec::new(),
            });
        }

        // Stage all mutations onto a structurally-shared `imbl` snapshot clone (O(k log n))
        let mut staged = (*current).clone();
        let mut prepared_mutations = Vec::with_capacity(batch.mutations.len());
        let mut events = Vec::with_capacity(batch.mutations.len());
        let now = Utc::now();

        for mutation in batch.mutations {
            let (prepared, ev) = stage_mutation(&mut staged, mutation, now)?;
            prepared_mutations.push(prepared);
            if let Some(e) = ev {
                events.push(e);
            }
        }

        // Persist entire batch in ONE ACID transaction
        let new_revision = self
            .repo
            .apply_batch(ctx, &prepared_mutations, batch.base_revision)
            .await?;

        staged.revision = new_revision;
        let applied_count = prepared_mutations.len();

        // Single atomic RCU snapshot swap for the entire batch!
        self.swap_snapshot(staged);

        // Broadcast events after snapshot visibility is guaranteed
        let actor = ctx.principal.username.clone();
        for ev in &events {
            self.events
                .publish(EventEnvelope::new(new_revision, actor.clone(), ev.clone()));
        }

        Ok(BatchCommitResult {
            revision: new_revision,
            applied_count,
            events,
        })
    }

    /// Upsert a workspace with optional optimistic concurrency check.
    pub async fn upsert_workspace(
        &self,
        ctx: &RequestContext,
        ws: WorkspaceInfo,
        expected: ExpectedVersion,
    ) -> GsResult<u64> {
        let mut batch = CatalogBatch::new();
        batch.upsert_workspace_checked(ws, expected);
        Ok(self.commit_batch(ctx, batch).await?.revision)
    }

    /// Delete a workspace, either failing if dependents exist (`cascade == false`) or cascading
    /// cleanly across all dependent stores, resources, layers, groups, and styles (`CAT-20`).
    pub async fn delete_workspace(
        &self,
        ctx: &RequestContext,
        id: WorkspaceId,
        cascade: bool,
    ) -> GsResult<CascadeDeleteReport> {
        let snap = self.snapshot();
        let report = snap.impact_delete_workspace(id)?;
        if report.has_dependents && !cascade {
            return Err(GsError::Conflict {
                message: format!(
                    "workspace '{}' has dependent entities (stores={}, layers={}, groups={}, styles={}); retry with cascade=true",
                    report.target_name,
                    report.deleted_stores.len(),
                    report.deleted_layers.len(),
                    report.deleted_layer_groups.len(),
                    report.deleted_styles.len()
                ),
            });
        }
        let batch = build_cascade_delete_batch(&snap, &report);
        self.commit_batch(ctx, batch).await?;
        Ok(report)
    }

    /// Upsert a store.
    pub async fn upsert_store(
        &self,
        ctx: &RequestContext,
        store: StoreInfo,
        expected: ExpectedVersion,
    ) -> GsResult<u64> {
        let mut batch = CatalogBatch::new();
        batch.push(CatalogMutation::UpsertStore {
            store: Box::new(store),
            expected,
        });
        Ok(self.commit_batch(ctx, batch).await?.revision)
    }

    /// Delete a store with optional cascade (`CAT-20`).
    pub async fn delete_store(
        &self,
        ctx: &RequestContext,
        id: StoreId,
        cascade: bool,
    ) -> GsResult<CascadeDeleteReport> {
        let snap = self.snapshot();
        let report = snap.impact_delete_store(id)?;
        if report.has_dependents && !cascade {
            return Err(GsError::Conflict {
                message: format!(
                    "store '{}' has {} dependent resource(s) and {} layer(s); retry with cascade=true",
                    report.target_name,
                    report.deleted_resources.len(),
                    report.deleted_layers.len()
                ),
            });
        }
        let batch = build_cascade_delete_batch(&snap, &report);
        self.commit_batch(ctx, batch).await?;
        Ok(report)
    }

    /// Upsert a resource.
    pub async fn upsert_resource(
        &self,
        ctx: &RequestContext,
        resource: ResourceInfo,
        expected: ExpectedVersion,
    ) -> GsResult<u64> {
        let mut batch = CatalogBatch::new();
        batch.push(CatalogMutation::UpsertResource {
            resource: Box::new(resource),
            expected,
        });
        Ok(self.commit_batch(ctx, batch).await?.revision)
    }

    /// Delete a resource with optional cascade (`CAT-20`).
    pub async fn delete_resource(
        &self,
        ctx: &RequestContext,
        id: ResourceId,
        cascade: bool,
    ) -> GsResult<CascadeDeleteReport> {
        let snap = self.snapshot();
        let report = snap.impact_delete_resource(id)?;
        if report.has_dependents && !cascade {
            return Err(GsError::Conflict {
                message: format!(
                    "resource '{}' has {} dependent layer(s); retry with cascade=true",
                    report.target_name,
                    report.deleted_layers.len()
                ),
            });
        }
        let batch = build_cascade_delete_batch(&snap, &report);
        self.commit_batch(ctx, batch).await?;
        Ok(report)
    }

    /// Upsert a layer.
    pub async fn upsert_layer(
        &self,
        ctx: &RequestContext,
        layer: LayerInfo,
        expected: ExpectedVersion,
    ) -> GsResult<u64> {
        let mut batch = CatalogBatch::new();
        batch.upsert_layer_checked(layer, expected);
        Ok(self.commit_batch(ctx, batch).await?.revision)
    }

    /// Delete a layer with optional cascade detaching it from parent layer groups (`CAT-20`).
    pub async fn delete_layer(
        &self,
        ctx: &RequestContext,
        id: LayerId,
        cascade: bool,
    ) -> GsResult<CascadeDeleteReport> {
        let snap = self.snapshot();
        let report = snap.impact_delete_layer(id)?;
        if report.has_dependents && !cascade {
            return Err(GsError::Conflict {
                message: format!(
                    "layer '{}' is referenced by {} layer group(s); retry with cascade=true",
                    report.target_name,
                    report.modified_layer_groups.len()
                ),
            });
        }
        let batch = build_cascade_delete_batch(&snap, &report);
        self.commit_batch(ctx, batch).await?;
        Ok(report)
    }

    /// Upsert a layer group (automatically runs cycle detection!).
    pub async fn upsert_layer_group(
        &self,
        ctx: &RequestContext,
        group: LayerGroupInfo,
        expected: ExpectedVersion,
    ) -> GsResult<u64> {
        let mut batch = CatalogBatch::new();
        batch.push(CatalogMutation::UpsertLayerGroup {
            group: Box::new(group),
            expected,
        });
        Ok(self.commit_batch(ctx, batch).await?.revision)
    }

    /// Delete a layer group with optional cascade detaching it from parent groups (`CAT-20`).
    pub async fn delete_layer_group(
        &self,
        ctx: &RequestContext,
        id: LayerGroupId,
        cascade: bool,
    ) -> GsResult<CascadeDeleteReport> {
        let snap = self.snapshot();
        let report = snap.impact_delete_layer_group(id)?;
        if report.has_dependents && !cascade {
            return Err(GsError::Conflict {
                message: format!(
                    "layer group '{}' is referenced by {} parent group(s); retry with cascade=true",
                    report.target_name,
                    report.modified_layer_groups.len()
                ),
            });
        }
        let batch = build_cascade_delete_batch(&snap, &report);
        self.commit_batch(ctx, batch).await?;
        Ok(report)
    }

    /// Upsert a style and record an immutable version entry (`STY-13`).
    pub async fn upsert_style(
        &self,
        ctx: &RequestContext,
        style: StyleInfo,
        expected: ExpectedVersion,
        version_comment: Option<String>,
    ) -> GsResult<u64> {
        let mut batch = CatalogBatch::new();
        batch.push(CatalogMutation::UpsertStyle {
            style: Box::new(style),
            expected,
            version_comment,
        });
        Ok(self.commit_batch(ctx, batch).await?.revision)
    }

    /// Delete a style with optional cascade detaching it from layers and layer groups (`CAT-20`).
    pub async fn delete_style(
        &self,
        ctx: &RequestContext,
        id: StyleId,
        cascade: bool,
    ) -> GsResult<CascadeDeleteReport> {
        let snap = self.snapshot();
        let report = snap.impact_delete_style(id)?;
        if report.has_dependents && !cascade {
            return Err(GsError::Conflict {
                message: format!(
                    "style '{}' is referenced by {} layer(s) and {} group(s); retry with cascade=true",
                    report.target_name,
                    report.modified_layers.len(),
                    report.modified_layer_groups.len()
                ),
            });
        }
        let batch = build_cascade_delete_batch(&snap, &report);
        self.commit_batch(ctx, batch).await?;
        Ok(report)
    }

    /// Upsert a global or workspace service configuration (`CAT-15`).
    pub async fn upsert_service_config(
        &self,
        ctx: &RequestContext,
        config: ServiceConfig,
        expected: ExpectedVersion,
    ) -> GsResult<u64> {
        let mut batch = CatalogBatch::new();
        batch.push(CatalogMutation::UpsertServiceConfig {
            config: Box::new(config),
            expected,
        });
        Ok(self.commit_batch(ctx, batch).await?.revision)
    }

    /// Update global server settings (`CFG-10`).
    pub async fn update_global_settings(
        &self,
        ctx: &RequestContext,
        settings: GlobalSettings,
        expected: ExpectedVersion,
    ) -> GsResult<u64> {
        let mut batch = CatalogBatch::new();
        batch.push(CatalogMutation::UpdateGlobalSettings {
            settings: Box::new(settings),
            expected,
        });
        Ok(self.commit_batch(ctx, batch).await?.revision)
    }

    /// Rename a workspace, emit tile cache invalidation events for contained layers, and return
    /// a [`RenameCascadeReport`] (`CAT-21`).
    pub async fn rename_workspace(
        &self,
        ctx: &RequestContext,
        id: WorkspaceId,
        new_name: &str,
    ) -> GsResult<RenameCascadeReport> {
        let snap = self.snapshot();
        let report = snap.plan_rename_workspace(id, new_name)?;
        let ws = snap
            .workspaces_by_id
            .get(&id)
            .ok_or_else(|| GsError::not_found("workspace", id.to_string()))?;
        let mut updated = (**ws).clone();
        updated.name = new_name.to_owned();
        let rev = self
            .upsert_workspace(ctx, updated, ExpectedVersion::Exact(ws.version))
            .await?;
        for &lid in &report.tile_cache_invalidation_layers {
            self.events.publish(EventEnvelope::new(
                rev,
                ctx.principal.username.clone(),
                CatalogEvent::TileCacheInvalidated {
                    layer_id: lid,
                    affected_bbox: None,
                },
            ));
        }
        Ok(report)
    }

    /// Rename a layer, emit tile cache invalidation, and return a [`RenameCascadeReport`] (`CAT-21`).
    pub async fn rename_layer(
        &self,
        ctx: &RequestContext,
        id: LayerId,
        new_name: &str,
    ) -> GsResult<RenameCascadeReport> {
        let snap = self.snapshot();
        let report = snap.plan_rename_layer(id, new_name)?;
        let layer = snap
            .layers_by_id
            .get(&id)
            .ok_or_else(|| GsError::not_found("layer", id.to_string()))?;
        let mut updated = (**layer).clone();
        updated.name = new_name.to_owned();
        let rev = self
            .upsert_layer(ctx, updated, ExpectedVersion::Exact(layer.version))
            .await?;
        self.events.publish(EventEnvelope::new(
            rev,
            ctx.principal.username.clone(),
            CatalogEvent::TileCacheInvalidated {
                layer_id: id,
                affected_bbox: None,
            },
        ));
        Ok(report)
    }

    /// Rename a style and invalidate tile caches of referencing layers (`CAT-21`).
    pub async fn rename_style(
        &self,
        ctx: &RequestContext,
        id: StyleId,
        new_name: &str,
    ) -> GsResult<RenameCascadeReport> {
        let snap = self.snapshot();
        let report = snap.plan_rename_style(id, new_name)?;
        let style = snap
            .styles_by_id
            .get(&id)
            .ok_or_else(|| GsError::not_found("style", id.to_string()))?;
        let mut updated = (**style).clone();
        updated.name = new_name.to_owned();
        let rev = self
            .upsert_style(
                ctx,
                updated,
                ExpectedVersion::Exact(style.version),
                Some(format!("renamed from '{}' to '{new_name}'", style.name)),
            )
            .await?;
        for &lid in &report.tile_cache_invalidation_layers {
            self.events.publish(EventEnvelope::new(
                rev,
                ctx.principal.username.clone(),
                CatalogEvent::TileCacheInvalidated {
                    layer_id: lid,
                    affected_bbox: None,
                },
            ));
        }
        Ok(report)
    }

    /// Atomically clone an entire workspace and all its child entities in a single batch (`CAT-22`).
    pub async fn clone_workspace(
        &self,
        ctx: &RequestContext,
        source_id: WorkspaceId,
        new_name: &str,
        new_namespace_uri: &str,
    ) -> GsResult<WorkspaceInfo> {
        let snap = self.snapshot();
        let bundle = snap.build_cloned_workspace(source_id, new_name, new_namespace_uri)?;
        let cloned_ws = bundle.workspace.clone();
        let mut batch = CatalogBatch::new();
        batch.upsert_workspace(bundle.workspace);
        for st in bundle.stores {
            batch.upsert_store(st);
        }
        for sy in bundle.styles {
            batch.upsert_style(sy, Some("cloned from workspace".to_owned()));
        }
        for res in bundle.resources {
            batch.upsert_resource(res);
        }
        for lay in bundle.layers {
            batch.upsert_layer(lay);
        }
        for grp in bundle.layer_groups {
            batch.upsert_layer_group(grp);
        }
        for cfg in bundle.service_configs {
            batch.upsert_service_config(cfg);
        }
        self.commit_batch(ctx, batch).await?;
        Ok(cloned_ws)
    }

    /// Atomically clone a layer and its resource in a single batch (`CAT-22`).
    pub async fn clone_layer(
        &self,
        ctx: &RequestContext,
        source_layer_id: LayerId,
        new_name: &str,
    ) -> GsResult<LayerInfo> {
        let snap = self.snapshot();
        let (new_res, new_layer) = snap.build_cloned_layer(source_layer_id, new_name)?;
        let ret = new_layer.clone();
        let mut batch = CatalogBatch::new();
        batch.upsert_resource(new_res);
        batch.upsert_layer(new_layer);
        self.commit_batch(ctx, batch).await?;
        Ok(ret)
    }

    /// Clone a style into a new name and optional target workspace (`CAT-22`).
    pub async fn clone_style(
        &self,
        ctx: &RequestContext,
        source_style_id: StyleId,
        new_name: &str,
        target_workspace: Option<WorkspaceId>,
    ) -> GsResult<StyleInfo> {
        let snap = self.snapshot();
        let cloned = snap.build_cloned_style(source_style_id, new_name, target_workspace)?;
        let ret = cloned.clone();
        self.upsert_style(
            ctx,
            cloned,
            ExpectedVersion::Any,
            Some("cloned style".to_owned()),
        )
        .await?;
        Ok(ret)
    }
}

fn build_cascade_delete_batch(
    snap: &CatalogSnapshot,
    report: &CascadeDeleteReport,
) -> CatalogBatch {
    let mut batch = CatalogBatch::new();

    // 1. Detach references from surviving layer groups first
    let del_layers: std::collections::HashSet<LayerId> =
        report.deleted_layers.iter().copied().collect();
    let del_groups: std::collections::HashSet<LayerGroupId> =
        report.deleted_layer_groups.iter().copied().collect();
    let del_styles: std::collections::HashSet<StyleId> =
        report.deleted_styles.iter().copied().collect();

    for &gid in &report.modified_layer_groups {
        if let Some(group) = snap.layer_groups_by_id.get(&gid) {
            let mut updated = (**group).clone();
            if updated
                .root_layer_id
                .is_some_and(|l| del_layers.contains(&l))
            {
                updated.root_layer_id = None;
                updated.root_layer_style_id = None;
            }
            if updated
                .root_layer_style_id
                .is_some_and(|s| del_styles.contains(&s))
            {
                updated.root_layer_style_id = None;
            }
            updated.items = updated
                .items
                .into_iter()
                .filter_map(|item| match item {
                    LayerGroupTarget::Layer {
                        layer_id,
                        override_style_id,
                    } => {
                        if del_layers.contains(&layer_id) {
                            None
                        } else {
                            let override_style_id = override_style_id
                                .filter(|s| !del_styles.contains(s));
                            Some(LayerGroupTarget::Layer {
                                layer_id,
                                override_style_id,
                            })
                        }
                    }
                    LayerGroupTarget::Group { group_id } => {
                        if del_groups.contains(&group_id) {
                            None
                        } else {
                            Some(LayerGroupTarget::Group { group_id })
                        }
                    }
                })
                .collect();
            batch.upsert_layer_group(updated);
        }
    }

    // 2. Detach deleted styles from surviving layers
    for &lid in &report.modified_layers {
        if let Some(layer) = snap.layers_by_id.get(&lid) {
            let mut updated = (**layer).clone();
            if updated
                .default_style_id
                .is_some_and(|s| del_styles.contains(&s))
            {
                updated.default_style_id = None;
            }
            updated
                .alternate_style_ids
                .retain(|s| !del_styles.contains(s));
            batch.upsert_layer(updated);
        }
    }

    // 3. Delete entities in reverse dependency order (groups -> layers -> resources -> stores -> styles -> workspaces)
    for &gid in &report.deleted_layer_groups {
        batch.delete_layer_group(gid);
    }
    for &lid in &report.deleted_layers {
        batch.delete_layer(lid);
    }
    for &rid in &report.deleted_resources {
        batch.delete_resource(rid);
    }
    for &sid in &report.deleted_stores {
        batch.delete_store(sid);
    }
    for &syid in &report.deleted_styles {
        batch.delete_style(syid);
    }
    for &wid in &report.deleted_workspaces {
        for svc in [
            ServiceType::Wms,
            ServiceType::Wfs,
            ServiceType::Wcs,
            ServiceType::Wmts,
            ServiceType::OgcApi,
        ] {
            if snap.service_configs.contains_key(&(Some(wid), svc)) {
                batch.delete_service_config(Some(wid), svc);
            }
        }
        batch.delete_workspace(wid);
    }
    batch
}

fn stage_mutation(
    staged: &mut CatalogSnapshot,
    mutation: CatalogMutation,
    now: chrono::DateTime<Utc>,
) -> GsResult<(CatalogMutation, Option<CatalogEvent>)> {
    match mutation {
        CatalogMutation::UpsertWorkspace {
            mut workspace,
            expected,
        } => {
            let existing = staged.workspaces_by_id.get(&workspace.id).cloned();
            expected.check(
                "workspace",
                &workspace.id.to_string(),
                existing.as_ref().map(|w| w.version),
            )?;
            validate_workspace(staged, &workspace)?;
            workspace.version = existing.as_ref().map_or(1, |w| w.version + 1);
            workspace.updated_at = now;
            let op = if existing.is_some() {
                ChangeOp::Modified
            } else {
                ChangeOp::Added
            };
            let ev = CatalogEvent::WorkspaceChanged {
                op,
                workspace_id: workspace.id,
            };
            staged.apply_workspace((*workspace).clone());
            Ok((
                CatalogMutation::UpsertWorkspace {
                    workspace,
                    expected: ExpectedVersion::Any,
                },
                Some(ev),
            ))
        }
        CatalogMutation::DeleteWorkspace { id } => {
            if staged.remove_workspace(id).is_none() {
                return Err(GsError::not_found("workspace", id.to_string()));
            }
            Ok((
                CatalogMutation::DeleteWorkspace { id },
                Some(CatalogEvent::WorkspaceChanged {
                    op: ChangeOp::Removed,
                    workspace_id: id,
                }),
            ))
        }
        CatalogMutation::UpsertStore {
            mut store,
            expected,
        } => {
            let existing = staged.stores_by_id.get(&store.id).cloned();
            expected.check(
                "store",
                &store.id.to_string(),
                existing.as_ref().map(|s| s.version),
            )?;
            validate_store(staged, &store)?;
            store.version = existing.as_ref().map_or(1, |s| s.version + 1);
            store.updated_at = now;
            let op = if existing.is_some() {
                ChangeOp::Modified
            } else {
                ChangeOp::Added
            };
            let ev = CatalogEvent::StoreChanged {
                op,
                workspace_id: store.workspace_id,
                store_id: store.id,
            };
            staged.apply_store((*store).clone());
            Ok((
                CatalogMutation::UpsertStore {
                    store,
                    expected: ExpectedVersion::Any,
                },
                Some(ev),
            ))
        }
        CatalogMutation::DeleteStore { id } => {
            let removed = staged
                .remove_store(id)
                .ok_or_else(|| GsError::not_found("store", id.to_string()))?;
            Ok((
                CatalogMutation::DeleteStore { id },
                Some(CatalogEvent::StoreChanged {
                    op: ChangeOp::Removed,
                    workspace_id: removed.workspace_id,
                    store_id: id,
                }),
            ))
        }
        CatalogMutation::UpsertResource {
            mut resource,
            expected,
        } => {
            let existing = staged.resources_by_id.get(&resource.id).cloned();
            expected.check(
                "resource",
                &resource.id.to_string(),
                existing.as_ref().map(|r| r.version),
            )?;
            validate_resource(staged, &resource)?;
            resource.version = existing.as_ref().map_or(1, |r| r.version + 1);
            resource.updated_at = now;
            let op = if existing.is_some() {
                ChangeOp::Modified
            } else {
                ChangeOp::Added
            };
            let ev = CatalogEvent::ResourceChanged {
                op,
                workspace_id: resource.workspace_id,
                store_id: resource.store_id,
                resource_id: resource.id,
            };
            staged.apply_resource((*resource).clone());
            Ok((
                CatalogMutation::UpsertResource {
                    resource,
                    expected: ExpectedVersion::Any,
                },
                Some(ev),
            ))
        }
        CatalogMutation::DeleteResource { id } => {
            let removed = staged
                .remove_resource(id)
                .ok_or_else(|| GsError::not_found("resource", id.to_string()))?;
            Ok((
                CatalogMutation::DeleteResource { id },
                Some(CatalogEvent::ResourceChanged {
                    op: ChangeOp::Removed,
                    workspace_id: removed.workspace_id,
                    store_id: removed.store_id,
                    resource_id: id,
                }),
            ))
        }
        CatalogMutation::UpsertLayer {
            mut layer,
            expected,
        } => {
            let existing = staged.layers_by_id.get(&layer.id).cloned();
            expected.check(
                "layer",
                &layer.id.to_string(),
                existing.as_ref().map(|l| l.version),
            )?;
            validate_layer(staged, &layer)?;
            layer.version = existing.as_ref().map_or(1, |l| l.version + 1);
            layer.updated_at = now;
            let op = if existing.is_some() {
                ChangeOp::Modified
            } else {
                ChangeOp::Added
            };
            let ev = CatalogEvent::LayerChanged {
                op,
                workspace_id: layer.workspace_id,
                layer_id: layer.id,
            };
            staged.apply_layer((*layer).clone());
            Ok((
                CatalogMutation::UpsertLayer {
                    layer,
                    expected: ExpectedVersion::Any,
                },
                Some(ev),
            ))
        }
        CatalogMutation::DeleteLayer { id } => {
            let removed = staged
                .remove_layer(id)
                .ok_or_else(|| GsError::not_found("layer", id.to_string()))?;
            Ok((
                CatalogMutation::DeleteLayer { id },
                Some(CatalogEvent::LayerChanged {
                    op: ChangeOp::Removed,
                    workspace_id: removed.workspace_id,
                    layer_id: id,
                }),
            ))
        }
        CatalogMutation::UpsertLayerGroup {
            mut group,
            expected,
        } => {
            let existing = staged.layer_groups_by_id.get(&group.id).cloned();
            expected.check(
                "layer_group",
                &group.id.to_string(),
                existing.as_ref().map(|g| g.version),
            )?;
            validate_layer_group(staged, &group)?;
            group.version = existing.as_ref().map_or(1, |g| g.version + 1);
            group.updated_at = now;
            let op = if existing.is_some() {
                ChangeOp::Modified
            } else {
                ChangeOp::Added
            };
            let ev = CatalogEvent::LayerGroupChanged {
                op,
                workspace_id: group.workspace_id,
                layer_group_id: group.id,
            };
            staged.apply_layer_group((*group).clone());
            Ok((
                CatalogMutation::UpsertLayerGroup {
                    group,
                    expected: ExpectedVersion::Any,
                },
                Some(ev),
            ))
        }
        CatalogMutation::DeleteLayerGroup { id } => {
            let removed = staged
                .remove_layer_group(id)
                .ok_or_else(|| GsError::not_found("layer_group", id.to_string()))?;
            Ok((
                CatalogMutation::DeleteLayerGroup { id },
                Some(CatalogEvent::LayerGroupChanged {
                    op: ChangeOp::Removed,
                    workspace_id: removed.workspace_id,
                    layer_group_id: id,
                }),
            ))
        }
        CatalogMutation::UpsertStyle {
            mut style,
            expected,
            version_comment,
        } => {
            let existing = staged.styles_by_id.get(&style.id).cloned();
            expected.check(
                "style",
                &style.id.to_string(),
                existing.as_ref().map(|s| s.version),
            )?;
            validate_style(staged, &style)?;
            style.version = existing.as_ref().map_or(1, |s| s.version + 1);
            style.updated_at = now;
            let op = if existing.is_some() {
                ChangeOp::Modified
            } else {
                ChangeOp::Added
            };
            let ev = CatalogEvent::StyleChanged {
                op,
                workspace_id: style.workspace_id,
                style_id: style.id,
            };
            staged.apply_style((*style).clone());
            Ok((
                CatalogMutation::UpsertStyle {
                    style,
                    expected: ExpectedVersion::Any,
                    version_comment,
                },
                Some(ev),
            ))
        }
        CatalogMutation::DeleteStyle { id } => {
            let removed = staged
                .remove_style(id)
                .ok_or_else(|| GsError::not_found("style", id.to_string()))?;
            Ok((
                CatalogMutation::DeleteStyle { id },
                Some(CatalogEvent::StyleChanged {
                    op: ChangeOp::Removed,
                    workspace_id: removed.workspace_id,
                    style_id: id,
                }),
            ))
        }
        CatalogMutation::UpsertServiceConfig {
            mut config,
            expected,
        } => {
            let existing = staged
                .service_configs
                .get(&(config.workspace_id, config.service_type))
                .cloned();
            expected.check(
                "service_config",
                &config.id.to_string(),
                existing.as_ref().map(|c| c.version),
            )?;
            validate_service_config(staged, &config)?;
            config.version = existing.as_ref().map_or(1, |c| c.version + 1);
            config.updated_at = now;
            let ev = CatalogEvent::ServiceConfigChanged {
                workspace_id: config.workspace_id,
                service_type: config.service_type.as_str().to_owned(),
            };
            staged.apply_service_config((*config).clone());
            Ok((
                CatalogMutation::UpsertServiceConfig {
                    config,
                    expected: ExpectedVersion::Any,
                },
                Some(ev),
            ))
        }
        CatalogMutation::DeleteServiceConfig {
            workspace_id,
            service_type,
        } => {
            if staged
                .remove_service_config(workspace_id, service_type)
                .is_none()
            {
                return Err(GsError::not_found(
                    "service_config",
                    service_type.as_str(),
                ));
            }
            Ok((
                CatalogMutation::DeleteServiceConfig {
                    workspace_id,
                    service_type,
                },
                Some(CatalogEvent::ServiceConfigChanged {
                    workspace_id,
                    service_type: service_type.as_str().to_owned(),
                }),
            ))
        }
        CatalogMutation::UpdateGlobalSettings {
            mut settings,
            expected,
        } => {
            let existing_ver = staged.global_settings.version;
            expected.check("global_settings", "global", Some(existing_ver))?;
            settings.version = existing_ver + 1;
            settings.updated_at = now;
            staged.apply_global_settings((*settings).clone());
            Ok((
                CatalogMutation::UpdateGlobalSettings {
                    settings,
                    expected: ExpectedVersion::Any,
                },
                None,
            ))
        }
    }
}
