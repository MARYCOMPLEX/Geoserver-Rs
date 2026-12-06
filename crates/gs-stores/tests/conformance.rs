//! End-to-end conformance test suite for `gs-stores` against `assets/sample_data/`
//! and synthetic clean-room fixtures (`VEC-32`, `RAS-14`, `R2`, `R8`, `R16`).

use futures::TryStreamExt;
use geo_types::{Coord, Geometry, LineString, Point, Polygon};
use gs_cql2::{BinaryOp, Expr, Literal, SpatialOp};
use gs_crs::CrsRef;
use gs_geo::GeometryType;
use gs_kernel::{
    BBox2D, GsError, KeyRing, MasterKey, RequestContext, RuntimeMode, REDACTED_MARKER,
};
use gs_security::OutboundUrlGuard;
use gs_store_api::{
    CoverageReader, DimensionSlice, DimensionValue, Feature, FeatureSchema, FieldDef, FieldType,
    NativeMvtRequest, OverviewPolicy, PropertyValue, RasterDataType, RasterReadPlan,
    ResamplingMethod, SortSpec, StoreFactoryRegistry, TileCoord, TileFormat, TileSource,
    TransactionOp, VectorQuery, VectorStore,
};
use gs_stores::cascade::{
    parse_wfs_capabilities, parse_wms_capabilities, parse_wmts_capabilities, CascadeAuth,
    CascadeHttpOptions, CascadingWfsStore, CascadingWmsStore, CascadingWmtsStore, CircuitBreaker,
    CircuitState, RemoteXyzTileSource,
};
use gs_stores::common::DefaultOutboundUrlGuard;
use gs_stores::mosaic::{CompositingRule, GranuleRecord, ImageMosaicStore};
use gs_stores::raster::{GeoTiffCogReader, WorldFileReader};
use gs_stores::tile::MbTilesSource;
use gs_stores::vector::{
    build_minimal_geoparquet_bytes, build_postgis_mvt_sql, build_postgis_select_sql,
    compile_sql_view, write_features_to_fgb, CsvStoreOptions, CsvVectorStore, FlatGeobufStore,
    GeoJsonStore, GeoPackageStore, GeoParquetStore, MemoryVectorStore, PostGisConfig,
    PostGisPoolManager, ShapefileStore, SqlViewDefinition, SqlViewParamSpec, SqlViewParamType,
};
use gs_stores::{register_builtin_factories, store_types};
use object_store::ObjectStoreExt;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use url::Url;

fn sample_data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("sample_data")
}

fn test_ctx() -> RequestContext {
    RequestContext::system(RuntimeMode::DesktopLocal)
}

async fn collect_all_features(
    store: &dyn VectorStore,
    ctx: &RequestContext,
    query: &VectorQuery,
) -> Vec<Feature> {
    let stream = store
        .query_features(ctx, query)
        .await
        .expect("query_features");
    let batches: Vec<_> = stream.try_collect().await.expect("collect stream");
    batches.into_iter().flat_map(|b| b.features).collect()
}

// ============================================================================
// 1. GeoJSON & GeoJSONSeq Conformance (`cities.geojson`, `provinces.geojson`, `roads.geojson`)
// ============================================================================

#[tokio::test]
async fn geojson_sample_data_conformance() {
    let ctx = test_ctx();
    let dir = sample_data_dir();
    let store = GeoJsonStore::open(&dir).expect("open sample_data geojson dir");

    let layers = store.list_native_layers(&ctx).await.expect("list layers");
    let names: Vec<&str> = layers.iter().map(|l| l.native_name.as_str()).collect();
    assert!(names.contains(&"cities"));
    assert!(names.contains(&"provinces"));
    assert!(names.contains(&"roads"));

    // Verify exact counts
    assert_eq!(
        store
            .count_features(&ctx, &VectorQuery::new("cities"))
            .await
            .unwrap(),
        24
    );
    assert_eq!(
        store
            .count_features(&ctx, &VectorQuery::new("provinces"))
            .await
            .unwrap(),
        16
    );
    assert_eq!(
        store
            .count_features(&ctx, &VectorQuery::new("roads"))
            .await
            .unwrap(),
        12
    );

    // Filter + sort + pagination + projection on Chinese cities
    let mut q = VectorQuery::new("cities")
        .with_filter(Expr::Binary {
            op: BinaryOp::And,
            left: Box::new(Expr::Binary {
                op: BinaryOp::Eq,
                left: Box::new(Expr::Property("country".into())),
                right: Box::new(Expr::Literal(Literal::String("China".into()))),
            }),
            right: Box::new(Expr::Binary {
                op: BinaryOp::Gt,
                left: Box::new(Expr::Property("population".into())),
                right: Box::new(Expr::Literal(Literal::Int(18_000_000))),
            }),
        })
        .with_limit(3);
    q.sort_by.push(SortSpec::desc("population"));
    q.properties = Some(vec!["name".into(), "name_zh".into(), "population".into()]);

    let feats = collect_all_features(&store, &ctx, &q).await;
    assert_eq!(feats.len(), 3);
    assert_eq!(
        feats[0].get("name").and_then(PropertyValue::as_str),
        Some("Chongqing")
    );
    assert_eq!(
        feats[0].get("name_zh").and_then(PropertyValue::as_str),
        Some("重庆")
    );
    assert_eq!(
        feats[1].get("name").and_then(PropertyValue::as_str),
        Some("Shanghai")
    );
    assert_eq!(
        feats[2].get("name").and_then(PropertyValue::as_str),
        Some("Beijing")
    );
    assert!(feats[0].get("country").is_none()); // projected out

    // Spatial bbox query around Henan / Central China
    let q_bbox = VectorQuery::new("cities").with_bbox(
        BBox2D::new(112.0, 33.5, 115.0, 36.0).unwrap(),
        Some(CrsRef::epsg(4326)),
    );
    let central = collect_all_features(&store, &ctx, &q_bbox).await;
    assert_eq!(central.len(), 1);
    assert_eq!(
        central[0].get("name").and_then(PropertyValue::as_str),
        Some("Zhengzhou")
    );

    // Field stats
    let stats = store
        .field_stats(&ctx, "cities", "population")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stats.count, 24);
    assert_eq!(stats.null_count, 0);
    assert!(stats.max.unwrap() >= 31_910_000.0);
}

#[tokio::test]
async fn geojsonseq_streaming_conformance() {
    let ctx = test_ctx();
    let tmp = TempDir::new().unwrap();
    let seq_path = tmp.path().join("points.geojsonl");
    let content = "\u{001e}{\"type\":\"Feature\",\"id\":\"p1\",\"properties\":{\"name\":\"Alpha\"},\"geometry\":{\"type\":\"Point\",\"coordinates\":[116.4,39.9]}}\n\
                   \u{001e}{\"type\":\"Feature\",\"id\":\"p2\",\"properties\":{\"name\":\"Beta\"},\"geometry\":{\"type\":\"Point\",\"coordinates\":[121.4,31.2]}}\n";
    std::fs::write(&seq_path, content).unwrap();

    let store = GeoJsonStore::open(&seq_path).unwrap();
    let mut q = VectorQuery::new("points");
    q.hints.use_spatial_index = false; // exercise direct streaming path
    let feats = collect_all_features(&store, &ctx, &q).await;
    assert_eq!(feats.len(), 2);
    assert_eq!(feats[0].id, "p1");
    assert_eq!(
        feats[1].get("name").and_then(PropertyValue::as_str),
        Some("Beta")
    );
}

