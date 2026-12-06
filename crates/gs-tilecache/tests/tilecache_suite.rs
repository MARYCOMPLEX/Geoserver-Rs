//! Comprehensive clean-room integration & unit test suite for `gs-tilecache` (`TILE-01`..`TILE-19`).

use async_trait::async_trait;
use bytes::Bytes;
use chrono::{Duration, Utc};
use geo_types::{polygon, Geometry};
use gs_catalog::{
    CatalogEngine, CatalogRepository, CatalogSnapshot, LayerGroupInfo, LayerInfo, ResourceInfo,
    StoreInfo, StyleInfo, WorkspaceInfo,
};
use gs_cql2::{BinaryOp, Expr, Literal};
use gs_crs::CrsRef;
use gs_kernel::{
    BBox2D, CatalogEvent, ChangeOp, EventBus, EventEnvelope, GsError, GsResult, LayerGroupId,
    LayerId, RequestContext, ResourceId, RuntimeMode, SecurityPrincipal, StoreId, StyleId,
    TaskStatus, WorkspaceId,
};
use gs_render::{
    FeatureInfoHit, FeatureInfoRequest, LegendRequest, MapRenderer, RenderFormat, RenderLayerSpec,
    RenderRequest, RenderedOutput,
};
use gs_security::{AclDecision, CatalogMode};
use gs_store_api::{TileCoord, TileFormat, TileSource, TileSourceMetadata};
use gs_style::{StyleFormat, StyleIR};
use gs_tilecache::*;
use http::header::{IF_MODIFIED_SINCE, IF_NONE_MATCH};
use http::{HeaderMap, HeaderValue};
use object_store::memory::InMemory;
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tempfile::TempDir;

/// Controllable mock renderer painting distinct deterministic RGBA patterns per sub-tile
/// so metatile cropping, gutter stripping, blank detection, and Singleflight counts can be verified.
#[derive(Debug)]
struct CountingMockRenderer {
    render_calls: AtomicUsize,
    delay_ms: u64,
    paint_transparent_blank: bool,
    opaque_mode: bool,
}

impl CountingMockRenderer {
    fn new(delay_ms: u64) -> Arc<Self> {
        Arc::new(Self {
            render_calls: AtomicUsize::new(0),
            delay_ms,
            paint_transparent_blank: false,
            opaque_mode: false,
        })
    }

    fn blank() -> Arc<Self> {
        Arc::new(Self {
            render_calls: AtomicUsize::new(0),
            delay_ms: 0,
            paint_transparent_blank: true,
            opaque_mode: false,
        })
    }

    fn opaque_mixed() -> Arc<Self> {
        Arc::new(Self {
            render_calls: AtomicUsize::new(0),
            delay_ms: 0,
            paint_transparent_blank: false,
            opaque_mode: true,
        })
    }

    fn call_count(&self) -> usize {
        self.render_calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl TileRenderDelegate for CountingMockRenderer {
    async fn render_metatile(
        &self,
        ctx: &RequestContext,
        req: &MetaTileRenderRequest,
    ) -> GsResult<RenderedOutput> {
        ctx.check_cancelled()?;
        self.render_calls.fetch_add(1, Ordering::SeqCst);
        if self.delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(self.delay_ms)).await;
        }
        ctx.check_cancelled()?;

        if req.format == RenderFormat::Mvt {
            let payload = format!(
                "mvt:{}:{}:{}:{}",
                req.spec.origin.z, req.spec.origin.x, req.spec.origin.y, req.params_hash
            );
            return Ok(RenderedOutput {
                content_type: RenderFormat::Mvt.mime_type().to_owned(),
                bytes: Bytes::from(payload),
                width: req.spec.render_width,
                height: req.spec.render_height,
                is_empty: false,
                query_ms: 0,
                render_ms: 1,
                encode_ms: 0,
            });
        }

        let w = req.spec.render_width;
        let h = req.spec.render_height;
        let mut rgba = vec![0u8; (w * h * 4) as usize];

        if !self.paint_transparent_blank {
            // Paint each sub-tile's interior pixels with a unique RGBA derived from (x, y, params_hash).
            // Embed the full params_hash across sub-tile columns so distinct hashes never collide.
            let hash_bytes = req.params_hash.as_bytes();
            for sub in &req.spec.sub_tiles {
                let r = ((sub.coord.x * 37) % 251) as u8;
                let g = ((sub.coord.y * 53) % 251) as u8;
                // In opaque_mixed mode, even x is fully opaque (alpha 255 -> JPEG), odd x has alpha 128 (-> PNG).
                let a = if self.opaque_mode && sub.coord.x % 2 == 1 {
                    128u8
                } else {
                    255u8
                };
                for py in sub.pixel_y..(sub.pixel_y + sub.height) {
                    for px in sub.pixel_x..(sub.pixel_x + sub.width) {
                        let b = if hash_bytes.is_empty() {
                            0u8
                        } else {
                            hash_bytes[(px - sub.pixel_x) as usize % hash_bytes.len()]
                        };
                        let idx = ((py * w + px) * 4) as usize;
                        rgba[idx] = r;
                        rgba[idx + 1] = g;
                        rgba[idx + 2] = b;
                        rgba[idx + 3] = a;
                    }
                }
            }
        }

        let png_bytes = encode_rgba_png(w, h, &rgba)?;
        Ok(RenderedOutput {
            content_type: "image/png".to_owned(),
            bytes: png_bytes,
            width: w,
            height: h,
            is_empty: self.paint_transparent_blank,
            query_ms: 0,
            render_ms: 1,
            encode_ms: 1,
        })
    }
}

/// Mock pre-tiled source representing a PMTiles or MBTiles backing store (`TILE-17`).
#[derive(Debug)]
struct MockPreTiledSource {
    meta: TileSourceMetadata,
    hits: AtomicUsize,
}

impl MockPreTiledSource {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            meta: TileSourceMetadata {
                name: "offline_basemap.pmtiles".to_owned(),
                format: TileFormat::Mvt,
                min_zoom: 0,
                max_zoom: 14,
                bounds: BBox2D::world_wgs84(),
                center: Some([116.4, 39.9, 5.0]),
                tile_size: 512,
                attribution: Some("Clean-Room Basemap".to_owned()),
                vector_layers: None,
            },
            hits: AtomicUsize::new(0),
        })
    }
}

#[async_trait]
impl TileSource for MockPreTiledSource {
    fn metadata(&self) -> &TileSourceMetadata {
        &self.meta
    }

    async fn get_tile(&self, _ctx: &RequestContext, coord: TileCoord) -> GsResult<Option<Bytes>> {
        self.hits.fetch_add(1, Ordering::SeqCst);
        Ok(Some(Bytes::from(format!(
            "PMTILES_RAW_{}_{}_{}",
            coord.z, coord.x, coord.y
        ))))
    }
}

fn principal_with_roles(username: &str, roles: &[&str]) -> SecurityPrincipal {
    let mut set = BTreeSet::new();
    for r in roles {
        set.insert((*r).to_owned());
    }
    SecurityPrincipal {
        user_id: None,
        username: username.to_owned(),
        roles: set,
        groups: BTreeSet::new(),
        workspace_admin_of: BTreeSet::new(),
        attributes: BTreeMap::new(),
        auth_method: gs_kernel::AuthMethod::JwtBearer,
    }
}

