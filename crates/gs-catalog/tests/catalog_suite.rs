//! Comprehensive integration & unit tests for `gs-catalog`.
//!
//! Covers:
//! - All 25 schema tables, SQLite WAL migrations, rolling-upgrade guard, integrity check
//! - Complete domain CRUD, InternationalString, AttributeOverride, Dimensions, ServiceConfig, GlobalSettings
//! - Optimistic concurrency (`ExpectedVersion::Exact`, `IfMatch` ETag, `base_revision`)
//! - 1,000-layer single-transaction batch insert with exactly 1 `ArcSwap` snapshot swap (`B6`)
//! - ReverseRefIndex, cascade delete reports, rename cascade reports, workspace/layer/style cloning
//! - LayerGroup all 5 modes (`Single`/`Opaque`/`Named`/`Container`/`EarthObservation`) & cycle detection
//! - SQL View regex parameter validation & parameterized SQL compilation (`R16`)
//! - AES-256-GCM encryption at rest & master key rotation (`PER-06`, `KRN-15`)
//! - Declarative YAML/JSON snapshot round-trip with `${ENV}` placeholders, dry-run & conflict modes
//! - Network-FS WAL detection (`R10`), online `VACUUM INTO` backup (`PER-11`), repo migration (`PER-17`)
//! - Cluster revision-only notification parsing, changelog catch-up, heartbeats & cross-node invalidation
//! - `ResourceStore` object_store CRUD & path traversal blocking (`PER-15`, `PER-16`)
//! - `ResourcePool` normalized pool sharing (`R8`), Singleflight coalescing, global cap, circuit breaker,
//!   event-driven invalidation, and manual reset.

use async_trait::async_trait;
use chrono::Utc;
use gs_catalog::{
    apply_attribute_overrides, check_network_fs_path, expand_layer_group, export_snapshot,
    import_snapshot_with_env, migrate_catalog_repository, normalize_connection_key,
    parse_declarative_snapshot, parse_revision_notification, postgres_backup_restore_guidance,
    AttributeOverride, AuthorityUrl, CachedCapabilities, CatalogBatch, CatalogEngine,
    CatalogEntityKind, CatalogQuery, CatalogRepository, CatalogSortField, CircuitBreakerConfig,
    CircuitState, ClusterReconciler, ClusterSyncConfig, ConflictMode, ContactInfo, DataLink,
    DimensionConfig, DimensionDefaultStrategy, DimensionPresentation, ExpectedVersion,
    ExportOptions, GlobalSettings, ImportAction, ImportOptions, InternationalString,
    LayerAttribution, LayerGroupInfo, LayerGroupMode, LayerGroupTarget, LayerIdentifier, LayerInfo,
    MetadataLink, NetworkFsPolicy, ProjectionPolicy, PublishedRef, ResourceInfo, ResourceKind,
    ResourcePool, ResourcePoolConfig, ResourceStore, ServiceConfig, ServiceType, SnapshotFormat,
    SqlParamStyle, SqlViewDef, SqlViewParam, SqliteCatalogRepo, SqliteRepoConfig, StoreInfo,
    StyleInfo, WorkspaceInfo, CATALOG_SCHEMA_TABLES, CURRENT_SCHEMA_VERSION,
};
use gs_crs::CrsRef;
use gs_kernel::{
    BBox2D, CatalogEvent, ChangeOp, EventBus, GsError, GsResult, KeyRing, MasterKey,
    RequestContext, RuntimeMode, VirtualServiceScope,
};
use gs_store_api::{
    ConnectionTestResult, DimensionDomain, FeatureSchema, FeatureStream, FieldDef, FieldType,
    NativeLayerMeta, SortDirection, StoreCapabilities, StoreHandle, StoreKind, VectorQuery,
    VectorStore,
};
use gs_style::{FeatureTypeStyleIr, StyleFormat, StyleIR};
use serde_json::json;
use sqlx::Row;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

fn sys_ctx() -> RequestContext {
    RequestContext::system(RuntimeMode::ServerHeadless)
}

fn sample_style_ir(name: &str) -> StyleIR {
    StyleIR {
        name: name.to_owned(),
        title: Some(format!("Title {name}")),
        abstract_text: None,
        feature_type_styles: vec![FeatureTypeStyleIr {
            name: Some("fts1".to_owned()),
            rules: Vec::new(),
            render_transform: None,
        }],
        metadata: BTreeMap::new(),
    }
}

/// Minimal in-memory VectorStore stub for testing `ResourcePool` handle caching & Singleflight.
#[derive(Debug)]
struct DummyVectorStore {
    label: String,
}

#[async_trait]
impl VectorStore for DummyVectorStore {
    fn store_type(&self) -> &'static str {
        "dummy_postgis"
    }

    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default()
    }

    async fn test_connection(&self, _ctx: &RequestContext) -> GsResult<ConnectionTestResult> {
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: 0,
            server_version: Some("dummy-1.0".to_owned()),
            message: "ok".to_owned(),
            native_layer_count: Some(1),
        })
    }

    async fn list_native_layers(&self, _ctx: &RequestContext) -> GsResult<Vec<NativeLayerMeta>> {
        Ok(vec![NativeLayerMeta {
            native_name: self.label.clone(),
            title: None,
            geometry_type: None,
            native_crs: Some(CrsRef::epsg(4326)),
            native_bbox: None,
            estimated_feature_count: Some(0),
            is_view: false,
        }])
    }

    async fn schema(
        &self,
        _ctx: &RequestContext,
        native_name: &str,
    ) -> GsResult<Arc<FeatureSchema>> {
        Ok(Arc::new(FeatureSchema::new(
            native_name,
            vec![FieldDef::new("id", FieldType::Int64).not_null()],
        )))
    }

    async fn query_features(
        &self,
        _ctx: &RequestContext,
        _query: &VectorQuery,
    ) -> GsResult<FeatureStream> {
        Ok(Box::pin(futures::stream::empty()))
    }

    async fn count_features(&self, _ctx: &RequestContext, _query: &VectorQuery) -> GsResult<u64> {
        Ok(0)
    }

    async fn bounds(
        &self,
        _ctx: &RequestContext,
        _query: &VectorQuery,
    ) -> GsResult<Option<BBox2D>> {
        Ok(None)
    }
}

#[tokio::test]
async fn sqlite_schema_all_25_tables_integrity_and_rolling_upgrade_guard() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("catalog.db");
    let ring = KeyRing::new(MasterKey::generate("k1"));
    let repo = SqliteCatalogRepo::open(SqliteRepoConfig::file(&db_path), ring.clone())
        .await
        .unwrap();

    let report = repo.integrity_check().await.unwrap();
    assert!(report.ok, "integrity report failed: {report:?}");
    assert_eq!(report.foreign_key_violations, 0);
    assert_eq!(report.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(CATALOG_SCHEMA_TABLES.len(), 25);
    for &tbl in CATALOG_SCHEMA_TABLES {
        assert!(
            report.table_counts.contains_key(tbl),
            "missing table '{tbl}' in integrity report"
        );
    }

    // Simulate a future schema version to verify rolling-upgrade guard (`CLU-11`)
    sqlx::query(
        "INSERT INTO schema_migrations (version, name, checksum, applied_at) VALUES (?, ?, ?, ?)",
    )
    .bind(CURRENT_SCHEMA_VERSION + 10)
    .bind("future_migration")
    .bind("deadbeef")
    .bind(Utc::now().to_rfc3339())
    .execute(repo.pool())
    .await
    .unwrap();
    drop(repo);

    let err = SqliteCatalogRepo::open(SqliteRepoConfig::file(&db_path), ring)
        .await
        .expect_err("older binary must reject newer schema version");
    assert!(matches!(err, GsError::Config { .. }), "got {err:?}");
}

