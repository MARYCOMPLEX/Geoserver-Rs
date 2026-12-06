//! Comprehensive clean-room integration & property test suite for `gs-style`.

use gs_cql2::{BinaryOp, Expr, Literal, SpatialOp};
use gs_style::{
    classify_numeric, codes, default_style_for_geometry, emit_maplibre, emit_maplibre_with_options,
    emit_sld, generate_classified_style, generate_unique_values_style, goodness_of_variance_fit,
    pack_sld_zip, pack_sprites_from_dir, parse_maplibre, parse_sld, parse_sld_with_limits,
    rewrite_maplibre_urls, sample_palette, scale_range_to_zoom_range, scale_to_zoom,
    unpack_sld_zip, validate_style_ir, zoom_range_to_scale_range, zoom_to_scale,
    zoom_to_scale_denominator, CategorizeMode, ClassificationMethod, ColorPalette,
    CompiledStyleCache, ConversionSeverity, DiagnosticSeverity, GeometryKind, GlyphRange,
    InterpolationMethod, MapLibreEmitOptions, MapLibreRewriteConfig, OfflineGlyphResponder,
    PbfGlyphs, RgbaColor, ScaleConversionConfig, ScaleRange, SldPackage, SldSecurityLimits,
    SldZipLimits, StyleCompiler, StyleEvalContext, StyleExpr, StyleFormat, StyleIR, StyleValue,
    StyleVersionHistory, Symbolizer, TileUrlProtocol, UnifiedStyleCompiler,
    DEFAULT_LOCAL_IDEOGRAPH_FONT_FAMILY, LOCAL_IDEOGRAPH_FONT_META_KEY, OGC_STANDARD_PIXEL_METRES,
    TILE_SIZE_256, TILE_SIZE_512,
};
use proptest::prelude::*;
use prost::Message;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn sample_styles_dir() -> PathBuf {
    repo_root().join("assets").join("sample_styles")
}

fn sample_icons_dir() -> PathBuf {
    repo_root().join("assets").join("icons")
}

// ---------------------------------------------------------------------------
// 1. ALL 11 Sample Styles in `assets/sample_styles/`
// ---------------------------------------------------------------------------

#[test]
fn parses_all_11_sample_styles_and_round_trips_compiled_json() {
    let dir = sample_styles_dir();
    let manifest_raw = fs::read_to_string(dir.join("manifest.json")).expect("read manifest.json");
    let manifest: Value = serde_json::from_str(&manifest_raw).expect("parse manifest.json");
    let styles = manifest["styles"].as_array().expect("styles array");
    assert_eq!(styles.len(), 11, "expected exactly 11 sample styles");

    let compiler = UnifiedStyleCompiler::new();

    for entry in styles {
        let id = entry["id"].as_str().expect("id");
        let file = entry["file"].as_str().expect("file");
        let fmt_str = entry["format"].as_str().expect("format");
        let format = match fmt_str {
            "SLD_10" => StyleFormat::Sld10,
            "SLD_11" => StyleFormat::Sld11,
            "MAPLIBRE_JSON" => StyleFormat::MaplibreJson,
            other => panic!("unexpected format '{other}'"),
        };

        let raw = fs::read_to_string(dir.join(file)).expect("read sample style");
        assert_eq!(
            StyleFormat::detect(&raw),
            Some(format),
            "format detect for {id}"
        );

        let (ir, report) = compiler
            .parse(format, &raw)
            .unwrap_or_else(|e| panic!("failed to parse sample style '{id}' ({file}): {e}"));

        assert_eq!(
            report.source_format,
            Some(format),
            "report source_format for {id}"
        );
        assert!(!ir.name.is_empty(), "style name empty for {id}");

        // Validate zero semantic errors on every sample style.
        let diags = validate_style_ir(&ir);
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == DiagnosticSeverity::Error)
            .collect();
        assert!(errors.is_empty(), "validation errors on '{id}': {errors:?}");

        // Round-trip StyleIR through compiled_ir_json (`STY-15`).
        let compiled = ir.to_compiled_json().expect("serialize compiled_ir_json");
        let restored =
            StyleIR::from_compiled_json(&compiled).expect("deserialize compiled_ir_json");
        assert_eq!(
            ir, restored,
            "compiled_ir_json round-trip mismatch for {id}"
        );

        // Verify cross-format emission succeeds cleanly with a structured ConversionReport.
        let (ml_json, ml_report) = compiler
            .emit(&ir, StyleFormat::MaplibreJson)
            .unwrap_or_else(|e| panic!("emit MapLibre failed for '{id}': {e}"));
        let parsed_ml: Value = serde_json::from_str(&ml_json).expect("valid emitted MapLibre JSON");
        assert_eq!(parsed_ml["version"], 8);
        assert!(parsed_ml["layers"].is_array());
        assert_eq!(ml_report.target_format, Some(StyleFormat::MaplibreJson));

        let (sld10_xml, sld10_report) = compiler
            .emit(&ir, StyleFormat::Sld10)
            .unwrap_or_else(|e| panic!("emit SLD 1.0 failed for '{id}': {e}"));
        assert!(sld10_xml.contains("<StyledLayerDescriptor"));
        assert_eq!(sld10_report.target_format, Some(StyleFormat::Sld10));

        let (sld11_xml, sld11_report) = compiler
            .emit(&ir, StyleFormat::Sld11)
            .unwrap_or_else(|e| panic!("emit SE 1.1 failed for '{id}': {e}"));
        assert!(sld11_xml.contains("version=\"1.1.0\""));
        assert_eq!(sld11_report.target_format, Some(StyleFormat::Sld11));

        // Re-parse emitted SLD 1.0, SE 1.1, and MapLibre JSON to ensure valid syntax!
        let _ = parse_sld(&sld10_xml)
            .unwrap_or_else(|e| panic!("re-parse emitted SLD 1.0 failed for '{id}': {e}"));
        let _ = parse_sld(&sld11_xml)
            .unwrap_or_else(|e| panic!("re-parse emitted SE 1.1 failed for '{id}': {e}"));
        let _ = parse_maplibre(&ml_json)
            .unwrap_or_else(|e| panic!("re-parse emitted MapLibre failed for '{id}': {e}"));
    }
}

