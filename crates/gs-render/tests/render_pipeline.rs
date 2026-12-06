//! End-to-end integration tests for `gs-render`:
//! vector rendering, multilingual & curved labeling, DirectRasterPipeline, rendering transforms,
//! legends & WMS decorations, all image/MVT/SVG/PDF/UTFGrid/vector encoders, style-aware
//! GetFeatureInfo, cancellation checkpoints (B7), and pixel snapshot assertions.

use flatgeobuf::FallibleStreamingIterator;
use geo_types::{Geometry, LineString, Point, Polygon};
use gs_cql2::{BinaryOp, Expr, Literal};
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsError, LayerId, RequestContext, RuntimeMode};
use gs_render::encode::{
    compress_gzip, decode_mvt, encode_csv, encode_flatgeobuf, encode_geojson, encode_geotiff,
    encode_gif, encode_gml, encode_jpeg, encode_jpeg_png_adaptive, encode_mvt_layers,
    encode_pdf_from_pixmap, encode_png8_palette, encode_png_rgba, encode_shapefile_zip,
    encode_svg_vector_layers, encode_utfgrid, encode_webp_lossless, GmlVersion, MvtGeomType,
    MvtLayerInput, MvtOptions, SvgLayerInput, UtfGridOptions,
};
use gs_render::label::{place_and_render_labels, LabelCandidate, LabelPlacement, ShieldStyle};
use gs_render::legend::{
    apply_decorations, build_legend_json, composite_group_legends, render_legend_pixmap,
    DecorationAnchor, LegendOptions, MapDecoration,
};
use gs_render::raster::{
    ColorMapMode, ContrastStretch, DirectRasterPipeline, HillshadeConfig, RasterRenderConfig,
};
use gs_render::transform::{
    cluster_points, grid_thinning, heatmap_kde, raster_contours, raster_to_polygons,
    wind_barbs_from_points, wind_barbs_from_raster,
};
use gs_render::{
    create_canvas, render_legend_json_bytes, DefaultMapRenderer, FeatureInfoRequest, FontRegistry,
    IconCache, LegendRequest, MapRenderer, MemoryRenderDataProvider, MetatileSpec, RenderFormat,
    RenderLayerSpec, RenderLimits, RenderRequest, ViewportTransform, OGC_STANDARD_DPI,
};
use gs_store_api::{
    DimensionSlice, Feature, PropertyValue, RasterSampleData, RasterTileBuffer, ResamplingMethod,
    TileCoord,
};
use gs_style::{FeatureTypeStyleIr, RgbaColor, ScaleRange, StyleIR, StyleRule, Symbolizer};
use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

fn rgba(r: f32, g: f32, b: f32, a: f32) -> RgbaColor {
    RgbaColor { r, g, b, a }
}

fn sample_polygon_style() -> StyleIR {
    StyleIR {
        name: "parcels".to_owned(),
        title: Some("Land Parcels".to_owned()),
        abstract_text: None,
        feature_type_styles: vec![FeatureTypeStyleIr {
            name: Some("base".to_owned()),
            render_transform: None,
            rules: vec![StyleRule {
                name: "red_poly".to_owned(),
                title: Some("Red Parcel".to_owned()),
                filter: None,
                else_filter: false,
                scale_range: ScaleRange::default(),
                symbolizers: vec![Symbolizer::Polygon {
                    fill_color: Some(rgba(0.9, 0.1, 0.1, 1.0)),
                    fill_opacity: 1.0,
                    stroke_color: Some(rgba(0.0, 0.0, 0.0, 1.0)),
                    stroke_width: 2.0,
                    dash_array: Vec::new(),
                }],
            }],
        }],
        metadata: BTreeMap::new(),
    }
}

fn sample_line_style() -> StyleIR {
    StyleIR {
        name: "roads".to_owned(),
        title: Some("Roads".to_owned()),
        abstract_text: None,
        feature_type_styles: vec![FeatureTypeStyleIr {
            name: Some("casing_and_core".to_owned()),
            render_transform: None,
            rules: vec![StyleRule {
                name: "highway".to_owned(),
                title: Some("Highway".to_owned()),
                filter: None,
                else_filter: false,
                scale_range: ScaleRange::default(),
                symbolizers: vec![
                    Symbolizer::Line {
                        stroke_color: rgba(0.1, 0.1, 0.1, 1.0),
                        stroke_width: 8.0,
                        stroke_opacity: 1.0,
                        dash_array: Vec::new(),
                        line_cap: "round".to_owned(),
                        line_join: "round".to_owned(),
                        offset: 0.0,
                    },
                    Symbolizer::Line {
                        stroke_color: rgba(1.0, 0.8, 0.0, 1.0),
                        stroke_width: 4.0,
                        stroke_opacity: 1.0,
                        dash_array: vec![8.0, 4.0],
                        line_cap: "butt".to_owned(),
                        line_join: "miter".to_owned(),
                        offset: 2.0,
                    },
                ],
            }],
        }],
        metadata: BTreeMap::new(),
    }
}

fn sample_point_and_svg_style() -> StyleIR {
    StyleIR {
        name: "pois".to_owned(),
        title: Some("Points of Interest".to_owned()),
        abstract_text: None,
        feature_type_styles: vec![FeatureTypeStyleIr {
            name: Some("marks".to_owned()),
            render_transform: None,
            rules: vec![
                StyleRule {
                    name: "svg_hospital".to_owned(),
                    title: Some("Hospital".to_owned()),
                    filter: Some(Expr::Binary {
                        op: BinaryOp::Eq,
                        left: Box::new(Expr::Property("kind".to_owned())),
                        right: Box::new(Expr::Literal(Literal::String("hospital".to_owned()))),
                    }),
                    else_filter: false,
                    scale_range: ScaleRange::default(),
                    symbolizers: vec![Symbolizer::Point {
                        mark_shape: "circle".to_owned(),
                        size: 24.0,
                        fill_color: None,
                        stroke_color: None,
                        stroke_width: 0.0,
                        rotation_deg: 0.0,
                        icon_href: Some("hospital_test.svg".to_owned()),
                    }],
                },
                StyleRule {
                    name: "star_else".to_owned(),
                    title: Some("Landmark".to_owned()),
                    filter: None,
                    else_filter: true,
                    scale_range: ScaleRange::default(),
                    symbolizers: vec![Symbolizer::Point {
                        mark_shape: "star".to_owned(),
                        size: 20.0,
                        fill_color: Some(rgba(0.1, 0.2, 0.95, 1.0)),
                        stroke_color: Some(rgba(1.0, 1.0, 1.0, 1.0)),
                        stroke_width: 1.5,
                        rotation_deg: 15.0,
                        icon_href: None,
                    }],
                },
            ],
        }],
        metadata: BTreeMap::new(),
    }
}