// ============================================================================
// 2. Shapefile Conformance (Single, Directory Multi-Layer, .prj, UTF-8 & GBK)
// ============================================================================

#[tokio::test]
async fn shapefile_sample_data_and_directory_conformance() {
    let ctx = test_ctx();
    let dir = sample_data_dir();

    // Directory-of-shapefiles multi-layer store (`VEC-20`)
    let dir_store = ShapefileStore::open(&dir).expect("open shapefile directory");
    let layers = dir_store.list_native_layers(&ctx).await.unwrap();
    let names: Vec<&str> = layers.iter().map(|l| l.native_name.as_str()).collect();
    assert!(names.contains(&"sample_cities"));
    assert!(names.contains(&"sample_provinces"));

    let city_schema = dir_store.schema(&ctx, "sample_cities").await.unwrap();
    assert_eq!(city_schema.native_crs, Some(CrsRef::epsg(4326)));
    assert_eq!(city_schema.geometry_type, Some(GeometryType::Point));
    assert_eq!(
        dir_store.detected_encoding(&ctx, "sample_cities").unwrap(),
        "UTF-8"
    );

    let cities = collect_all_features(&dir_store, &ctx, &VectorQuery::new("sample_cities")).await;
    assert_eq!(cities.len(), 24);
    let bj = cities
        .iter()
        .find(|f| f.get("CODE").and_then(PropertyValue::as_str) == Some("BJ"))
        .expect("Beijing feature");
    assert_eq!(
        bj.get("NAME_ZH").and_then(PropertyValue::as_str),
        Some("北京")
    );

    // Polygon shapefile + R-tree spatial bbox query
    let q_henan = VectorQuery::new("sample_provinces").with_bbox(
        BBox2D::new(113.0, 34.0, 114.0, 35.0).unwrap(),
        Some(CrsRef::epsg(4326)),
    );
    let provs = collect_all_features(&dir_store, &ctx, &q_henan).await;
    assert!(provs
        .iter()
        .any(|f| f.get("NAME_ZH").and_then(PropertyValue::as_str) == Some("河南省")));
}

#[tokio::test]
async fn shapefile_gbk_chinese_auto_detection() {
    let ctx = test_ctx();
    let tmp = TempDir::new().unwrap();
    let shp_path = tmp.path().join("gbk_cities.shp");

    // Copy geometry .shp/.shx/.prj from sample_cities and craft a real GBK-encoded .dbf WITHOUT .cpg!
    let src_dir = sample_data_dir();
    std::fs::copy(src_dir.join("sample_cities.shp"), &shp_path).unwrap();
    std::fs::copy(
        src_dir.join("sample_cities.shx"),
        shp_path.with_extension("shx"),
    )
    .unwrap();
    std::fs::copy(
        src_dir.join("sample_cities.prj"),
        shp_path.with_extension("prj"),
    )
    .unwrap();

    // Craft minimal 24-record DBF with GBK-encoded Chinese city names and NO .cpg file
    let mut dbf = Vec::new();
    let num_recs: u32 = 24;
    let header_len: u16 = 32 + 32 + 1;
    let rec_len: u16 = 1 + 20;
    dbf.extend_from_slice(&[0x03, 125, 12, 6]);
    dbf.extend_from_slice(&num_recs.to_le_bytes());
    dbf.extend_from_slice(&header_len.to_le_bytes());
    dbf.extend_from_slice(&rec_len.to_le_bytes());
    dbf.extend_from_slice(&[0u8; 20]); // LDID = 0x00 (unspecified -> forces byte-level GBK auto-detect!)
                                       // Field descriptor: NAME_ZH, 'C', len=20
    let mut fname = [0u8; 11];
    fname[..7].copy_from_slice(b"NAME_ZH");
    dbf.extend_from_slice(&fname);
    dbf.push(b'C');
    dbf.extend_from_slice(&[0u8; 4]);
    dbf.push(20);
    dbf.push(0);
    dbf.extend_from_slice(&[0u8; 14]);
    dbf.push(0x0D);

    let (gbk_bj, _, _) = encoding_rs::GBK.encode("北京市海淀区");
    for _ in 0..num_recs {
        dbf.push(0x20);
        let mut cell = vec![b' '; 20];
        let n = gbk_bj.len().min(20);
        cell[..n].copy_from_slice(&gbk_bj[..n]);
        dbf.extend_from_slice(&cell);
    }
    dbf.push(0x1A);
    std::fs::write(shp_path.with_extension("dbf"), &dbf).unwrap();

    let store = ShapefileStore::open(&shp_path).unwrap();
    assert_eq!(store.detected_encoding(&ctx, "gbk_cities").unwrap(), "GBK");
    let feats = collect_all_features(&store, &ctx, &VectorQuery::new("gbk_cities")).await;
    assert_eq!(feats.len(), 24);
    assert_eq!(
        feats[0].get("NAME_ZH").and_then(PropertyValue::as_str),
        Some("北京市海淀区")
    );
}

// ============================================================================
// 3. GeoPackage 1.3 Conformance + WFS-T Write / Update / Replace / Delete
// ============================================================================