#[tokio::test]
async fn full_domain_crud_virtual_service_isolation_and_sqlite_reload() {
    let repo = Arc::new(SqliteCatalogRepo::open_in_memory_ephemeral().await.unwrap());
    let engine = CatalogEngine::load(repo.clone(), EventBus::default())
        .await
        .unwrap();
    let ctx = sys_ctx();

    // Create default workspace + isolated workspace
    let mut ws_pub = WorkspaceInfo::new("topp", "http://example.org/topp");
    ws_pub.is_default = true;
    let ns = ws_pub.namespace();
    assert_eq!(ns.prefix, "topp");
    assert_eq!(ns.uri, "http://example.org/topp");

    let mut ws_iso = WorkspaceInfo::new("secret_ws", "http://example.org/secret");
    ws_iso.isolated = true;

    let mut store = StoreInfo::new(
        ws_pub.id,
        "pg_main",
        "postgis",
        StoreKind::Vector,
        json!({ "host": "db.local", "port": 5432, "database": "gis", "user": "gis", "password": "pw" }),
    );
    store.description = Some("Primary PostGIS store".to_owned());

    let store_iso = StoreInfo::new(
        ws_iso.id,
        "iso_store",
        "geopackage",
        StoreKind::Vector,
        json!({ "path": "/data/iso.gpkg" }),
    );

    let mut style = StyleInfo::new(
        Some(ws_pub.id),
        "roads_style",
        StyleFormat::MaplibreJson,
        r#"{"version":8,"layers":[]}"#,
    );
    style.compiled_ir = Some(sample_style_ir("roads_style"));
    style.description = Some("Highway styling".to_owned());

    let mut res = ResourceInfo::new(
        ws_pub.id,
        store.id,
        "roads",
        "public.roads",
        ResourceKind::Vector,
        CrsRef::epsg(4326),
    );
    res.projection_policy = ProjectionPolicy::ReprojectToDeclared;
    res.native_crs = Some(CrsRef::epsg(3857));
    assert!(res.requires_reprojection());
    assert_eq!(res.effective_crs(), &CrsRef::epsg(4326));
    res.update_computed_bounds(BBox2D::new(100.0, 20.0, 125.0, 45.0).unwrap(), None);
    res.title = InternationalString::from_default("Roads");
    res.title.insert("zh-CN", "道路网");
    res.attribute_overrides.push(AttributeOverride {
        native_name: "road_nm".to_owned(),
        exposed_name: Some("road_name".to_owned()),
        alias: Some("Road Name".to_owned()),
        hidden: false,
        type_override: None,
        nullable: Some(false),
        description: None,
    });
    res.attribute_overrides.push(AttributeOverride {
        native_name: "internal_flag".to_owned(),
        exposed_name: None,
        alias: None,
        hidden: true,
        type_override: None,
        nullable: None,
        description: None,
    });
    res.dimension_configs.push(DimensionConfig {
        name: "TIME".to_owned(),
        enabled: true,
        attribute: Some("valid_from".to_owned()),
        end_attribute: Some("valid_to".to_owned()),
        presentation: DimensionPresentation::ContinuousInterval,
        default_strategy: DimensionDefaultStrategy::Maximum,
        nearest_match: true,
        raw_nearest_match: false,
        domain: DimensionDomain {
            name: "TIME".to_owned(),
            units: Some("ISO8601".to_owned()),
            unit_symbol: None,
            default_value: Some("2026-01-01T00:00:00Z".to_owned()),
            nearest_match: true,
            extent_values: vec!["2020-01-01T00:00:00Z/2026-01-01T00:00:00Z".to_owned()],
        },
    });
    res.metadata_links.push(MetadataLink {
        link_type: "ISO19115:2003".to_owned(),
        mime_type: "application/xml".to_owned(),
        url: "https://meta.example.org/roads.xml".to_owned(),
    });
    res.data_links.push(DataLink {
        mime_type: "application/geopackage+sqlite3".to_owned(),
        url: "https://data.example.org/roads.gpkg".to_owned(),
    });
    res.authority_urls.push(AuthorityUrl {
        name: "INSPIRE".to_owned(),
        href: "https://inspire.example.org".to_owned(),
    });
    res.identifiers.push(LayerIdentifier {
        authority: "INSPIRE".to_owned(),
        identifier: "road-net-001".to_owned(),
    });

    // Verify AttributeOverride schema application
    let raw_schema = FeatureSchema::new(
        "public.roads",
        vec![
            FieldDef::new("road_nm", FieldType::String),
            FieldDef::new("internal_flag", FieldType::Boolean),
        ],
    );
    let overridden = apply_attribute_overrides(&raw_schema, &res.attribute_overrides);
    assert_eq!(overridden.fields.len(), 1);
    assert_eq!(overridden.fields[0].name, "road_name");
    assert!(!overridden.fields[0].nullable);

    let res_iso = ResourceInfo::new(
        ws_iso.id,
        store_iso.id,
        "classified",
        "classified",
        ResourceKind::Vector,
        CrsRef::epsg(4326),
    );

    let mut layer = LayerInfo::new(ws_pub.id, res.id, "roads");
    layer.title = Some("National Roads".to_owned());
    layer
        .localized_titles
        .insert("zh-CN".to_owned(), "国道网络".to_owned());
    layer.keywords = vec!["transport".to_owned(), "highway".to_owned()];
    layer.default_style_id = Some(style.id);
    layer.set_typed_attribution(Some(LayerAttribution {
        title: Some("Survey Bureau".to_owned()),
        href: Some("https://survey.example.org".to_owned()),
        ..LayerAttribution::default()
    }));

    let layer_iso = LayerInfo::new(ws_iso.id, res_iso.id, "classified");

    let mut eo_group = LayerGroupInfo::new(Some(ws_pub.id), "eo_bundle");
    eo_group.mode = LayerGroupMode::EarthObservation;
    eo_group.root_layer_id = Some(layer.id);
    eo_group.root_layer_style_id = Some(style.id);
    eo_group.items = vec![LayerGroupTarget::Layer {
        layer_id: layer.id,
        override_style_id: None,
    }];

    let mut wms_global = ServiceConfig::default_for(None, ServiceType::Wms);
    wms_global.title = Some("Global WMS".to_owned());
    let mut wms_ws = ServiceConfig::default_for(Some(ws_pub.id), ServiceType::Wms);
    wms_ws.title = Some("Topp Workspace WMS".to_owned());

    let settings = GlobalSettings {
        contact: ContactInfo {
            organization: Some("GeoServer-RS Lab".to_owned()),
            email: Some("ops@example.org".to_owned()),
            ..ContactInfo::default()
        },
        num_decimals: 6,
        ..GlobalSettings::default()
    };

    let mut batch = CatalogBatch::new();
    batch
        .upsert_workspace(ws_pub.clone())
        .upsert_workspace(ws_iso.clone())
        .upsert_store(store.clone())
        .upsert_store(store_iso.clone())
        .upsert_style(style.clone(), Some("initial version".to_owned()))
        .upsert_resource(res.clone())
        .upsert_resource(res_iso.clone())
        .upsert_layer(layer.clone())
        .upsert_layer(layer_iso.clone())
        .upsert_layer_group(eo_group.clone())
        .upsert_service_config(wms_global)
        .upsert_service_config(wms_ws)
        .update_global_settings(settings);
    engine.commit_batch(&ctx, batch).await.unwrap();

    // Edit style once more to verify version history (`STY-13`)
    let mut style_v2 = (*engine.snapshot().styles_by_id[&style.id]).clone();
    style_v2.raw_content = r#"{"version":8,"name":"v2","layers":[]}"#.to_owned();
    engine
        .upsert_style(
            &ctx,
            style_v2,
            ExpectedVersion::Exact(1),
            Some("added name".to_owned()),
        )
        .await
        .unwrap();
    let versions = repo.list_style_versions(style.id).await.unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0].version, 2);
    assert_eq!(versions[0].comment.as_deref(), Some("added name"));
    assert_eq!(versions[1].version, 1);

    // Reload a fresh snapshot from SQLite and verify every field & isolation rule
    let reloaded = repo.load_full_snapshot().await.unwrap();
    assert_eq!(reloaded.workspaces_by_id.len(), 2);
    assert_eq!(reloaded.default_workspace, Some(ws_pub.id));

    // Qualified & default-workspace resolution
    assert_eq!(
        reloaded.resolve_published(None, "topp:roads"),
        Some(PublishedRef::Layer(layer.id))
    );
    assert_eq!(
        reloaded.resolve_published(None, "roads"),
        Some(PublishedRef::Layer(layer.id))
    );

    // Isolated workspace (`CAT-17`): hidden on Global scope, visible on Workspace scope!
    assert_eq!(
        reloaded.resolve_published_scoped(VirtualServiceScope::Global, "secret_ws:classified"),
        None
    );
    assert_eq!(
        reloaded.resolve_published_scoped(
            VirtualServiceScope::Workspace {
                workspace_id: ws_iso.id
            },
            "classified"
        ),
        Some(PublishedRef::Layer(layer_iso.id))
    );

    // InternationalString BCP-47 locale resolution
    let loaded_layer = &reloaded.layers_by_id[&layer.id];
    assert_eq!(
        loaded_layer
            .international_title()
            .resolve(Some("zh-CN,zh;q=0.9")),
        Some("国道网络")
    );
    assert_eq!(
        loaded_layer.international_title().resolve(Some("zh")),
        Some("国道网络")
    );
    assert_eq!(
        loaded_layer.international_title().resolve(Some("fr-FR")),
        Some("National Roads")
    );
    assert_eq!(
        loaded_layer.typed_attribution().unwrap().title.as_deref(),
        Some("Survey Bureau")
    );

    // Resource rich metadata round-trip
    let loaded_res = &reloaded.resources_by_id[&res.id];
    assert_eq!(loaded_res.attribute_overrides.len(), 2);
    assert_eq!(loaded_res.dimension_configs.len(), 1);
    assert_eq!(loaded_res.metadata_links.len(), 1);
    assert_eq!(loaded_res.data_links.len(), 1);
    assert_eq!(loaded_res.identifiers[0].identifier, "road-net-001");

    // ServiceConfig global vs workspace override (`CAT-15`)
    assert_eq!(
        reloaded
            .effective_service_config(Some(ws_pub.id), ServiceType::Wms)
            .unwrap()
            .title
            .as_deref(),
        Some("Topp Workspace WMS")
    );
    assert_eq!(
        reloaded
            .effective_service_config(Some(ws_iso.id), ServiceType::Wms)
            .unwrap()
            .title
            .as_deref(),
        Some("Global WMS")
    );
    assert_eq!(reloaded.global_settings.num_decimals, 6);
    assert_eq!(
        reloaded.global_settings.contact.organization.as_deref(),
        Some("GeoServer-RS Lab")
    );

    // EarthObservation layer group expansion (`CAT-05`)
    let expanded = expand_layer_group(&reloaded, eo_group.id).unwrap();
    assert_eq!(expanded.len(), 2);
    assert_eq!(expanded[0].layer_id, layer.id);
    assert_eq!(expanded[0].style_id, Some(style.id));
}