fn decode_png_pixels(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder.read_info().expect("valid PNG header");
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).expect("valid PNG frame");
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

#[tokio::test]
async fn vector_pipeline_polygon_line_point_svg_and_metatile_pixel_snapshot() {
    let provider = Arc::new(MemoryRenderDataProvider::new());
    let poly_layer = LayerId::new();
    let line_layer = LayerId::new();
    let poi_layer = LayerId::new();

    // Polygon covering left half [10..40, 10..90] with an interior hole [20..30, 40..60]
    let ext = LineString::from(vec![
        (10.0, 10.0),
        (40.0, 10.0),
        (40.0, 90.0),
        (10.0, 90.0),
        (10.0, 10.0),
    ]);
    let hole = LineString::from(vec![
        (20.0, 40.0),
        (30.0, 40.0),
        (30.0, 60.0),
        (20.0, 60.0),
        (20.0, 40.0),
    ]);
    provider.insert_vector(
        poly_layer,
        "parcels",
        vec![
            Feature::new("p1", Some(Geometry::Polygon(Polygon::new(ext, vec![hole]))))
                .with_property("name", "Zone A"),
        ],
    );

    // Horizontal highway across y = 50 from x = 50 to x = 95
    provider.insert_vector(
        line_layer,
        "roads",
        vec![Feature::new(
            "r1",
            Some(Geometry::LineString(LineString::from(vec![
                (50.0, 50.0),
                (95.0, 50.0),
            ]))),
        )
        .with_property("name", "Main St")],
    );

    // Two POIs: one SVG icon at (75, 25), one blue star (elseFilter) at (75, 75)
    provider.insert_vector(
        poi_layer,
        "pois",
        vec![
            Feature::new("poi_h", Some(Geometry::Point(Point::new(75.0, 25.0))))
                .with_property("kind", "hospital"),
            Feature::new("poi_s", Some(Geometry::Point(Point::new(75.0, 75.0))))
                .with_property("kind", "park"),
        ],
    );

    let icons = Arc::new(IconCache::new(64));
    icons.register_svg(
        "hospital_test.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">
            <rect width="24" height="24" fill="#00cc44"/>
            <rect x="10" y="4" width="4" height="16" fill="#ffffff"/>
            <rect x="4" y="10" width="16" height="4" fill="#ffffff"/>
        </svg>"##,
    );

    let renderer = DefaultMapRenderer::new(provider).with_icons(Arc::clone(&icons));
    let ctx = RequestContext::anonymous(RuntimeMode::ServerHeadless);
    let bbox = BBox2D::new(0.0, 0.0, 100.0, 100.0).unwrap();

    let req = RenderRequest {
        layers: vec![
            RenderLayerSpec {
                layer_id: poly_layer,
                style: sample_polygon_style(),
                filter: None,
                dimensions: DimensionSlice::default(),
            },
            RenderLayerSpec {
                layer_id: line_layer,
                style: sample_line_style(),
                filter: None,
                dimensions: DimensionSlice::default(),
            },
            RenderLayerSpec {
                layer_id: poi_layer,
                style: sample_point_and_svg_style(),
                filter: None,
                dimensions: DimensionSlice::default(),
            },
        ],
        bbox,
        crs: CrsRef::epsg(3857),
        width: 200,
        height: 200,
        dpi: OGC_STANDARD_DPI,
        transparent: true,
        bg_color: [255, 255, 255, 255],
        antialias: true,
        format: RenderFormat::Png,
        buffer_px: 8,
        angle_deg: 0.0,
        format_options: BTreeMap::new(),
    };

    let out = renderer
        .render_map(&ctx, &req)
        .await
        .expect("render succeeds");
    assert_eq!(out.content_type, "image/png");
    assert!(!out.is_empty);
    assert_eq!(&out.bytes[0..8], b"\x89PNG\r\n\x1a\n");

    let (w, h, rgba_px) = decode_png_pixels(&out.bytes);
    assert_eq!((w, h), (200, 200));
    let px_at = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [rgba_px[i], rgba_px[i + 1], rgba_px[i + 2], rgba_px[i + 3]]
    };

    // Pixel snapshot assertions!
    // (1) Inside red polygon at world (15, 50) -> pixel (30, 100): high red, low green/blue, opaque
    let red_px = px_at(30, 100);
    assert!(
        red_px[0] > 200 && red_px[1] < 40 && red_px[3] == 255,
        "got {red_px:?}"
    );

    // (2) Inside polygon hole at world (25, 50) -> pixel (50, 100): transparent!
    let hole_px = px_at(50, 100);
    assert_eq!(hole_px[3], 0, "hole should be transparent, got {hole_px:?}");

    // (3) On SVG hospital icon at world (75, 25) -> pixel (150, 150): white cross center & green border
    let svg_center = px_at(150, 150);
    assert!(
        svg_center[0] > 220 && svg_center[1] > 220 && svg_center[3] == 255,
        "got {svg_center:?}"
    );
    let svg_corner = px_at(142, 142);
    assert!(
        svg_corner[1] > 180 && svg_corner[0] < 40,
        "expected SVG green corner, got {svg_corner:?}"
    );
    assert!(icons.cached_count() >= 1, "SVG icon should be cached");

    // (4) On blue star mark at world (75, 75) -> pixel (150, 50): high blue, opaque
    let star_px = px_at(150, 50);
    assert!(
        star_px[2] > 200 && star_px[3] == 255,
        "expected blue star, got {star_px:?}"
    );

    // (5) 3x3 metatile render & crop (`RND-11`)
    let meta_tiles = renderer
        .render_metatile(&ctx, &req, MetatileSpec::standard_3x3(64, 8))
        .await
        .expect("metatile succeeds");
    assert_eq!(meta_tiles.len(), 9);
    for t in &meta_tiles {
        assert_eq!((t.width, t.height), (64, 64));
        assert_eq!(&t.bytes[0..8], b"\x89PNG\r\n\x1a\n");
    }
}