#[tokio::test]
async fn geopackage_read_rtree_and_wfst_transactions() {
    let ctx = test_ctx();
    let tmp = TempDir::new().unwrap();
    let gpkg_copy = tmp.path().join("sample_geodata_rw.gpkg");
    std::fs::copy(sample_data_dir().join("sample_geodata.gpkg"), &gpkg_copy).unwrap();

    let store = GeoPackageStore::open(&gpkg_copy).await.expect("open gpkg");
    let conn = store.test_connection(&ctx).await.unwrap();
    assert!(conn.ok);
    assert_eq!(conn.native_layer_count, Some(3));

    let layers = store.list_native_layers(&ctx).await.unwrap();
    let layer_names: Vec<&str> = layers.iter().map(|l| l.native_name.as_str()).collect();
    assert_eq!(layer_names, vec!["cities", "provinces", "roads"]);

    assert_eq!(
        store
            .count_features(&ctx, &VectorQuery::new("cities"))
            .await
            .unwrap(),
        24
    );
    assert_eq!(
        store
            .count_features(&ctx, &VectorQuery::new("roads"))
            .await
            .unwrap(),
        12
    );
    assert_eq!(
        store
            .count_features(&ctx, &VectorQuery::new("provinces"))
            .await
            .unwrap(),
        16
    );

    // Spatial R-tree query around Zhengzhou
    let q_zz = VectorQuery::new("cities").with_bbox(
        BBox2D::new(113.0, 34.0, 114.5, 35.5).unwrap(),
        Some(CrsRef::epsg(4326)),
    );
    let zz_feats = collect_all_features(&store, &ctx, &q_zz).await;
    assert_eq!(zz_feats.len(), 1);
    assert_eq!(
        zz_feats[0].get("name_zh").and_then(PropertyValue::as_str),
        Some("郑州")
    );

    // WFS-T Insert + Readback + R-tree verification
    let tx = store.transaction_cap().expect("gpkg supports WFS-T");
    let new_city = Feature::new("", Some(Geometry::Point(Point::new(119.5, 35.5))))
        .with_property("code", "RZ")
        .with_property("name", "Rizhao")
        .with_property("name_zh", "日照")
        .with_property("country", "China")
        .with_property("country_zh", "中国")
        .with_property("category", "port")
        .with_property("population", 2_960_000i64)
        .with_property("elevation", 15.0f64)
        .with_property("is_capital", 0i64)
        .with_property("icon", "port")
        .with_property("access_tier", "public")
        .with_property("timestamp", "2026-01-01T00:00:00Z");

    let ins_res = tx
        .execute_transaction(
            &ctx,
            vec![TransactionOp::Insert {
                native_name: "cities".into(),
                features: vec![new_city],
            }],
        )
        .await
        .expect("WFS-T insert");
    assert_eq!(ins_res.inserted_fids.len(), 1);
    let inserted_fid = ins_res.inserted_fids[0].clone();
    assert!(ins_res.affected_bbox.is_some());
    assert_eq!(
        store
            .count_features(&ctx, &VectorQuery::new("cities"))
            .await
            .unwrap(),
        25
    );

    // R-tree spatial query MUST locate the newly inserted feature!
    let q_rz = VectorQuery::new("cities").with_bbox(
        BBox2D::new(119.0, 35.0, 120.0, 36.0).unwrap(),
        Some(CrsRef::epsg(4326)),
    );
    let rz_feats = collect_all_features(&store, &ctx, &q_rz).await;
    assert_eq!(rz_feats.len(), 1);
    assert_eq!(
        rz_feats[0].get("name_zh").and_then(PropertyValue::as_str),
        Some("日照")
    );

    // WFS-T Update via CQL2 filter
    let mut upd_props = BTreeMap::new();
    upd_props.insert("population".into(), PropertyValue::Int(3_100_000));
    let upd_res = tx
        .execute_transaction(
            &ctx,
            vec![TransactionOp::Update {
                native_name: "cities".into(),
                filter: Some(Expr::Binary {
                    op: BinaryOp::Eq,
                    left: Box::new(Expr::Property("code".into())),
                    right: Box::new(Expr::Literal(Literal::String("RZ".into()))),
                }),
                properties: upd_props,
                geometry: Some(Geometry::Point(Point::new(119.55, 35.42))),
            }],
        )
        .await
        .expect("WFS-T update");
    assert_eq!(upd_res.updated_count, 1);

    let rz_after = collect_all_features(&store, &ctx, &q_rz).await;
    assert_eq!(
        rz_after[0]
            .get("population")
            .and_then(PropertyValue::as_i64),
        Some(3_100_000)
    );

    // WFS-T Delete by FID
    let del_res = tx
        .execute_transaction(
            &ctx,
            vec![TransactionOp::Delete {
                native_name: "cities".into(),
                filter: None,
                fids: vec![inserted_fid],
            }],
        )
        .await
        .expect("WFS-T delete");
    assert_eq!(del_res.deleted_count, 1);
    assert_eq!(
        store
            .count_features(&ctx, &VectorQuery::new("cities"))
            .await
            .unwrap(),
        24
    );
    let rz_gone = collect_all_features(&store, &ctx, &q_rz).await;
    assert!(rz_gone.is_empty());

    store.close().await;
}

// ============================================================================
// 4. CSV Store Conformance (`sample_cities.csv` WKT + Lon/Lat modes)
// ============================================================================

#[tokio::test]
async fn csv_sample_cities_wkt_and_lonlat_modes() {
    let ctx = test_ctx();
    let csv_path = sample_data_dir().join("sample_cities.csv");

    // Default (WKT preferred)
    let store_wkt = CsvVectorStore::open(&csv_path).expect("open csv WKT");
    assert_eq!(
        store_wkt
            .count_features(&ctx, &VectorQuery::new("sample_cities"))
            .await
            .unwrap(),
        24
    );

    // Explicit Lon/Lat mode
    let opts = CsvStoreOptions {
        prefer_wkt: false,
        ..CsvStoreOptions::default()
    };
    let store_ll = CsvVectorStore::open_with_options(&csv_path, opts).expect("open csv lon/lat");
    let feats = collect_all_features(&store_ll, &ctx, &VectorQuery::new("sample_cities")).await;
    assert_eq!(feats.len(), 24);
    assert_eq!(
        feats[0].get("name_zh").and_then(PropertyValue::as_str),
        Some("北京")
    );
    assert_eq!(
        feats[0].geometry,
        Some(Geometry::Point(Point::new(116.4074, 39.9042)))
    );
}

// ============================================================================
// 5. Memory Vector Store Full CRUD & Spatial Predicates
// ============================================================================

#[tokio::test]
async fn memory_store_crud_and_atomic_rollback() {
    let ctx = test_ctx();
    let store = MemoryVectorStore::new("scratch");
    let schema = FeatureSchema::new(
        "poi",
        vec![
            FieldDef::new("name", FieldType::String),
            FieldDef::new("score", FieldType::Int64),
            FieldDef::geometry("geom", GeometryType::Point, Some(4326)),
        ],
    );
    store.add_layer(schema, Vec::new());

    let tx = store.transaction_cap().unwrap();
    let res = tx
        .execute_transaction(
            &ctx,
            vec![TransactionOp::Insert {
                native_name: "poi".into(),
                features: vec![
                    Feature::new("p1", Some(Geometry::Point(Point::new(116.4, 39.9))))
                        .with_property("name", "Temple")
                        .with_property("score", 95i64),
                    Feature::new("p2", Some(Geometry::Point(Point::new(121.5, 31.2))))
                        .with_property("name", "Bund")
                        .with_property("score", 90i64),
                ],
            }],
        )
        .await
        .unwrap();
    assert_eq!(res.inserted_fids, vec!["p1", "p2"]);
    assert!(res.affected_bbox.is_some());

    // Duplicate FID must fail AND roll back any earlier ops in the same transaction
    let dup_err = tx
        .execute_transaction(
            &ctx,
            vec![
                TransactionOp::Insert {
                    native_name: "poi".into(),
                    features: vec![Feature::new(
                        "p3",
                        Some(Geometry::Point(Point::new(114.3, 30.6))),
                    )
                    .with_property("name", "Tower")
                    .with_property("score", 88i64)],
                },
                TransactionOp::Insert {
                    native_name: "poi".into(),
                    features: vec![Feature::new(
                        "p1",
                        Some(Geometry::Point(Point::new(0.0, 0.0))),
                    )],
                },
            ],
        )
        .await;
    assert!(matches!(dup_err, Err(GsError::Conflict { .. })));
    assert_eq!(
        store
            .count_features(&ctx, &VectorQuery::new("poi"))
            .await
            .unwrap(),
        2 // p3 was rolled back!
    );

    // Replace + CQL2 spatial Within filter
    let repl = tx
        .execute_transaction(
            &ctx,
            vec![TransactionOp::Replace {
                native_name: "poi".into(),
                fid: "p2".into(),
                feature: Feature::new("p2", Some(Geometry::Point(Point::new(121.49, 31.24))))
                    .with_property("name", "Lujiazui")
                    .with_property("score", 99i64),
            }],
        )
        .await
        .unwrap();
    assert_eq!(repl.replaced_count, 1);

    let sh_poly = Geometry::Polygon(Polygon::new(
        LineString::new(vec![
            Coord { x: 120.5, y: 30.5 },
            Coord { x: 122.5, y: 30.5 },
            Coord { x: 122.5, y: 32.0 },
            Coord { x: 120.5, y: 32.0 },
            Coord { x: 120.5, y: 30.5 },
        ]),
        Vec::new(),
    ));
    let q_within = VectorQuery::new("poi").with_filter(Expr::Spatial {
        op: SpatialOp::Within,
        left: Box::new(Expr::Property("geom".into())),
        right: Box::new(Expr::Literal(Literal::Geometry(sh_poly))),
        distance: None,
        units: None,
    });
    let matched = collect_all_features(&store, &ctx, &q_within).await;
    assert_eq!(matched.len(), 1);
    assert_eq!(
        matched[0].get("name").and_then(PropertyValue::as_str),
        Some("Lujiazui")
    );
}