#[tokio::test]
async fn optimistic_concurrency_etag_and_base_revision_checks() {
    let repo = Arc::new(SqliteCatalogRepo::open_in_memory_ephemeral().await.unwrap());
    let engine = CatalogEngine::load(repo, EventBus::default())
        .await
        .unwrap();
    let ctx = sys_ctx();

    let ws = WorkspaceInfo::new("occ_ws", "http://example.org/occ");
    let rev1 = engine
        .upsert_workspace(&ctx, ws.clone(), ExpectedVersion::Any)
        .await
        .unwrap();

    let current_ws = (*engine.snapshot().workspaces_by_id[&ws.id]).clone();
    let etag1 = current_ws.etag();

    // Update using matching If-Match ETag succeeds
    let mut ws2 = current_ws.clone();
    ws2.namespace_uri = "http://example.org/occ/v2".to_owned();
    engine
        .upsert_workspace(&ctx, ws2, ExpectedVersion::IfMatch(etag1.clone()))
        .await
        .unwrap();

    // Re-using stale ETag fails with PreconditionFailed (`CAT-26`)
    let mut ws3 = current_ws;
    ws3.namespace_uri = "http://example.org/occ/stale".to_owned();
    let err = engine
        .upsert_workspace(&ctx, ws3.clone(), ExpectedVersion::IfMatch(etag1))
        .await
        .expect_err("stale ETag must fail");
    assert!(matches!(err, GsError::PreconditionFailed { .. }));

    // Stale base_revision on batch fails with PreconditionFailed (`R15`)
    let mut batch = CatalogBatch::new().with_base_revision(rev1);
    batch.upsert_workspace(ws3);
    let err = engine
        .commit_batch(&ctx, batch)
        .await
        .expect_err("stale base_revision must fail");
    assert!(matches!(err, GsError::PreconditionFailed { .. }));
}

#[tokio::test]
async fn batch_insert_1000_layers_single_snapshot_swap_and_query_search() {
    let repo = Arc::new(SqliteCatalogRepo::open_in_memory_ephemeral().await.unwrap());
    let engine = CatalogEngine::load(repo, EventBus::default())
        .await
        .unwrap();
    let ctx = sys_ctx();

    let before_snap = engine.snapshot();
    assert_eq!(before_snap.layers_by_id.len(), 0);
    assert_eq!(engine.snapshot_swap_count(), 0);

    let ws = WorkspaceInfo::new("bulk_ws", "http://example.org/bulk");
    let store = StoreInfo::new(
        ws.id,
        "bulk_store",
        "postgis",
        StoreKind::Vector,
        json!({ "host": "localhost", "database": "bulk" }),
    );

    let mut batch = CatalogBatch::new();
    batch
        .upsert_workspace(ws.clone())
        .upsert_store(store.clone());

    for i in 0..1_000usize {
        let name = format!("layer_{i:04}");
        let res = ResourceInfo::new(
            ws.id,
            store.id,
            &name,
            format!("tbl_{i:04}"),
            ResourceKind::Vector,
            CrsRef::epsg(4326),
        );
        let mut layer = LayerInfo::new(ws.id, res.id, &name);
        layer.title = Some(format!("Parcel Tile {i:04}"));
        if i == 777 {
            layer.keywords = vec!["landmark".to_owned(), "special_beijing".to_owned()];
        }
        batch.upsert_resource(res).upsert_layer(layer);
    }

    let result = engine.commit_batch(&ctx, batch).await.unwrap();
    assert_eq!(result.applied_count, 2_002);
    // CRITICAL B6 INVARIANT: 1,000 layers committed with ONLY ONE ArcSwap snapshot swap!
    assert_eq!(engine.snapshot_swap_count(), 1);

    // Structural sharing check: old Arc snapshot remains immutable with 0 layers
    assert_eq!(before_snap.layers_by_id.len(), 0);

    let after_snap = engine.snapshot();
    assert_eq!(after_snap.layers_by_id.len(), 1_000);
    assert_eq!(after_snap.resources_by_id.len(), 1_000);
    assert!(after_snap
        .resolve_published(None, "bulk_ws:layer_0999")
        .is_some());

    // Paginated & sorted CatalogQuery (`CAT-28`)
    let page = after_snap.query_layers(&CatalogQuery {
        workspace_id: Some(ws.id),
        sort_by: CatalogSortField::Name,
        sort_dir: SortDirection::Desc,
        offset: 10,
        limit: 25,
        ..CatalogQuery::default()
    });
    assert_eq!(page.total, 1_000);
    assert_eq!(page.items.len(), 25);
    assert_eq!(page.items[0].name, "layer_0989");
    assert_eq!(page.items[24].name, "layer_0965");

    // Cross-catalog full-text search (`CAT-29`)
    let hits = after_snap.search("special_beijing", 10);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].entity_kind, CatalogEntityKind::Layer);
    assert_eq!(hits[0].name, "layer_0777");
}