#[test]
fn multilingual_cjk_labels_collision_shield_and_curved_text_on_path() {
    let fonts = FontRegistry::new();
    let cancel = CancellationToken::new();
    let mut canvas = create_canvas(400, 300, false, [255, 255, 255, 255]).unwrap();

    // 1. Overlapping point labels at (100, 100): high priority wins, low priority collides,
    //    displaced candidate succeeds via maxDisplacement, and grouped duplicate is skipped!
    let mut cands = vec![
        LabelCandidate {
            text: "北京 Beijing".to_owned(),
            font_family: vec!["Microsoft YaHei".to_owned(), "Noto Sans".to_owned()],
            font_size: 14.0,
            fill_color: rgba(0.0, 0.0, 0.0, 1.0),
            halo_color: Some(rgba(1.0, 1.0, 1.0, 1.0)),
            halo_radius: 2.0,
            placement: LabelPlacement::Point {
                x: 100.0,
                y: 80.0,
                anchor_x: 0.5,
                anchor_y: 0.5,
                offset_x: 0.0,
                offset_y: 0.0,
                rotation_deg: 0.0,
            },
            priority: 100.0,
            layer_order: 1,
            group: Some("capital".to_owned()),
            label_all_group: false,
            repeat_px: None,
            max_displacement_px: 0.0,
            space_around_px: 4.0,
            auto_wrap_px: Some(120.0),
            max_angle_delta_deg: 25.0,
            allow_partials: false,
            conflict_resolution: true,
            shield: Some(ShieldStyle {
                fill_color: rgba(0.95, 0.92, 0.75, 1.0),
                stroke_color: Some(rgba(0.3, 0.3, 0.3, 1.0)),
                stroke_width: 1.0,
                padding_x: 5.0,
                padding_y: 3.0,
                corner_radius: 4.0,
            }),
        },
        // Collides directly with "北京 Beijing" and has 0 displacement -> MUST be rejected!
        LabelCandidate {
            text: "Blocked Label".to_owned(),
            font_family: vec!["Noto Sans".to_owned()],
            font_size: 13.0,
            fill_color: rgba(0.0, 0.0, 0.0, 1.0),
            halo_color: None,
            halo_radius: 0.0,
            placement: LabelPlacement::Point {
                x: 100.0,
                y: 80.0,
                anchor_x: 0.5,
                anchor_y: 0.5,
                offset_x: 0.0,
                offset_y: 0.0,
                rotation_deg: 0.0,
            },
            priority: 10.0,
            layer_order: 0,
            group: None,
            label_all_group: false,
            repeat_px: None,
            max_displacement_px: 0.0,
            space_around_px: 4.0,
            auto_wrap_px: None,
            max_angle_delta_deg: 25.0,
            allow_partials: false,
            conflict_resolution: true,
            shield: None,
        },
        // Same group "capital" -> deduplicated!
        LabelCandidate {
            text: "北京 Beijing".to_owned(),
            font_family: vec!["Noto Sans".to_owned()],
            font_size: 14.0,
            fill_color: rgba(0.0, 0.0, 0.0, 1.0),
            halo_color: None,
            halo_radius: 0.0,
            placement: LabelPlacement::Point {
                x: 300.0,
                y: 50.0,
                anchor_x: 0.5,
                anchor_y: 0.5,
                offset_x: 0.0,
                offset_y: 0.0,
                rotation_deg: 0.0,
            },
            priority: 50.0,
            layer_order: 1,
            group: Some("capital".to_owned()),
            label_all_group: false,
            repeat_px: None,
            max_displacement_px: 0.0,
            space_around_px: 2.0,
            auto_wrap_px: None,
            max_angle_delta_deg: 25.0,
            allow_partials: false,
            conflict_resolution: true,
            shield: None,
        },
    ];

    // 2. Curved text-on-path along a gentle RIGHT-TO-LEFT arc -> MUST flip to read left-to-right!
    let mut gentle_rtl_arc = Vec::new();
    for i in 0..=20 {
        let t = i as f32 / 20.0;
        let x = 360.0 - t * 320.0; // right-to-left!
        let y = 175.0 - (t * std::f32::consts::PI).sin() * 25.0;
        gentle_rtl_arc.push((x, y));
    }
    cands.push(LabelCandidate {
        text: "Yangtze River".to_owned(),
        font_family: vec!["Noto Sans".to_owned(), "Arial".to_owned()],
        font_size: 13.0,
        fill_color: rgba(0.05, 0.25, 0.65, 1.0),
        halo_color: Some(rgba(1.0, 1.0, 1.0, 0.95)),
        halo_radius: 2.0,
        placement: LabelPlacement::CurvedLine {
            polyline: gentle_rtl_arc,
        },
        priority: 80.0,
        layer_order: 2,
        group: None,
        label_all_group: false,
        repeat_px: None,
        max_displacement_px: 20.0,
        space_around_px: 2.0,
        auto_wrap_px: None,
        max_angle_delta_deg: 30.0,
        allow_partials: false,
        conflict_resolution: true,
        shield: None,
    });

    // 3. Sharp hairpin V-bend (150-degree corner) -> MUST be rejected by maxAngleDelta!
    let hairpin = vec![(40.0, 260.0), (160.0, 260.0), (170.0, 260.0), (50.0, 275.0)];
    cands.push(LabelCandidate {
        text: "Sharp Hairpin Bend Road".to_owned(),
        font_family: vec!["Noto Sans".to_owned()],
        font_size: 13.0,
        fill_color: rgba(0.0, 0.0, 0.0, 1.0),
        halo_color: None,
        halo_radius: 0.0,
        placement: LabelPlacement::CurvedLine { polyline: hairpin },
        priority: 70.0,
        layer_order: 2,
        group: None,
        label_all_group: false,
        repeat_px: None,
        max_displacement_px: 0.0,
        space_around_px: 2.0,
        auto_wrap_px: None,
        max_angle_delta_deg: 18.0,
        allow_partials: false,
        conflict_resolution: true,
        shield: None,
    });

    let report = place_and_render_labels(&fonts, &mut canvas, cands, &cancel)
        .expect("label layout succeeds");

    assert!(
        report.placed.iter().any(|p| p.text == "北京 Beijing"),
        "primary CJK/Latin label must be placed"
    );
    assert!(
        !report.placed.iter().any(|p| p.text == "Blocked Label"),
        "overlapping lower-priority label must be rejected by R-tree"
    );
    assert_eq!(report.rejected_collision, 1);
    assert_eq!(report.rejected_group_dup, 1);
    assert!(
        report.rejected_bend_or_length >= 1,
        "hairpin curved label must be rejected for exceeding max bend angle"
    );

    let curved = report
        .placed
        .iter()
        .find(|p| p.text == "Yangtze River")
        .expect("gentle curved label must be placed");
    assert!(curved.curved);
    assert!(
        curved.flipped_for_readability,
        "right-to-left polyline must flip so glyphs read left-to-right"
    );
    assert!(curved.curved_glyphs.len() >= 10);
    // Verify glyphs progress left-to-right (increasing X) after upside-down flip!
    let first_x = curved.curved_glyphs.first().unwrap().x;
    let last_x = curved.curved_glyphs.last().unwrap().x;
    assert!(
        last_x > first_x,
        "flipped curved glyphs should progress left-to-right: first={first_x}, last={last_x}"
    );
    // Verify pixels were actually drawn onto the white canvas
    let non_white_px = canvas
        .pixels()
        .iter()
        .filter(|p| p.red() < 250 || p.green() < 250 || p.blue() < 250)
        .count();
    assert!(
        non_white_px > 100,
        "expected rendered label/shield pixels, got {non_white_px}"
    );
}

