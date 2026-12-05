//! GeoServer-RS Catalog Domain Model & Lock-Free RCU Engine (`gs-catalog`).
//!
//! Clean-room implementation of the geospatial catalog (`Workspace`, `Store`, `Resource`,
//! `Layer`, `LayerGroup`, `Style`, `ServiceConfig`) backed by `ArcSwap<CatalogSnapshot>`
//! over persistent `imbl::HashMap` structures (`CAT-23`, `B6`) and SQLite/PostgreSQL via `sqlx`.

use arc_swap::ArcSwap;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use compact_str::CompactString;
use gs_crs::CrsRef;
use gs_kernel::{
    BBox2D, EventBus, GsResult, LayerGroupId, LayerId, RequestContext, ResourceId, StoreId,
    StyleId, WorkspaceId,
};
use gs_security::CompiledAclIndex;
use gs_store_api::{DimensionDomain, StoreKind};
use gs_style::{StyleFormat, StyleIR};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Projection reconciliation strategy between native and declared SRS (`CAT-09`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProjectionPolicy {
    #[default]
    ForceDeclared,
    ReprojectToDeclared,
    KeepNative,
}

/// Resource sub-kind (`CAT-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResourceKind {
    Vector,
    Raster,
    Tile,
    WmsLayer,
    WmtsLayer,
}

/// LayerGroup publishing semantics (`CAT-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LayerGroupMode {
    #[default]
    Single,
    Opaque,
    Named,
    Container,
    EarthObservation,
}

/// Catalog Workspace / Namespace binding (`CAT-01`, `CAT-16`, `CAT-17`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub id: WorkspaceId,
    pub name: String,
    pub namespace_uri: String,
    pub is_default: bool,
    pub isolated: bool,
    pub settings: Value,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

/// Configured Data Store metadata (`CAT-02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoreInfo {
    pub id: StoreId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    pub store_type: String,
    pub kind: StoreKind,
    pub enabled: bool,
    /// Decrypted in memory only when opened; persisted encrypted via AES-256-GCM.
    pub connection_params: Value,
    pub description: Option<String>,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

/// SQL view parameter validation rule (`CAT-30`, `SEC-10`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqlViewParam {
    pub name: String,
    pub default_value: String,
    pub validation_regex: String,
}

/// Parameterized SQL View definition (`CAT-30`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqlViewDef {
    pub sql: String,
    pub geometry_column: Option<String>,
    pub geometry_srid: Option<i32>,
    pub key_column: Option<String>,
    pub params: Vec<SqlViewParam>,
}

/// Underlying FeatureType / Coverage / Tile resource (`CAT-03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceInfo {
    pub id: ResourceId,
    pub workspace_id: WorkspaceId,
    pub store_id: StoreId,
    pub name: String,
    pub native_name: String,
    pub kind: ResourceKind,
    pub native_crs: Option<CrsRef>,
    pub declared_crs: CrsRef,
    pub projection_policy: ProjectionPolicy,
    pub native_bbox: Option<BBox2D>,
    pub latlon_bbox: Option<BBox2D>,
    pub schema_override: Option<Value>,
    pub dimensions: Vec<DimensionDomain>,
    pub sql_view: Option<SqlViewDef>,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

/// Published Layer bound to a [`ResourceInfo`] and styles (`CAT-04`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerInfo {
    pub id: LayerId,
    pub workspace_id: WorkspaceId,
    pub resource_id: ResourceId,
    pub name: String,
    pub title: Option<String>,
    pub abstract_text: Option<String>,
    pub localized_titles: BTreeMap<String, String>,
    pub localized_abstracts: BTreeMap<String, String>,
    pub keywords: Vec<String>,
    pub default_style_id: Option<StyleId>,
    pub alternate_style_ids: Vec<StyleId>,
    pub enabled: bool,
    pub advertised: bool,
    pub queryable: bool,
    pub opaque: bool,
    pub tile_cache_config: Option<Value>,
    pub attribution: Option<Value>,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

/// Target item inside a [`LayerGroupInfo`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "target_kind", rename_all = "snake_case")]
pub enum LayerGroupTarget {
    Layer {
        layer_id: LayerId,
        override_style_id: Option<StyleId>,
    },
    Group {
        group_id: LayerGroupId,
    },
}

/// Ordered group of layers/nested groups (`CAT-05`, `CAT-06`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerGroupInfo {
    pub id: LayerGroupId,
    pub workspace_id: Option<WorkspaceId>,
    pub name: String,
    pub title: Option<String>,
    pub abstract_text: Option<String>,
    pub mode: LayerGroupMode,
    pub bounds: Option<BBox2D>,
    pub bounds_crs: Option<CrsRef>,
    pub items: Vec<LayerGroupTarget>,
    pub enabled: bool,
    pub advertised: bool,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