#[test]
fn verifies_detailed_semantics_of_key_sample_styles() {
    let dir = sample_styles_dir();

    // 1) roads_line_sld10: 2 FeatureTypeStyle passes, dashed stroke, curved along-line labels.
    let roads_xml = fs::read_to_string(dir.join("roads_line_sld10.sld")).unwrap();
    let (roads_ir, _) = parse_sld(&roads_xml).unwrap();
    assert_eq!(roads_ir.feature_type_styles.len(), 2);
    assert_eq!(roads_ir.feature_type_styles[0].rules.len(), 2);
    assert_eq!(roads_ir.feature_type_styles[1].rules.len(), 4);
    let regional_rule = &roads_ir.feature_type_styles[1].rules[2];
    match &regional_rule.symbolizers[0] {
        Symbolizer::Line { dash_array, .. } => assert_eq!(dash_array, &[6.0, 3.0]),
        other => panic!("expected Line symbolizer, got {other:?}"),
    }
    let label_rule = &roads_ir.feature_type_styles[1].rules[3];
    assert_eq!(label_rule.scale_range.max_denominator, Some(25_000_000.0));
    match &label_rule.symbolizers[0] {
        Symbolizer::Text {
            label_expr,
            follow_line,
            vendor_options,
            ..
        } => {
            assert_eq!(label_expr, "code");
            assert!(*follow_line);
            assert_eq!(
                vendor_options.get("repeat").map(String::as_str),
                Some("250")
            );
            assert_eq!(vendor_options.get("group").map(String::as_str), Some("yes"));
            assert_eq!(
                vendor_options.get("maxDisplacement").map(String::as_str),
                Some("40")
            );
        }
        other => panic!("expected Text symbolizer, got {other:?}"),
    }

    // 2) cities_point_label_sld10: star mark, ElseFilter, Priority literal & property.
    let cities_xml = fs::read_to_string(dir.join("cities_point_label_sld10.sld")).unwrap();
    let (cities_ir, _) = parse_sld(&cities_xml).unwrap();
    let rules = &cities_ir.feature_type_styles[0].rules;
    assert_eq!(rules.len(), 3);
    assert!(rules[2].else_filter);
    match &rules[0].symbolizers[0] {
        Symbolizer::Point {
            mark_shape, size, ..
        } => {
            assert_eq!(mark_shape, "star");
            assert!((size - 14.0).abs() < 1e-4);
        }
        other => panic!("expected Point symbolizer, got {other:?}"),
    }
    match &rules[0].symbolizers[1] {
        Symbolizer::Text { priority, .. } => assert!((*priority - 1000.0).abs() < 1e-3),
        other => panic!("expected Text symbolizer, got {other:?}"),
    }

    // 3) dem_raster_colormap_sld10 & dem_raster_se11: ColorMap stops + ShadedRelief.
    let dem10_xml = fs::read_to_string(dir.join("dem_raster_colormap_sld10.sld")).unwrap();
    let (dem10_ir, _) = parse_sld(&dem10_xml).unwrap();
    match &dem10_ir.feature_type_styles[0].rules[0].symbolizers[0] {
        Symbolizer::Raster {
            colormap,
            colormap_mode,
            hillshade_azimuth,
            ..
        } => {
            assert_eq!(colormap_mode, "ramp");
            assert_eq!(colormap.len(), 6);
            assert!(hillshade_azimuth.is_some());
        }
        other => panic!("expected Raster symbolizer, got {other:?}"),
    }

    let dem11_xml = fs::read_to_string(dir.join("dem_raster_se11.sld")).unwrap();
    let (dem11_ir, dem11_rep) = parse_sld(&dem11_xml).unwrap();
    assert_eq!(dem11_rep.source_format, Some(StyleFormat::Sld11));
    match &dem11_ir.feature_type_styles[0].rules[0].symbolizers[0] {
        Symbolizer::Raster { colormap, .. } => assert_eq!(colormap.len(), 5),
        other => panic!("expected Raster symbolizer, got {other:?}"),
    }

    // 4) dem_raster.maplibre.json: geoserver-rs:colormap metadata hydrated into Raster symbolizer.
    let dem_ml = fs::read_to_string(dir.join("dem_raster.maplibre.json")).unwrap();
    let (dem_ml_ir, _) = parse_maplibre(&dem_ml).unwrap();
    match &dem_ml_ir.feature_type_styles[0].rules[0].symbolizers[0] {
        Symbolizer::Raster {
            opacity, colormap, ..
        } => {
            assert!((*opacity - 0.92).abs() < 1e-3);
            assert_eq!(colormap.len(), 5);
        }
        other => panic!("expected Raster symbolizer, got {other:?}"),
    }

    // 5) offline_demo_bundle.maplibre.json: background + 4 vector layers + 4 sources.
    let bundle_ml = fs::read_to_string(dir.join("offline_demo_bundle.maplibre.json")).unwrap();
    let (bundle_ir, _) = parse_maplibre(&bundle_ml).unwrap();
    let ext = bundle_ir.extensions().expect("extensions");
    assert!(ext.background.is_some());
    assert_eq!(ext.sources.len(), 4);
    assert_eq!(bundle_ir.feature_type_styles.len(), 4);

    // 6) roads_line.maplibre.json: modern `in` filter -> CQL2 InList.
    let roads_ml = fs::read_to_string(dir.join("roads_line.maplibre.json")).unwrap();
    let (roads_ml_ir, _) = parse_maplibre(&roads_ml).unwrap();
    assert!(matches!(
        roads_ml_ir.feature_type_styles[0].rules[0].filter,
        Some(Expr::InList { negated: false, .. })
    ));
}

// ---------------------------------------------------------------------------
// 2. Loss-Aware Bidirectional Conversions & ConversionReport Verification (`B5`)
// ---------------------------------------------------------------------------