async fn wait_for_task_terminal(
    engine: &DefaultTileCacheEngine,
    task_id: gs_kernel::TaskId,
) -> gs_kernel::TaskInfo {
    for _ in 0..200 {
        if let Some(info) = engine.tasks().get(task_id) {
            if info.status.is_terminal() {
                return info;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
    panic!("background task {task_id} did not reach terminal state in time");
}

// ============================================================================
// 1. GridSets, Tile Math & OGC 2D TileMatrixSet JSON (TILE-01, TILE-02)
// ============================================================================

#[test]
fn web_mercator_quad_exact_math_and_roundtrip() {
    let gs = GridSet::web_mercator_quad();
    assert_eq!(gs.name, GRIDSET_WEB_MERCATOR_QUAD);
    assert_eq!(gs.crs, CrsRef::epsg(3857));
    assert_eq!(gs.tile_width, 256);
    assert_eq!(gs.tile_height, 256);
    assert_eq!(gs.matrices.len(), 23); // z = 0..=22

    // z=0 covers the entire Web Mercator square.
    let z0 = gs.tile_bbox(TileCoord::new(0, 0, 0)).unwrap();
    assert!((z0.min_x + WEB_MERCATOR_HALF_EXTENT_M).abs() < 1e-6);
    assert!((z0.max_x - WEB_MERCATOR_HALF_EXTENT_M).abs() < 1e-6);
    assert!((z0.min_y + WEB_MERCATOR_HALF_EXTENT_M).abs() < 1e-6);
    assert!((z0.max_y - WEB_MERCATOR_HALF_EXTENT_M).abs() < 1e-6);

    // z=1 NW quadrant (0, 0) covers [-half, 0] x [0, half].
    let z1_nw = gs.tile_bbox(TileCoord::new(1, 0, 0)).unwrap();
    assert!((z1_nw.min_x + WEB_MERCATOR_HALF_EXTENT_M).abs() < 1e-6);
    assert!(z1_nw.max_x.abs() < 1e-6);
    assert!(z1_nw.min_y.abs() < 1e-6);
    assert!((z1_nw.max_y - WEB_MERCATOR_HALF_EXTENT_M).abs() < 1e-6);

    // Exact roundtrip: tile_bbox -> bbox_to_tile_range returns ONLY that single tile.
    for &(z, x, y) in &[(0, 0, 0), (1, 1, 1), (5, 17, 11), (12, 3370, 1551)] {
        let coord = TileCoord::new(z, x, y);
        let bbox = gs.tile_bbox(coord).unwrap();
        let range = gs.bbox_to_tile_range(z, bbox).unwrap().unwrap();
        assert_eq!(range.min_x, x);
        assert_eq!(range.max_x, x);
        assert_eq!(range.min_y, y);
        assert_eq!(range.max_y, y);
        assert_eq!(range.tile_count(), 1);

        let center_x = 0.5 * (bbox.min_x + bbox.max_x);
        let center_y = 0.5 * (bbox.min_y + bbox.max_y);
        assert_eq!(
            gs.coord_for_point(z, center_x, center_y).unwrap(),
            Some(coord)
        );
    }

    // Out-of-bounds coordinates return clean errors without panicking.
    assert!(gs.tile_bbox(TileCoord::new(0, 1, 0)).is_err());
    assert!(gs.tile_bbox(TileCoord::new(30, 0, 0)).is_err());
}

#[test]
fn world_crs84_quad_math_and_rectangular_flip_y() {
    let gs = GridSet::world_crs84_quad();
    assert_eq!(gs.name, GRIDSET_WORLD_CRS84_QUAD);
    assert_eq!(gs.crs, CrsRef::epsg(4326));
    let m0 = gs.matrix_by_zoom(0).unwrap();
    assert_eq!(m0.matrix_width, 2);
    assert_eq!(m0.matrix_height, 1);
    assert!((m0.resolution - 0.703125).abs() < 1e-12);

    // West & East hemispheres at z=0.
    let west = gs.tile_bbox(TileCoord::new(0, 0, 0)).unwrap();
    assert_eq!(west, BBox2D::new(-180.0, -90.0, 0.0, 90.0).unwrap());
    let east = gs.tile_bbox(TileCoord::new(0, 1, 0)).unwrap();
    assert_eq!(east, BBox2D::new(0.0, -90.0, 180.0, 90.0).unwrap());

    // Rectangular Y flip at z=1 (4x2): top row y=0 <-> bottom row y=1.
    let flipped = gs.flip_y(TileCoord::new(1, 3, 0)).unwrap();
    assert_eq!(flipped, TileCoord::new(1, 3, 1));
    assert_eq!(gs.flip_y(flipped).unwrap(), TileCoord::new(1, 3, 0));
}

#[test]
fn cgcs2000_tianditu_20_level_matrix() {
    let gs = GridSet::cgcs2000_tianditu();
    assert_eq!(gs.name, GRIDSET_CGCS2000);
    assert_eq!(gs.crs, CrsRef::epsg(4490));
    assert_eq!(gs.matrices.len(), 20);
    assert_eq!(gs.min_zoom(), Some(1));
    assert_eq!(gs.max_zoom(), Some(20));
    assert!(gs.matrix_by_zoom(0).is_none());

    let l1 = gs.matrix_by_zoom(1).unwrap();
    assert_eq!(l1.identifier, "1");
    assert_eq!(l1.matrix_width, 2);
    assert_eq!(l1.matrix_height, 1);
    assert!((l1.resolution - 0.703125).abs() < 1e-12);

    let l20 = gs.matrix_by_zoom(20).unwrap();
    assert_eq!(l20.identifier, "20");
    assert_eq!(l20.matrix_width, 1 << 20);
    assert_eq!(l20.matrix_height, 1 << 19);
    assert!((l20.resolution - (1.40625 / f64::from(1u32 << 20))).abs() < 1e-15);

    // Beijing (116.4, 39.9) at level 10 round-trips inside its tile bbox.
    let bj = gs.coord_for_point(10, 116.4, 39.9).unwrap().unwrap();
    let bj_bbox = gs.tile_bbox(bj).unwrap();
    assert!(bj_bbox.min_x <= 116.4 && 116.4 <= bj_bbox.max_x);
    assert!(bj_bbox.min_y <= 39.9 && 39.9 <= bj_bbox.max_y);
}

#[test]
fn custom_gridset_builder_and_ogc_json_serialization() {
    let custom = GridSet::builder(
        "ChinaUTM50N",
        CrsRef::epsg(32650),
        BBox2D::new(166_000.0, 0.0, 834_000.0, 9_329_000.0).unwrap(),
    )
    .tile_size(512, 512)
    .geometric_pyramid(0, 6, 4096.0)
    .build()
    .unwrap();

    assert_eq!(custom.matrices.len(), 6);
    assert_eq!(custom.tile_width, 512);
    assert!((custom.matrix_by_zoom(2).unwrap().resolution - 1024.0).abs() < 1e-12);

    // Invalid empty gridset rejected cleanly.
    assert!(
        GridSet::builder("Empty", CrsRef::epsg(3857), BBox2D::world_wgs84())
            .build()
            .is_err()
    );

    // OGC 17-083r4 TileMatrixSet JSON serialization.
    let reg = GridSetRegistry::with_builtins();
    reg.register(custom);
    let wm = reg.get("EPSG:3857").unwrap();
    let json = wm.to_ogc_json().unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed["id"], "WebMercatorQuad");
    assert_eq!(parsed["crs"], "http://www.opengis.net/def/crs/EPSG/0/3857");
    assert_eq!(parsed["tileMatrices"][0]["cornerOfOrigin"], "topLeft");
    assert_eq!(parsed["tileMatrices"][0]["tileWidth"], 256);
    assert_eq!(parsed["tileMatrices"][0]["matrixWidth"], 1);
    assert_eq!(parsed["tileMatrices"].as_array().unwrap().len(), 23);
}

#[test]
fn metatile_spec_edge_clamping_and_gutter_offsets() {
    let gs = GridSet::web_mercator_quad();

    // z=0 has only 1x1 tiles -> 3x3 metatile clamps to 1x1.
    let z0_spec = gs.metatile_spec(TileCoord::new(0, 0, 0), 3, 3, 16).unwrap();
    assert_eq!(z0_spec.tiles_x, 1);
    assert_eq!(z0_spec.tiles_y, 1);
    assert_eq!(z0_spec.render_width, 256 + 32);
    assert_eq!(z0_spec.render_height, 256 + 32);
    assert_eq!(z0_spec.sub_tiles.len(), 1);
    assert_eq!(z0_spec.sub_tiles[0].pixel_x, 16);
    assert_eq!(z0_spec.sub_tiles[0].pixel_y, 16);

    // z=2 (4x4 matrix): tile (3, 3) has origin (3, 3) -> clamped to 1x1; tile (1, 2) has origin (0, 0) -> 3x3!
    let edge = gs.metatile_spec(TileCoord::new(2, 3, 3), 3, 3, 0).unwrap();
    assert_eq!(edge.origin, TileCoord::new(2, 3, 3));
    assert_eq!(edge.tiles_x, 1);
    assert_eq!(edge.tiles_y, 1);

    let full = gs.metatile_spec(TileCoord::new(2, 1, 2), 3, 3, 8).unwrap();
    assert_eq!(full.origin, TileCoord::new(2, 0, 0));
    assert_eq!(full.tiles_x, 3);
    assert_eq!(full.tiles_y, 3);
    assert_eq!(full.render_width, 768 + 16);
    assert_eq!(full.render_height, 768 + 16);
    assert_eq!(full.sub_tiles.len(), 9);
}

// ============================================================================
// 2. Singleflight Coalescing & L1 + L2 Two-Tier Caching (TILE-06, TILE-08)
// ============================================================================

#[tokio::test]
async fn singleflight_ten_concurrent_callers_execute_one_render() {
    let renderer = CountingMockRenderer::new(40);
    let engine = DefaultTileCacheEngine::builder(renderer.clone()).build();
    let layer_id = LayerId::new();
    let ctx = RequestContext::anonymous(RuntimeMode::ServerHeadless);
    let key = TileCacheKey::new(
        layer_id,
        "default",
        GRIDSET_WEB_MERCATOR_QUAD,
        TileCoord::new(4, 5, 5),
        RenderFormat::Png,
        "default",
    );

    let mut handles = Vec::new();
    for _ in 0..10 {
        let eng = engine.clone();
        let c = ctx.clone();
        let k = key.clone();
        handles.push(tokio::spawn(
            async move { eng.get_or_render_tile(&c, &k).await },
        ));
    }

    let mut etags = Vec::new();
    for h in handles {
        let res = h.await.unwrap().unwrap();
        assert_eq!(res.content_type, "image/png");
        assert!(!res.bytes.is_empty());
        etags.push(res.etag);
    }

    // All 10 concurrent callers received the identical rendered tile with ONLY 1 render call!
    assert_eq!(renderer.call_count(), 1);
    assert!(etags.windows(2).all(|w| w[0] == w[1]));
    let stats = engine.stats();
    assert_eq!(stats.metatiles_rendered, 1);
    assert_eq!(stats.singleflight_coalesced, 9);

    // Subsequent fetch hits L1 memory with zero renders.
    let hit_l1 = engine.get_or_render_tile(&ctx, &key).await.unwrap();
    assert_eq!(hit_l1.cache_tier, TileCacheTier::L1Memory);
    assert_eq!(renderer.call_count(), 1);

    // Clear L1 -> fetch falls back to L2 storage and promotes back to L1 with zero renders.
    engine.clear_l1().await;
    let hit_l2 = engine.get_or_render_tile(&ctx, &key).await.unwrap();
    assert_eq!(hit_l2.cache_tier, TileCacheTier::L2Storage);
    assert_eq!(hit_l2.etag, etags[0]);
    assert_eq!(renderer.call_count(), 1);

    let hit_l1_again = engine.get_or_render_tile(&ctx, &key).await.unwrap();
    assert_eq!(hit_l1_again.cache_tier, TileCacheTier::L1Memory);
    assert_eq!(renderer.call_count(), 1);
}

#[tokio::test]
async fn singleflight_nine_sibling_tiles_slice_with_gutter_in_one_render() {
    let renderer = CountingMockRenderer::new(35);
    let engine = DefaultTileCacheEngine::builder(renderer.clone()).build();
    let layer_id = LayerId::new();
    engine.set_layer_config(
        layer_id,
        TileLayerConfig {
            meta_tile_width: 3,
            meta_tile_height: 3,
            gutter_px: 16,
            ..TileLayerConfig::default()
        },
    );
    let ctx = RequestContext::anonymous(RuntimeMode::ServerHeadless);

    // Concurrently request all 9 tiles belonging to metatile origin (z=4, x=3, y=6).
    let mut handles = Vec::new();
    for dy in 0..3u32 {
        for dx in 0..3u32 {
            let coord = TileCoord::new(4, 3 + dx, 6 + dy);
            let key = TileCacheKey::new(
                layer_id,
                "default",
                GRIDSET_WEB_MERCATOR_QUAD,
                coord,
                RenderFormat::Png,
                "default",
            );
            let eng = engine.clone();
            let c = ctx.clone();
            handles.push(tokio::spawn(async move {
                (coord, eng.get_or_render_tile(&c, &key).await.unwrap())
            }));
        }
    }

    for h in handles {
        let (coord, tile) = h.await.unwrap();
        let img = image::load_from_memory(&tile.bytes).unwrap().to_rgba8();
        assert_eq!(img.width(), 256);
        assert_eq!(img.height(), 256);
        // Verify gutter was stripped and each sub-tile contains its exact unique color!
        let px = img.get_pixel(10, 10);
        assert_eq!(px[0], ((coord.x * 37) % 251) as u8);
        assert_eq!(px[1], ((coord.y * 53) % 251) as u8);
    }

    // All 9 distinct tiles in the 3x3 metatile satisfied by 1 single render call!
    assert_eq!(renderer.call_count(), 1);
    assert_eq!(engine.stats().singleflight_coalesced, 8);
}

#[tokio::test]
async fn metatile_adaptive_jpeg_png_encodes_per_subtile_alpha() {
    let renderer = CountingMockRenderer::opaque_mixed();
    let engine = DefaultTileCacheEngine::builder(renderer.clone()).build();
    let layer_id = LayerId::new();
    engine.set_layer_config(
        layer_id,
        TileLayerConfig {
            formats: vec![RenderFormat::JpegPng { quality: 85 }],
            meta_tile_width: 3,
            meta_tile_height: 3,
            ..TileLayerConfig::default()
        },
    );
    let ctx = RequestContext::anonymous(RuntimeMode::ServerHeadless);

    // Even x=0 -> opaque -> JPEG; Odd x=1 -> semi-transparent -> PNG!
    let even_key = TileCacheKey::new(
        layer_id,
        "default",
        GRIDSET_WEB_MERCATOR_QUAD,
        TileCoord::new(3, 0, 0),
        RenderFormat::JpegPng { quality: 85 },
        "default",
    );
    let odd_key = even_key.with_coord(TileCoord::new(3, 1, 0));

    let even_tile = engine.get_or_render_tile(&ctx, &even_key).await.unwrap();
    let odd_tile = engine.get_or_render_tile(&ctx, &odd_key).await.unwrap();

    assert_eq!(even_tile.content_type, "image/jpeg");
    assert!(even_tile.bytes.starts_with(&[0xFF, 0xD8, 0xFF]));
    assert_eq!(odd_tile.content_type, "image/png");
    assert!(odd_tile.bytes.starts_with(b"\x89PNG"));
    assert_eq!(renderer.call_count(), 1);
}

// ============================================================================
// 3. Parameter Filters & ACL Cache Partitioning / Bypass (TILE-04, TILE-18)
// ============================================================================

#[test]
fn parameter_filters_validate_and_prevent_cache_explosion() {
    let filters = ParameterFilterSet::default()
        .with_rule(
            "TIME",
            ParameterFilterRule::Regex {
                pattern: r"^\d{4}-\d{2}-\d{2}$".to_owned(),
                default_value: Some("2026-01-01".to_owned()),
            },
        )
        .with_rule(
            "ELEVATION",
            ParameterFilterRule::FloatRange {
                min: 0.0,
                max: 1000.0,
                default_value: None,
            },
        )
        .with_rule(
            "STYLES",
            ParameterFilterRule::StringList {
                values: vec!["day".to_owned(), "night".to_owned()],
                default_value: Some("day".to_owned()),
                case_sensitive: false,
            },
        );

    let mut good = BTreeMap::new();
    good.insert("time".to_owned(), "2026-06-15".to_owned());
    good.insert("elevation".to_owned(), "250".to_owned());
    good.insert("styles".to_owned(), "NIGHT".to_owned());

    let res = filters.evaluate(&good).unwrap();
    let ParameterEvalResult::Cacheable(canonical) = res else {
        panic!("expected cacheable params");
    };
    assert_eq!(
        canonical.get("TIME").map(String::as_str),
        Some("2026-06-15")
    );
    assert_eq!(canonical.get("STYLES").map(String::as_str), Some("night"));

    // Unlisted CQL_FILTER bypasses cache by default to prevent cache-key DoS.
    let mut bad = good.clone();
    bad.insert("CQL_FILTER".to_owned(), "pop > 1000".to_owned());
    assert!(matches!(
        filters.evaluate(&bad).unwrap(),
        ParameterEvalResult::BypassCache { .. }
    ));

    // Reject policy returns InvalidParameter error instead of bypass.
    let strict = filters.with_unmatched_policy(UnmatchedParamPolicy::Reject);
    assert!(matches!(
        strict.evaluate(&bad),
        Err(GsError::InvalidParameter { .. })
    ));
}

#[tokio::test]
async fn acl_cache_partitioning_bypass_and_deny() {
    let renderer = CountingMockRenderer::new(0);
    let cfg = TileCacheEngineConfig {
        acl_cache: AclCacheConfig {
            strategy: AclCacheStrategy::RolePartitioned,
            always_partition_by_role: false,
        },
        ..TileCacheEngineConfig::default()
    };
    let engine = DefaultTileCacheEngine::builder(renderer.clone())
        .config(cfg)
        .build();
    let layer_id = LayerId::new();

    // 1. Denied caller -> NotFound (Hide) or Unauthorized/Forbidden (Challenge).
    let anon_ctx = RequestContext::anonymous(RuntimeMode::ServerHeadless);
    let mut denied_req = TileLookupRequest::new(
        layer_id,
        "default",
        GRIDSET_WEB_MERCATOR_QUAD,
        TileCoord::new(2, 1, 1),
        RenderFormat::Png,
    );
    denied_req.acl_decision = Some(AclDecision::deny(CatalogMode::Hide, None));
    assert!(matches!(
        engine.fetch_tile_with_options(&anon_ctx, &denied_req).await,
        Err(GsError::NotFound { .. })
    ));

    denied_req.acl_decision = Some(AclDecision::deny(CatalogMode::Challenge, None));
    assert!(matches!(
        engine.fetch_tile_with_options(&anon_ctx, &denied_req).await,
        Err(GsError::Unauthorized { .. })
    ));

    // 2. Role-partitioned row-filtered layer: Role A and Role B get isolated cache entries!
    let row_filter = Expr::Binary {
        op: BinaryOp::Eq,
        left: Box::new(Expr::Property("region".into())),
        right: Box::new(Expr::Literal(Literal::String("north".into()))),
    };
    let decision_filtered = AclDecision {
        allowed: true,
        catalog_mode: CatalogMode::Challenge,
        matched_rule_id: Some(gs_kernel::RuleId::new()),
        row_filter: Some(row_filter),
        allowed_attributes: None,
        allowed_area: None,
        allowed_area_crs: None,
    };

    let ctx_a = RequestContext::new(
        RuntimeMode::ServerHeadless,
        principal_with_roles("alice", &["ROLE_NORTH"]),
    );
    let ctx_b = RequestContext::new(
        RuntimeMode::ServerHeadless,
        principal_with_roles("bob", &["ROLE_SOUTH"]),
    );

    let mut req = TileLookupRequest::new(
        layer_id,
        "default",
        GRIDSET_WEB_MERCATOR_QUAD,
        TileCoord::new(2, 1, 1),
        RenderFormat::Png,
    );
    req.acl_decision = Some(decision_filtered.clone());

    let resp_a1 = engine.fetch_tile_with_options(&ctx_a, &req).await.unwrap();
    assert_eq!(resp_a1.result.cache_tier, TileCacheTier::RenderedMiss);
    assert!(resp_a1.headers.cache_control.starts_with("private,"));
    assert!(!resp_a1.bypassed_cache);
    assert_eq!(renderer.call_count(), 1);

    // Same role hits L1!
    let resp_a2 = engine.fetch_tile_with_options(&ctx_a, &req).await.unwrap();
    assert_eq!(resp_a2.result.cache_tier, TileCacheTier::L1Memory);
    assert_eq!(renderer.call_count(), 1);

    // Different role MUST NOT see Role A's cached tile -> separate render & distinct bytes/ETag!
    let resp_b = engine.fetch_tile_with_options(&ctx_b, &req).await.unwrap();
    assert_eq!(resp_b.result.cache_tier, TileCacheTier::RenderedMiss);
    assert_ne!(resp_b.result.etag, resp_a1.result.etag);
    assert_eq!(renderer.call_count(), 2);

    // 3. Bypass strategy on spatial-fenced layer -> never cached, Cache-Control: no-store!
    let renderer_bypass = CountingMockRenderer::new(0);
    let bypass_engine = DefaultTileCacheEngine::builder(renderer_bypass.clone())
        .config(TileCacheEngineConfig {
            acl_cache: AclCacheConfig {
                strategy: AclCacheStrategy::BypassOnFiltered,
                always_partition_by_role: false,
            },
            ..TileCacheEngineConfig::default()
        })
        .build();
    let fence = Geometry::Polygon(polygon![
        (x: 115.0, y: 39.0),
        (x: 117.0, y: 39.0),
        (x: 117.0, y: 41.0),
        (x: 115.0, y: 41.0),
        (x: 115.0, y: 39.0),
    ]);
    let mut fenced_req = req.clone();
    fenced_req.acl_decision = Some(AclDecision {
        allowed: true,
        catalog_mode: CatalogMode::Hide,
        matched_rule_id: None,
        row_filter: None,
        allowed_attributes: None,
        allowed_area: Some(fence),
        allowed_area_crs: Some(CrsRef::epsg(4326)),
    });

    let b1 = bypass_engine
        .fetch_tile_with_options(&ctx_a, &fenced_req)
        .await
        .unwrap();
    let b2 = bypass_engine
        .fetch_tile_with_options(&ctx_a, &fenced_req)
        .await
        .unwrap();
    assert!(b1.bypassed_cache && b2.bypassed_cache);
    assert_eq!(b1.headers.cache_control, "no-store");
    assert_eq!(b1.headers.x_cache, "BYPASS");
    assert_eq!(renderer_bypass.call_count(), 2);
}

// ============================================================================
// 4. L2 Storage (Local FS XYZ/GWC, Cloud URI, SQLite MBTiles), Empty Dedup & Quota
// ============================================================================

#[tokio::test]
async fn local_fs_xyz_and_gwc_layouts_and_cloud_uri_parsing() {
    for layout in [TilePathLayout::Xyz, TilePathLayout::Gwc] {
        let dir = TempDir::new().unwrap();
        let l2 = L2StoreConfig::LocalFs {
            root_dir: dir.path().to_path_buf(),
            layout,
            prefix: "cache".to_owned(),
            dedup_empty_tiles: true,
        }
        .build()
        .await
        .unwrap();

        let renderer = CountingMockRenderer::new(0);
        let engine = DefaultTileCacheEngine::builder(renderer.clone())
            .l2_store(l2.clone())
            .build();
        let lid = LayerId::new();
        let ctx = RequestContext::anonymous(RuntimeMode::DesktopLocal);
        let key = TileCacheKey::new(
            lid,
            "roads",
            GRIDSET_WEB_MERCATOR_QUAD,
            TileCoord::new(5, 10, 12),
            RenderFormat::Png,
            "default",
        );

        let first = engine.get_or_render_tile(&ctx, &key).await.unwrap();
        assert_eq!(first.cache_tier, TileCacheTier::RenderedMiss);
        engine.clear_l1().await;

        let second = engine.get_or_render_tile(&ctx, &key).await.unwrap();
        assert_eq!(second.cache_tier, TileCacheTier::L2Storage);
        assert_eq!(second.etag, first.etag);
        assert_eq!(renderer.call_count(), 1);
        assert!(l2.total_bytes().await.unwrap() > 0);
    }

    // Cloud URI recognition (S3 / MinIO / Azure / GCS / File / Memory).
    let s3 = parse_blob_store_uri("s3://geo-tiles-prod/v1/cache").unwrap();
    assert_eq!(s3.provider, BlobStoreProvider::S3Compatible);
    assert_eq!(s3.bucket_or_container.as_deref(), Some("geo-tiles-prod"));
    assert_eq!(s3.prefix, "v1/cache");

    let az = parse_blob_store_uri("az://tiles-container/prefix").unwrap();
    assert_eq!(az.provider, BlobStoreProvider::AzureBlob);

    let gcs = parse_blob_store_uri("gs://my-gcs-bucket/tiles").unwrap();
    assert_eq!(gcs.provider, BlobStoreProvider::GoogleCloudStorage);

    assert!(parse_blob_store_uri("ftp://unsupported/bucket").is_err());
}

#[tokio::test]
async fn mbtiles_l2_backend_and_empty_tile_deduplication() {
    let mbtiles = Arc::new(
        MbtilesTileBackend::open_in_memory("test-cache")
            .await
            .unwrap(),
    );
    let renderer = CountingMockRenderer::blank();
    let engine = DefaultTileCacheEngine::builder(renderer.clone())
        .l2_store(mbtiles.clone())
        .build();
    let layer_id = LayerId::new();
    engine.set_layer_config(
        layer_id,
        TileLayerConfig {
            meta_tile_width: 3,
            meta_tile_height: 3,
            ..TileLayerConfig::default()
        },
    );
    let ctx = RequestContext::anonymous(RuntimeMode::DesktopLocal);

    // Render 2 metatiles (= 18 empty transparent PNG tiles).
    let k1 = TileCacheKey::new(
        layer_id,
        "default",
        GRIDSET_WEB_MERCATOR_QUAD,
        TileCoord::new(4, 0, 0),
        RenderFormat::Png,
        "default",
    );
    let k2 = k1.with_coord(TileCoord::new(4, 3, 0));

    let t1 = engine.get_or_render_tile(&ctx, &k1).await.unwrap();
    let t2 = engine.get_or_render_tile(&ctx, &k2).await.unwrap();
    assert_eq!(t1.etag, t2.etag);

    // MBTiles content-addressed `images` table stores ONLY 1 unique empty PNG payload!
    assert_eq!(mbtiles.distinct_image_count().await.unwrap(), 1);
    assert_eq!(mbtiles.mbtiles_view_count().await.unwrap(), 18);
    assert_eq!(engine.stats().empty_tiles_deduped, 18);

    // Clearing L1 and fetching back from MBTiles L2 still returns valid PNG bytes!
    engine.clear_l1().await;
    let from_l2 = engine.get_or_render_tile(&ctx, &k2).await.unwrap();
    assert_eq!(from_l2.cache_tier, TileCacheTier::L2Storage);
    assert_eq!(from_l2.bytes, t2.bytes);

    // Also verify ObjectStore empty-tile deduplication round-trip.
    let obj_backend = Arc::new(ObjectStoreTileBackend::in_memory(TilePathLayout::Xyz));
    let obj_engine = DefaultTileCacheEngine::builder(CountingMockRenderer::blank())
        .l2_store(obj_backend)
        .build();
    let ot1 = obj_engine.get_or_render_tile(&ctx, &k1).await.unwrap();
    obj_engine.clear_l1().await;
    let ot2 = obj_engine.get_or_render_tile(&ctx, &k1).await.unwrap();
    assert_eq!(ot2.cache_tier, TileCacheTier::L2Storage);
    assert_eq!(ot2.bytes, ot1.bytes);
}

#[tokio::test]
async fn disk_quota_lru_eviction_removes_cold_tiles() {
    let renderer = CountingMockRenderer::new(0);
    let cfg = TileCacheEngineConfig {
        disk_quota: DiskQuotaConfig {
            // Very small quota: MVT tiles are ~20 bytes each; max 60 bytes triggers LRU eviction.
            max_bytes: Some(60),
            high_watermark: 0.9,
            low_watermark: 0.5,
            policy: EvictionPolicy::Lru,
        },
        ..TileCacheEngineConfig::default()
    };
    let engine = DefaultTileCacheEngine::builder(renderer.clone())
        .config(cfg)
        .build();
    let lid = LayerId::new();
    let ctx = RequestContext::anonymous(RuntimeMode::ServerHeadless);

    let keys: Vec<TileCacheKey> = (0..5)
        .map(|x| {
            TileCacheKey::new(
                lid,
                "default",
                GRIDSET_WEB_MERCATOR_QUAD,
                TileCoord::new(4, x, 0),
                RenderFormat::Mvt,
                "default",
            )
        })
        .collect();

    // Insert k0, k1, k2; touch k0 to make it hot; then insert k3, k4 to force eviction.
    let _ = engine.get_or_render_tile(&ctx, &keys[0]).await.unwrap();
    let _ = engine.get_or_render_tile(&ctx, &keys[1]).await.unwrap();
    let _ = engine.get_or_render_tile(&ctx, &keys[0]).await.unwrap(); // k0 accessed recently
    let _ = engine.get_or_render_tile(&ctx, &keys[2]).await.unwrap();
    let _ = engine.get_or_render_tile(&ctx, &keys[3]).await.unwrap();
    let _ = engine.get_or_render_tile(&ctx, &keys[4]).await.unwrap();

    let stats = engine.stats();
    assert!(stats.evictions > 0, "expected LRU disk quota evictions");
    assert!(engine.quota().total_bytes() <= 60);
}

// ============================================================================
// 5. HTTP Cache Headers & Conditional 304 (TILE-13)
// ============================================================================

#[test]
fn http_conditional_304_evaluation() {
    let ts = Utc::now() - Duration::seconds(60);
    let etag = compute_etag(b"tile-payload-v1");
    let headers = TileHttpHeaders::build(
        etag.clone(),
        ts,
        CacheControlPolicy::Public { max_age_secs: 3600 },
        TileCacheTier::L1Memory,
        false,
    );
    let map = headers.to_header_map();
    assert_eq!(map.get("cache-control").unwrap(), "public, max-age=3600");
    assert_eq!(map.get("x-tile-cache").unwrap(), "HIT-L1");

    // Exact ETag match -> 304.
    let mut req_headers = HeaderMap::new();
    req_headers.insert(IF_NONE_MATCH, HeaderValue::from_str(&etag).unwrap());
    let cond = ConditionalHeaders::from_header_map(&req_headers);
    assert_eq!(
        evaluate_conditional(&cond, &etag, ts),
        ConditionalOutcome::NotModified304
    );

    // Weak ETag match -> 304.
    let weak = ConditionalHeaders {
        if_none_match: Some(format!("\"other\", W/{etag}")),
        if_modified_since: None,
    };
    assert_eq!(
        evaluate_conditional(&weak, &etag, ts),
        ConditionalOutcome::NotModified304
    );

    // Mismatched If-None-Match takes precedence over newer If-Modified-Since -> 200.
    let mismatch = ConditionalHeaders {
        if_none_match: Some("\"different\"".to_owned()),
        if_modified_since: Some(Utc::now()),
    };
    assert_eq!(
        evaluate_conditional(&mismatch, &etag, ts),
        ConditionalOutcome::SendFull200
    );

    // If-Modified-Since without If-None-Match -> 304 when unmodified since client timestamp.
    let mut ims_map = HeaderMap::new();
    ims_map.insert(
        IF_MODIFIED_SINCE,
        HeaderValue::from_str(&format_http_date(Utc::now())).unwrap(),
    );
    let ims_cond = ConditionalHeaders::from_header_map(&ims_map);
    assert_eq!(
        evaluate_conditional(&ims_cond, &etag, ts),
        ConditionalOutcome::NotModified304
    );
}

// ============================================================================
// 6. WFS-T BBox Truncation, Style/Layer Events & Cluster Sync (TILE-11, TILE-19)
// ============================================================================

#[tokio::test]
async fn wfst_bbox_event_truncates_only_overlapping_tiles_and_style_events_invalidate() {
    let renderer = CountingMockRenderer::new(0);
    let bus = EventBus::default();
    let engine = DefaultTileCacheEngine::builder(renderer.clone())
        .events(bus.clone())
        .build();
    let _sub = engine.spawn_event_subscriber(&bus);

    let ws_id = WorkspaceId::new();
    let layer_id = LayerId::new();
    let style_id = StyleId::new();
    engine.bind_layer_style(layer_id, style_id);
    engine.set_layer_config(
        layer_id,
        TileLayerConfig {
            meta_tile_width: 1,
            meta_tile_height: 1,
            ..TileLayerConfig::default()
        },
    );

    let ctx = RequestContext::anonymous(RuntimeMode::ServerHeadless);
    // Two distant tiles at z=4 on WebMercatorQuad:
    // (4, 1, 1) spans lon [-157.5°, -135.0°], lat [+79.171°, +82.676°];
    // (4, 14, 14) spans lon [+135.0°, +157.5°], lat [-82.676°, -79.171°].
    let nw_key = TileCacheKey::new(
        layer_id,
        "default",
        GRIDSET_WEB_MERCATOR_QUAD,
        TileCoord::new(4, 1, 1),
        RenderFormat::Png,
        "default",
    );
    let se_key = nw_key.with_coord(TileCoord::new(4, 14, 14));

    let _ = engine.get_or_render_tile(&ctx, &nw_key).await.unwrap();
    let _ = engine.get_or_render_tile(&ctx, &se_key).await.unwrap();
    assert_eq!(renderer.call_count(), 2);

    // Emit WFS-T FeaturesMutated in EPSG:4326 overlapping ONLY tile (4, 1, 1) in far NW!
    let nw_wgs84_bbox = BBox2D::new(-150.0, 80.0, -145.0, 82.0).unwrap();
    bus.publish(EventEnvelope::new(
        1,
        "wfs-t",
        CatalogEvent::FeaturesMutated {
            workspace_id: ws_id,
            layer_id,
            affected_bbox: Some(nw_wgs84_bbox),
            crs_code: Some("EPSG:4326".to_owned()),
        },
    ));
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;

    // Distant SE tile MUST remain warm in L1 (0 renders)!
    let se_after = engine.get_or_render_tile(&ctx, &se_key).await.unwrap();
    assert_eq!(se_after.cache_tier, TileCacheTier::L1Memory);
    assert_eq!(renderer.call_count(), 2);

    // Affected NW tile MUST be truncated from BOTH L1 and L2 -> triggers fresh render!
    let nw_after = engine.get_or_render_tile(&ctx, &nw_key).await.unwrap();
    assert_eq!(nw_after.cache_tier, TileCacheTier::RenderedMiss);
    assert_eq!(renderer.call_count(), 3);

    // Peer cluster TileCacheInvalidated clears L1 only while sharing L2!
    engine
        .handle_catalog_event(&CatalogEvent::TileCacheInvalidated {
            layer_id,
            affected_bbox: None,
        })
        .await
        .unwrap();
    let se_from_l2 = engine.get_or_render_tile(&ctx, &se_key).await.unwrap();
    assert_eq!(se_from_l2.cache_tier, TileCacheTier::L2Storage);
    assert_eq!(renderer.call_count(), 3);

    // StyleChanged invalidates all layers referencing style_id (both L1 and L2)!
    engine
        .handle_catalog_event(&CatalogEvent::StyleChanged {
            op: ChangeOp::Modified,
            workspace_id: Some(ws_id),
            style_id,
        })
        .await
        .unwrap();
    let se_rerendered = engine.get_or_render_tile(&ctx, &se_key).await.unwrap();
    assert_eq!(se_rerendered.cache_tier, TileCacheTier::RenderedMiss);
    assert_eq!(renderer.call_count(), 4);
}

// ============================================================================
// 7. Resumable Background Seed & Truncate Lifecycle (TILE-09, TILE-10)
// ============================================================================

#[tokio::test]
async fn seed_truncate_and_cancel_resume_lifecycle() {
    let renderer = CountingMockRenderer::new(0);
    let engine = DefaultTileCacheEngine::builder(renderer.clone()).build();
    let lid = LayerId::new();
    engine.set_layer_config(
        lid,
        TileLayerConfig {
            meta_tile_width: 2,
            meta_tile_height: 2,
            ..TileLayerConfig::default()
        },
    );
    let ctx = RequestContext::system(RuntimeMode::ServerHeadless);

    // 1. Seed z=0..=2 (z0: 1 metatile, z1: 1 metatile, z2: 4 metatiles = 6 metatiles = 21 tiles).
    let seed_req = TileJobRequest {
        layer_id: lid,
        gridset_name: GRIDSET_WEB_MERCATOR_QUAD.to_owned(),
        style_name: Some("default".to_owned()),
        format: RenderFormat::Png,
        min_zoom: 0,
        max_zoom: 2,
        bbox: None,
        concurrency: 2,
    };
    let seed_task = engine.start_seed(&ctx, seed_req.clone()).await.unwrap();
    let seed_info = wait_for_task_terminal(&engine, seed_task).await;
    assert_eq!(seed_info.status, TaskStatus::Succeeded);
    assert!((seed_info.progress - 1.0).abs() < 1e-6);
    assert_eq!(renderer.call_count(), 6);

    // Verify seeded tile at z=2 hits L1 immediately.
    let z2_key = TileCacheKey::new(
        lid,
        "default",
        GRIDSET_WEB_MERCATOR_QUAD,
        TileCoord::new(2, 3, 2),
        RenderFormat::Png,
        "default",
    );
    let z0_key = z2_key.with_coord(TileCoord::new(0, 0, 0));
    assert_eq!(
        engine
            .get_or_render_tile(&ctx, &z2_key)
            .await
            .unwrap()
            .cache_tier,
        TileCacheTier::L1Memory
    );

    // 2. Truncate z=1..=2 while leaving z=0 untouched.
    let trunc_req = TileJobRequest {
        min_zoom: 1,
        max_zoom: 2,
        ..seed_req
    };
    let trunc_task = engine.start_truncate(&ctx, trunc_req).await.unwrap();
    let trunc_info = wait_for_task_terminal(&engine, trunc_task).await;
    assert_eq!(trunc_info.status, TaskStatus::Succeeded);

    // z0 still cached; z2 was truncated and re-renders.
    assert_eq!(
        engine
            .get_or_render_tile(&ctx, &z0_key)
            .await
            .unwrap()
            .cache_tier,
        TileCacheTier::L1Memory
    );
    assert_eq!(
        engine
            .get_or_render_tile(&ctx, &z2_key)
            .await
            .unwrap()
            .cache_tier,
        TileCacheTier::RenderedMiss
    );

    // 3. Cancel a slow seed job mid-flight and resume cleanly from saved checkpoint!
    let slow_renderer = CountingMockRenderer::new(25);
    let slow_engine = DefaultTileCacheEngine::builder(slow_renderer.clone()).build();
    let lid2 = LayerId::new();
    slow_engine.set_layer_config(
        lid2,
        TileLayerConfig {
            meta_tile_width: 1,
            meta_tile_height: 1,
            ..TileLayerConfig::default()
        },
    );

    let big_seed = TileJobRequest {
        layer_id: lid2,
        gridset_name: GRIDSET_WEB_MERCATOR_QUAD.to_owned(),
        style_name: Some("default".to_owned()),
        format: RenderFormat::Mvt,
        min_zoom: 2,
        max_zoom: 3, // 16 + 64 = 80 tiles
        bbox: None,
        concurrency: 1,
    };
    let cancel_task_id = slow_engine.start_seed(&ctx, big_seed).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(90)).await;
    slow_engine.tasks().cancel(cancel_task_id).unwrap();

    let cancelled_info = wait_for_task_terminal(&slow_engine, cancel_task_id).await;
    assert_eq!(cancelled_info.status, TaskStatus::Cancelled);

    let cp = slow_engine
        .checkpoints()
        .load(cancel_task_id)
        .await
        .unwrap()
        .expect("checkpoint should be saved on cancellation");
    assert!(!cp.completed);
    let renders_before_resume = slow_renderer.call_count();
    assert!(renders_before_resume < 80);

    // Resume from checkpoint -> completes the job!
    let resumed_id = slow_engine.resume_seed(&ctx, cancel_task_id).await.unwrap();
    let resumed_info = wait_for_task_terminal(&slow_engine, resumed_id).await;
    assert_eq!(resumed_info.status, TaskStatus::Succeeded);
    let summary: TileJobSummary = serde_json::from_value(resumed_info.result.unwrap()).unwrap();
    assert!(summary.resumed_from_checkpoint);

    // Final tile at z=3 (7, 7) is now warm in L1.
    let last_tile = TileCacheKey::new(
        lid2,
        "default",
        GRIDSET_WEB_MERCATOR_QUAD,
        TileCoord::new(3, 7, 7),
        RenderFormat::Mvt,
        "default",
    );
    assert_eq!(
        slow_engine
            .get_or_render_tile(&ctx, &last_tile)
            .await
            .unwrap()
            .cache_tier,
        TileCacheTier::L1Memory
    );
}

// ============================================================================
// 8. WMS `tiled=true` Interceptor & Pre-Tiled Passthrough (TILE-15, TILE-17)
// ============================================================================

#[tokio::test]
async fn wms_tiled_alignment_interceptor_and_pre_tiled_passthrough() {
    let renderer = CountingMockRenderer::new(0);
    let engine = DefaultTileCacheEngine::builder(renderer.clone()).build();
    let interceptor = WmsCacheInterceptor::new(engine.clone());

    let layer_id = LayerId::new();
    let ctx = RequestContext::anonymous(RuntimeMode::ServerHeadless);
    let gs = engine.gridsets().get(GRIDSET_WEB_MERCATOR_QUAD).unwrap();
    let target_coord = TileCoord::new(5, 11, 14);
    let exact_bbox = gs.tile_bbox(target_coord).unwrap();

    // Aligned WMS tiled=true request hits cache!
    let aligned_probe = WmsTileProbe {
        layer_id,
        style_name: "default".to_owned(),
        crs: CrsRef::epsg(3857),
        bbox: exact_bbox,
        width: 256,
        height: 256,
        format: RenderFormat::Png,
        tiled: true,
        tiles_origin: Some((-WEB_MERCATOR_HALF_EXTENT_M, WEB_MERCATOR_HALF_EXTENT_M)),
        params: BTreeMap::new(),
    };
    let detection = interceptor
        .detect_alignment(&ctx, &aligned_probe, None)
        .unwrap();
    assert!(matches!(
        detection,
        WmsAlignmentResult::Aligned { coord, .. } if coord == target_coord
    ));

    let resp1 = interceptor
        .try_serve_wms(&ctx, &aligned_probe, None, ConditionalHeaders::default())
        .await
        .unwrap()
        .expect("aligned tiled=true WMS request should be intercepted");
    assert_eq!(resp1.result.cache_tier, TileCacheTier::RenderedMiss);
    assert_eq!(renderer.call_count(), 1);

    let resp2 = interceptor
        .try_serve_wms(&ctx, &aligned_probe, None, ConditionalHeaders::default())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resp2.result.cache_tier, TileCacheTier::L1Memory);
    assert_eq!(renderer.call_count(), 1);

    // tiled=false -> NotAligned, falls back cleanly.
    let mut untiled = aligned_probe.clone();
    untiled.tiled = false;
    assert_eq!(
        interceptor.detect_alignment(&ctx, &untiled, None).unwrap(),
        WmsAlignmentResult::NotAligned {
            reason: AlignmentMissReason::TiledFlagFalse
        }
    );
    assert!(interceptor
        .try_serve_wms(&ctx, &untiled, None, ConditionalHeaders::default())
        .await
        .unwrap()
        .is_none());

    // Shifted BBOX (half a tile off) -> GridOriginMisaligned.
    let shift = exact_bbox.width() * 0.5;
    let mut shifted = aligned_probe.clone();
    shifted.bbox = BBox2D::new(
        exact_bbox.min_x + shift,
        exact_bbox.min_y,
        exact_bbox.max_x + shift,
        exact_bbox.max_y,
    )
    .unwrap();
    assert_eq!(
        interceptor.detect_alignment(&ctx, &shifted, None).unwrap(),
        WmsAlignmentResult::NotAligned {
            reason: AlignmentMissReason::GridOriginMisaligned
        }
    );

    // Pre-tiled PMTiles/MBTiles passthrough layer (`TILE-17`): ZERO renderer invocations!
    let pretiled_layer = LayerId::new();
    let mock_source = MockPreTiledSource::new();
    engine.register_pre_tiled_source(pretiled_layer, mock_source.clone());

    let pt_key = TileCacheKey::new(
        pretiled_layer,
        "default",
        GRIDSET_WEB_MERCATOR_QUAD,
        TileCoord::new(6, 52, 24),
        RenderFormat::Mvt,
        "default",
    );
    let renders_before = renderer.call_count();
    let pt_res = engine.get_or_render_tile(&ctx, &pt_key).await.unwrap();
    assert_eq!(pt_res.cache_tier, TileCacheTier::PreTiledSource);
    assert_eq!(pt_res.bytes, Bytes::from_static(b"PMTILES_RAW_6_52_24"));
    assert_eq!(pt_res.content_type, "application/vnd.mapbox-vector-tile");
    assert_eq!(renderer.call_count(), renders_before);
    assert_eq!(mock_source.hits.load(Ordering::SeqCst), 1);

    // Also via WMS tiled=true interceptor!
    let pt_bbox = gs.tile_bbox(TileCoord::new(6, 52, 24)).unwrap();
    let pt_probe = WmsTileProbe {
        layer_id: pretiled_layer,
        style_name: "default".to_owned(),
        crs: CrsRef::epsg(3857),
        bbox: pt_bbox,
        width: 256,
        height: 256,
        format: RenderFormat::Mvt,
        tiled: true,
        tiles_origin: None,
        params: BTreeMap::new(),
    };
    let pt_wms = interceptor
        .try_serve_wms(&ctx, &pt_probe, None, ConditionalHeaders::default())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pt_wms.result.cache_tier, TileCacheTier::PreTiledSource);
    assert_eq!(pt_wms.headers.x_cache, "PASSTHROUGH");
    assert_eq!(renderer.call_count(), renders_before);
    assert_eq!(mock_source.hits.load(Ordering::SeqCst), 2);
}