#[test]
fn direct_raster_pipeline_colormap_hillshade_contrast_acl_mask_and_mosaic() {
    let cancel = CancellationToken::new();
    let bounds = BBox2D::new(0.0, 0.0, 64.0, 64.0).unwrap();

    // Build a 64x64 synthetic cone DEM with a NoData pixel at (0, 0)
    let mut dem = vec![0.0_f32; 64 * 64];
    for y in 0..64 {
        for x in 0..64 {
            let dx = x as f32 - 32.0;
            let dy = y as f32 - 32.0;
            dem[y * 64 + x] = (500.0 - dx.hypot(dy) * 12.0).max(0.0);
        }
    }
    dem[0] = -9999.0;

    let raster = RasterTileBuffer {
        width: 64,
        height: 64,
        band_count: 1,
        bounds,
        crs: CrsRef::epsg(3857),
        nodata: vec![Some(-9999.0)],
        data: RasterSampleData::F32(dem),
        alpha_mask: None,
    };

    let vp =
        ViewportTransform::new(bounds, CrsRef::epsg(3857), 64, 64, OGC_STANDARD_DPI, 0.0).unwrap();

    // 1. ColorMap Ramp + Hillshade + ACL polygon mask (only right half x >= 32 allowed)
    let cfg = RasterRenderConfig {
        opacity: 1.0,
        band_indices: vec![0],
        resampling: ResamplingMethod::Bicubic,
        colormap: vec![
            (0.0, rgba(0.1, 0.3, 0.8, 1.0)),
            (250.0, rgba(0.2, 0.8, 0.3, 1.0)),
            (500.0, rgba(0.95, 0.95, 0.95, 1.0)),
        ],
        colormap_mode: ColorMapMode::Ramp,
        hillshade: Some(HillshadeConfig {
            azimuth_deg: 315.0,
            altitude_deg: 45.0,
            z_factor: 1.5,
            blend_strength: 0.6,
        }),
        ..RasterRenderConfig::default()
    };

    let acl_poly = Geometry::Polygon(Polygon::new(
        LineString::from(vec![
            (32.0, 0.0),
            (64.0, 0.0),
            (64.0, 64.0),
            (32.0, 64.0),
            (32.0, 0.0),
        ]),
        Vec::new(),
    ));

    let pm = DirectRasterPipeline::render_to_pixmap(
        &raster,
        &vp,
        &cfg,
        None,
        Some(&acl_poly),
        true,
        [0, 0, 0, 0],
        &cancel,
    )
    .expect("raster render succeeds");

    // Outside ACL polygon (x = 10, y = 32) MUST be transparent!
    assert_eq!(pm.pixel(10, 32).unwrap().alpha(), 0);
    // Inside ACL polygon (x = 40, y = 32) MUST be opaque!
    assert_eq!(pm.pixel(40, 32).unwrap().alpha(), 255);

    // Without ACL mask, NoData at (0, 0) must stay transparent (with Nearest resampling)
    let mut cfg_nearest = cfg.clone();
    cfg_nearest.resampling = ResamplingMethod::Nearest;
    let pm_no_acl = DirectRasterPipeline::render_to_pixmap(
        &raster,
        &vp,
        &cfg_nearest,
        None,
        None,
        true,
        [0, 0, 0, 0],
        &cancel,
    )
    .unwrap();
    assert_eq!(pm_no_acl.pixel(0, 0).unwrap().alpha(), 0);

    // NW slope (x=24, y=24) facing sun (315 deg) should be brighter than SE slope (x=40, y=40)
    let nw = pm_no_acl.pixel(24, 24).unwrap();
    let se = pm_no_acl.pixel(40, 40).unwrap();
    let nw_lum = u16::from(nw.red()) + u16::from(nw.green()) + u16::from(nw.blue());
    let se_lum = u16::from(se.red()) + u16::from(se.green()) + u16::from(se.blue());
    assert!(
        nw_lum > se_lum,
        "hillshade NW illuminated slope ({nw_lum}) should be brighter than SE shadow ({se_lum})"
    );

    // 2. Contrast stretch modes on 3-band RGB raster + mosaic compositing
    for stretch in [
        ContrastStretch::MinMax {
            min: None,
            max: None,
        },
        ContrastStretch::Percentile {
            low_pct: 2.0,
            high_pct: 98.0,
        },
        ContrastStretch::StdDev { factor: 2.0 },
        ContrastStretch::Gamma { gamma: 1.8 },
        ContrastStretch::HistogramEqualize,
    ] {
        let stretch_cfg = RasterRenderConfig {
            contrast: stretch,
            resampling: ResamplingMethod::Bilinear,
            ..RasterRenderConfig::default()
        };
        let out = DirectRasterPipeline::render_to_pixmap(
            &raster,
            &vp,
            &stretch_cfg,
            None,
            None,
            false,
            [0, 0, 0, 255],
            &cancel,
        )
        .unwrap();
        assert_eq!((out.width(), out.height()), (64, 64));
    }

    let mosaic = DirectRasterPipeline::composite_mosaic(
        &[&raster],
        bounds,
        32,
        32,
        ResamplingMethod::Bilinear,
        &cancel,
    )
    .unwrap();
    assert_eq!((mosaic.width, mosaic.height), (32, 32));
    assert!(mosaic.sample_as_f64(0, 16, 16).unwrap() > 400.0);
}