#[test]
fn sld_to_maplibre_emits_explicit_conversion_report_for_all_lossy_elements() {
    let dir = sample_styles_dir();
    let compiler = UnifiedStyleCompiler::new();

    // Raster ColorMap + ShadedRelief -> MapLibre must emit Unsupported ColorMap & Approximated ShadedRelief.
    let dem_xml = fs::read_to_string(dir.join("dem_raster_colormap_sld10.sld")).unwrap();
    let (ml_json, _ir, report) = compiler
        .convert(StyleFormat::Sld10, &dem_xml, StyleFormat::MaplibreJson)
        .unwrap();
    assert!(report.has_loss());
    assert!(report.contains_code(codes::RASTER_COLORMAP_UNSUPPORTED_IN_MAPLIBRE));
    assert!(report.contains_code(codes::HILLSHADE_APPROXIMATED));
    assert!(report
        .issues
        .iter()
        .any(|i| i.severity == ConversionSeverity::Unsupported));
    assert!(report
        .issues
        .iter()
        .any(|i| i.severity == ConversionSeverity::Approximated));
    let detailed = report.to_detailed_json();
    assert_eq!(detailed["summary"]["lossless"], false);
    assert!(ml_json.contains("geoserver-rs:colormap"));

    // Cities SLD -> MapLibre must report ElseFilter + ScaleRange latitude dependence.
    let cities_xml = fs::read_to_string(dir.join("cities_point_label_sld10.sld")).unwrap();
    let (cities_ml, _, cities_rep) = compiler
        .convert(StyleFormat::Sld10, &cities_xml, StyleFormat::MaplibreJson)
        .unwrap();
    assert!(cities_rep.contains_code(codes::ELSE_FILTER_APPROXIMATED));
    assert!(cities_rep.contains_code(codes::SCALE_LATITUDE_DEPENDENT));
    assert!(cities_rep.contains_code(codes::CJK_LOCAL_IDEOGRAPH_RECOMMENDED));
    let ml_doc: Value = serde_json::from_str(&cities_ml).unwrap();
    assert_eq!(
        ml_doc["metadata"][LOCAL_IDEOGRAPH_FONT_META_KEY].as_str(),
        Some(DEFAULT_LOCAL_IDEOGRAPH_FONT_FAMILY)
    );
}

#[test]
fn rich_sld_features_round_trip_and_report_lossiness() {
    let rich_sld = r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0"
  xmlns="http://www.opengis.net/sld"
  xmlns:ogc="http://www.opengis.net/ogc"
  xmlns:xlink="http://www.w3.org/1999/xlink">
  <NamedLayer>
    <Name>complex_layer</Name>
    <UserStyle>
      <Name>complex_style</Name>
      <FeatureTypeStyle>
        <Name>transform_pass</Name>
        <Transformation>
          <ogc:Function name="ras:Contour">
            <ogc:Function name="parameter">
              <ogc:Literal>levels</ogc:Literal>
              <ogc:Literal>100</ogc:Literal>
              <ogc:Literal>200</ogc:Literal>
            </ogc:Function>
          </ogc:Function>
        </Transformation>
        <Rule>
          <Name>spatial_and_graphic_fill</Name>
          <ogc:Filter>
            <ogc:Intersects>
              <ogc:PropertyName>geom</ogc:PropertyName>
              <gml:Envelope xmlns:gml="http://www.opengis.net/gml">
                <gml:lowerCorner>100 20</gml:lowerCorner>
                <gml:upperCorner>120 40</gml:upperCorner>
              </gml:Envelope>
            </ogc:Intersects>
          </ogc:Filter>
          <PolygonSymbolizer>
            <Fill>
              <GraphicFill>
                <Graphic>
                  <Mark>
                    <WellKnownName>wkt://LINESTRING(0 0, 1 1)</WellKnownName>
                    <Stroke>
                      <CssParameter name="stroke">#334155</CssParameter>
                    </Stroke>
                  </Mark>
                  <Size>8</Size>
                </Graphic>
              </GraphicFill>
            </Fill>
            <Stroke>
              <CssParameter name="stroke">
                <ogc:Function name="env">
                  <ogc:Literal>borderColor</ogc:Literal>
                  <ogc:Literal>#1E293B</ogc:Literal>
                </ogc:Function>
              </CssParameter>
              <CssParameter name="stroke-width">2.0</CssParameter>
              <CssParameter name="stroke-dasharray">5 3</CssParameter>
              <CssParameter name="stroke-dashoffset">2.5</CssParameter>
            </Stroke>
          </PolygonSymbolizer>
          <PointSymbolizer>
            <Graphic>
              <Mark>
                <WellKnownName>wkt://POLYGON((0 0, 1 0, 0.5 1, 0 0))</WellKnownName>
                <Fill><CssParameter name="fill">#EF4444</CssParameter></Fill>
              </Mark>
              <Size>12</Size>
            </Graphic>
          </PointSymbolizer>
          <TextSymbolizer>
            <Label><ogc:PropertyName>code</ogc:PropertyName></Label>
            <Font>
              <CssParameter name="font-family">Noto Sans</CssParameter>
              <CssParameter name="font-size">11</CssParameter>
            </Font>
            <Fill><CssParameter name="fill">#FFFFFF</CssParameter></Fill>
            <Graphic>
              <ExternalGraphic>
                <OnlineResource xlink:type="simple" xlink:href="icons/highway.svg"/>
                <Format>image/svg+xml</Format>
              </ExternalGraphic>
              <Size>20</Size>
            </Graphic>
            <VendorOption name="graphic-resize">stretch</VendorOption>
            <VendorOption name="graphic-margin">2 4</VendorOption>
            <VendorOption name="goodnessOfFit">0.7</VendorOption>
            <VendorOption name="partials">true</VendorOption>
          </TextSymbolizer>
        </Rule>
        <Rule>
          <Name>raster_bands_contrast</Name>
          <RasterSymbolizer>
            <Opacity>0.9</Opacity>
            <ChannelSelection>
              <RedChannel><SourceChannelName>4</SourceChannelName></RedChannel>
              <GreenChannel><SourceChannelName>3</SourceChannelName></GreenChannel>
              <BlueChannel><SourceChannelName>2</SourceChannelName></BlueChannel>
            </ChannelSelection>
            <ContrastEnhancement>
              <Normalize>
                <VendorOption name="algorithm">Percentile</VendorOption>
                <VendorOption name="lowPercentile">2</VendorOption>
                <VendorOption name="highPercentile">98</VendorOption>
              </Normalize>
              <GammaValue>1.2</GammaValue>
            </ContrastEnhancement>
          </RasterSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#;

    let (ir, _parse_rep) = parse_sld(rich_sld).expect("parse rich SLD");
    let rt = ir.feature_type_styles[0]
        .parsed_render_transform()
        .expect("parsed RenderingTransform");
    assert_eq!(rt.process_id, "ras:Contour");
    assert!(matches!(
        ir.feature_type_styles[0].rules[0].filter,
        Some(Expr::Spatial {
            op: SpatialOp::Intersects,
            ..
        })
    ));
    // Verify RGB channel selection bands 4, 3, 2
    match &ir.feature_type_styles[0].rules[1].symbolizers[0] {
        Symbolizer::Raster { band_indices, .. } => assert_eq!(band_indices, &[4, 3, 2]),
        other => panic!("expected Raster symbolizer, got {other:?}"),
    }
    // Verify resource discovery found the shield SVG icon & font
    let res = ir.collect_resources();
    assert!(res.icons.contains("icons/highway.svg"));
    assert!(res.fonts.contains("Noto Sans"));

    // Emit to MapLibre and check EVERY expected lossy/unsupported diagnostic code!
    let (_ml, ml_rep) = emit_maplibre(&ir).expect("emit MapLibre");
    assert!(ml_rep.contains_code(codes::RENDER_TRANSFORM_UNSUPPORTED_IN_MAPLIBRE));
    assert!(ml_rep.contains_code(codes::SPATIAL_FILTER_UNSUPPORTED_IN_MAPLIBRE));
    assert!(ml_rep.contains_code(codes::GRAPHIC_FILL_APPROXIMATED));
    assert!(ml_rep.contains_code(codes::ENV_FUNCTION_DEFAULT_SUBSTITUTED));
    assert!(ml_rep.contains_code(codes::DASH_OFFSET_UNSUPPORTED_IN_MAPLIBRE));
    assert!(ml_rep.contains_code(codes::WKT_MARK_APPROXIMATED));
    assert!(ml_rep.contains_code(codes::LABEL_SHIELD_APPROXIMATED));
    assert!(ml_rep.contains_code(codes::VENDOR_OPTION_UNSUPPORTED));
    assert!(ml_rep.contains_code(codes::RASTER_CHANNEL_SELECTION_SERVER_ONLY));
    assert!(ml_rep.contains_code(codes::RASTER_CONTRAST_ENHANCEMENT_SERVER_ONLY));

    // Round-trip through SLD 1.0 and SE 1.1
    let (sld_out, _) = emit_sld(&ir, StyleFormat::Sld10).expect("emit SLD 1.0");
    assert!(sld_out.contains("<Transformation>"));
    assert!(sld_out.contains("ras:Contour"));
    assert!(sld_out.contains("wkt://POLYGON"));
    assert!(sld_out.contains("<ChannelSelection>"));
    assert!(sld_out.contains("Percentile"));
    let (ir2, _) = parse_sld(&sld_out).expect("re-parse emitted SLD 1.0");
    assert_eq!(
        ir2.feature_type_styles[0]
            .parsed_render_transform()
            .unwrap()
            .process_id,
        "ras:Contour"
    );
}