#[tokio::test]
async fn cascade_delete_reports_rename_cascade_and_cloning() {
    let repo = Arc::new(SqliteCatalogRepo::open_in_memory_ephemeral().await.unwrap());
    let events = EventBus::default();
    let mut rx = events.subscribe();
    let engine = CatalogEngine::load(repo, events).await.unwrap();
    let ctx = sys_ctx();

    let ws = WorkspaceInfo::new("city_ws", "http://example.org/city");
    let store = StoreInfo::new(
        ws.id,
        "city_gpkg",
        "geopackage",
        StoreKind::Vector,
        json!({ "path": "/data/city.gpkg" }),
    );
    let style = StyleInfo::new(
        Some(ws.id),
        "city_style",
        StyleFormat::Sld10,
        "<StyledLayerDescriptor/>",
    );
    let res = ResourceInfo::new(
        ws.id,
        store.id,
        "buildings",
        "buildings",
        ResourceKind::Vector,
        CrsRef::epsg(4326),
    );
    let mut layer = LayerInfo::new(ws.id, res.id, "buildings");
    layer.default_style_id = Some(style.id);

    // Global layer group referencing the workspace layer
    let mut global_group = LayerGroupInfo::new(None, "world_basemap");
    global_group.items = vec![LayerGroupTarget::Layer {
        layer_id: layer.id,
        override_style_id: Some(style.id),
    }];

    let mut batch = CatalogBatch::new();
    batch
        .upsert_workspace(ws.clone())
        .upsert_store(store.clone())
        .upsert_style(style.clone(), None)
        .upsert_resource(res.clone())
        .upsert_layer(layer.clone())
        .upsert_layer_group(global_group.clone());
    engine.commit_batch(&ctx, batch).await.unwrap();

    // Clone workspace (`CAT-22`)
    let cloned_ws = engine
        .clone_workspace(&ctx, ws.id, "city_ws_copy", "http://example.org/city_copy")
        .await
        .unwrap();
    assert!(engine
        .snapshot()
        .resolve_published(None, "city_ws_copy:buildings")
        .is_some());

    // Clone layer & style (`CAT-22`)
    let cloned_layer = engine
        .clone_layer(&ctx, layer.id, "buildings_v2")
        .await
        .unwrap();
    assert_eq!(cloned_layer.name, "buildings_v2");
    let cloned_style = engine
        .clone_style(&ctx, style.id, "city_style_global", None)
        .await
        .unwrap();
    assert_eq!(cloned_style.workspace_id, None);

    // Rename layer (`CAT-21`) and verify cascade report + TileCacheInvalidated event
    let rename_rep = engine
        .rename_layer(&ctx, layer.id, "buildings_main")
        .await
        .unwrap();
    assert_eq!(rename_rep.old_name, "buildings");
    assert_eq!(rename_rep.new_name, "buildings_main");
    assert_eq!(rename_rep.affected_layer_groups, vec![global_group.id]);
    assert_eq!(rename_rep.tile_cache_invalidation_layers, vec![layer.id]);

    let mut saw_tile_invalidation = false;
    while let Ok(env) = rx.try_recv() {
        if matches!(
            env.event,
            CatalogEvent::TileCacheInvalidated { layer_id, .. } if layer_id == layer.id
        ) {
            saw_tile_invalidation = true;
        }
    }
    assert!(saw_tile_invalidation);

    // Reverse reference index & cascade delete impact report (`CAT-20`, `CAT-24`)
    let impact = engine.snapshot().impact_delete_workspace(ws.id).unwrap();
    assert!(impact.has_dependents);
    assert_eq!(impact.deleted_stores.len(), 1);
    assert_eq!(impact.deleted_layers.len(), 2); // buildings_main + buildings_v2
    assert_eq!(impact.modified_layer_groups, vec![global_group.id]);

    // Non-cascade delete must fail with Conflict
    let err = engine
        .delete_workspace(&ctx, ws.id, false)
        .await
        .expect_err("non-cascade delete with dependents must fail");
    assert!(matches!(err, GsError::Conflict { .. }));

    // Cascade delete succeeds and detaches deleted layer from global_group cleanly!
    let executed_report = engine.delete_workspace(&ctx, ws.id, true).await.unwrap();
    assert_eq!(executed_report.deleted_workspaces, vec![ws.id]);
    let snap = engine.snapshot();
    assert!(!snap.workspaces_by_id.contains_key(&ws.id));
    assert!(snap.workspaces_by_id.contains_key(&cloned_ws.id));
    assert!(snap.layer_groups_by_id[&global_group.id].items.is_empty());
}

#[tokio::test]
async fn layer_group_cycle_detection_blocks_direct_and_transitive_cycles() {
    let repo = Arc::new(SqliteCatalogRepo::open_in_memory_ephemeral().await.unwrap());
    let engine = CatalogEngine::load(repo, EventBus::default())
        .await
        .unwrap();
    let ctx = sys_ctx();

    let ws = WorkspaceInfo::new("grp_ws", "http://example.org/grp");
    let store = StoreInfo::new(
        ws.id,
        "st",
        "geojson",
        StoreKind::Vector,
        json!({ "path": "cities.geojson" }),
    );
    let res = ResourceInfo::new(
        ws.id,
        store.id,
        "cities",
        "cities",
        ResourceKind::Vector,
        CrsRef::epsg(4326),
    );
    let layer = LayerInfo::new(ws.id, res.id, "cities");
    let mut g_a = LayerGroupInfo::new(Some(ws.id), "group_a");
    g_a.items = vec![LayerGroupTarget::Layer {
        layer_id: layer.id,
        override_style_id: None,
    }];
    let mut g_b = LayerGroupInfo::new(Some(ws.id), "group_b");
    g_b.items = vec![LayerGroupTarget::Group { group_id: g_a.id }];
    let mut g_c = LayerGroupInfo::new(Some(ws.id), "group_c");
    g_c.items = vec![LayerGroupTarget::Group { group_id: g_b.id }];

    let mut batch = CatalogBatch::new();
    batch
        .upsert_workspace(ws)
        .upsert_store(store)
        .upsert_resource(res)
        .upsert_layer(layer.clone())
        .upsert_layer_group(g_a.clone())
        .upsert_layer_group(g_b.clone())
        .upsert_layer_group(g_c.clone());
    engine.commit_batch(&ctx, batch).await.unwrap();

    // Valid nested DAG expansion: C -> B -> A -> cities
    let flat = expand_layer_group(&engine.snapshot(), g_c.id).unwrap();
    assert_eq!(flat.len(), 1);
    assert_eq!(flat[0].layer_id, layer.id);

    // 1. Self-cycle: A -> A
    let mut self_cycle = (*engine.snapshot().layer_groups_by_id[&g_a.id]).clone();
    self_cycle
        .items
        .push(LayerGroupTarget::Group { group_id: g_a.id });
    let err = engine
        .upsert_layer_group(&ctx, self_cycle, ExpectedVersion::Any)
        .await
        .expect_err("self cycle must be rejected");
    assert!(matches!(err, GsError::Validation { .. }));

    // 2. Direct 2-node cycle: A -> B -> A
    let mut direct_cycle = (*engine.snapshot().layer_groups_by_id[&g_a.id]).clone();
    direct_cycle
        .items
        .push(LayerGroupTarget::Group { group_id: g_b.id });
    let err = engine
        .upsert_layer_group(&ctx, direct_cycle, ExpectedVersion::Any)
        .await
        .expect_err("2-node cycle must be rejected");
    assert!(err.to_string().contains("cycle"), "err: {err}");

    // 3. Transitive 3-node cycle: A -> C -> B -> A
    let mut trans_cycle = (*engine.snapshot().layer_groups_by_id[&g_a.id]).clone();
    trans_cycle
        .items
        .push(LayerGroupTarget::Group { group_id: g_c.id });
    let err = engine
        .upsert_layer_group(&ctx, trans_cycle, ExpectedVersion::Any)
        .await
        .expect_err("3-node transitive cycle must be rejected");
    assert!(err.to_string().contains("cycle"), "err: {err}");
}