#[test]
fn rendering_transforms_heatmap_cluster_contours_polygons_wind_thinning() {
    let cancel = CancellationToken::new();
    let limits = RenderLimits::default();
    let bbox = BBox2D::new(0.0, 0.0, 100.0, 100.0).unwrap();

    let mut pts = Vec::new();
    for i in 0..20 {
        let x = 25.0 + (i % 4) as f64 * 1.5;
        let y = 25.0 + (i / 4) as f64 * 1.5;
        pts.push(
            Feature::new(format!("pt_{i}"), Some(Geometry::Point(Point::new(x, y))))
                .with_property("weight", 2.0)
                .with_property("u", 5.0)
                .with_property("v", 3.0)
                .with_property("score", i as i64),
        );
    }
    pts.push(
        Feature::new("pt_far", Some(Geometry::Point(Point::new(80.0, 80.0))))
            .with_property("weight", 1.0)
            .with_property("u", -4.0)
            .with_property("v", 2.0)
            .with_property("score", 99i64),
    );

    // 1. Heatmap KDE
    let heat = heatmap_kde(
        &pts,
        bbox,
        CrsRef::epsg(3857),
        100,
        100,
        15.0,
        Some("weight"),
        2,
        true,
        &limits,
        &cancel,
    )
    .unwrap();
    assert_eq!((heat.width, heat.height), (50, 50));
    let peak = heat.sample_as_f64(0, 14, 36).unwrap_or(0.0);
    assert!(peak > 0.5, "heatmap should peak near cluster, got {peak}");

    // 2. Point Clustering
    let clusters = cluster_points(&pts, bbox, 100, 100, 20.0, None, &limits, &cancel).unwrap();
    assert_eq!(
        clusters.len(),
        2,
        "20 clustered pts + 1 far pt => 2 clusters"
    );
    let total_count: i64 = clusters
        .iter()
        .filter_map(|c| c.get("count").and_then(PropertyValue::as_i64))
        .sum();
    assert_eq!(total_count, 21);

    // 3. Raster Contours (Marching Squares) & Raster-to-Polygons
    let contours = raster_contours(&heat, 0, &[0.3, 0.6], None, &limits, &cancel).unwrap();
    assert!(
        !contours.is_empty(),
        "marching squares must produce isolines"
    );
    let rpolys = raster_to_polygons(&heat, 0, &[0.25, 0.5, 0.75], &limits, &cancel).unwrap();
    assert!(!rpolys.is_empty());

    // 4. Wind Barbs from points and from 2-band raster
    let barbs = wind_barbs_from_points(&pts, "u", "v", 1.0, &cancel).unwrap();
    assert_eq!(barbs.len(), pts.len());
    assert!(
        barbs[0]
            .get("knots")
            .and_then(PropertyValue::as_f64)
            .unwrap()
            > 10.0
    );

    let uv_raster = RasterTileBuffer {
        width: 16,
        height: 16,
        band_count: 2,
        bounds: bbox,
        crs: CrsRef::epsg(3857),
        nodata: vec![None, None],
        data: RasterSampleData::F32([3.0, 4.0].repeat(16 * 16)),
        alpha_mask: None,
    };
    let rbarbs = wind_barbs_from_raster(&uv_raster, 0, 1, 4, 1.0, &cancel).unwrap();
    assert_eq!(rbarbs.len(), 16);

    // 5. Grid Thinning
    let thinned = grid_thinning(&pts, bbox, 100, 100, 20.0, 2, Some("score"), &cancel).unwrap();
    assert_eq!(thinned.len(), 3, "2 kept in dense cell + 1 in far cell");
}

#[test]
fn legends_and_wms_decorations() {
    let fonts = FontRegistry::new();
    let icons = IconCache::new(32);
    icons.register_svg(
        "logo.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="14" fill="#1e88e5"/></svg>"##,
    );

    let vec_style = sample_line_style();
    let leg_opts = LegendOptions {
        show_title: true,
        force_labels: true,
        ..LegendOptions::default()
    };
    let vec_leg = render_legend_pixmap(&vec_style, &leg_opts, &fonts, &icons).unwrap();
    assert!(vec_leg.width() > 24 && vec_leg.height() > 20);

    // Raster ColorMap ramp legend
    let raster_style = StyleIR {
        name: "dem".to_owned(),
        title: Some("Elevation".to_owned()),
        abstract_text: None,
        feature_type_styles: vec![FeatureTypeStyleIr {
            name: None,
            render_transform: None,
            rules: vec![StyleRule {
                name: "dem_ramp".to_owned(),
                title: Some("DEM".to_owned()),
                filter: None,
                else_filter: false,
                scale_range: ScaleRange::default(),
                symbolizers: vec![Symbolizer::Raster {
                    opacity: 1.0,
                    band_indices: vec![0],
                    colormap: vec![
                        (0.0, rgba(0.0, 0.2, 0.8, 1.0)),
                        (1000.0, rgba(0.9, 0.2, 0.1, 1.0)),
                    ],
                    colormap_mode: "ramp".to_owned(),
                    hillshade_azimuth: None,
                    hillshade_altitude: None,
                }],
            }],
        }],
        metadata: BTreeMap::new(),
    };
    let ras_leg = render_legend_pixmap(&raster_style, &leg_opts, &fonts, &icons).unwrap();
    assert!(ras_leg.height() >= 80);

    // Group composite & JSON legend
    let grouped =
        composite_group_legends(&[vec_leg, ras_leg], false, 6, false, [255, 255, 255, 255])
            .unwrap();
    assert!(grouped.height() > 100);

    let leg_json = build_legend_json(&vec_style, None);
    assert_eq!(leg_json.legend.len(), 1);
    assert_eq!(leg_json.legend[0].rules.len(), 1);
    let json_bytes = render_legend_json_bytes(&vec_style, None).unwrap();
    assert!(std::str::from_utf8(&json_bytes)
        .unwrap()
        .contains("Highway"));

    // WMS Map Decorations (ScaleBar, NorthArrow, TextWatermark, ImageWatermark, InsetLegend)
    let bbox = BBox2D::new(0.0, 0.0, 10_000.0, 10_000.0).unwrap();
    let vp =
        ViewportTransform::new(bbox, CrsRef::epsg(3857), 320, 240, OGC_STANDARD_DPI, 10.0).unwrap();
    let mut canvas = create_canvas(320, 240, false, [240, 248, 255, 255]).unwrap();
    let decos = vec![
        MapDecoration::ScaleBar {
            anchor: DecorationAnchor::BottomLeft,
            margin_px: 10.0,
            max_width_px: 100.0,
            bar_height_px: 8.0,
        },
        MapDecoration::NorthArrow {
            anchor: DecorationAnchor::TopRight,
            margin_px: 10.0,
            size_px: 36.0,
        },
        MapDecoration::TextWatermark {
            text: "GeoServer-RS".to_owned(),
            anchor: DecorationAnchor::BottomRight,
            margin_px: 8.0,
            font_size: 11.0,
            color: rgba(0.2, 0.2, 0.2, 0.9),
            bg_color: Some(rgba(1.0, 1.0, 1.0, 0.7)),
        },
        MapDecoration::ImageWatermark {
            icon_href: "logo.svg".to_owned(),
            anchor: DecorationAnchor::TopLeft,
            margin_px: 8.0,
            width_px: 24,
            height_px: 24,
            opacity: 0.85,
        },
        MapDecoration::InsetLegend {
            style: vec_style,
            anchor: DecorationAnchor::MiddleLeft,
            margin_px: 8.0,
            options: LegendOptions::default(),
        },
    ];
    apply_decorations(&mut canvas, &decos, &vp, &fonts, &icons).unwrap();
    let changed = canvas
        .pixels()
        .iter()
        .filter(|p| p.red() != 240 || p.green() != 248 || p.blue() != 255)
        .count();
    assert!(changed > 500, "decorations should paint visible pixels");
}