#[test]
fn maplibre_special_layers_heatmap_hillshade_fill_extrusion_and_url_rewriter() {
    let style_json = r##"{
      "version": 8,
      "name": "3D + Heatmap + Hillshade",
      "sprite": "https://cdn.example.com/sprites/v1",
      "glyphs": "https://cdn.example.com/fonts/{fontstack}/{range}.pbf",
      "sources": {
        "buildings": { "type": "vector", "url": "https://cdn.example.com/tiles.json" },
        "incidents": { "type": "geojson", "data": "https://cdn.example.com/incidents.geojson" },
        "terrain": { "type": "raster", "url": "https://cdn.example.com/dem.json" }
      },
      "layers": [
        { "id": "bg", "type": "background", "paint": { "background-color": "#0F172A" } },
        {
          "id": "buildings-3d",
          "type": "fill-extrusion",
          "source": "buildings",
          "source-layer": "buildings",
          "paint": {
            "fill-extrusion-color": "#94A3B8",
            "fill-extrusion-height": ["get", "height"],
            "fill-extrusion-opacity": 0.85
          }
        },
        {
          "id": "incidents-heat",
          "type": "heatmap",
          "source": "incidents",
          "paint": {
            "heatmap-radius": 24,
            "heatmap-intensity": 1.2,
            "heatmap-opacity": 0.75
          }
        },
        {
          "id": "dem-shade",
          "type": "hillshade",
          "source": "terrain",
          "paint": {
            "hillshade-illumination-direction": 315,
            "hillshade-exaggeration": 0.6
          }
        }
      ]
    }"##;

    let (ir, parse_rep) = parse_maplibre(style_json).expect("parse special MapLibre layers");
    assert!(parse_rep.contains_code(codes::FILL_EXTRUSION_DOWNGRADED));
    assert!(parse_rep.contains_code(codes::HEATMAP_APPROXIMATED));
    assert!(parse_rep.contains_code(codes::HILLSHADE_APPROXIMATED));

    // Confirm fill-extrusion downgraded to Polygon in core Symbolizer for CPU renderer
    assert!(matches!(
        ir.feature_type_styles[0].rules[0].symbolizers[0],
        Symbolizer::Polygon { .. }
    ));
    // Confirm heatmap generated vec:Heatmap RenderingTransform
    assert_eq!(
        ir.feature_type_styles[1]
            .parsed_render_transform()
            .unwrap()
            .process_id,
        "vec:Heatmap"
    );

    // Emit to SLD -> must warn about Background & FillExtrusion downgrade
    let (_sld, sld_rep) = emit_sld(&ir, StyleFormat::Sld10).unwrap();
    assert!(sld_rep.contains_code(codes::BACKGROUND_UNSUPPORTED_IN_SLD));
    assert!(sld_rep.contains_code(codes::FILL_EXTRUSION_DOWNGRADED));

    // Rewrite URLs for offline local GeoServer-RS serving (zero external CDN links!)
    let mut source_map = BTreeMap::new();
    source_map.insert("buildings".into(), "city_buildings".into());
    let rewrite_cfg = MapLibreRewriteConfig {
        base_url: "http://127.0.0.1:18080".into(),
        workspace: Some("demo".into()),
        style_name: "city_3d".into(),
        tile_matrix_set: "WebMercatorQuad".into(),
        vector_protocol: TileUrlProtocol::OgcApiTilesMvt,
        source_layer_map: source_map,
        local_ideograph_font_family: DEFAULT_LOCAL_IDEOGRAPH_FONT_FAMILY.into(),
    };
    let opts = MapLibreEmitOptions {
        rewrite: Some(rewrite_cfg.clone()),
        ..MapLibreEmitOptions::default()
    };
    let (rewritten_str, _) = emit_maplibre_with_options(&ir, &opts).unwrap();
    assert!(
        !rewritten_str.contains("cdn.example.com"),
        "external CDN leaked"
    );
    let rewritten: Value = serde_json::from_str(&rewritten_str).unwrap();
    assert_eq!(
        rewritten["sprite"],
        "http://127.0.0.1:18080/sprites/city_3d"
    );
    assert_eq!(
        rewritten["glyphs"],
        "http://127.0.0.1:18080/fonts/{fontstack}/{range}.pbf"
    );
    assert_eq!(
        rewritten["sources"]["buildings"]["tiles"][0],
        "http://127.0.0.1:18080/geoserver/demo/ogc/tiles/v1/collections/city_buildings/tiles/WebMercatorQuad/{z}/{y}/{x}?f=mvt"
    );

    // Also test standalone rewrite_maplibre_urls mutating a raw JSON value directly.
    let mut raw_val: Value = serde_json::from_str(style_json).unwrap();
    let rw_rep = rewrite_maplibre_urls(&mut raw_val, &rewrite_cfg);
    assert!(!rw_rep.issues.is_empty());
    assert!(!raw_val.to_string().contains("cdn.example.com"));
}