// ============================================================================
// 9. ObjectStore Checkpoint Store, MapRenderer Delegate & Property Tests
// ============================================================================

#[tokio::test]
async fn object_store_checkpoint_store_roundtrip() {
    let mem = Arc::new(InMemory::new());
    let store = ObjectStoreCheckpointStore::new(mem, "tilecache");
    let task_id = gs_kernel::TaskId::new();
    let cp = TileJobCheckpoint {
        task_id,
        kind: TileJobKind::Seed,
        request: TileJobRequest {
            layer_id: LayerId::new(),
            gridset_name: GRIDSET_CGCS2000.to_owned(),
            style_name: Some("default".to_owned()),
            format: RenderFormat::Png,
            min_zoom: 1,
            max_zoom: 4,
            bbox: Some(BBox2D::new(110.0, 30.0, 120.0, 40.0).unwrap()),
            concurrency: 4,
        },
        params_hash: "default".to_owned(),
        current_zoom: 2,
        next_item_index: 5,
        completed_units: 7,
        total_units: 20,
        tiles_processed: 63,
        failed_units: 0,
        completed: false,
        updated_at: Utc::now(),
    };

    store.save(&cp).await.unwrap();
    let loaded = store.load(task_id).await.unwrap().unwrap();
    assert_eq!(loaded.task_id, task_id);
    assert_eq!(loaded.current_zoom, 2);
    assert_eq!(loaded.next_item_index, 5);
    assert_eq!(store.list().await.unwrap().len(), 1);

    store.delete(task_id).await.unwrap();
    assert!(store.load(task_id).await.unwrap().is_none());
}