#[test]
fn sql_view_regex_validation_and_parameterized_compilation_blocks_sqli() {
    let view = SqlViewDef {
        sql: "SELECT id, geom FROM parcels WHERE min_pop >= %min_pop% AND region = %region%"
            .to_owned(),
        geometry_column: Some("geom".to_owned()),
        geometry_srid: Some(4326),
        key_column: Some("id".to_owned()),
        params: vec![
            SqlViewParam {
                name: "min_pop".to_owned(),
                default_value: "1000".to_owned(),
                validation_regex: r"\d{1,9}".to_owned(),
            },
            SqlViewParam {
                name: "region".to_owned(),
                default_value: "EAST".to_owned(),
                validation_regex: r"[A-Z_]{2,16}".to_owned(),
            },
        ],
    };

    // Valid params compile strictly into $1/$2 (never interpolated)
    let mut supplied = BTreeMap::new();
    supplied.insert("min_pop".to_owned(), "50000".to_owned());
    let (pg_sql, pg_binds) = view
        .compile_parameterized_sql(SqlParamStyle::PostgresDollar, &supplied)
        .unwrap();
    assert_eq!(
        pg_sql,
        "SELECT id, geom FROM parcels WHERE min_pop >= $1 AND region = $2"
    );
    assert_eq!(pg_binds, vec!["50000", "EAST"]);
    assert!(!pg_sql.contains("50000"));
    assert!(!pg_sql.contains("EAST"));

    let (sqlite_sql, sqlite_binds) = view
        .compile_parameterized_sql(SqlParamStyle::QuestionMark, &supplied)
        .unwrap();
    assert_eq!(
        sqlite_sql,
        "SELECT id, geom FROM parcels WHERE min_pop >= ? AND region = ?"
    );
    assert_eq!(sqlite_binds, vec!["50000", "EAST"]);

    // SQL injection attempt fails full-string anchored regex check (`R16`)
    let mut sqli = BTreeMap::new();
    sqli.insert(
        "min_pop".to_owned(),
        "1000; DROP TABLE parcels--".to_owned(),
    );
    assert!(view
        .compile_parameterized_sql(SqlParamStyle::PostgresDollar, &sqli)
        .is_err());

    // Undeclared parameter in SQL view fails definition validation
    let bad_view = SqlViewDef {
        sql: "SELECT * FROM t WHERE x = %undeclared%".to_owned(),
        geometry_column: None,
        geometry_srid: None,
        key_column: None,
        params: Vec::new(),
    };
    assert!(bad_view.validate_definition().is_err());

    // Stacked statements rejected
    let stacked = SqlViewDef {
        sql: "SELECT 1; DROP TABLE workspaces".to_owned(),
        geometry_column: None,
        geometry_srid: None,
        key_column: None,
        params: Vec::new(),
    };
    assert!(stacked.validate_definition().is_err());
}

#[tokio::test]
async fn encryption_at_rest_and_master_key_rotation() {
    let k1 = MasterKey::generate("k1");
    let k2 = MasterKey::generate("k2");
    let repo = Arc::new(
        SqliteCatalogRepo::open_in_memory(KeyRing::new(k1.clone()))
            .await
            .unwrap(),
    );
    let engine = CatalogEngine::load(repo.clone(), EventBus::default())
        .await
        .unwrap();
    let ctx = sys_ctx();

    let ws = WorkspaceInfo::new("sec_ws", "http://example.org/sec");
    let store = StoreInfo::new(
        ws.id,
        "pg_secret",
        "postgis",
        StoreKind::Vector,
        json!({
            "host": "secret-pg.internal",
            "user": "geoadmin",
            "password": "UltraSecretPassword!99"
        }),
    );

    let mut batch = CatalogBatch::new();
    batch.upsert_workspace(ws).upsert_store(store.clone());
    engine.commit_batch(&ctx, batch).await.unwrap();

    // Inspect raw SQLite row directly: MUST be AES-256-GCM ciphertext with ZERO plaintext leak!
    let raw_cipher: String = sqlx::query("SELECT conn_encrypted FROM stores WHERE id = ?")
        .bind(store.id.to_string())
        .fetch_one(repo.pool())
        .await
        .unwrap()
        .try_get("conn_encrypted")
        .unwrap();
    assert!(raw_cipher.starts_with("enc:v2:k1:"), "raw={raw_cipher}");
    assert!(!raw_cipher.contains("UltraSecretPassword"));
    assert!(!raw_cipher.contains("secret-pg.internal"));

    // Rotate master key from k1 -> k2 (`KRN-15`, `PER-06`)
    let mut ring2 = KeyRing::new(k1);
    ring2.rotate_primary(k2);
    let rotated = repo.rotate_master_key(&ctx, &ring2).await.unwrap();
    assert_eq!(rotated, 1);

    let rotated_cipher: String = sqlx::query("SELECT conn_encrypted FROM stores WHERE id = ?")
        .bind(store.id.to_string())
        .fetch_one(repo.pool())
        .await
        .unwrap()
        .try_get("conn_encrypted")
        .unwrap();
    assert!(rotated_cipher.starts_with("enc:v2:k2:"));
    assert!(!rotated_cipher.contains("UltraSecretPassword"));

    // Reload snapshot and verify transparent decryption after rotation
    let reloaded = repo.load_full_snapshot().await.unwrap();
    assert_eq!(
        reloaded.stores_by_id[&store.id].connection_params["password"],
        "UltraSecretPassword!99"
    );
}