// ============================================================================
// 6. FlatGeobuf Round-Trip (Hilbert R-tree Spatial Index + SSRF Check)
// ============================================================================

#[tokio::test]
async fn flatgeobuf_indexed_roundtrip_and_ssrf_guard() {
    let ctx = test_ctx();
    let gj = GeoJsonStore::open(sample_data_dir().join("cities.geojson")).unwrap();
    let schema = gj.schema(&ctx, "cities").await.unwrap();
    let features = collect_all_features(&gj, &ctx, &VectorQuery::new("cities")).await;

    let tmp = TempDir::new().unwrap();
    let fgb_path = tmp.path().join("cities.fgb");
    write_features_to_fgb(&fgb_path, &schema, &features).expect("write fgb");

    let fgb = FlatGeobufStore::open_local(&fgb_path).expect("open fgb");
    assert!(fgb.capabilities().spatial_filter_pushdown);
    assert_eq!(
        fgb.count_features(&ctx, &VectorQuery::new("cities"))
            .await
            .unwrap(),
        24
    );

    // Built-in packed Hilbert R-tree bbox query
    let q_bj = VectorQuery::new("cities").with_bbox(
        BBox2D::new(115.0, 39.0, 118.0, 41.0).unwrap(),
        Some(CrsRef::epsg(4326)),
    );
    let hits = collect_all_features(&fgb, &ctx, &q_bj).await;
    assert_eq!(hits.len(), 1);
    assert_eq!(
        hits[0].get("name_zh").and_then(PropertyValue::as_str),
        Some("北京")
    );

    // Remote FlatGeobuf MUST enforce OutboundUrlGuard SSRF check!
    let guard: Arc<dyn OutboundUrlGuard> = Arc::new(DefaultOutboundUrlGuard::strict());
    let ssrf_res = FlatGeobufStore::open_http("http://169.254.169.254/latest.fgb", guard).await;
    assert!(matches!(ssrf_res, Err(GsError::Security { .. })));
}

// ============================================================================
// 7. GeoParquet 1.1 Metadata Reader & ObjectStore Range Access
// ============================================================================

#[tokio::test]
async fn geoparquet_footer_parser_and_object_store_range() {
    let ctx = test_ctx();
    let geo_json = serde_json::json!({
        "version": "1.1.0",
        "primary_column": "geometry",
        "columns": {
            "geometry": {
                "encoding": "WKB",
                "geometry_types": ["Point"],
                "crs": { "id": { "authority": "EPSG", "code": 4326 } },
                "bbox": [110.0, 31.0, 118.0, 39.0],
                "covering": {
                    "bbox": {
                        "xmin": ["bbox", "xmin"],
                        "ymin": ["bbox", "ymin"],
                        "xmax": ["bbox", "xmax"],
                        "ymax": ["bbox", "ymax"]
                    }
                }
            }
        }
    })
    .to_string();

    let parquet_bytes = build_minimal_geoparquet_bytes(
        &[("id", 2, None), ("name", 6, Some(0)), ("geometry", 6, None)],
        42,
        &geo_json,
    );

    let mem_store = Arc::new(object_store::memory::InMemory::new());
    let obj_path = object_store::path::Path::from("datasets/sample_points.parquet");
    mem_store
        .put(&obj_path, bytes::Bytes::from(parquet_bytes).into())
        .await
        .unwrap();

    let gp = GeoParquetStore::open_object_store(mem_store, &obj_path)
        .await
        .expect("open geoparquet via object_store");
    assert!(gp.has_covering_bbox_column());
    assert_eq!(
        gp.count_features(&ctx, &VectorQuery::new("sample_points"))
            .await
            .unwrap(),
        42
    );
    let schema = gp.schema(&ctx, "sample_points").await.unwrap();
    assert_eq!(schema.native_crs, Some(CrsRef::epsg(4326)));
    assert_eq!(schema.geometry_column.as_deref(), Some("geometry"));

    // Disjoint bbox prunes cleanly to 0 rows without needing GDAL/Arrow
    let disjoint_q = VectorQuery::new("sample_points")
        .with_bbox(BBox2D::new(0.0, 0.0, 10.0, 10.0).unwrap(), None);
    assert_eq!(gp.count_features(&ctx, &disjoint_q).await.unwrap(), 0);

    // Intersecting read returns clear gdal-ext diagnostic
    let err = gp
        .query_features(&ctx, &VectorQuery::new("sample_points"))
        .await
        .err()
        .expect("expected gdal-ext diagnostic error");
    assert!(err.to_string().contains("gdal-ext"));
}

// ============================================================================
// 8. PostGIS Parameterized SQL Views (R16), Query Pushdown & ST_AsMVT
// ============================================================================

#[test]
fn postgis_sql_view_strict_regex_and_bind_params_r16() {
    let view = SqlViewDefinition {
        name: "filtered_cities".into(),
        sql: "SELECT id, name, geom FROM cities WHERE country = %country% AND population >= %min_pop%"
            .into(),
        geometry_column: "geom".into(),
        geometry_type: GeometryType::Point,
        srid: 4326,
        pk_column: Some("id".into()),
        params: vec![
            SqlViewParamSpec {
                name: "country".into(),
                default_value: "China".into(),
                validation_regex: r"[A-Za-z ]{2,40}".into(),
                param_type: SqlViewParamType::Text,
            },
            SqlViewParamSpec {
                name: "min_pop".into(),
                default_value: "1000000".into(),
                validation_regex: r"[0-9]{1,10}".into(),
                param_type: SqlViewParamType::Int64,
            },
        ],
    };

    // Valid params compile strictly to $1, $2 bind placeholders (ZERO string interpolation!)
    let mut vp = BTreeMap::new();
    vp.insert("country".into(), "Japan".into());
    let compiled = compile_sql_view(&view, &vp, 1).expect("valid sql view");
    assert_eq!(
        compiled.sql,
        "SELECT id, name, geom FROM cities WHERE country = $1 AND population >= $2"
    );
    assert!(!compiled.sql.contains("Japan"));
    assert_eq!(compiled.params.len(), 2);

    // SQL injection attempt MUST be rejected by strict regex validation!
    let mut evil = BTreeMap::new();
    evil.insert("country".into(), "China' OR '1'='1".into());
    assert!(matches!(
        compile_sql_view(&view, &evil, 1),
        Err(GsError::Validation { .. })
    ));

    // Semicolon statement stacking in view SQL body MUST be rejected!
    let mut bad_view = view.clone();
    bad_view.sql = "SELECT * FROM cities; DROP TABLE cities".into();
    assert!(matches!(
        compile_sql_view(&bad_view, &BTreeMap::new(), 1),
        Err(GsError::Validation { .. })
    ));

    // Undeclared placeholder MUST be rejected!
    let mut undecl = view;
    undecl.sql = "SELECT * FROM cities WHERE name = %sneaky%".into();
    assert!(matches!(
        compile_sql_view(&undecl, &BTreeMap::new(), 1),
        Err(GsError::Validation { .. })
    ));
}