#[test]
fn all_image_svg_pdf_utfgrid_encoders_produce_valid_bytes() {
    let cancel = CancellationToken::new();
    let bbox = BBox2D::new(0.0, 0.0, 100.0, 100.0).unwrap();
    let crs = CrsRef::epsg(4326);
    let vp = ViewportTransform::new(bbox, crs.clone(), 64, 64, OGC_STANDARD_DPI, 0.0).unwrap();

    // Opaque canvas (for JPEG / adaptive jpeg-png -> JPEG branch)
    let opaque_pm = create_canvas(64, 64, false, [40, 120, 200, 255]).unwrap();
    // Transparent canvas with one drawn shape (for PNG8 / adaptive jpeg-png -> PNG branch)
    let mut trans_pm = create_canvas(64, 64, true, [0, 0, 0, 0]).unwrap();
    gs_render::vector::draw_vector_mark(
        &mut trans_pm,
        "circle",
        32.0,
        32.0,
        30.0,
        Some(rgba(0.9, 0.2, 0.1, 1.0)),
        Some(rgba(0.0, 0.0, 0.0, 1.0)),
        2.0,
        0.0,
        true,
    );

    // PNG RGBA
    let png_bytes = encode_png_rgba(&trans_pm).unwrap();
    assert_eq!(&png_bytes[0..8], b"\x89PNG\r\n\x1a\n");

    // PNG8 palette quantized
    let png8_bytes = encode_png8_palette(&trans_pm).unwrap();
    assert_eq!(&png8_bytes[0..8], b"\x89PNG\r\n\x1a\n");
    let png8_dec = png::Decoder::new(Cursor::new(&png8_bytes));
    let png8_reader = png8_dec.read_info().unwrap();
    assert_eq!(png8_reader.info().color_type, png::ColorType::Indexed);

    // JPEG
    let jpg_bytes = encode_jpeg(&opaque_pm, 85, [255, 255, 255, 255]).unwrap();
    assert_eq!(&jpg_bytes[0..3], b"\xFF\xD8\xFF");

    // Adaptive image/vnd.jpeg-png
    let (adapt_opaque, mime_opaque) =
        encode_jpeg_png_adaptive(&opaque_pm, 85, [255, 255, 255, 255]).unwrap();
    assert_eq!(mime_opaque, "image/jpeg");
    assert_eq!(&adapt_opaque[0..3], b"\xFF\xD8\xFF");

    let (adapt_trans, mime_trans) =
        encode_jpeg_png_adaptive(&trans_pm, 85, [255, 255, 255, 255]).unwrap();
    assert_eq!(mime_trans, "image/png");
    assert_eq!(&adapt_trans[0..8], b"\x89PNG\r\n\x1a\n");

    // Lossless WebP
    let webp_bytes = encode_webp_lossless(&trans_pm).unwrap();
    assert_eq!(&webp_bytes[0..4], b"RIFF");
    assert_eq!(&webp_bytes[8..12], b"WEBP");

    // GIF
    let gif_bytes = encode_gif(&opaque_pm).unwrap();
    assert!(gif_bytes.starts_with(b"GIF8"));

    // GeoTIFF with GeoKeys verified via tiff::Decoder
    let tif_bytes = encode_geotiff(&opaque_pm, bbox, &crs).unwrap();
    let mut tdec = tiff::decoder::Decoder::new(Cursor::new(&tif_bytes)).unwrap();
    assert_eq!(tdec.dimensions().unwrap(), (64, 64));
    assert!(tdec
        .find_tag(tiff::tags::Tag::ModelPixelScaleTag)
        .unwrap()
        .is_some());
    assert!(tdec
        .find_tag(tiff::tags::Tag::ModelTiepointTag)
        .unwrap()
        .is_some());
    assert!(tdec
        .find_tag(tiff::tags::Tag::GeoKeyDirectoryTag)
        .unwrap()
        .is_some());

    // Vector SVG
    let feat = Feature::new(
        "f1",
        Some(Geometry::Polygon(Polygon::new(
            LineString::from(vec![
                (10.0, 10.0),
                (90.0, 10.0),
                (90.0, 90.0),
                (10.0, 90.0),
                (10.0, 10.0),
            ]),
            Vec::new(),
        ))),
    )
    .with_property("name", "Square");
    let style = sample_polygon_style();
    let svg_bytes = encode_svg_vector_layers(
        &[SvgLayerInput {
            name: "parcels",
            features: std::slice::from_ref(&feat),
            style: &style,
        }],
        &vp,
        false,
        [255, 255, 255, 255],
        &HashMap::new(),
    )
    .unwrap();
    let svg_str = std::str::from_utf8(&svg_bytes).unwrap();
    assert!(svg_str.contains("<svg") && svg_str.contains("<path") && svg_str.contains("</svg>"));

    // PDF 1.4
    let pdf_bytes = encode_pdf_from_pixmap(&opaque_pm, [255, 255, 255, 255], Some("Map")).unwrap();
    assert!(pdf_bytes.starts_with(b"%PDF-1.4"));
    let pdf_tail = std::str::from_utf8(&pdf_bytes[pdf_bytes.len() - 64..]).unwrap();
    assert!(pdf_tail.contains("startxref") && pdf_tail.contains("%%EOF"));

    // UTFGrid 1.3
    let utf_bytes = encode_utfgrid(
        std::slice::from_ref(&feat),
        &vp,
        UtfGridOptions::default(),
        &cancel,
    )
    .unwrap();
    let utf_json: serde_json::Value = serde_json::from_slice(&utf_bytes).unwrap();
    assert_eq!(utf_json["grid"].as_array().unwrap().len(), 16); // 64 / 4
    assert!(utf_json["data"]["f1"]["name"] == "Square");

    // Gzip response compression
    let gz = compress_gzip(&svg_bytes).unwrap();
    assert_eq!(&gz[0..2], &[0x1f, 0x8b]);
}