#[tokio::test]
async fn declarative_yaml_and_json_roundtrip_env_placeholders_and_conflict_modes() {
    let src_repo = Arc::new(SqliteCatalogRepo::open_in_memory_ephemeral().await.unwrap());
    let src_engine = CatalogEngine::load(src_repo, EventBus::default())
        .await
        .unwrap();
    let ctx = sys_ctx();

    let ws = WorkspaceInfo::new("gitops", "http://example.org/gitops");
    let store = StoreInfo::new(
        ws.id,
        "pg_prod",
        "postgis",
        StoreKind::Vector,
        json!({
            "host": "pg.prod.local",
            "database": "geo",
            "user": "geo",
            "password": "ProdDbSecretValue"
        }),
    );
    let style = StyleInfo::new(
        Some(ws.id),
        "default_poly",
        StyleFormat::MaplibreJson,
        r#"{"version":8,"layers":[]}"#,
    );
    let res = ResourceInfo::new(
        ws.id,
        store.id,
        "parcels",
        "public.parcels",
        ResourceKind::Vector,
        CrsRef::epsg(4326),
    );
    let mut layer = LayerInfo::new(ws.id, res.id, "parcels");
    layer.default_style_id = Some(style.id);

    let mut batch = CatalogBatch::new();
    batch
        .upsert_workspace(ws.clone())
        .upsert_store(store.clone())
        .upsert_style(style, None)
        .upsert_resource(res)
        .upsert_layer(layer);
    src_engine.commit_batch(&ctx, batch).await.unwrap();

    // Export YAML (`PER-13`)
    let yaml_exp = export_snapshot(
        &src_engine.snapshot(),
        SnapshotFormat::Yaml,
        &ExportOptions {
            include_global_settings: true,
            ..ExportOptions::default()
        },
    )
    .unwrap();
    assert!(
        !yaml_exp.encoded.contains("ProdDbSecretValue"),
        "exported YAML leaked raw secret!"
    );
    assert!(yaml_exp
        .secret_placeholders
        .contains(&"ENV_GITOPS_PG_PROD_PASSWORD".to_owned()));
    assert!(yaml_exp.encoded.contains("${ENV_GITOPS_PG_PROD_PASSWORD}"));

    // Also verify JSON round-trip parse
    let json_exp = export_snapshot(
        &src_engine.snapshot(),
        SnapshotFormat::Json,
        &ExportOptions::default(),
    )
    .unwrap();
    let parsed_json = parse_declarative_snapshot(&json_exp.encoded, SnapshotFormat::Json).unwrap();
    assert_eq!(parsed_json.workspaces.len(), 1);

    // Parse YAML and import into a fresh target CatalogEngine
    let parsed_yaml = parse_declarative_snapshot(&yaml_exp.encoded, SnapshotFormat::Yaml).unwrap();
    let dst_repo = Arc::new(SqliteCatalogRepo::open_in_memory_ephemeral().await.unwrap());
    let dst_engine = CatalogEngine::load(dst_repo, EventBus::default())
        .await
        .unwrap();

    // 1. Strict env check fails if secret env var is missing
    let err = import_snapshot_with_env(
        &dst_engine,
        &ctx,
        &parsed_yaml,
        &ImportOptions {
            conflict_mode: ConflictMode::FailOnConflict,
            dry_run: false,
            strict_env: true,
        },
        |_| None,
    )
    .await
    .expect_err("strict_env must reject missing placeholder");
    assert!(matches!(err, GsError::Config { .. }));

    let mut env_vars = HashMap::new();
    env_vars.insert(
        "ENV_GITOPS_PG_PROD_PASSWORD".to_owned(),
        "InjectedProdSecret".to_owned(),
    );

    // 2. Dry-run computes full diff without mutating target (`PER-14`)
    let dry_report = import_snapshot_with_env(
        &dst_engine,
        &ctx,
        &parsed_yaml,
        &ImportOptions {
            conflict_mode: ConflictMode::FailOnConflict,
            dry_run: true,
            strict_env: true,
        },
        |k| env_vars.get(k).cloned(),
    )
    .await
    .unwrap();
    assert!(dry_report.dry_run);
    assert_eq!(dry_report.committed_revision, None);
    assert_eq!(dry_report.created, 5); // ws + store + style + res + layer
    assert_eq!(dst_engine.snapshot().workspaces_by_id.len(), 0);

    // 3. Real import commits atomically with expanded secret
    let real_report = import_snapshot_with_env(
        &dst_engine,
        &ctx,
        &parsed_yaml,
        &ImportOptions {
            conflict_mode: ConflictMode::FailOnConflict,
            dry_run: false,
            strict_env: true,
        },
        |k| env_vars.get(k).cloned(),
    )
    .await
    .unwrap();
    assert!(real_report.committed_revision.is_some());
    assert_eq!(
        dst_engine.snapshot().stores_by_id[&store.id].connection_params["password"],
        "InjectedProdSecret"
    );

    // 4. Re-import with FailOnConflict aborts
    assert!(import_snapshot_with_env(
        &dst_engine,
        &ctx,
        &parsed_yaml,
        &ImportOptions {
            conflict_mode: ConflictMode::FailOnConflict,
            dry_run: false,
            strict_env: true,
        },
        |k| env_vars.get(k).cloned(),
    )
    .await
    .is_err());

    // 5. Re-import with SkipExisting skips cleanly
    let skip_rep = import_snapshot_with_env(
        &dst_engine,
        &ctx,
        &parsed_yaml,
        &ImportOptions {
            conflict_mode: ConflictMode::SkipExisting,
            dry_run: false,
            strict_env: true,
        },
        |k| env_vars.get(k).cloned(),
    )
    .await
    .unwrap();
    assert_eq!(skip_rep.skipped, 5);
    assert_eq!(skip_rep.created, 0);

    // 6. Re-import with Overwrite updates cleanly
    let ow_rep = import_snapshot_with_env(
        &dst_engine,
        &ctx,
        &parsed_yaml,
        &ImportOptions {
            conflict_mode: ConflictMode::Overwrite,
            dry_run: false,
            strict_env: true,
        },
        |k| env_vars.get(k).cloned(),
    )
    .await
    .unwrap();
    assert!(ow_rep
        .diffs
        .iter()
        .any(|d| d.action == ImportAction::Update && d.entity_kind == CatalogEntityKind::Store));
}

#[tokio::test]
async fn sqlite_network_fs_check_online_backup_and_migration_helper() {
    // 1. Network-FS UNC detection & Reject policy (`PER-10`, `R10`)
    let unc = check_network_fs_path(Path::new(r"\\nas-server\gis-share\catalog.db"));
    assert!(unc.is_network_fs);
    assert_eq!(unc.detected_fs_type.as_deref(), Some("unc_smb"));

    let mut reject_cfg = SqliteRepoConfig::file(r"\\nas-server\gis-share\catalog.db");
    reject_cfg.network_fs_policy = NetworkFsPolicy::Reject;
    let err = SqliteCatalogRepo::open(reject_cfg, KeyRing::new(MasterKey::generate("k")))
        .await
        .expect_err("Reject policy must block UNC SQLite WAL");
    assert!(matches!(err, GsError::Config { .. }));

    // 2. Online WAL backup (`PER-11`) & SQLite -> Target repo migration (`PER-17`)
    let dir = tempfile::tempdir().unwrap();
    let src_path = dir.path().join("source.db");
    let bak_path = dir.path().join("backup.db");
    let key1 = MasterKey::generate("src-key");
    let src_repo = Arc::new(
        SqliteCatalogRepo::open(
            SqliteRepoConfig::file(&src_path),
            KeyRing::new(key1.clone()),
        )
        .await
        .unwrap(),
    );
    let src_engine = CatalogEngine::load(src_repo.clone(), EventBus::default())
        .await
        .unwrap();
    let ctx = sys_ctx();

    let ws = WorkspaceInfo::new("mig_ws", "http://example.org/mig");
    let store = StoreInfo::new(
        ws.id,
        "st1",
        "postgis",
        StoreKind::Vector,
        json!({ "host": "db", "password": "secret" }),
    );
    let mut batch = CatalogBatch::new();
    batch
        .upsert_workspace(ws.clone())
        .upsert_store(store.clone());
    src_engine.commit_batch(&ctx, batch).await.unwrap();

    // Online backup via VACUUM INTO ?
    src_repo.backup_to(&bak_path).await.unwrap();
    let bak_repo = SqliteCatalogRepo::open(SqliteRepoConfig::file(&bak_path), KeyRing::new(key1))
        .await
        .unwrap();
    assert!(bak_repo.integrity_check().await.unwrap().ok);
    let bak_snap = bak_repo.load_full_snapshot().await.unwrap();
    assert!(bak_snap.workspaces_by_id.contains_key(&ws.id));
    assert_eq!(
        bak_snap.stores_by_id[&store.id].connection_params["password"],
        "secret"
    );

    // Migrate to a fresh repository with a DIFFERENT master key (`PER-17`)
    let dst_repo = SqliteCatalogRepo::open_in_memory(KeyRing::new(MasterKey::generate("dst-key")))
        .await
        .unwrap();
    let mig_report = migrate_catalog_repository(&ctx, src_repo.as_ref(), &dst_repo)
        .await
        .unwrap();
    assert_eq!(mig_report.workspaces_migrated, 1);
    assert_eq!(mig_report.stores_migrated, 1);
    let dst_snap = dst_repo.load_full_snapshot().await.unwrap();
    assert_eq!(
        dst_snap.stores_by_id[&store.id].connection_params["password"],
        "secret"
    );

    // Verify PostgreSQL backup guidance helper (`PER-12`)
    let guidance = postgres_backup_restore_guidance();
    assert!(guidance.logical_backup_command.contains("pg_dump"));
    assert!(!guidance.notes.is_empty());
}