#[test]
fn postgis_parameterized_select_mvt_and_pool_normalization() {
    let schema = FeatureSchema::new(
        "cities",
        vec![
            FieldDef::new("id", FieldType::Int64).not_null(),
            FieldDef::new("name", FieldType::String),
            FieldDef::new("population", FieldType::Int64),
            FieldDef::geometry("geom", GeometryType::Point, Some(4326)),
        ],
    );
    let mut q = VectorQuery::new("cities")
        .with_bbox(BBox2D::new(110.0, 30.0, 120.0, 40.0).unwrap(), None)
        .with_filter(Expr::Binary {
            op: BinaryOp::Gt,
            left: Box::new(Expr::Property("population".into())),
            right: Box::new(Expr::Literal(Literal::Int(5_000_000))),
        })
        .with_simplify(0.01)
        .with_limit(50)
        .with_offset(10);
    q.sort_by.push(SortSpec::desc("population"));

    let built = build_postgis_select_sql("public", &schema, false, None, &q).unwrap();
    assert!(built.sql.contains("ST_SimplifyPreserveTopology"));
    assert!(built.sql.contains("ST_AsEWKB"));
    assert!(built.sql.contains("ST_MakeEnvelope"));
    assert!(built.sql.contains("ORDER BY \"population\" DESC"));
    assert!(built.sql.contains("LIMIT $"));
    assert!(built.sql.contains("OFFSET $"));
    assert!(built.residual_filter.is_none());

    // Native ST_AsMVT SQL generation (`VEC-06`)
    let mvt_req = NativeMvtRequest {
        native_name: "cities".into(),
        layer_name: "cities".into(),
        tile_bbox: BBox2D::new(12_000_000.0, 3_500_000.0, 13_000_000.0, 4_500_000.0).unwrap(),
        tile_crs: CrsRef::epsg(3857),
        extent: 4096,
        buffer: 64,
        filter: None,
        properties: Some(vec!["name".into()]),
        clip_geometry: None,
    };
    let (mvt_sql, mvt_params) = build_postgis_mvt_sql("public", &schema, false, &mvt_req).unwrap();
    assert!(mvt_sql.contains("ST_AsMVTGeom"));
    assert!(mvt_sql.contains("ST_AsMVT("));
    assert!(mvt_sql.contains("ST_Transform(\"geom\", 3857)"));
    assert_eq!(mvt_params.len(), 7);

    // Normalized pool key deduplicates case differences (`R8`)
    let cfg1 = PostGisConfig {
        host: "DB.Internal".into(),
        ..PostGisConfig::default()
    };
    let cfg2 = PostGisConfig {
        host: "db.internal".into(),
        ..PostGisConfig::default()
    };
    assert_eq!(
        PostGisPoolManager::normalized_key(&cfg1),
        PostGisPoolManager::normalized_key(&cfg2)
    );
}

// ============================================================================
// 9. GeoTIFF / COG Conformance (`sample_dem.tif`, `sample_rgb.tif`, ObjectStore, LERC R2)
// ============================================================================