#[test]
fn mvt_protobuf_v2_clipping_zigzag_and_roundtrip() {
    let cancel = CancellationToken::new();
    let tile_bbox = BBox2D::new(0.0, 0.0, 100.0, 100.0).unwrap();

    let features = vec![
        // Point inside tile
        Feature::new("1", Some(Geometry::Point(Point::new(50.0, 50.0))))
            .with_property("name", "Center")
            .with_property("rank", 1i64),
        // Point far outside tile + buffer -> MUST be clipped out!
        Feature::new("2", Some(Geometry::Point(Point::new(500.0, 500.0))))
            .with_property("name", "Outside"),
        // Line extending far beyond tile edges -> MUST be clipped to [-buffer, extent+buffer]
        Feature::new(
            "3",
            Some(Geometry::LineString(LineString::from(vec![
                (-50.0, 50.0),
                (150.0, 50.0),
            ]))),
        )
        .with_property("road", "E-W"),
        // Polygon with hole extending partially outside tile
        Feature::new(
            "4",
            Some(Geometry::Polygon(Polygon::new(
                LineString::from(vec![
                    (-20.0, 10.0),
                    (80.0, 10.0),
                    (80.0, 90.0),
                    (-20.0, 90.0),
                    (-20.0, 10.0),
                ]),
                vec![LineString::from(vec![
                    (30.0, 30.0),
                    (60.0, 30.0),
                    (60.0, 60.0),
                    (30.0, 60.0),
                    (30.0, 30.0),
                ])],
            ))),
        )
        .with_property("zone", "A"),
    ];

    let bytes = encode_mvt_layers(
        &[MvtLayerInput {
            name: "mixed",
            features: &features,
            allowed_properties: None,
        }],
        tile_bbox,
        MvtOptions::default(),
        &cancel,
    )
    .expect("MVT encoding succeeds");
    assert!(!bytes.is_empty());

    let decoded = decode_mvt(&bytes).expect("valid MVT protobuf");
    assert_eq!(decoded.layers.len(), 1);
    let layer = &decoded.layers[0];
    assert_eq!(layer.version, 2);
    assert_eq!(layer.name, "mixed");
    assert_eq!(layer.extent, Some(4096));
    // Feature "2" (outside tile) was clipped away -> 3 remaining features!
    assert_eq!(layer.features.len(), 3);
    assert_eq!(layer.features[0].r#type, Some(MvtGeomType::Point as i32));
    assert_eq!(
        layer.features[1].r#type,
        Some(MvtGeomType::Linestring as i32)
    );
    assert_eq!(layer.features[2].r#type, Some(MvtGeomType::Polygon as i32));
    assert!(layer.keys.contains(&"name".to_owned()));
    assert!(layer
        .values
        .iter()
        .any(|v| v.string_value.as_deref() == Some("Center")));
}

#[test]
fn vector_exporters_geojson_gml_csv_shapefile_zip_flatgeobuf() {
    let cancel = CancellationToken::new();
    let crs = CrsRef::epsg(4326);
    let features = vec![
        Feature::new(
            "city.1",
            Some(Geometry::Point(Point::new(116.4074, 39.9042))),
        )
        .with_property("name", "Beijing")
        .with_property("pop", 21_540_000i64)
        .with_property("capital", true),
        Feature::new(
            "city.2",
            Some(Geometry::Point(Point::new(121.4737, 31.2304))),
        )
        .with_property("name", "Shanghai")
        .with_property("pop", 24_870_000i64)
        .with_property("capital", false),
    ];

    // 1. Streaming GeoJSON
    let gj = encode_geojson(
        &features,
        BBox2D::new(116.0, 31.0, 122.0, 40.0),
        Some(4),
        &cancel,
    )
    .unwrap();
    let gj_val: serde_json::Value = serde_json::from_slice(&gj).unwrap();
    assert_eq!(gj_val["type"], "FeatureCollection");
    assert_eq!(gj_val["features"].as_array().unwrap().len(), 2);
    assert_eq!(gj_val["features"][0]["properties"]["name"], "Beijing");

    // 2. GML 2 / 3.1 / 3.2
    let gml2 = encode_gml(
        "cities",
        "gs",
        "http://example.org/gs",
        &crs,
        &features,
        GmlVersion::Gml2,
        &cancel,
    )
    .unwrap();
    let gml2_s = std::str::from_utf8(&gml2).unwrap();
    assert!(gml2_s.contains("gml:coordinates") && gml2_s.contains("fid=\"city.1\""));

    let gml31 = encode_gml(
        "cities",
        "gs",
        "http://example.org/gs",
        &crs,
        &features,
        GmlVersion::Gml31,
        &cancel,
    )
    .unwrap();
    let gml31_s = std::str::from_utf8(&gml31).unwrap();
    assert!(gml31_s.contains("gml:pos") && gml31_s.contains("gml:id=\"city.1\""));

    let gml32 = encode_gml(
        "cities",
        "gs",
        "http://example.org/gs",
        &crs,
        &features,
        GmlVersion::Gml32,
        &cancel,
    )
    .unwrap();
    let gml32_s = std::str::from_utf8(&gml32).unwrap();
    assert!(gml32_s.contains("http://www.opengis.net/gml/3.2") && gml32_s.contains("wfs:member"));

    // 3. CSV
    let csv_bytes = encode_csv(&features, None, &cancel).unwrap();
    let mut rdr = csv::Reader::from_reader(Cursor::new(&csv_bytes));
    let rows: Vec<_> = rdr.records().map(|r| r.unwrap()).collect();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].get(1).unwrap().starts_with("POINT("));

    // 4. Shapefile ZIP (.shp, .shx, .dbf, .prj, .cpg)
    let shp_zip = encode_shapefile_zip("cities", &crs, &features, None, &cancel).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&shp_zip)).unwrap();
    assert_eq!(archive.len(), 5);
    let mut names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index(i).unwrap().name().to_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            "cities.cpg",
            "cities.dbf",
            "cities.prj",
            "cities.shp",
            "cities.shx"
        ]
    );
    // Read .shp back via shapefile::ShapeReader
    let mut shp_bytes = Vec::new();
    std::io::Read::read_to_end(&mut archive.by_name("cities.shp").unwrap(), &mut shp_bytes)
        .unwrap();
    let mut sr = shapefile::ShapeReader::new(Cursor::new(&shp_bytes)).unwrap();
    let shapes: Vec<shapefile::Point> = sr
        .iter_shapes_as::<shapefile::Point>()
        .map(|s| s.unwrap())
        .collect();
    assert_eq!(shapes.len(), 2);
    assert!((shapes[0].x - 116.4074).abs() < 1e-4);

    // 5. FlatGeobuf (.fgb)
    let fgb_bytes = encode_flatgeobuf("cities", &crs, &features, None, &cancel).unwrap();
    assert_eq!(&fgb_bytes[0..3], b"fgb");
    let mut cursor = Cursor::new(fgb_bytes.as_ref());
    let mut fgb_reader = flatgeobuf::FgbReader::open(&mut cursor)
        .unwrap()
        .select_all()
        .unwrap();
    assert_eq!(fgb_reader.features_count(), Some(2));
    assert!(fgb_reader.next().unwrap().is_some());
}