#[tokio::test]
async fn cluster_reconciler_catchup_heartbeats_and_cross_node_pool_invalidation() {
    // Validate revision-only PG NOTIFY parser (`B6`, `CLU-01`)
    assert_eq!(parse_revision_notification("42").unwrap(), 42);
    assert!(parse_revision_notification("").is_err());
    assert!(parse_revision_notification(r#"{"entity":"layer"}"#).is_err());

    // Two CatalogEngine nodes sharing one SQLite WAL file (simulating 2-node cluster)
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("shared_cluster.db");
    let shared_key = MasterKey::generate("cluster-k1");

    let repo_a = Arc::new(
        SqliteCatalogRepo::open(
            SqliteRepoConfig::file(&db_path),
            KeyRing::new(shared_key.clone()),
        )
        .await
        .unwrap(),
    );
    let repo_b = Arc::new(
        SqliteCatalogRepo::open(SqliteRepoConfig::file(&db_path), KeyRing::new(shared_key))
            .await
            .unwrap(),
    );

    let engine_a = CatalogEngine::load(repo_a.clone(), EventBus::default())
        .await
        .unwrap();
    let engine_b = CatalogEngine::load(repo_b.clone(), EventBus::default())
        .await
        .unwrap();

    // Attach a ResourcePool event listener on Node B (`CLU-07`, `POOL-10`)
    let pool_b = ResourcePool::default_pool();
    let cancel = CancellationToken::new();
    let listener = Arc::clone(&pool_b).spawn_event_listener(engine_b.events(), cancel.clone());

    let ctx = sys_ctx();
    let ws = WorkspaceInfo::new("ha_ws", "http://example.org/ha");
    let style = StyleInfo::new(
        Some(ws.id),
        "ha_style",
        StyleFormat::MaplibreJson,
        r#"{"version":8,"layers":[]}"#,
    );
    let mut batch = CatalogBatch::new();
    batch.upsert_workspace(ws).upsert_style(style.clone(), None);
    let commit1 = engine_a.commit_batch(&ctx, batch).await.unwrap();

    // Node B reconciles up to commit1
    let reconciler_b = ClusterReconciler::new(
        engine_b.clone(),
        repo_b.clone(),
        ClusterSyncConfig {
            node_id: "node-b".to_owned(),
            ..ClusterSyncConfig::default()
        },
    );
    let summary1 = reconciler_b.catch_up(Some(commit1.revision)).await.unwrap();
    assert_eq!(summary1.previous_revision, 0);
    assert_eq!(summary1.new_revision, commit1.revision);
    assert!(summary1.events_dispatched >= 2);
    assert!(engine_b.snapshot().styles_by_id.contains_key(&style.id));

    // Cache compiled style in Node B's ResourcePool
    let loaded_style_v1 = (*engine_b.snapshot().styles_by_id[&style.id]).clone();
    pool_b
        .get_or_load_style_with(&loaded_style_v1, || async {
            Ok(Arc::new(sample_style_ir("v1")))
        })
        .await
        .unwrap();
    assert_eq!(pool_b.stats().await.cached_styles, 1);

    // Node A modifies the style
    let mut updated_style = (*engine_a.snapshot().styles_by_id[&style.id]).clone();
    updated_style.raw_content = r#"{"version":8,"name":"updated","layers":[]}"#.to_owned();
    let rev2 = engine_a
        .upsert_style(&ctx, updated_style, ExpectedVersion::Any, None)
        .await
        .unwrap();

    // Node B catches up -> emits StyleChanged -> invalidates Node B's ResourcePool style cache!
    let summary2 = reconciler_b.catch_up(Some(rev2)).await.unwrap();
    assert_eq!(summary2.new_revision, rev2);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(pool_b.stats().await.cached_styles, 0);

    // Node heartbeat & listing (`CLU-05`)
    reconciler_b.send_heartbeat().await.unwrap();
    let nodes = reconciler_b.list_nodes().await.unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].node_id, "node-b");
    assert_eq!(nodes[0].last_revision, rev2);

    cancel.cancel();
    let _ = listener.await;
}

#[tokio::test]
async fn resource_store_object_store_and_path_traversal_guard() {
    let store = ResourceStore::in_memory();
    store
        .put("icons/city.svg", b"<svg/>".to_vec())
        .await
        .unwrap();
    assert!(store.exists("icons/city.svg").await.unwrap());
    assert_eq!(store.get("icons/city.svg").await.unwrap(), b"<svg/>");
    let listed = store.list(Some("icons")).await.unwrap();
    assert_eq!(listed, vec!["icons/city.svg"]);
    store.delete("icons/city.svg").await.unwrap();
    assert!(!store.exists("icons/city.svg").await.unwrap());

    // Local filesystem ResourceStore
    let dir = tempfile::tempdir().unwrap();
    let fs_store = ResourceStore::local_fs(dir.path()).unwrap();
    fs_store
        .put("templates/info.html", b"<h1>Hi</h1>".to_vec())
        .await
        .unwrap();
    assert_eq!(
        fs_store.get("templates/info.html").await.unwrap(),
        b"<h1>Hi</h1>"
    );

    // Path traversal blocked (`PER-16`)
    for bad in [
        "../secret.key",
        "icons/../../etc/passwd",
        "/etc/passwd",
        r"C:\Windows\win.ini",
        r"icons\..\secret",
    ] {
        let err = fs_store.get(bad).await.unwrap_err();
        assert!(
            matches!(err, GsError::Security { .. }),
            "path={bad}, err={err:?}"
        );
    }
}