#[tokio::test]
async fn geotiff_sample_dem_and_rgb_conformance() {
    let ctx = test_ctx();
    let dir = sample_data_dir();

    // A) Float32 DEM (`sample_dem.tif`) verified against exact probes in `sample_raster_spec.json`
    let dem = GeoTiffCogReader::open_local(dir.join("sample_dem.tif")).expect("open sample_dem");
    let meta = dem.metadata();
    assert_eq!(meta.width, 64);
    assert_eq!(meta.height, 64);
    assert_eq!(meta.crs, CrsRef::epsg(4326));
    assert_eq!(meta.bands.len(), 1);
    assert_eq!(meta.bands[0].data_type, RasterDataType::Float32);
    assert_eq!(meta.bands[0].nodata, Some(-9999.0));
    assert!((meta.bounds.min_x - 110.0).abs() < 1e-6);
    assert!((meta.bounds.max_x - 118.0).abs() < 1e-6);
    assert!((meta.bounds.min_y - 31.0).abs() < 1e-6);
    assert!((meta.bounds.max_y - 39.0).abs() < 1e-6);

    // Probe 1: zhengzhou_plain (113.625, 34.75) -> ~767.02 (shift slightly inside pixel cell center)
    let p_zz = dem
        .sample_point(
            &ctx,
            Coord {
                x: 113.625 + 0.05,
                y: 34.75 - 0.05,
            },
            &DimensionSlice::default(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!((p_zz.col, p_zz.row), (29, 34));
    assert!((p_zz.values[0].unwrap() - 767.02).abs() < 0.05);

    // Probe 2: western_highland (111.0, 34.0) -> ~1513.53
    let p_wh = dem
        .sample_point(
            &ctx,
            Coord {
                x: 111.0 + 0.05,
                y: 34.0 - 0.05,
            },
            &DimensionSlice::default(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!((p_wh.col, p_wh.row), (8, 40));
    assert!((p_wh.values[0].unwrap() - 1513.53).abs() < 0.05);

    // Probe 3: nodata_corner (117.75, 38.75) -> None (NoData = -9999)
    let p_nd = dem
        .sample_point(
            &ctx,
            Coord {
                x: 117.75 + 0.05,
                y: 38.75 - 0.05,
            },
            &DimensionSlice::default(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!((p_nd.col, p_nd.row), (62, 2));
    assert_eq!(p_nd.values[0], None);

    // Full band stats match `sample_raster_spec.json` (4080 valid, 16 nodata, min 18.83, max 1742.72)
    let stats = dem.compute_statistics(&ctx, 0, 10).await.unwrap();
    assert_eq!(stats.valid_count, 4080);
    assert_eq!(stats.nodata_count, 16);
    assert!((stats.min.unwrap() - 18.83).abs() < 0.1);
    assert!((stats.max.unwrap() - 1742.72).abs() < 0.1);
    assert!((stats.mean.unwrap() - 756.25).abs() < 0.5);

    // Windowed Bilinear read + ACL clip polygon masking
    let clip_poly = Geometry::Polygon(Polygon::new(
        LineString::new(vec![
            Coord { x: 112.0, y: 33.0 },
            Coord { x: 116.0, y: 33.0 },
            Coord { x: 116.0, y: 37.0 },
            Coord { x: 112.0, y: 37.0 },
            Coord { x: 112.0, y: 33.0 },
        ]),
        Vec::new(),
    ));
    let plan = RasterReadPlan {
        bbox: meta.bounds,
        target_crs: None,
        out_width: 32,
        out_height: 32,
        bands: Some(vec![0]),
        overview_policy: OverviewPolicy::Auto,
        resampling: ResamplingMethod::Bilinear,
        dimensions: DimensionSlice::default(),
        acl_clip_geometry: Some(clip_poly),
    };
    let buf = dem.read_window(&ctx, &plan).await.unwrap();
    assert_eq!(buf.sample_as_f64(0, 0, 0), None); // outside ACL clip polygon -> masked!
    assert!(buf.sample_as_f64(0, 16, 16).is_some()); // inside ACL clip polygon -> valid!

    // B) 3-band UInt8 DEFLATE-compressed RGB (`sample_rgb.tif`)
    let rgb = GeoTiffCogReader::open_local(dir.join("sample_rgb.tif")).expect("open sample_rgb");
    assert_eq!(rgb.metadata().bands.len(), 3);
    assert_eq!(rgb.metadata().bands[0].data_type, RasterDataType::UInt8);
    let rgb_buf = rgb
        .read_window(
            &ctx,
            &RasterReadPlan {
                bbox: rgb.metadata().bounds,
                target_crs: None,
                out_width: 32,
                out_height: 32,
                bands: None,
                overview_policy: OverviewPolicy::Auto,
                resampling: ResamplingMethod::Nearest,
                dimensions: DimensionSlice::default(),
                acl_clip_geometry: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(rgb_buf.band_count, 3);
    assert!(rgb_buf.sample_as_f64(0, 10, 10).is_some());

    // C) object_store Range reader (`RAS-08`)
    let fs_store = Arc::new(
        object_store::local::LocalFileSystem::new_with_prefix(&dir).expect("local object_store"),
    );
    let dem_obj = GeoTiffCogReader::open_object_store(
        fs_store,
        object_store::path::Path::from("sample_dem.tif"),
    )
    .await
    .expect("open COG via object_store");
    let p_obj = dem_obj
        .sample_point(
            &ctx,
            Coord {
                x: 113.625 + 0.05,
                y: 34.75 - 0.05,
            },
            &DimensionSlice::default(),
        )
        .await
        .unwrap()
        .unwrap();
    assert!((p_obj.values[0].unwrap() - 767.02).abs() < 0.05);
}

#[test]
fn geotiff_lerc_compression_emits_clear_gdal_ext_error_r2() {
    // Craft a minimal Little-Endian TIFF with Compression tag 259 = 34887 (LERC)
    let tmp = TempDir::new().unwrap();
    let lerc_path = tmp.path().join("unsupported_lerc.tif");
    let mut buf = Vec::new();
    buf.extend_from_slice(b"II");
    buf.extend_from_slice(&42u16.to_le_bytes());
    buf.extend_from_slice(&8u32.to_le_bytes());
    let tags: [(u16, u16, u32, u32); 7] = [
        (256, 4, 1, 8),     // ImageWidth
        (257, 4, 1, 8),     // ImageLength
        (258, 3, 1, 8),     // BitsPerSample
        (259, 3, 1, 34887), // Compression = LERC!
        (262, 3, 1, 1),     // Photometric = MinIsBlack
        (273, 4, 1, 128),   // StripOffsets
        (279, 4, 1, 64),    // StripByteCounts
    ];
    buf.extend_from_slice(&(tags.len() as u16).to_le_bytes());
    for (tag, ftype, count, val) in tags {
        buf.extend_from_slice(&tag.to_le_bytes());
        buf.extend_from_slice(&ftype.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&val.to_le_bytes());
    }
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.resize(192, 0);
    std::fs::write(&lerc_path, &buf).unwrap();

    let err = GeoTiffCogReader::open_local(&lerc_path).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("LERC") && msg.contains("gdal-ext"),
        "expected explicit LERC + gdal-ext message, got: {msg}"
    );
}

// ============================================================================
// 10. WorldFile + PNG Reader (`RAS-13`) & MBTiles 1.3 (`RAS-12`)
// ============================================================================

#[tokio::test]
async fn worldfile_png_reader_conformance() {
    let ctx = test_ctx();
    let tmp = TempDir::new().unwrap();
    let png_path = tmp.path().join("overlay.png");

    let mut img = image::RgbImage::new(8, 8);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = image::Rgb([(x * 30) as u8, (y * 30) as u8, 128]);
    }
    img.save(&png_path).unwrap();

    // 1 degree per pixel covering [100..108, 30..38] (center of UL pixel = 100.5, 37.5)
    std::fs::write(
        png_path.with_extension("pgw"),
        "1.0\n0.0\n0.0\n-1.0\n100.5\n37.5\n",
    )
    .unwrap();

    let wf = WorldFileReader::open(&png_path, None).expect("open worldfile");
    assert_eq!(wf.metadata().width, 8);
    assert_eq!(
        wf.metadata().bounds,
        BBox2D::new(100.0, 30.0, 108.0, 38.0).unwrap()
    );

    let sample = wf
        .sample_point(
            &ctx,
            Coord { x: 102.5, y: 34.5 },
            &DimensionSlice::default(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!((sample.col, sample.row), (2, 3));
    assert_eq!(sample.values, vec![Some(60.0), Some(90.0), Some(128.0)]);
}

#[tokio::test]
async fn mbtiles_sqlite_tms_flip_and_tilejson() {
    let ctx = test_ctx();
    let tmp = TempDir::new().unwrap();
    let mb_path = tmp.path().join("demo.mbtiles");

    let opts = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&mb_path)
        .create_if_missing(true);
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE metadata (name TEXT, value TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TABLE tiles (zoom_level INTEGER, tile_column INTEGER, tile_row INTEGER, tile_data BLOB)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO metadata VALUES ('name', 'demo_tiles'), ('format', 'png'), ('minzoom', '0'), ('maxzoom', '4'), ('bounds', '110,31,118,39')")
        .execute(&pool)
        .await
        .unwrap();
    // XYZ (z=2, x=1, y=0) corresponds to TMS tile_row = (1<<2) - 1 - 0 = 3
    let payload: Vec<u8> = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A];
    sqlx::query("INSERT INTO tiles VALUES (2, 1, 3, ?1)")
        .bind(&payload)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;

    let src = MbTilesSource::open(&mb_path).await.expect("open mbtiles");
    assert_eq!(src.metadata().format, TileFormat::Png);
    assert_eq!(src.metadata().max_zoom, 4);

    let tile = src
        .get_tile(&ctx, TileCoord::new(2, 1, 0))
        .await
        .unwrap()
        .expect("tile found via TMS flip");
    assert_eq!(tile.as_ref(), payload.as_slice());
    assert!(src
        .get_tile(&ctx, TileCoord::new(2, 0, 0))
        .await
        .unwrap()
        .is_none());

    let tj = src.tilejson("https://tiles.example.org/{z}/{x}/{y}.png");
    assert_eq!(tj["tilejson"], "3.0.0");
    assert_eq!(tj["name"], "demo_tiles");
    src.close().await;
}

// ============================================================================
// 11. ImageMosaic Directory Scanner, STAC Catalog Indexer & Granule CRUD (`MOS`)
// ============================================================================

#[tokio::test]
async fn mosaic_directory_stac_temporal_filtering_and_granule_api() {
    let ctx = test_ctx();
    let tmp = TempDir::new().unwrap();
    let dem_src = sample_data_dir().join("sample_dem.tif");
    let g1 = tmp.path().join("dem_2025-01-15.tif");
    let g2 = tmp.path().join("dem_2025-06-20.tif");
    std::fs::copy(&dem_src, &g1).unwrap();
    std::fs::copy(&dem_src, &g2).unwrap();

    // Directory scan (`MOS-02`)
    let mut mosaic = ImageMosaicStore::from_directory(
        "dem_series",
        tmp.path(),
        false,
        CompositingRule::NewestFirst,
    )
    .expect("scan mosaic dir");
    assert_eq!(mosaic.list_granules().len(), 2);
    assert_eq!(mosaic.metadata().dimensions.len(), 1);
    assert_eq!(mosaic.metadata().dimensions[0].name, "time");

    // Temporal slice selecting only Jan 2025 granule (`MOS-04`, `MOS-09`)
    let dims = DimensionSlice {
        time: Some(DimensionValue::TimeRange {
            start: Some("2025-01-01T00:00:00Z".parse().unwrap()),
            end: Some("2025-02-01T00:00:00Z".parse().unwrap()),
        }),
        elevation: None,
        custom: BTreeMap::new(),
    };
    let selected = mosaic.select_granules(mosaic.metadata().bounds, &dims);
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].id, "dem_2025-01-15");

    // Read composited window & sample point
    let sample = mosaic
        .sample_point(
            &ctx,
            Coord {
                x: 113.625 + 0.05,
                y: 34.75 - 0.05,
            },
            &dims,
        )
        .await
        .unwrap()
        .unwrap();
    assert!((sample.values[0].unwrap() - 767.02).abs() < 0.05);

    // Dynamic granule add/remove (`MOS-08`)
    assert!(mosaic.remove_granule("dem_2025-01-15"));
    assert_eq!(mosaic.list_granules().len(), 1);
    let extra = GranuleRecord {
        id: "manual_granule".into(),
        location: g1.clone(),
        footprint: gs_stores::common::query_eval::bbox_to_polygon(mosaic.metadata().bounds),
        bbox: mosaic.metadata().bounds,
        crs: CrsRef::epsg(4326),
        resolution_x: 0.125,
        resolution_y: 0.125,
        time_start: Some("2025-09-01T00:00:00Z".parse().unwrap()),
        time_end: Some("2025-09-01T00:00:00Z".parse().unwrap()),
        elevation: Some(500.0),
        attributes: BTreeMap::new(),
        band_count: 1,
        data_type: RasterDataType::Float32,
    };
    mosaic.add_granule(extra);
    assert_eq!(mosaic.list_granules().len(), 2);

    // STAC 1.0.0 Catalog + Item JSON indexing (`MOS-03`)
    let stac_item_path = tmp.path().join("item1.json");
    let stac_catalog_path = tmp.path().join("catalog.json");
    std::fs::write(
        &stac_item_path,
        serde_json::json!({
            "type": "Feature",
            "stac_version": "1.0.0",
            "id": "henan-dem-2025",
            "bbox": [110.0, 31.0, 118.0, 39.0],
            "geometry": {
                "type": "Polygon",
                "coordinates": [[[110.0, 31.0], [118.0, 31.0], [118.0, 39.0], [110.0, 39.0], [110.0, 31.0]]]
            },
            "properties": {
                "datetime": "2025-05-01T00:00:00Z",
                "elevation": 100.0
            },
            "assets": {
                "dem": {
                    "href": "dem_2025-01-15.tif",
                    "type": "image/tiff; application=geotiff",
                    "roles": ["data"]
                }
            }
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        &stac_catalog_path,
        serde_json::json!({
            "type": "Catalog",
            "stac_version": "1.0.0",
            "id": "demo-stac",
            "links": [
                { "rel": "item", "href": "item1.json" }
            ]
        })
        .to_string(),
    )
    .unwrap();

    let stac_mosaic = ImageMosaicStore::from_stac_json(
        "stac_dem",
        &stac_catalog_path,
        CompositingRule::NewestFirst,
    )
    .expect("load STAC catalog");
    assert_eq!(stac_mosaic.list_granules().len(), 1);
    assert_eq!(stac_mosaic.list_granules()[0].id, "henan-dem-2025");
}

// ============================================================================
// 12. Cascading OGC Capabilities, SSRF Guard, Encrypted Auth & Circuit Breaker (`CAS`)
// ============================================================================

#[test]
fn cascade_capabilities_ssrf_auth_and_circuit_breaker() {
    // 1. SSRF OutboundUrlGuard (`CAS-06`)
    let guard = DefaultOutboundUrlGuard::strict();
    for blocked in [
        "http://127.0.0.1:8080/wms",
        "http://localhost/wfs",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.5/internal",
        "http://192.168.1.10/wmts",
        "http://[::1]/wms",
        "file:///etc/passwd",
    ] {
        let u = Url::parse(blocked).unwrap();
        assert!(
            matches!(guard.validate_url(&u), Err(GsError::Security { .. })),
            "expected SSRF block for {blocked}"
        );
    }
    assert!(guard
        .validate_url(&Url::parse("https://ows.example.org/geoserver/wms").unwrap())
        .is_ok());

    // 2. Encrypted credentials decrypted cleanly via KeyRing (`CAS-05`)
    let master = MasterKey::from_bytes("k1", [0x42u8; 32]);
    let kr = KeyRing::new(master);
    let enc_secret = kr.encrypt(b"super-secret-token").unwrap();
    let auth = CascadeAuth::Bearer { token: enc_secret };
    let headers = auth.build_headers(Some(&kr)).unwrap();
    assert_eq!(
        headers
            .get(reqwest::header::AUTHORIZATION)
            .unwrap()
            .to_str()
            .unwrap(),
        "Bearer super-secret-token"
    );

    // 3. Circuit breaker Closed -> Open -> HalfOpen -> Closed (`CAS-07`)
    let cb = CircuitBreaker::new(2, Duration::from_millis(20));
    assert_eq!(cb.state(), CircuitState::Closed);
    assert!(cb.check_allow().is_ok());
    cb.record_failure();
    assert_eq!(cb.state(), CircuitState::Closed);
    cb.record_failure();
    assert_eq!(cb.state(), CircuitState::Open);
    assert!(cb.check_allow().is_err());
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(cb.state(), CircuitState::HalfOpen);
    cb.record_success();
    assert_eq!(cb.state(), CircuitState::Closed);

    // 4. WMS / WMTS / WFS Capabilities XML parsing + URL building
    let wms_xml = r#"<WMS_Capabilities version="1.3.0"><Capability><Layer>
        <Layer queryable="1"><Name>topp:states</Name><Title>US States</Title><CRS>EPSG:4326</CRS>
        <EX_GeographicBoundingBox><westBoundLongitude>-125</westBoundLongitude><eastBoundLongitude>-66</eastBoundLongitude><southBoundLatitude>24</southBoundLatitude><northBoundLatitude>50</northBoundLatitude></EX_GeographicBoundingBox>
        </Layer></Layer></Capability></WMS_Capabilities>"#;
    let wms_layers = parse_wms_capabilities(wms_xml).unwrap();
    assert_eq!(wms_layers.len(), 1);
    assert_eq!(wms_layers[0].name, "topp:states");
    assert!(wms_layers[0].queryable);

    let guard_arc: Arc<dyn OutboundUrlGuard> = Arc::new(guard);
    let wms_store = CascadingWmsStore::new(
        "https://ows.example.org/wms",
        "topp:states",
        "1.3.0",
        CrsRef::epsg(4326),
        BBox2D::world_wgs84(),
        Arc::clone(&guard_arc),
        &CascadeAuth::None,
        None,
        CascadeHttpOptions::default(),
    )
    .unwrap();
    let map_url = wms_store.build_get_map_url(&RasterReadPlan {
        bbox: BBox2D::new(110.0, 31.0, 118.0, 39.0).unwrap(),
        target_crs: Some(CrsRef::epsg(4326)),
        out_width: 256,
        out_height: 256,
        bands: None,
        overview_policy: OverviewPolicy::Auto,
        resampling: ResamplingMethod::Nearest,
        dimensions: DimensionSlice::default(),
        acl_clip_geometry: None,
    });
    // WMS 1.3.0 EPSG:4326 MUST swap BBOX to lat,lon,lat,lon!
    assert!(map_url.as_str().contains("BBOX=31%2C110%2C39%2C118"));

    let wmts_xml = r#"<Capabilities><Contents><Layer>
        <ows:Identifier>basemap</ows:Identifier><ows:Title>Basemap</ows:Title>
        <Format>image/png</Format>
        <TileMatrixSetLink><TileMatrixSet>WebMercatorQuad</TileMatrixSet></TileMatrixSetLink>
        <ResourceURL format="image/png" resourceType="tile" template="https://tiles.example.org/{TileMatrixSet}/{TileMatrix}/{TileCol}/{TileRow}.png"/>
        </Layer></Contents></Capabilities>"#;
    let wmts_layers = parse_wmts_capabilities(wmts_xml).unwrap();
    assert_eq!(wmts_layers.len(), 1);
    assert_eq!(wmts_layers[0].identifier, "basemap");

    let wmts_store = CascadingWmtsStore::new(
        "https://ows.example.org/wmts",
        "basemap",
        "WebMercatorQuad",
        TileFormat::Png,
        wmts_layers[0].resource_url_template.clone(),
        Arc::clone(&guard_arc),
        &CascadeAuth::None,
        None,
        CascadeHttpOptions::default(),
    )
    .unwrap();
    assert_eq!(
        wmts_store
            .build_tile_url(TileCoord::new(5, 10, 12))
            .unwrap()
            .as_str(),
        "https://tiles.example.org/WebMercatorQuad/5/10/12.png"
    );

    let wfs_xml = r#"<wfs:WFS_Capabilities version="2.0.0"><FeatureTypeList><FeatureType>
        <Name>demo:cities</Name><Title>Cities</Title><DefaultCRS>urn:ogc:def:crs:EPSG::4326</DefaultCRS>
        <ows:WGS84BoundingBox><ows:LowerCorner>-180 -90</ows:LowerCorner><ows:UpperCorner>180 90</ows:UpperCorner></ows:WGS84BoundingBox>
        </FeatureType></FeatureTypeList></wfs:WFS_Capabilities>"#;
    let wfs_types = parse_wfs_capabilities(wfs_xml).unwrap();
    assert_eq!(wfs_types.len(), 1);
    assert_eq!(wfs_types[0].default_crs, Some(CrsRef::epsg(4326)));

    let wfs_store = CascadingWfsStore::new(
        "https://ows.example.org/wfs",
        "2.0.0",
        Arc::clone(&guard_arc),
        &CascadeAuth::None,
        None,
        CascadeHttpOptions::default(),
    )
    .unwrap();
    let gf_url = wfs_store.build_get_feature_url(&VectorQuery::new("demo:cities").with_limit(20));
    assert!(gf_url.as_str().contains("TYPENAMES=demo%3Acities"));
    assert!(gf_url.as_str().contains("COUNT=20"));

    let xyz = RemoteXyzTileSource::new(
        "osm",
        "https://{s}.tile.example.org/{z}/{x}/{-y}.png",
        TileFormat::Png,
        0,
        18,
        vec!["a".into(), "b".into()],
        guard_arc,
        &CascadeAuth::None,
        None,
        CascadeHttpOptions::default(),
    )
    .unwrap();
    assert_eq!(
        xyz.resolve_tile_url(TileCoord::new(2, 1, 0))
            .unwrap()
            .as_str(),
        "https://b.tile.example.org/2/1/3.png"
    );
}

// ============================================================================
// 13. StoreFactoryRegistry Registration, JSON Schema & Secret Redaction
// ============================================================================

#[tokio::test]
async fn builtin_factory_registry_and_extension_sniffer() {
    let ctx = test_ctx();
    let mut registry = StoreFactoryRegistry::default();
    register_builtin_factories(&mut registry);

    let descs = registry.list_descriptors();
    assert_eq!(descs.len(), 18);

    // Every registered store exposes valid JSON Schema 2020-12
    for d in &descs {
        assert_eq!(
            d.param_schema["$schema"],
            "https://json-schema.org/draft/2020-12/schema"
        );
        assert_eq!(d.param_schema["type"], "object");
    }

    // Extension sniffing for desktop drag-and-drop
    assert_eq!(
        registry.match_extension(".gpkg"),
        vec![store_types::GEOPACKAGE]
    );
    assert_eq!(
        registry.match_extension(".shp"),
        vec![store_types::SHAPEFILE]
    );
    assert_eq!(
        registry.match_extension(".geojson"),
        vec![store_types::GEOJSON]
    );
    assert_eq!(
        registry.match_extension(".fgb"),
        vec![store_types::FLATGEOBUF]
    );
    assert_eq!(registry.match_extension(".csv"), vec![store_types::CSV]);
    assert_eq!(registry.match_extension(".tif"), vec![store_types::GEOTIFF]);
    assert_eq!(
        registry.match_extension(".pmtiles"),
        vec![store_types::PMTILES]
    );
    assert_eq!(
        registry.match_extension(".mbtiles"),
        vec![store_types::MBTILES]
    );
    assert_eq!(
        registry.match_extension(".parquet"),
        vec![store_types::GEOPARQUET]
    );

    // Secret field redaction
    let redacted = registry.redact_params(
        store_types::POSTGIS,
        &serde_json::json!({
            "host": "db.internal",
            "database": "gis",
            "username": "admin",
            "password": "my-secret-password"
        }),
    );
    assert_eq!(redacted["password"], REDACTED_MARKER);
    assert_eq!(redacted["host"], "db.internal");

    // Open a real store through the registry!
    let handle = registry
        .open(
            &ctx,
            store_types::GEOJSON,
            &serde_json::json!({
                "path": sample_data_dir().join("cities.geojson").to_string_lossy()
            }),
        )
        .await
        .expect("open via registry");
    assert!(matches!(handle, gs_store_api::StoreHandle::Vector(_)));
}