#[tokio::test]
async fn style_aware_get_feature_info_and_cancellation() {
    let provider = Arc::new(MemoryRenderDataProvider::new());
    let pt_layer = LayerId::new();
    let ras_layer = LayerId::new();

    provider.insert_vector(
        pt_layer,
        "stations",
        vec![
            Feature::new("st_1", Some(Geometry::Point(Point::new(50.0, 50.0))))
                .with_property("station", "Central"),
        ],
    );

    let dem_buf = RasterTileBuffer {
        width: 10,
        height: 10,
        band_count: 1,
        bounds: BBox2D::new(0.0, 0.0, 100.0, 100.0).unwrap(),
        crs: CrsRef::epsg(3857),
        nodata: vec![None],
        data: RasterSampleData::F32(vec![123.5; 100]),
        alpha_mask: None,
    };
    provider.insert_raster(ras_layer, "elevation", dem_buf, None);

    let renderer = DefaultMapRenderer::new(provider);
    let ctx = RequestContext::anonymous(RuntimeMode::ServerHeadless);

    // Wide 24px symbol -> pixel 8px away from center (100, 100) MUST still hit!
    let wide_style = StyleIR {
        name: "wide_pt".to_owned(),
        title: None,
        abstract_text: None,
        feature_type_styles: vec![FeatureTypeStyleIr {
            name: None,
            render_transform: None,
            rules: vec![StyleRule {
                name: "big_dot".to_owned(),
                title: None,
                filter: None,
                else_filter: false,
                scale_range: ScaleRange {
                    min_denominator: Some(100.0),
                    max_denominator: Some(10_000_000.0),
                },
                symbolizers: vec![Symbolizer::Point {
                    mark_shape: "circle".to_owned(),
                    size: 24.0,
                    fill_color: Some(rgba(1.0, 0.0, 0.0, 1.0)),
                    stroke_color: None,
                    stroke_width: 0.0,
                    rotation_deg: 0.0,
                    icon_href: None,
                }],
            }],
        }],
        metadata: BTreeMap::new(),
    };

    let req = FeatureInfoRequest {
        render: RenderRequest {
            layers: vec![
                RenderLayerSpec {
                    layer_id: ras_layer,
                    style: sample_polygon_style(),
                    filter: None,
                    dimensions: DimensionSlice::default(),
                },
                RenderLayerSpec {
                    layer_id: pt_layer,
                    style: wide_style.clone(),
                    filter: None,
                    dimensions: DimensionSlice::default(),
                },
            ],
            bbox: BBox2D::new(0.0, 0.0, 100.0, 100.0).unwrap(),
            crs: CrsRef::epsg(3857),
            width: 200,
            height: 200,
            dpi: OGC_STANDARD_DPI,
            transparent: true,
            bg_color: [255, 255, 255, 255],
            antialias: true,
            format: RenderFormat::Png,
            buffer_px: 0,
            angle_deg: 0.0,
            format_options: BTreeMap::new(),
        },
        pixel_x: 108, // 8px right of center (100, 100), inside 12px symbol radius!
        pixel_y: 100,
        max_features: 5,
        buffer_px: None,
    };

    let hits = renderer.get_feature_info(&ctx, &req).await.unwrap();
    assert_eq!(
        hits.len(),
        2,
        "should hit top vector station + underlying raster band"
    );
    assert_eq!(hits[0].layer_name, "stations");
    assert_eq!(hits[0].feature_id.as_deref(), Some("st_1"));
    assert_eq!(hits[1].layer_name, "elevation");
    assert_eq!(
        hits[1]
            .properties
            .get("band_0")
            .and_then(PropertyValue::as_f64),
        Some(123.5)
    );

    // Out-of-scale rule should NOT hit vector layer
    let mut hidden_req = req.clone();
    hidden_req.render.layers[1].style.feature_type_styles[0].rules[0].scale_range = ScaleRange {
        min_denominator: Some(1.0),
        max_denominator: Some(10.0), // far below current scale
    };
    let hidden_hits = renderer.get_feature_info(&ctx, &hidden_req).await.unwrap();
    assert!(
        !hidden_hits.iter().any(|h| h.layer_name == "stations"),
        "invisible out-of-scale feature must not be returned by style-aware GetFeatureInfo"
    );

    // Legend endpoint via MapRenderer trait
    let leg_out = renderer
        .render_legend(
            &ctx,
            &LegendRequest {
                style: wide_style,
                width: 24,
                height: 24,
                scale_denominator: Some(5000.0),
                format: RenderFormat::Png,
                show_labels: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(leg_out.content_type, "image/png");
    assert_eq!(&leg_out.bytes[0..8], b"\x89PNG\r\n\x1a\n");

    // CancellationToken enforcement (`B7`)
    let cancelled_tok = CancellationToken::new();
    cancelled_tok.cancel();
    let cancelled_ctx = ctx.with_cancel_token(cancelled_tok);

    let err_map = renderer
        .render_map(&cancelled_ctx, &req.render)
        .await
        .unwrap_err();
    assert!(matches!(err_map, GsError::Cancelled));

    let err_mvt = renderer
        .render_mvt(
            &cancelled_ctx,
            &req.render.layers,
            TileCoord::new(0, 0, 0),
            req.render.bbox,
            &req.render.crs,
        )
        .await
        .unwrap_err();
    assert!(matches!(err_mvt, GsError::Cancelled));

    // RenderLimits enforcement
    let mut huge = req.render.clone();
    huge.width = 50_000;
    let err_dim = renderer
        .render_map(
            &RequestContext::anonymous(RuntimeMode::ServerHeadless),
            &huge,
        )
        .await
        .unwrap_err();
    assert!(matches!(err_dim, GsError::InvalidParameter { .. }));

    // catch_unwind panic isolation verification (`RND-18`)
    let isolated: gs_kernel::GsResult<()> = gs_kernel::run_isolated("gs-render.test", || {
        panic!("simulated symbolizer panic");
    });
    assert!(
        matches!(isolated, Err(GsError::Internal { ref message }) if message.contains("simulated symbolizer panic")),
        "panic inside render task must be caught and converted to GsError::Internal"
    );
}