#[derive(Debug)]
struct DummyCatalogRepo;

#[async_trait]
impl CatalogRepository for DummyCatalogRepo {
    async fn load_full_snapshot(&self) -> GsResult<CatalogSnapshot> {
        Ok(CatalogSnapshot::default())
    }
    async fn current_revision(&self) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_workspace(&self, _: &RequestContext, _: &WorkspaceInfo) -> GsResult<u64> {
        Ok(1)
    }
    async fn delete_workspace(&self, _: &RequestContext, _: WorkspaceId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_store(&self, _: &RequestContext, _: &StoreInfo) -> GsResult<u64> {
        Ok(1)
    }
    async fn delete_store(&self, _: &RequestContext, _: StoreId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_resource(&self, _: &RequestContext, _: &ResourceInfo) -> GsResult<u64> {
        Ok(1)
    }
    async fn delete_resource(&self, _: &RequestContext, _: ResourceId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_layer(&self, _: &RequestContext, _: &LayerInfo) -> GsResult<u64> {
        Ok(1)
    }
    async fn delete_layer(&self, _: &RequestContext, _: LayerId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_layer_group(&self, _: &RequestContext, _: &LayerGroupInfo) -> GsResult<u64> {
        Ok(1)
    }
    async fn delete_layer_group(&self, _: &RequestContext, _: LayerGroupId) -> GsResult<u64> {
        Ok(1)
    }
    async fn upsert_style(&self, _: &RequestContext, _: &StyleInfo) -> GsResult<u64> {
        Ok(1)
    }
    async fn delete_style(&self, _: &RequestContext, _: StyleId) -> GsResult<u64> {
        Ok(1)
    }
}

#[derive(Debug)]
struct StubMapRenderer {
    map_calls: AtomicUsize,
    mvt_calls: AtomicUsize,
}

#[async_trait]
impl MapRenderer for StubMapRenderer {
    async fn render_map(
        &self,
        _: &RequestContext,
        req: &RenderRequest,
    ) -> GsResult<RenderedOutput> {
        self.map_calls.fetch_add(1, Ordering::SeqCst);
        let rgba = vec![200u8; (req.width * req.height * 4) as usize];
        let png = encode_rgba_png(req.width, req.height, &rgba)?;
        Ok(RenderedOutput {
            content_type: "image/png".to_owned(),
            bytes: png,
            width: req.width,
            height: req.height,
            is_empty: false,
            query_ms: 0,
            render_ms: 1,
            encode_ms: 1,
        })
    }

    async fn render_mvt(
        &self,
        _: &RequestContext,
        _: &[RenderLayerSpec],
        coord: TileCoord,
        _: BBox2D,
        _: &CrsRef,
    ) -> GsResult<Bytes> {
        self.mvt_calls.fetch_add(1, Ordering::SeqCst);
        Ok(Bytes::from(format!(
            "mvt-{}-{}-{}",
            coord.z, coord.x, coord.y
        )))
    }

    async fn get_feature_info(
        &self,
        _: &RequestContext,
        _: &FeatureInfoRequest,
    ) -> GsResult<Vec<FeatureInfoHit>> {
        Ok(Vec::new())
    }

    async fn render_legend(
        &self,
        _: &RequestContext,
        _: &LegendRequest,
    ) -> GsResult<RenderedOutput> {
        Err(GsError::UnsupportedOperation {
            operation: "render_legend".to_owned(),
            message: "stub".to_owned(),
        })
    }
}

#[tokio::test]
async fn map_renderer_tile_delegate_serves_raster_and_mvt_with_catalog() {
    let ws_id = WorkspaceId::new();
    let res_id = ResourceId::new();
    let layer_id = LayerId::new();
    let style_id = StyleId::new();

    let mut style = StyleInfo::new(Some(ws_id), "roads", StyleFormat::MaplibreJson, "{}");
    style.id = style_id;
    style.compiled_ir = Some(StyleIR {
        name: "roads".to_owned(),
        title: None,
        abstract_text: None,
        feature_type_styles: Vec::new(),
        metadata: BTreeMap::new(),
    });
    let mut layer = LayerInfo::new(ws_id, res_id, "highways");
    layer.id = layer_id;
    layer.default_style_id = Some(style_id);

    let mut snap = CatalogSnapshot::default();
    snap.styles_by_id.insert(style_id, Arc::new(style));
    snap.layers_by_id.insert(layer_id, Arc::new(layer));

    let catalog = CatalogEngine::new(snap, Arc::new(DummyCatalogRepo), EventBus::default());
    let stub = Arc::new(StubMapRenderer {
        map_calls: AtomicUsize::new(0),
        mvt_calls: AtomicUsize::new(0),
    });
    let delegate = Arc::new(MapRendererTileDelegate::new(stub.clone(), catalog.clone()));
    let engine = DefaultTileCacheEngine::builder(delegate)
        .catalog(catalog)
        .build();

    let ctx = RequestContext::anonymous(RuntimeMode::ServerHeadless);
    let png_key = TileCacheKey::new(
        layer_id,
        "roads",
        GRIDSET_WEB_MERCATOR_QUAD,
        TileCoord::new(2, 1, 1),
        RenderFormat::Png,
        "default",
    );
    let png_res = engine.get_or_render_tile(&ctx, &png_key).await.unwrap();
    assert!(png_res.bytes.starts_with(b"\x89PNG"));
    assert_eq!(stub.map_calls.load(Ordering::SeqCst), 1);

    let mvt_key = TileCacheKey::new(
        layer_id,
        "roads",
        GRIDSET_WEB_MERCATOR_QUAD,
        TileCoord::new(2, 1, 1),
        RenderFormat::Mvt,
        "default",
    );
    let mvt_res = engine.get_or_render_tile(&ctx, &mvt_key).await.unwrap();
    assert_eq!(mvt_res.bytes, Bytes::from_static(b"mvt-2-1-1"));
    assert_eq!(stub.mvt_calls.load(Ordering::SeqCst), 1);
}

proptest! {
    #[test]
    fn proptest_gridset_tile_bbox_roundtrip_and_metatile_containment(
        z in 0u8..12u8,
        x_frac in 0.0f64..1.0f64,
        y_frac in 0.0f64..1.0f64,
    ) {
        let gs = GridSet::web_mercator_quad();
        let m = gs.matrix_by_zoom(z).unwrap();
        let x = ((x_frac * f64::from(m.matrix_width)).floor() as u32).min(m.matrix_width - 1);
        let y = ((y_frac * f64::from(m.matrix_height)).floor() as u32).min(m.matrix_height - 1);
        let coord = TileCoord::new(z, x, y);

        let bbox = gs.tile_bbox(coord).unwrap();
        let range = gs.bbox_to_tile_range(z, bbox).unwrap().unwrap();
        prop_assert_eq!(range.min_x, x);
        prop_assert_eq!(range.max_x, x);
        prop_assert_eq!(range.min_y, y);
        prop_assert_eq!(range.max_y, y);

        let meta = gs.metatile_spec(coord, 3, 3, 8).unwrap();
        prop_assert!(meta.sub_tiles.iter().any(|s| s.coord == coord));
        prop_assert!(meta.tiles_x >= 1 && meta.tiles_x <= 3);
        prop_assert!(meta.tiles_y >= 1 && meta.tiles_y <= 3);
    }
}