// ---------------------------------------------------------------------------
// 3. Security Limits & SLD ZIP Bundler (`SLD-10`, `SLD-11`)
// ---------------------------------------------------------------------------

#[test]
fn rejects_xxe_custom_entities_depth_and_size_limits() {
    // 1) XXE DOCTYPE attack
    let xxe = r#"<?xml version="1.0"?>
<!DOCTYPE foo [<!ENTITY xxe SYSTEM "file:///etc/passwd">]>
<StyledLayerDescriptor version="1.0.0"><NamedLayer><Name>&xxe;</Name></NamedLayer></StyledLayerDescriptor>"#;
    let err = parse_sld(xxe).expect_err("must reject DOCTYPE/XXE");
    assert!(err.to_string().contains("forbidden"));

    // 2) Custom undeclared entity without DOCTYPE
    let custom_ent = r#"<StyledLayerDescriptor version="1.0.0"><NamedLayer><Name>&secret;</Name><UserStyle><Name>a</Name></UserStyle></NamedLayer></StyledLayerDescriptor>"#;
    let err = parse_sld(custom_ent).expect_err("must reject custom entity");
    assert!(err.to_string().contains("forbidden"));

    // 3) Strict size limit
    let tiny_limits = SldSecurityLimits {
        max_document_bytes: 32,
        ..SldSecurityLimits::default()
    };
    assert!(parse_sld_with_limits(custom_ent, None, &tiny_limits).is_err());

    // 4) Strict depth limit
    let shallow_limits = SldSecurityLimits {
        max_xml_depth: 2,
        ..SldSecurityLimits::default()
    };
    let deep = "<StyledLayerDescriptor version=\"1.0.0\"><NamedLayer><UserStyle/></NamedLayer></StyledLayerDescriptor>";
    assert!(parse_sld_with_limits(deep, None, &shallow_limits).is_err());

    // 5) Malformed XML reports line/col
    let bad_xml = "<StyledLayerDescriptor>\n  <NamedLayer>\n</StyledLayerDescriptor>";
    let err = parse_sld(bad_xml).expect_err("malformed XML must fail");
    assert!(err.to_string().contains("line"));

    // 6) Malformed JSON reports line/col
    let bad_json = "{\n  \"version\": 8,\n  \"layers\": [\n}";
    let err = parse_maplibre(bad_json).expect_err("malformed JSON must fail");
    assert!(err.to_string().contains("line"));
}

#[test]
fn sld_zip_package_round_trip_and_path_traversal_guard() {
    let dir = sample_styles_dir();
    let sld_xml = fs::read_to_string(dir.join("cities_point_label_sld10.sld")).unwrap();
    let city_svg = fs::read(sample_icons_dir().join("city.svg")).unwrap();
    let capital_svg = fs::read(sample_icons_dir().join("capital.svg")).unwrap();

    let mut assets = BTreeMap::new();
    assets.insert("icons/city.svg".into(), city_svg.clone());
    assets.insert("icons/capital.svg".into(), capital_svg.clone());

    let pkg = SldPackage {
        sld_filename: "cities.sld".into(),
        format: StyleFormat::Sld10,
        sld_xml: sld_xml.clone(),
        assets,
    };

    let zip_bytes = pack_sld_zip(&pkg).expect("pack SLD zip");
    let (unpacked, ir, _rep) =
        unpack_sld_zip(&zip_bytes, &SldZipLimits::default()).expect("unpack SLD zip");

    assert_eq!(unpacked.sld_filename, "cities.sld");
    assert_eq!(unpacked.format, StyleFormat::Sld10);
    assert_eq!(unpacked.assets.get("icons/city.svg"), Some(&city_svg));
    assert_eq!(unpacked.assets.get("icons/capital.svg"), Some(&capital_svg));
    assert_eq!(ir.name, "cities_point_and_label");

    // Path traversal rejected on pack
    let mut bad_assets = BTreeMap::new();
    bad_assets.insert("../escape.svg".into(), vec![1, 2, 3]);
    let bad_pkg = SldPackage {
        sld_filename: "style.sld".into(),
        format: StyleFormat::Sld10,
        sld_xml,
        assets: bad_assets,
    };
    assert!(pack_sld_zip(&bad_pkg).is_err());

    // Zip bomb / small uncompressed cap rejected on unpack
    let tiny_zip_limits = SldZipLimits {
        max_total_uncompressed_bytes: 128,
        ..SldZipLimits::default()
    };
    assert!(unpack_sld_zip(&zip_bytes, &tiny_zip_limits).is_err());
}

// ---------------------------------------------------------------------------
// 4. Exact OGC Scale Denominator <-> Zoom Math (`STY-07`, `B5`)
// ---------------------------------------------------------------------------