/// Catalog Style entity preserving raw source and precompiled [`StyleIR`] (`CAT-07`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleInfo {
    pub id: StyleId,
    pub workspace_id: Option<WorkspaceId>,
    pub name: String,
    pub format: StyleFormat,
    pub raw_content: String,
    pub compiled_ir: Option<StyleIR>,
    pub legend_config: Option<Value>,
    pub version: u64,
    pub updated_at: DateTime<Utc>,
}

/// Reference to a published layer or layer group resolved by qualified name (`ws:name`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PublishedRef {
    Layer(LayerId),
    LayerGroup(LayerGroupId),
}

/// Immutable, structurally-shared catalog snapshot served lock-free via [`ArcSwap`] (`CAT-23`).
#[derive(Debug, Clone, Default)]
pub struct CatalogSnapshot {
    pub revision: u64,
    pub workspaces_by_id: imbl::HashMap<WorkspaceId, Arc<WorkspaceInfo>>,
    pub workspaces_by_name: imbl::HashMap<CompactString, WorkspaceId>,
    pub default_workspace: Option<WorkspaceId>,
    pub stores_by_id: imbl::HashMap<StoreId, Arc<StoreInfo>>,
    pub resources_by_id: imbl::HashMap<ResourceId, Arc<ResourceInfo>>,
    pub layers_by_id: imbl::HashMap<LayerId, Arc<LayerInfo>>,
    pub published_by_qname: imbl::HashMap<(WorkspaceId, CompactString), PublishedRef>,
    pub layer_groups_by_id: imbl::HashMap<LayerGroupId, Arc<LayerGroupInfo>>,
    pub styles_by_id: imbl::HashMap<StyleId, Arc<StyleInfo>>,
    pub acl_index: Arc<CompiledAclIndex>,
}

impl CatalogSnapshot {
    /// Resolve a `"ws:name"` or local `"name"` (within a workspace or default workspace) in O(1).
    #[must_use]
    pub fn resolve_published(
        &self,
        scope_workspace: Option<WorkspaceId>,
        raw_name: &str,
    ) -> Option<PublishedRef> {
        if let Some((ws_name, local)) = raw_name.split_once(':') {
            let ws_id = *self.workspaces_by_name.get(ws_name)?;
            return self
                .published_by_qname
                .get(&(ws_id, CompactString::new(local)))
                .copied();
        }
        let ws_id = scope_workspace.or(self.default_workspace)?;
        self.published_by_qname
            .get(&(ws_id, CompactString::new(raw_name)))
            .copied()
    }
}

/// Persistence repository contract implemented for SQLite WAL and PostgreSQL (`PER-01`).
#[async_trait]
pub trait CatalogRepository: Send + Sync + 'static {
    async fn load_full_snapshot(&self) -> GsResult<CatalogSnapshot>;
    async fn current_revision(&self) -> GsResult<u64>;
    async fn upsert_workspace(&self, ctx: &RequestContext, ws: &WorkspaceInfo) -> GsResult<u64>;
    async fn delete_workspace(&self, ctx: &RequestContext, id: WorkspaceId) -> GsResult<u64>;
    async fn upsert_store(&self, ctx: &RequestContext, store: &StoreInfo) -> GsResult<u64>;
    async fn delete_store(&self, ctx: &RequestContext, id: StoreId) -> GsResult<u64>;
    async fn upsert_resource(&self, ctx: &RequestContext, res: &ResourceInfo) -> GsResult<u64>;
    async fn delete_resource(&self, ctx: &RequestContext, id: ResourceId) -> GsResult<u64>;
    async fn upsert_layer(&self, ctx: &RequestContext, layer: &LayerInfo) -> GsResult<u64>;
    async fn delete_layer(&self, ctx: &RequestContext, id: LayerId) -> GsResult<u64>;
    async fn upsert_layer_group(&self, ctx: &RequestContext, group: &LayerGroupInfo)
        -> GsResult<u64>;
    async fn delete_layer_group(&self, ctx: &RequestContext, id: LayerGroupId) -> GsResult<u64>;
    async fn upsert_style(&self, ctx: &RequestContext, style: &StyleInfo) -> GsResult<u64>;
    async fn delete_style(&self, ctx: &RequestContext, id: StyleId) -> GsResult<u64>;
}

/// Lock-free RCU catalog coordinator pairing [`ArcSwap<CatalogSnapshot>`] with [`CatalogRepository`].
pub struct CatalogEngine {
    snapshot: ArcSwap<CatalogSnapshot>,
    repo: Arc<dyn CatalogRepository>,
    events: EventBus,
}

impl std::fmt::Debug for CatalogEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogEngine")
            .field("revision", &self.snapshot.load().revision)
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
        })
    }

    /// Lock-free O(1) read of the current consistent [`CatalogSnapshot`].
    #[must_use]
    pub fn snapshot(&self) -> Arc<CatalogSnapshot> {
        self.snapshot.load_full()
    }

    /// Atomically swap in a newer snapshot.
    pub fn swap_snapshot(&self, next: CatalogSnapshot) {
        self.snapshot.store(Arc::new(next));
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
}