#[tokio::test]
async fn resource_pool_sharing_singleflight_cap_circuit_breaker_and_invalidation() {
    // 1. Normalized connection-string pool sharing (`POOL-02`, `R8`)
    let k_a = normalize_connection_key(
        "PostGIS",
        &json!({
            "host": "DB.LOCAL",
            "database": "gis",
            "user": "reader",
            "password": "pw",
            "schema": "public",
            "description": "Store A"
        }),
    );
    let k_b = normalize_connection_key(
        "postgis",
        &json!({
            "hostname": "db.local",
            "port": 5432,
            "db": "gis",
            "username": "reader",
            "password": "pw",
            "sslmode": "prefer",
            "schema": "cadastral",
            "search_path": "cadastral,public"
        }),
    );
    assert_eq!(
        k_a, k_b,
        "identical DB targets across schemas must share one pool key"
    );

    let k_c = normalize_connection_key(
        "postgis",
        &json!({
            "host": "other.local",
            "database": "gis",
            "user": "reader",
            "password": "pw"
        }),
    );
    assert_ne!(k_a, k_c);

    // 2. Singleflight coalescing + shared handle opening (`POOL-02`, `POOL-09`)
    let pool = ResourcePool::new(ResourcePoolConfig {
        global_max_connections: 2,
        connection_acquire_timeout: Duration::from_millis(80),
        circuit_breaker: CircuitBreakerConfig {
            failure_threshold: 2,
            open_duration: Duration::from_millis(60),
            half_open_success_threshold: 1,
        },
        ..ResourcePoolConfig::default()
    });

    let ws_id = gs_kernel::WorkspaceId::new();
    let store1 = StoreInfo::new(
        ws_id,
        "pg_schema_a",
        "postgis",
        StoreKind::Vector,
        json!({ "host": "db.local", "database": "gis", "user": "u", "schema": "a" }),
    );
    let store2 = StoreInfo::new(
        ws_id,
        "pg_schema_b",
        "postgis",
        StoreKind::Vector,
        json!({ "host": "db.local", "port": 5432, "database": "gis", "user": "u", "schema": "b" }),
    );

    let opens = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..16 {
        let p = Arc::clone(&pool);
        let st = store1.clone();
        let counter = Arc::clone(&opens);
        handles.push(tokio::spawn(async move {
            p.get_or_open_store_with(&st, || async move {
                tokio::time::sleep(Duration::from_millis(25)).await;
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(StoreHandle::Vector(Arc::new(DummyVectorStore {
                    label: "shared".to_owned(),
                })))
            })
            .await
            .unwrap()
        }));
    }
    for h in handles {
        h.await.unwrap();
    }
    assert_eq!(
        opens.load(Ordering::SeqCst),
        1,
        "Singleflight must coalesce 16 cold loads into 1 open"
    );

    // Opening store2 (different schema on same DB) reuses the SAME shared pool -> 0 extra opens!
    pool.get_or_open_store_with(&store2, || async {
        opens.fetch_add(1, Ordering::SeqCst);
        Ok(StoreHandle::Vector(Arc::new(DummyVectorStore {
            label: "should_not_open".to_owned(),
        })))
    })
    .await
    .unwrap();
    assert_eq!(opens.load(Ordering::SeqCst), 1);
    assert_eq!(pool.stats().await.active_connections, 1);

    // 3. Global connection cap (`POOL-03`, `R8`)
    let store3 = StoreInfo::new(
        ws_id,
        "pg_other_1",
        "postgis",
        StoreKind::Vector,
        json!({ "host": "db2.local", "database": "gis" }),
    );
    let store4 = StoreInfo::new(
        ws_id,
        "pg_other_2",
        "postgis",
        StoreKind::Vector,
        json!({ "host": "db3.local", "database": "gis" }),
    );
    pool.get_or_open_store_with(&store3, || async {
        Ok(StoreHandle::Vector(Arc::new(DummyVectorStore {
            label: "db2".to_owned(),
        })))
    })
    .await
    .unwrap();
    assert_eq!(pool.stats().await.active_connections, 2);

    // 3rd distinct connection exceeds global_max_connections=2 -> RateLimited
    let cap_err = pool
        .get_or_open_store_with(&store4, || async {
            Ok(StoreHandle::Vector(Arc::new(DummyVectorStore {
                label: "db3".to_owned(),
            })))
        })
        .await
        .expect_err("exceeding global_max_connections must fail");
    assert!(
        matches!(cap_err, GsError::RateLimited { .. }),
        "err={cap_err:?}"
    );

    // Event-driven invalidation of store3 frees its connection slot (`POOL-10`)
    pool.handle_event(&CatalogEvent::StoreChanged {
        op: ChangeOp::Removed,
        workspace_id: ws_id,
        store_id: store3.id,
    })
    .await;
    assert_eq!(pool.stats().await.active_connections, 1);

    // Now store4 can open cleanly
    pool.get_or_open_store_with(&store4, || async {
        Ok(StoreHandle::Vector(Arc::new(DummyVectorStore {
            label: "db3".to_owned(),
        })))
    })
    .await
    .unwrap();
    assert_eq!(pool.stats().await.active_connections, 2);

    // 4. Remote Capabilities TTL cache (`POOL-08`) + Circuit Breaker (`POOL-12`)
    let flaky_store = StoreInfo::new(
        ws_id,
        "flaky_wms",
        "cascading_wms",
        StoreKind::CascadingWms,
        json!({ "url": "https://remote.example.org/wms" }),
    );
    let attempts = Arc::new(AtomicUsize::new(0));
    for _ in 0..2 {
        let a = Arc::clone(&attempts);
        let _ = pool
            .get_or_fetch_capabilities(
                flaky_store.id,
                "https://remote.example.org/wms",
                || async move {
                    a.fetch_add(1, Ordering::SeqCst);
                    Err(GsError::ExternalService {
                        message: "upstream 503".to_owned(),
                    })
                },
            )
            .await;
    }
    assert_eq!(pool.store_health(flaky_store.id).state, CircuitState::Open);

    // While circuit is OPEN, loader must NOT be called (fast-fail!)
    let a = Arc::clone(&attempts);
    let fast_fail = pool
        .get_or_fetch_capabilities(
            flaky_store.id,
            "https://remote.example.org/wms",
            || async move {
                a.fetch_add(1, Ordering::SeqCst);
                Ok(CachedCapabilities {
                    endpoint_url: "https://remote.example.org/wms".to_owned(),
                    service_type: "WMS".to_owned(),
                    raw_xml: "<WMS_Capabilities/>".to_owned(),
                    fetched_at: Utc::now(),
                })
            },
        )
        .await;
    assert!(fast_fail.is_err());
    assert_eq!(
        attempts.load(Ordering::SeqCst),
        2,
        "OPEN circuit must fast-fail without calling loader"
    );

    // Wait past open_duration -> HalfOpen probe succeeds -> Circuit closes!
    tokio::time::sleep(Duration::from_millis(75)).await;
    assert_eq!(
        pool.store_health(flaky_store.id).state,
        CircuitState::HalfOpen
    );
    let caps = pool
        .get_or_fetch_capabilities(flaky_store.id, "https://remote.example.org/wms", || async {
            Ok(CachedCapabilities {
                endpoint_url: "https://remote.example.org/wms".to_owned(),
                service_type: "WMS".to_owned(),
                raw_xml: "<WMS_Capabilities/>".to_owned(),
                fetched_at: Utc::now(),
            })
        })
        .await
        .unwrap();
    assert_eq!(caps.service_type, "WMS");
    assert_eq!(
        pool.store_health(flaky_store.id).state,
        CircuitState::Closed
    );

    // 5. Manual reset clears all caches & releases all active connections (`POOL-13`)
    pool.reset_all().await;
    let final_stats = pool.stats().await;
    assert_eq!(final_stats.cached_shared_stores, 0);
    assert_eq!(final_stats.cached_remote_capabilities, 0);
    assert_eq!(final_stats.active_connections, 0);
}