#[test]
fn scale_zoom_matches_ogc_reference_table_and_latitude_cosine() {
    // Reference values from `docs/STYLE_COMPATIBILITY.md §2` (0.28 mm pixel, equator).
    let expected = [
        (0.0_f64, 559_082_264.0_f64),
        (5.0, 17_471_321.0),
        (10.0, 545_979.0),
        (14.0, 34_124.0),
        (18.0, 2_133.0),
    ];

    for (z256, expected_scale) in expected {
        let s256 = zoom_to_scale(z256, TILE_SIZE_256, 0.0);
        assert!(
            (s256 - expected_scale).abs() < 1.0,
            "z256={z256}: got {s256}, expected {expected_scale}"
        );
        // Backwards-compatible wrapper matches equator formula identically.
        assert!((zoom_to_scale_denominator(z256, TILE_SIZE_256) - s256).abs() < 1e-6);

        // 512 px tile shifts zoom by exactly 1.0 level (z_512 = z_256 - 1.0).
        if z256 >= 1.0 {
            let s512 = zoom_to_scale(z256 - 1.0, TILE_SIZE_512, 0.0);
            assert!((s512 - s256).abs() < 1e-6);
        }

        // Round-trip back to zoom
        let recovered = scale_to_zoom(s256, TILE_SIZE_256, 0.0).unwrap();
        assert!((recovered - z256).abs() < 1e-9);
    }

    // Latitude dependence: at 60° N, cos(60°) = 0.5 -> half the scale denominator (1 full zoom level).
    let s_eq = zoom_to_scale(10.0, TILE_SIZE_512, 0.0);
    let s_60 = zoom_to_scale(10.0, TILE_SIZE_512, 60.0);
    assert!((s_60 / s_eq - 0.5).abs() < 1e-12);
    let z_eq = scale_to_zoom(50_000.0, TILE_SIZE_512, 0.0).unwrap();
    let z_60 = scale_to_zoom(50_000.0, TILE_SIZE_512, 60.0).unwrap();
    assert!((z_eq - z_60 - 1.0).abs() < 1e-9);

    // ScaleRange [min, max) OGC semantics & zoom inversion
    let range = ScaleRange {
        min_denominator: Some(10_000.0),
        max_denominator: Some(100_000.0),
    };
    assert!(range.matches(10_000.0));
    assert!(range.matches(50_000.0));
    assert!(!range.matches(100_000.0));
    assert!(!range.matches(9_999.0));

    let cfg = ScaleConversionConfig::maplibre_512();
    let (minz, maxz) = scale_range_to_zoom_range(range, &cfg);
    assert!(minz.unwrap() < maxz.unwrap());
    let back = zoom_range_to_scale_range(minz, maxz, &cfg);
    assert!((back.min_denominator.unwrap() - 10_000.0).abs() < 1e-3);
    assert!((back.max_denominator.unwrap() - 100_000.0).abs() < 1e-3);

    // Invalid inputs return None safely without panic
    assert!(scale_to_zoom(0.0, 512, 0.0).is_none());
    assert!(scale_to_zoom(-100.0, 512, 0.0).is_none());
    assert!(scale_to_zoom(50_000.0, 512, 90.0).is_none());
    assert!(scale_to_zoom(50_000.0, 0, 0.0).is_none());
    assert!((OGC_STANDARD_PIXEL_METRES - 0.00028).abs() < 1e-12);
}

// ---------------------------------------------------------------------------
// 5. Auto Default Style Generator & Thematic Classification (`STY-10`, `STY-11`)
// ---------------------------------------------------------------------------

#[test]
fn auto_default_styles_and_all_color_palettes_valid() {
    for kind in [
        GeometryKind::Point,
        GeometryKind::LineString,
        GeometryKind::Polygon,
        GeometryKind::Raster,
        GeometryKind::Mixed,
    ] {
        let style = default_style_for_geometry("demo_layer", kind);
        let diags = validate_style_ir(&style);
        assert!(
            diags
                .iter()
                .all(|d| d.severity != DiagnosticSeverity::Error),
            "default style for {kind:?} had validation errors: {diags:?}"
        );
        let (sld, _) = emit_sld(&style, StyleFormat::Sld10).unwrap();
        assert!(parse_sld(&sld).is_ok());
        let (ml, _) = emit_maplibre(&style).unwrap();
        assert!(parse_maplibre(&ml).is_ok());
    }

    for &palette in ColorPalette::all() {
        for n in [1, 3, 5, 11] {
            let colors = sample_palette(palette, n);
            assert_eq!(colors.len(), n);
        }
    }
}

#[test]
fn thematic_classification_jenks_quantile_equal_interval_stddev_and_unique() {
    // Three well-separated natural clusters: ~[1..5], ~[50..55], ~[500..520]
    let clustered = vec![
        1.0, 2.0, 2.5, 3.0, 4.0, 5.0, // cluster 1
        50.0, 51.0, 52.0, 53.0, 54.0, 55.0, // cluster 2
        500.0, 505.0, 510.0, 515.0, 520.0, // cluster 3
    ];

    let jenks = classify_numeric(
        &clustered,
        ClassificationMethod::JenksNaturalBreaks,
        3,
        ColorPalette::Viridis,
    )
    .unwrap();
    assert_eq!(jenks.len(), 3);
    assert_eq!(jenks[0].count, 6);
    assert_eq!(jenks[1].count, 6);
    assert_eq!(jenks[2].count, 5);
    let gvf_jenks = goodness_of_variance_fit(&clustered, &jenks);
    assert!(
        gvf_jenks > 0.99,
        "Jenks GVF on 3 crisp clusters should exceed 0.99, got {gvf_jenks}"
    );

    let eq = classify_numeric(
        &clustered,
        ClassificationMethod::EqualInterval,
        3,
        ColorPalette::Blues,
    )
    .unwrap();
    assert_eq!(eq.len(), 3);
    assert!(gvf_jenks >= goodness_of_variance_fit(&clustered, &eq));

    let quant = classify_numeric(
        &clustered,
        ClassificationMethod::Quantile,
        3,
        ColorPalette::RdYlGn,
    )
    .unwrap();
    assert_eq!(quant.len(), 3);
    assert!(quant.iter().all(|b| b.count >= 4));

    let stddev = classify_numeric(
        &clustered,
        ClassificationMethod::StandardDeviation { step: 0.5 },
        4,
        ColorPalette::Spectral,
    )
    .unwrap();
    assert!(!stddev.is_empty());

    // Generate complete choropleth StyleIR and verify SLD + MapLibre export!
    let (choro_ir, breaks) = generate_classified_style(
        "provinces",
        "gdp",
        GeometryKind::Polygon,
        &clustered,
        ClassificationMethod::JenksNaturalBreaks,
        3,
        ColorPalette::Terrain,
    )
    .unwrap();
    assert_eq!(choro_ir.feature_type_styles[0].rules.len(), breaks.len());
    let (sld, _) = emit_sld(&choro_ir, StyleFormat::Sld10).unwrap();
    assert!(sld.contains("gdp"));

    // Unique values with overflow -> creates ElseFilter catch-all rule!
    let cats: Vec<String> = vec![
        "urban", "urban", "urban", "forest", "forest", "water", "wetland", "desert",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let unique_ir = generate_unique_values_style(
        "landcover",
        "class",
        GeometryKind::Polygon,
        &cats,
        3,
        ColorPalette::Category10,
    )
    .unwrap();
    let rules = &unique_ir.feature_type_styles[0].rules;
    assert_eq!(rules.len(), 4); // top 3 + ElseFilter
    assert!(rules[3].else_filter);
}

// ---------------------------------------------------------------------------
// 6. Offline MapLibre Sprite Packer & Glyphs PBF Range Responder (`MBS-06`, `MBS-07`, `B4`)
// ---------------------------------------------------------------------------

#[test]
fn packs_all_24_svg_icons_into_valid_1x_and_2x_sprites() {
    let bundle = pack_sprites_from_dir(&sample_icons_dir()).expect("pack all SVG icons");
    assert_eq!(bundle.x1.index.len(), 24, "expected all 24 icons packed");
    assert_eq!(bundle.x2.index.len(), 24);
    assert_eq!(bundle.x1.pixel_ratio, 1);
    assert_eq!(bundle.x2.pixel_ratio, 2);

    // Valid PNG magic headers
    let png_magic = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    assert!(bundle.x1.png_bytes.starts_with(&png_magic));
    assert!(bundle.x2.png_bytes.starts_with(&png_magic));

    // Verify @2x icon pixel dimensions are exact 2x of @1x and every entry fits inside atlas
    for (id, e1) in &bundle.x1.index {
        let e2 = bundle.x2.index.get(id).expect("matching @2x icon");
        assert_eq!(e1.pixel_ratio, 1);
        assert_eq!(e2.pixel_ratio, 2);
        assert_eq!(e2.width, e1.width * 2);
        assert_eq!(e2.height, e1.height * 2);
        assert!(e1.x + e1.width <= bundle.x1.width);
        assert!(e1.y + e1.height <= bundle.x1.height);
        assert!(e2.x + e2.width <= bundle.x2.width);
        assert!(e2.y + e2.height <= bundle.x2.height);
    }

    // Verify sprite JSON uses camelCase `pixelRatio` per MapLibre Sprite Spec
    let json_x2 = bundle.x2.to_json().unwrap();
    let parsed: Value = serde_json::from_str(&json_x2).unwrap();
    assert_eq!(parsed["city"]["pixelRatio"], 2);
    assert_eq!(parsed["airport"]["width"], 48);
}

#[test]
fn offline_glyphs_pbf_serves_latin_sdf_and_guides_cjk_local_ideograph() {
    let responder = OfflineGlyphResponder::new();

    // Basic Latin range 0-255 -> decodable protobuf containing ASCII 32..=126 SDF bitmaps
    let latin = responder
        .serve_range("Noto Sans Regular", "0-255")
        .expect("serve 0-255");
    assert_eq!(latin.content_type, "application/x-protobuf");
    assert!(!latin.is_cjk_range);
    let decoded = PbfGlyphs::decode(latin.pbf_bytes.as_slice()).expect("decode PbfGlyphs");
    assert_eq!(decoded.stacks.len(), 1);
    assert_eq!(decoded.stacks[0].name, "Noto Sans Regular");
    assert_eq!(decoded.stacks[0].range, "0-255");
    assert_eq!(decoded.stacks[0].glyphs.len(), 95); // 32..=126
    let glyph_a = decoded.stacks[0]
        .glyphs
        .iter()
        .find(|g| g.id == u32::from(b'A'))
        .expect("glyph 'A'");
    assert!(glyph_a.bitmap.as_ref().is_some_and(|b| !b.is_empty()));

    // CJK Unified Ideographs range 19968-20223 (U+4E00..U+4EFF) -> CJK flag + localIdeographFontFamily guidance
    let cjk = responder
        .serve_range("Noto Sans CJK SC", "19968-20223.pbf")
        .expect("serve CJK range");
    assert!(cjk.is_cjk_range);
    assert!(cjk.local_ideograph_font_family.contains("Microsoft YaHei"));
    let cjk_decoded = PbfGlyphs::decode(cjk.pbf_bytes.as_slice()).expect("decode CJK PbfGlyphs");
    assert_eq!(cjk_decoded.stacks.len(), 1);
    assert!(cjk_decoded.stacks[0].glyphs.is_empty());

    // Security & range validation
    assert!(GlyphRange::parse("0-999").is_err());
    assert!(GlyphRange::parse("bad").is_err());
    assert!(responder.serve_range("../etc", "0-255").is_err());
}

// ---------------------------------------------------------------------------
// 7. Expression Evaluation, Version History (`STY-13`), Cache (`STY-14`) & Proptest
// ---------------------------------------------------------------------------

#[test]
fn evaluates_dynamic_style_expressions_and_version_history_and_cache() {
    let expr = StyleExpr::Categorize {
        input: Box::new(StyleExpr::Property("pop".into())),
        default_value: Box::new(StyleExpr::Literal(StyleValue::Color(
            RgbaColor::from_hex("#E0F2FE").unwrap(),
        ))),
        thresholds: vec![
            (
                100.0,
                StyleExpr::Literal(StyleValue::Color(RgbaColor::from_hex("#3B82F6").unwrap())),
            ),
            (
                1000.0,
                StyleExpr::Literal(StyleValue::Color(RgbaColor::from_hex("#1D4ED8").unwrap())),
            ),
        ],
        belongs_to: CategorizeMode::Succeeding,
    };

    let mut ctx = StyleEvalContext::default();
    ctx.properties
        .insert("pop".into(), StyleValue::Number(250.0));
    assert_eq!(
        expr.evaluate(&ctx)
            .and_then(|v| v.as_color())
            .map(RgbaColor::to_hex),
        Some("#3B82F6".to_owned())
    );

    let interp = StyleExpr::Interpolate {
        input: Box::new(StyleExpr::Zoom),
        method: InterpolationMethod::Linear,
        stops: vec![
            (2.0, StyleExpr::Literal(StyleValue::Number(1.0))),
            (6.0, StyleExpr::Literal(StyleValue::Number(5.0))),
        ],
    };
    ctx.zoom = Some(4.0);
    assert_eq!(interp.evaluate(&ctx).and_then(|v| v.as_f64()), Some(3.0));

    let env_expr = StyleExpr::Env {
        name: "theme_width".into(),
        default: Some(Box::new(StyleExpr::Literal(StyleValue::Number(2.0)))),
    };
    assert_eq!(env_expr.evaluate(&ctx).and_then(|v| v.as_f64()), Some(2.0));
    ctx.env
        .insert("theme_width".into(), StyleValue::Number(4.5));
    assert_eq!(env_expr.evaluate(&ctx).and_then(|v| v.as_f64()), Some(4.5));

    // Version history & rollback (`STY-13`)
    let mut history = StyleVersionHistory::new();
    let s1 = default_style_for_geometry("roads", GeometryKind::LineString);
    let s2 = default_style_for_geometry("cities", GeometryKind::Point);
    let v1 = history
        .record(
            StyleFormat::Sld10,
            "<v1/>",
            s1.clone(),
            Some("initial".into()),
        )
        .version;
    let v2 = history
        .record(StyleFormat::Sld10, "<v2/>", s2, Some("update".into()))
        .version;
    assert_eq!((v1, v2), (1, 2));
    let v3 = history.rollback_to(1, None).expect("rollback to v1");
    assert_eq!(v3.version, 3);
    assert_eq!(v3.raw_content, "<v1/>");
    assert_eq!(v3.compiled_ir, s1);

    // Pre-compile cache (`STY-14`)
    let cache = CompiledStyleCache::new(16);
    let compiler = UnifiedStyleCompiler::new();
    let sample =
        fs::read_to_string(sample_styles_dir().join("provinces_polygon_sld10.sld")).unwrap();
    let mut compiles = 0usize;
    let a = cache
        .get_or_compile(StyleFormat::Sld10, &sample, |f, r| {
            compiles += 1;
            compiler.parse(f, r)
        })
        .unwrap();
    let b = cache
        .get_or_compile(StyleFormat::Sld10, &sample, |f, r| {
            compiles += 1;
            compiler.parse(f, r)
        })
        .unwrap();
    assert_eq!(compiles, 1, "second lookup must hit cache");
    assert_eq!(a.0, b.0);
    assert_eq!(cache.len(), 1);
}

#[test]
fn sld_recode_categorize_interpolate_functions_parse_and_emit_to_maplibre() {
    let sld_funcs = r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0"
  xmlns="http://www.opengis.net/sld"
  xmlns:ogc="http://www.opengis.net/ogc">
  <NamedLayer>
    <Name>roads</Name>
    <UserStyle>
      <Name>dynamic_roads</Name>
      <FeatureTypeStyle>
        <Rule>
          <Name>fn_rule</Name>
          <LineSymbolizer>
            <Stroke>
              <CssParameter name="stroke">
                <ogc:Function name="Recode">
                  <ogc:PropertyName>category</ogc:PropertyName>
                  <ogc:Literal>expressway</ogc:Literal>
                  <ogc:Literal>#F97316</ogc:Literal>
                  <ogc:Literal>national</ogc:Literal>
                  <ogc:Literal>#FACC15</ogc:Literal>
                </ogc:Function>
              </CssParameter>
              <CssParameter name="stroke-width">
                <ogc:Function name="Interpolate">
                  <ogc:PropertyName>lanes</ogc:PropertyName>
                  <ogc:Literal>2</ogc:Literal>
                  <ogc:Literal>1.5</ogc:Literal>
                  <ogc:Literal>8</ogc:Literal>
                  <ogc:Literal>6.0</ogc:Literal>
                  <ogc:Literal>numeric</ogc:Literal>
                  <ogc:Literal>linear</ogc:Literal>
                </ogc:Function>
              </CssParameter>
            </Stroke>
          </LineSymbolizer>
        </Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#;

    let (ir, _) = parse_sld(sld_funcs).expect("parse SLD Recode + Interpolate");
    let (ml, _) = emit_maplibre(&ir).expect("emit MapLibre from SLD functions");
    let doc: Value = serde_json::from_str(&ml).unwrap();
    let paint = &doc["layers"][0]["paint"];
    assert_eq!(paint["line-color"][0], "match");
    assert_eq!(paint["line-width"][0], "interpolate");

    // Verify SLD 1.1 emission preserves se:Recode & se:Interpolate
    let (se11, _) = emit_sld(&ir, StyleFormat::Sld11).unwrap();
    assert!(se11.contains("<se:Recode"));
    assert!(se11.contains("<se:Interpolate"));

    // Verify CQL2 expression translation to StyleExpr
    let cql_eq = Expr::Binary {
        op: BinaryOp::Eq,
        left: Box::new(Expr::Property("a".into())),
        right: Box::new(Expr::Literal(Literal::Int(1))),
    };
    let style_eq = StyleExpr::from_cql2(&cql_eq);
    let mut ctx = StyleEvalContext::default();
    ctx.properties.insert("a".into(), StyleValue::Number(1.0));
    assert_eq!(style_eq.evaluate(&ctx), Some(StyleValue::Bool(true)));
}

proptest! {
    #[test]
    fn prop_scale_zoom_roundtrip(
        zoom in 0.0_f64..22.0_f64,
        lat in -80.0_f64..80.0_f64,
        use_512 in any::<bool>()
    ) {
        let tile_px = if use_512 { TILE_SIZE_512 } else { TILE_SIZE_256 };
        let scale = zoom_to_scale(zoom, tile_px, lat);
        prop_assert!(scale.is_finite() && scale > 0.0);
        let recovered = scale_to_zoom(scale, tile_px, lat).expect("valid zoom");
        prop_assert!((recovered - zoom).abs() < 1e-8);
    }

    #[test]
    fn prop_hex_color_roundtrip(r in any::<u8>(), g in any::<u8>(), b in any::<u8>()) {
        let c = RgbaColor::from_u8(r, g, b, 255);
        let hex = c.to_hex();
        let parsed = RgbaColor::from_hex(&hex).expect("parse hex");
        prop_assert_eq!(parsed.to_u8(), [r, g, b, 255]);
    }
}
