//! Clean-room `StyleIR` -> MapLibre Style Spec v8 JSON serializer with explicit loss reporting (`MBS-05`, `MBS-08`, `B4`, `B5`).

use crate::diagnostics::codes;
use crate::ir::{
    BackgroundSpec, ColorMapSpec, FillExtrusionSpec, GraphicSpec, HeatmapSpec, LineSpec, MarkKind,
    PolygonSpec, RasterSpec, RichSymbolizer, SourceKind, StyleExpr, TextPlacement, TextSpec,
    WellKnownMark, DEFAULT_LOCAL_IDEOGRAPH_FONT_FAMILY, LOCAL_IDEOGRAPH_FONT_META_KEY,
    STYLE_EXTENSIONS_META_KEY,
};
use crate::maplibre::expr::{emit_maplibre_expr, emit_maplibre_filter};
use crate::maplibre::rewrite::{rewrite_maplibre_urls, MapLibreRewriteConfig};
use crate::scale::{scale_range_to_zoom_range, ScaleConversionConfig};
use crate::{ConversionReport, ConversionSeverity, StyleFormat, StyleIR, Symbolizer};
use gs_kernel::{GsError, GsResult};
use serde_json::{json, Map, Value};

/// Options controlling `StyleIR` -> MapLibre Style Spec v8 emission (`MBS-04`, `MBS-05`, `B4`, `B5`).
#[derive(Debug, Clone)]
pub struct MapLibreEmitOptions {
    /// Scale denominator <-> zoom conversion parameters (default: 512 px tile at equator, 0.28 mm pixel).
    pub scale_config: ScaleConversionConfig,
    /// Optional local URL rewriter pointing sources/sprites/glyphs to GeoServer-RS offline endpoints.
    pub rewrite: Option<MapLibreRewriteConfig>,
    /// Pretty-print output JSON (default: `true`).
    pub pretty: bool,
}

impl Default for MapLibreEmitOptions {
    fn default() -> Self {
        Self {
            scale_config: ScaleConversionConfig::maplibre_512(),
            rewrite: None,
            pretty: true,
        }
    }
}

/// Emit a [`StyleIR`] as a MapLibre Style Spec v8 JSON string using default options.
pub fn emit_maplibre(style: &StyleIR) -> GsResult<(String, ConversionReport)> {
    emit_maplibre_with_options(style, &MapLibreEmitOptions::default())
}

/// Emit a [`StyleIR`] as a MapLibre Style Spec v8 JSON string with custom [`MapLibreEmitOptions`].
pub fn emit_maplibre_with_options(
    style: &StyleIR,
    opts: &MapLibreEmitOptions,
) -> GsResult<(String, ConversionReport)> {
    let mut report = ConversionReport::new(None, Some(StyleFormat::MaplibreJson));
    let ext = style.extensions().unwrap_or_default();

    let default_source_id = ext
        .named_layer
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| ext.sources.keys().next().cloned())
        .unwrap_or_else(|| style.name.clone());

    let mut metadata = Map::new();
    for (k, v) in &style.metadata {
        if k != STYLE_EXTENSIONS_META_KEY {
            metadata.insert(k.clone(), v.clone());
        }
    }
    metadata
        .entry("geoserver-rs:offline".to_owned())
        .or_insert_with(|| Value::Bool(true));
    let ideograph_stack = ext
        .local_ideograph_font_family
        .clone()
        .or_else(|| {
            opts.rewrite
                .as_ref()
                .map(|r| r.local_ideograph_font_family.clone())
        })
        .unwrap_or_else(|| DEFAULT_LOCAL_IDEOGRAPH_FONT_FAMILY.to_owned());
    metadata.insert(
        LOCAL_IDEOGRAPH_FONT_META_KEY.into(),
        Value::String(ideograph_stack),
    );

    let mut sources = Map::new();
    for (src_id, spec) in &ext.sources {
        let mut obj = Map::new();
        let kind_str = match spec.kind {
            SourceKind::Vector => "vector",
            SourceKind::Raster => "raster",
            SourceKind::RasterDem => "raster-dem",
            SourceKind::Geojson => "geojson",
            SourceKind::Image => "image",
            SourceKind::Video => "video",
        };
        obj.insert("type".into(), Value::String(kind_str.into()));
        if let Some(u) = &spec.url {
            obj.insert("url".into(), Value::String(u.clone()));
        }
        if !spec.tiles.is_empty() {
            obj.insert("tiles".into(), json!(spec.tiles));
        }
        if let Some(d) = &spec.data {
            obj.insert("data".into(), d.clone());
        }
        if let Some(ts) = spec.tile_size {
            obj.insert("tileSize".into(), json!(ts));
        }
        if let Some(minz) = spec.minzoom {
            obj.insert("minzoom".into(), json!(minz));
        }
        if let Some(maxz) = spec.maxzoom {
            obj.insert("maxzoom".into(), json!(maxz));
        }
        if let Some(attr) = &spec.attribution {
            obj.insert("attribution".into(), Value::String(attr.clone()));
        }
        sources.insert(src_id.clone(), Value::Object(obj));
    }

    let mut layers: Vec<Value> = Vec::new();
    let mut needs_vector_source = false;
    let mut needs_raster_source = false;
    let mut has_text_layer = false;
    let mut has_sprite_ref = false;

    if let Some(bg) = &ext.background {
        layers.push(emit_background_layer(bg, &mut report));
    }

    let mut layer_seq = 0usize;

    for (fts_idx, fts) in style.feature_type_styles.iter().enumerate() {
        let fts_path = format!("FeatureTypeStyle[{fts_idx}]");
        if let Some(rt) = fts.parsed_render_transform() {
            if rt.process_id.to_ascii_lowercase().contains("heatmap") {
                report.push_coded(
                    ConversionSeverity::Approximated,
                    codes::HEATMAP_APPROXIMATED,
                    format!("{fts_path}/Transformation"),
                    format!(
                        "Rendering transformation '{}' approximated as MapLibre heatmap layer.",
                        rt.process_id
                    ),
                );
            } else {
                report.push_coded(
                    ConversionSeverity::Unsupported,
                    codes::RENDER_TRANSFORM_UNSUPPORTED_IN_MAPLIBRE,
                    format!("{fts_path}/Transformation"),
                    format!(
                        "Server-side rendering transformation '{}' cannot execute in client MapLibre; use WMS/OGC API Maps.",
                        rt.process_id
                    ),
                );
            }
        }

        let rich_pass = ext.passes.get(fts_idx);
        let mut prior_filters: Vec<Value> = Vec::new();

        for (rule_idx, rule) in fts.rules.iter().enumerate() {
            let rule_path = format!("{fts_path}/Rule[{rule_idx}]");
            let rich_rule = rich_pass.and_then(|p| p.rules.get(rule_idx));
            let source_id = rich_rule
                .and_then(|r| r.source_id.clone())
                .unwrap_or_else(|| default_source_id.clone());
            let source_layer = rich_rule.and_then(|r| r.source_layer.clone()).or_else(|| {
                // Only attach source-layer for vector sources (not geojson/raster).
                match ext.sources.get(&source_id).map(|s| &s.kind) {
                    Some(SourceKind::Geojson | SourceKind::Raster | SourceKind::RasterDem) => None,
                    _ => Some(source_id.clone()),
                }
            });

            // ScaleRange -> minzoom / maxzoom (`STY-07`, `B5`)
            let (minzoom, maxzoom) = if let Some((rz_min, rz_max)) = rich_rule
                .filter(|r| r.minzoom.is_some() || r.maxzoom.is_some())
                .map(|r| (r.minzoom, r.maxzoom))
            {
                (rz_min, rz_max)
            } else if !rule.scale_range.is_unbounded() {
                let (minz, maxz) = scale_range_to_zoom_range(rule.scale_range, &opts.scale_config);
                report.push_coded(
                    ConversionSeverity::Approximated,
                    codes::SCALE_LATITUDE_DEPENDENT,
                    format!("{rule_path}/ScaleRange"),
                    format!(
                        "Converted OGC ScaleRange ({:?}..{:?}) to MapLibre zoom ({minz:?}..{maxz:?}) using {}px tiles at lat={}°; Mercator ground scale varies with cos(lat).",
                        rule.scale_range.min_denominator,
                        rule.scale_range.max_denominator,
                        opts.scale_config.tile_size_px,
                        opts.scale_config.reference_latitude_deg
                    ),
                );
                (minz, maxz)
            } else {
                (None, None)
            };

            // Filter & ElseFilter (`STYLE_COMPATIBILITY.md §4.1`)
            let layer_filter = if rule.else_filter {
                if !prior_filters.is_empty() {
                    report.push_coded(
                        ConversionSeverity::Approximated,
                        codes::ELSE_FILTER_APPROXIMATED,
                        format!("{rule_path}/ElseFilter"),
                        "SLD <ElseFilter/> approximated in MapLibre as negated disjunction of prior sibling rule filters.",
                    );
                    if prior_filters.len() == 1 {
                        Some(json!(["!", prior_filters[0].clone()]))
                    } else {
                        let mut any = vec![Value::String("any".into())];
                        any.extend(prior_filters.clone());
                        Some(json!(["!", Value::Array(any)]))
                    }
                } else {
                    report.push_coded(
                        ConversionSeverity::Approximated,
                        codes::ELSE_FILTER_APPROXIMATED,
                        format!("{rule_path}/ElseFilter"),
                        "SLD <ElseFilter/> with no prior filtered rules emitted as unfiltered fallback layer.",
                    );
                    None
                }
            } else if let Some(filter) = &rule.filter {
                let f_val =
                    emit_maplibre_filter(filter, &format!("{rule_path}/Filter"), &mut report);
                if let Some(fv) = &f_val {
                    prior_filters.push(fv.clone());
                }
                f_val
            } else {
                None
            };

            let rich_slice = rich_rule
                .map(|r| r.rich_symbolizers.as_slice())
                .unwrap_or(&[]);

            if !rich_slice.is_empty() {
                // Combine adjacent Point(ExternalImage) + Text in the same rule into a single symbol layer if both exist?
                // Emitting deterministic ordered layers preserves exact z-order & per-symbolizer fidelity.
                for (sym_idx, rich) in rich_slice.iter().enumerate() {
                    let sym_path = format!("{rule_path}/Symbolizer[{sym_idx}]");
                    layer_seq += 1;
                    let base_id = make_layer_id(&rule.name, sym_idx, layer_seq);
                    match rich {
                        RichSymbolizer::Polygon(p) => {
                            needs_vector_source = true;
                            if p.fill
                                .as_ref()
                                .and_then(|f| f.graphic_fill.as_ref())
                                .is_some()
                            {
                                has_sprite_ref = true;
                            }
                            let produced = emit_polygon_layers(
                                &base_id,
                                &source_id,
                                source_layer.as_deref(),
                                layer_filter.as_ref(),
                                minzoom,
                                maxzoom,
                                p,
                                &sym_path,
                                &mut report,
                            );
                            layers.extend(produced);
                        }
                        RichSymbolizer::Line(l) => {
                            needs_vector_source = true;
                            let produced = emit_line_layers(
                                &base_id,
                                &source_id,
                                source_layer.as_deref(),
                                layer_filter.as_ref(),
                                minzoom,
                                maxzoom,
                                l,
                                &sym_path,
                                &mut report,
                            );
                            layers.extend(produced);
                        }
                        RichSymbolizer::Point(g) => {
                            needs_vector_source = true;
                            if !matches!(g.mark, MarkKind::WellKnown(WellKnownMark::Circle)) {
                                has_sprite_ref = true;
                            }
                            layers.push(emit_point_layer(
                                &base_id,
                                &source_id,
                                source_layer.as_deref(),
                                layer_filter.as_ref(),
                                minzoom,
                                maxzoom,
                                g,
                                &sym_path,
                                &mut report,
                            ));
                        }
                        RichSymbolizer::Text(t) => {
                            needs_vector_source = true;
                            has_text_layer = true;
                            if t.shield.is_some() {
                                has_sprite_ref = true;
                            }
                            layers.push(emit_text_layer(
                                &base_id,
                                &source_id,
                                source_layer.as_deref(),
                                layer_filter.as_ref(),
                                minzoom,
                                maxzoom,
                                t,
                                &sym_path,
                                &mut report,
                            ));
                        }
                        RichSymbolizer::Raster(r) => {
                            needs_raster_source = true;
                            if let Some(cm) = &r.color_map {
                                metadata.insert(
                                    "geoserver-rs:colormap".into(),
                                    colormap_to_metadata_json(cm),
                                );
                            }
                            layers.push(emit_raster_layer(
                                &base_id,
                                &source_id,
                                minzoom,
                                maxzoom,
                                r,
                                &sym_path,
                                &mut report,
                            ));
                        }
                        RichSymbolizer::Heatmap(hm) => {
                            needs_vector_source = true;
                            layers.push(emit_heatmap_layer(
                                &base_id,
                                &source_id,
                                source_layer.as_deref(),
                                layer_filter.as_ref(),
                                minzoom,
                                maxzoom,
                                hm,
                                &sym_path,
                                &mut report,
                            ));
                        }
                        RichSymbolizer::FillExtrusion(fe) => {
                            needs_vector_source = true;
                            layers.push(emit_fill_extrusion_layer(
                                &base_id,
                                &source_id,
                                source_layer.as_deref(),
                                layer_filter.as_ref(),
                                minzoom,
                                maxzoom,
                                fe,
                                &sym_path,
                                &mut report,
                            ));
                        }
                        RichSymbolizer::Background(bg) => {
                            layers.push(emit_background_layer(bg, &mut report));
                        }
                    }
                }
            } else {
                // Core Symbolizer fallback when StyleIR was built programmatically without extensions.
                for (sym_idx, sym) in rule.symbolizers.iter().enumerate() {
                    let sym_path = format!("{rule_path}/Symbolizer[{sym_idx}]");
                    layer_seq += 1;
                    let base_id = make_layer_id(&rule.name, sym_idx, layer_seq);
                    match sym {
                        Symbolizer::Polygon {
                            fill_color,
                            fill_opacity,
                            stroke_color,
                            stroke_width,
                            dash_array,
                        } => {
                            needs_vector_source = true;
                            let poly = PolygonSpec {
                                fill: fill_color.map(|c| crate::ir::FillSpec {
                                    color: Some(c),
                                    opacity: *fill_opacity,
                                    ..crate::ir::FillSpec::default()
                                }),
                                stroke: stroke_color.map(|c| crate::ir::StrokeSpec {
                                    color: c,
                                    width: *stroke_width,
                                    dash_array: dash_array.clone(),
                                    ..crate::ir::StrokeSpec::default()
                                }),
                                perpendicular_offset: 0.0,
                                displacement: [0.0; 2],
                                vendor_options: Default::default(),
                            };
                            layers.extend(emit_polygon_layers(
                                &base_id,
                                &source_id,
                                source_layer.as_deref(),
                                layer_filter.as_ref(),
                                minzoom,
                                maxzoom,
                                &poly,
                                &sym_path,
                                &mut report,
                            ));
                        }
                        Symbolizer::Line {
                            stroke_color,
                            stroke_width,
                            stroke_opacity,
                            dash_array,
                            line_cap,
                            line_join,
                            offset,
                        } => {
                            needs_vector_source = true;
                            let line = LineSpec {
                                stroke: crate::ir::StrokeSpec {
                                    color: *stroke_color,
                                    width: *stroke_width,
                                    opacity: *stroke_opacity,
                                    dash_array: dash_array.clone(),
                                    line_cap: crate::ir::LineCap::from_name(line_cap),
                                    line_join: crate::ir::LineJoin::from_name(line_join),
                                    perpendicular_offset: *offset,
                                    ..crate::ir::StrokeSpec::default()
                                },
                                vendor_options: Default::default(),
                            };
                            layers.extend(emit_line_layers(
                                &base_id,
                                &source_id,
                                source_layer.as_deref(),
                                layer_filter.as_ref(),
                                minzoom,
                                maxzoom,
                                &line,
                                &sym_path,
                                &mut report,
                            ));
                        }
                        Symbolizer::Point {
                            mark_shape,
                            size,
                            fill_color,
                            stroke_color,
                            stroke_width,
                            rotation_deg,
                            icon_href,
                        } => {
                            needs_vector_source = true;
                            let mark = if let Some(href) = icon_href {
                                has_sprite_ref = true;
                                MarkKind::ExternalImage {
                                    href: href.clone(),
                                    format: None,
                                }
                            } else if let Some(wkt) = mark_shape.strip_prefix("wkt://") {
                                has_sprite_ref = true;
                                MarkKind::Wkt(wkt.to_owned())
                            } else {
                                let wk = WellKnownMark::from_name(mark_shape);
                                if wk != WellKnownMark::Circle {
                                    has_sprite_ref = true;
                                }
                                MarkKind::WellKnown(wk)
                            };
                            let g = GraphicSpec {
                                mark,
                                size: *size,
                                size_expr: None,
                                opacity: 1.0,
                                rotation_deg: *rotation_deg,
                                rotation_expr: None,
                                fill: fill_color.map(|c| crate::ir::FillSpec {
                                    color: Some(c),
                                    ..crate::ir::FillSpec::default()
                                }),
                                stroke: stroke_color.map(|c| crate::ir::StrokeSpec {
                                    color: c,
                                    width: *stroke_width,
                                    ..crate::ir::StrokeSpec::default()
                                }),
                                anchor: [0.5, 0.5],
                                displacement: [0.0, 0.0],
                                icon_expr: None,
                            };
                            layers.push(emit_point_layer(
                                &base_id,
                                &source_id,
                                source_layer.as_deref(),
                                layer_filter.as_ref(),
                                minzoom,
                                maxzoom,
                                &g,
                                &sym_path,
                                &mut report,
                            ));
                        }
                        Symbolizer::Text {
                            label_expr,
                            font_family,
                            font_size,
                            fill_color,
                            halo_color,
                            halo_radius,
                            follow_line,
                            priority,
                            vendor_options,
                        } => {
                            needs_vector_source = true;
                            has_text_layer = true;
                            let t = TextSpec {
                                label_expr: StyleExpr::Property(label_expr.clone()),
                                font_family: font_family.clone(),
                                font_size: *font_size,
                                font_size_expr: None,
                                font_weight: crate::ir::FontWeight::Normal,
                                font_style: crate::ir::FontStyle::Normal,
                                fill_color: *fill_color,
                                fill_color_expr: None,
                                fill_opacity: fill_color.a,
                                halo: halo_color.map(|c| crate::ir::TextHalo {
                                    color: c,
                                    opacity: c.a,
                                    radius: *halo_radius,
                                }),
                                placement: TextPlacement::default(),
                                follow_line: *follow_line,
                                priority_expr: if priority.abs() > f32::EPSILON {
                                    Some(StyleExpr::Literal(crate::ir::StyleValue::Number(
                                        f64::from(*priority),
                                    )))
                                } else {
                                    None
                                },
                                group: false,
                                repeat: None,
                                auto_wrap: None,
                                space_around: None,
                                max_displacement: None,
                                conflict_resolution: None,
                                goodness_of_fit: None,
                                partials: None,
                                label_all_group: None,
                                shield: None,
                                vendor_options: vendor_options.clone(),
                            };
                            layers.push(emit_text_layer(
                                &base_id,
                                &source_id,
                                source_layer.as_deref(),
                                layer_filter.as_ref(),
                                minzoom,
                                maxzoom,
                                &t,
                                &sym_path,
                                &mut report,
                            ));
                        }
                        Symbolizer::Raster {
                            opacity,
                            band_indices,
                            colormap,
                            colormap_mode,
                            hillshade_azimuth,
                            hillshade_altitude,
                        } => {
                            needs_raster_source = true;
                            let cm = if !colormap.is_empty() {
                                Some(ColorMapSpec {
                                    kind: crate::ir::ColorMapType::from_name(colormap_mode),
                                    extended: false,
                                    nodata: None,
                                    entries: colormap
                                        .iter()
                                        .map(|(q, c)| crate::ir::ColorMapEntry {
                                            quantity: *q,
                                            color: *c,
                                            opacity: c.a,
                                            label: None,
                                        })
                                        .collect(),
                                })
                            } else {
                                None
                            };
                            if let Some(c) = &cm {
                                metadata.insert(
                                    "geoserver-rs:colormap".into(),
                                    colormap_to_metadata_json(c),
                                );
                            }
                            let cs = match band_indices.as_slice() {
                                [r, g, b] => Some(crate::ir::ChannelSelection::Rgb {
                                    red: crate::ir::BandRef {
                                        source_channel_name: r.to_string(),
                                        contrast_enhancement: None,
                                    },
                                    green: crate::ir::BandRef {
                                        source_channel_name: g.to_string(),
                                        contrast_enhancement: None,
                                    },
                                    blue: crate::ir::BandRef {
                                        source_channel_name: b.to_string(),
                                        contrast_enhancement: None,
                                    },
                                }),
                                [g] => {
                                    Some(crate::ir::ChannelSelection::Gray(crate::ir::BandRef {
                                        source_channel_name: g.to_string(),
                                        contrast_enhancement: None,
                                    }))
                                }
                                _ => None,
                            };
                            let r = RasterSpec {
                                opacity: *opacity,
                                channel_selection: cs,
                                color_map: cm,
                                contrast_enhancement: None,
                                shaded_relief: if hillshade_azimuth.is_some()
                                    || hillshade_altitude.is_some()
                                {
                                    Some(crate::ir::ShadedReliefSpec {
                                        brightness_only: false,
                                        relief_factor: 1.5,
                                        azimuth_deg: *hillshade_azimuth,
                                        altitude_deg: *hillshade_altitude,
                                    })
                                } else {
                                    None
                                },
                                brightness_min: None,
                                brightness_max: None,
                                saturation: None,
                                contrast: None,
                                resampling: None,
                            };
                            layers.push(emit_raster_layer(
                                &base_id,
                                &source_id,
                                minzoom,
                                maxzoom,
                                &r,
                                &sym_path,
                                &mut report,
                            ));
                        }
                    }
                }
            }
        }
    }

    // Synthesize a default local offline source if none was present in extensions.
    if sources.is_empty() {
        let default_cfg = MapLibreRewriteConfig {
            style_name: style.name.clone(),
            ..MapLibreRewriteConfig::default()
        };
        if needs_raster_source && !needs_vector_source {
            sources.insert(
                default_source_id.clone(),
                json!({
                    "type": "raster",
                    "tiles": [default_cfg.raster_wms_url(&default_source_id)],
                    "tileSize": 256
                }),
            );
        } else {
            sources.insert(
                default_source_id.clone(),
                json!({
                    "type": "vector",
                    "tiles": [default_cfg.vector_tile_url(&default_source_id)],
                    "minzoom": 0,
                    "maxzoom": 14
                }),
            );
        }
    }

    if has_text_layer {
        report.push_coded(
            ConversionSeverity::Info,
            codes::COLLISION_ALGORITHM_DIFFERS,
            "layers",
            "Client MapLibre label placement & collision resolution differs from server tiny-skia/rstar authoritative rendering.",
        );
        report.push_coded(
            ConversionSeverity::Info,
            codes::CJK_LOCAL_IDEOGRAPH_RECOMMENDED,
            "glyphs",
            "Offline MapLibre clients should configure localIdeographFontFamily for CJK text while loading Latin PBF ranges from /fonts/{fontstack}/{range}.pbf.",
        );
    }

    let mut root = Map::new();
    root.insert("version".into(), json!(8));
    root.insert(
        "name".into(),
        Value::String(style.title.clone().unwrap_or_else(|| style.name.clone())),
    );
    root.insert("metadata".into(), Value::Object(metadata));
    if let Some(sp) = ext
        .sprite_url
        .or_else(|| has_sprite_ref.then(|| format!("/sprites/{}", style.name)))
    {
        root.insert("sprite".into(), Value::String(sp));
    }
    let glyphs = ext
        .glyphs_url
        .unwrap_or_else(|| "/fonts/{fontstack}/{range}.pbf".to_owned());
    root.insert("glyphs".into(), Value::String(glyphs));
    root.insert("sources".into(), Value::Object(sources));
    root.insert("layers".into(), Value::Array(layers));

    let mut doc = Value::Object(root);
    if let Some(rewrite_cfg) = &opts.rewrite {
        let rw_report = rewrite_maplibre_urls(&mut doc, rewrite_cfg);
        report.extend_from(rw_report);
    }

    let serialized = if opts.pretty {
        serde_json::to_string_pretty(&doc)
    } else {
        serde_json::to_string(&doc)
    }
    .map_err(|e| GsError::Style {
        message: format!("failed to serialize MapLibre Style JSON: {e}"),
    })?;

    Ok((serialized, report))
}

fn make_layer_id(rule_name: &str, sym_idx: usize, seq: usize) -> String {
    let sanitized: String = rule_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if sanitized.is_empty() {
        format!("layer-{seq}")
    } else if sym_idx == 0 {
        sanitized
    } else {
        format!("{sanitized}-{sym_idx}")
    }
}

fn attach_common_layer_props(
    obj: &mut Map<String, Value>,
    source_id: &str,
    source_layer: Option<&str>,
    filter: Option<&Value>,
    minzoom: Option<f64>,
    maxzoom: Option<f64>,
) {
    obj.insert("source".into(), Value::String(source_id.to_owned()));
    if let Some(sl) = source_layer {
        obj.insert("source-layer".into(), Value::String(sl.to_owned()));
    }
    if let Some(f) = filter {
        obj.insert("filter".into(), f.clone());
    }
    if let Some(minz) = minzoom {
        obj.insert("minzoom".into(), json!(round2(minz)));
    }
    if let Some(maxz) = maxzoom {
        obj.insert("maxzoom".into(), json!(round2(maxz)));
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn emit_background_layer(bg: &BackgroundSpec, report: &mut ConversionReport) -> Value {
    let mut paint = Map::new();
    if let Some(expr) = &bg.color_expr {
        paint.insert(
            "background-color".into(),
            emit_maplibre_expr(expr, "background/color", report),
        );
    } else if let Some(c) = bg.color {
        paint.insert("background-color".into(), Value::String(c.to_css()));
    }
    if (bg.opacity - 1.0).abs() > 1e-4 {
        paint.insert("background-opacity".into(), json!(bg.opacity));
    }
    if let Some(pat) = &bg.pattern {
        paint.insert("background-pattern".into(), Value::String(pat.clone()));
    }
    json!({
        "id": "background",
        "type": "background",
        "paint": paint
    })
}

#[allow(clippy::too_many_arguments)]
fn emit_polygon_layers(
    base_id: &str,
    source_id: &str,
    source_layer: Option<&str>,
    filter: Option<&Value>,
    minzoom: Option<f64>,
    maxzoom: Option<f64>,
    poly: &PolygonSpec,
    path: &str,
    report: &mut ConversionReport,
) -> Vec<Value> {
    let mut out = Vec::new();
    let mut paint = Map::new();

    if let Some(fill) = &poly.fill {
        if let Some(gf) = &fill.graphic_fill {
            let pat_name = gf
                .pattern_name
                .clone()
                .unwrap_or_else(|| format!("{base_id}-pattern"));
            paint.insert("fill-pattern".into(), Value::String(pat_name));
            report.push_coded(
                ConversionSeverity::Approximated,
                codes::GRAPHIC_FILL_APPROXIMATED,
                format!("{path}/Fill/GraphicFill"),
                "SLD GraphicFill approximated as MapLibre fill-pattern referencing packed sprite image.",
            );
        } else if let Some(expr) = &fill.color_expr {
            paint.insert(
                "fill-color".into(),
                emit_maplibre_expr(expr, &format!("{path}/Fill/color"), report),
            );
        } else if let Some(c) = fill.color {
            paint.insert("fill-color".into(), Value::String(c.to_css()));
        }
        if let Some(expr) = &fill.opacity_expr {
            paint.insert(
                "fill-opacity".into(),
                emit_maplibre_expr(expr, &format!("{path}/Fill/opacity"), report),
            );
        } else if (fill.opacity - 1.0).abs() > 1e-4 {
            paint.insert("fill-opacity".into(), json!(fill.opacity));
        }
    }

    // If stroke is simple 1px solid, use fill-outline-color; otherwise emit a dedicated companion line layer.
    let mut separate_outline = false;
    if let Some(stroke) = &poly.stroke {
        if stroke.dash_array.is_empty()
            && (stroke.width - 1.0).abs() < 0.05
            && stroke.width_expr.is_none()
            && stroke.color_expr.is_none()
        {
            paint.insert(
                "fill-outline-color".into(),
                Value::String(stroke.color.to_css()),
            );
        } else if stroke.width > 0.0 || stroke.width_expr.is_some() {
            separate_outline = true;
        }
    }

    let mut fill_obj = Map::new();
    fill_obj.insert("id".into(), Value::String(base_id.to_owned()));
    fill_obj.insert("type".into(), Value::String("fill".into()));
    attach_common_layer_props(
        &mut fill_obj,
        source_id,
        source_layer,
        filter,
        minzoom,
        maxzoom,
    );
    fill_obj.insert("paint".into(), Value::Object(paint));
    out.push(Value::Object(fill_obj));

    if separate_outline {
        if let Some(stroke) = &poly.stroke {
            let line = LineSpec {
                stroke: stroke.clone(),
                vendor_options: Default::default(),
            };
            out.extend(emit_line_layers(
                &format!("{base_id}-outline"),
                source_id,
                source_layer,
                filter,
                minzoom,
                maxzoom,
                &line,
                &format!("{path}/Stroke"),
                report,
            ));
        }
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn emit_line_layers(
    base_id: &str,
    source_id: &str,
    source_layer: Option<&str>,
    filter: Option<&Value>,
    minzoom: Option<f64>,
    maxzoom: Option<f64>,
    line: &LineSpec,
    path: &str,
    report: &mut ConversionReport,
) -> Vec<Value> {
    let mut strokes = vec![&line.stroke];
    strokes.extend(line.stroke.additional_strokes.iter());
    let mut out = Vec::new();

    for (idx, stroke) in strokes.into_iter().enumerate() {
        let mut paint = Map::new();
        let mut layout = Map::new();
        if let Some(expr) = &stroke.color_expr {
            paint.insert(
                "line-color".into(),
                emit_maplibre_expr(expr, &format!("{path}/color"), report),
            );
        } else {
            paint.insert("line-color".into(), Value::String(stroke.color.to_css()));
        }
        if let Some(expr) = &stroke.width_expr {
            paint.insert(
                "line-width".into(),
                emit_maplibre_expr(expr, &format!("{path}/width"), report),
            );
        } else {
            paint.insert("line-width".into(), json!(stroke.width));
        }
        if let Some(expr) = &stroke.opacity_expr {
            paint.insert(
                "line-opacity".into(),
                emit_maplibre_expr(expr, &format!("{path}/opacity"), report),
            );
        } else if (stroke.opacity - 1.0).abs() > 1e-4 {
            paint.insert("line-opacity".into(), json!(stroke.opacity));
        }
        if !stroke.dash_array.is_empty() {
            paint.insert("line-dasharray".into(), json!(stroke.dash_array));
        }
        if stroke.dash_offset.abs() > f32::EPSILON {
            report.push_coded(
                ConversionSeverity::Approximated,
                codes::DASH_OFFSET_UNSUPPORTED_IN_MAPLIBRE,
                format!("{path}/stroke-dashoffset"),
                format!(
                    "SLD stroke-dashoffset ({}) is not supported in MapLibre line layers and was omitted.",
                    stroke.dash_offset
                ),
            );
        }
        if stroke.perpendicular_offset.abs() > f32::EPSILON {
            paint.insert("line-offset".into(), json!(stroke.perpendicular_offset));
        }
        layout.insert(
            "line-cap".into(),
            Value::String(stroke.line_cap.as_str().to_owned()),
        );
        layout.insert(
            "line-join".into(),
            Value::String(stroke.line_join.as_str().to_owned()),
        );

        let id = if idx == 0 {
            base_id.to_owned()
        } else {
            format!("{base_id}-stroke-{idx}")
        };
        let mut obj = Map::new();
        obj.insert("id".into(), Value::String(id));
        obj.insert("type".into(), Value::String("line".into()));
        attach_common_layer_props(&mut obj, source_id, source_layer, filter, minzoom, maxzoom);
        obj.insert("layout".into(), Value::Object(layout));
        obj.insert("paint".into(), Value::Object(paint));
        out.push(Value::Object(obj));
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn emit_point_layer(
    base_id: &str,
    source_id: &str,
    source_layer: Option<&str>,
    filter: Option<&Value>,
    minzoom: Option<f64>,
    maxzoom: Option<f64>,
    g: &GraphicSpec,
    path: &str,
    report: &mut ConversionReport,
) -> Value {
    let mut obj = Map::new();
    obj.insert("id".into(), Value::String(base_id.to_owned()));

    match &g.mark {
        MarkKind::WellKnown(WellKnownMark::Circle) => {
            obj.insert("type".into(), Value::String("circle".into()));
            attach_common_layer_props(&mut obj, source_id, source_layer, filter, minzoom, maxzoom);
            let mut paint = Map::new();
            if let Some(expr) = &g.size_expr {
                paint.insert(
                    "circle-radius".into(),
                    emit_maplibre_expr(expr, &format!("{path}/size"), report),
                );
            } else {
                paint.insert("circle-radius".into(), json!(g.size / 2.0));
            }
            if let Some(fill) = &g.fill {
                if let Some(expr) = &fill.color_expr {
                    paint.insert(
                        "circle-color".into(),
                        emit_maplibre_expr(expr, &format!("{path}/fill"), report),
                    );
                } else if let Some(c) = fill.color {
                    paint.insert("circle-color".into(), Value::String(c.to_css()));
                }
                if (fill.opacity - 1.0).abs() > 1e-4 {
                    paint.insert("circle-opacity".into(), json!(fill.opacity));
                }
            }
            if let Some(stroke) = &g.stroke {
                paint.insert(
                    "circle-stroke-color".into(),
                    Value::String(stroke.color.to_css()),
                );
                paint.insert("circle-stroke-width".into(), json!(stroke.width));
                if (stroke.opacity - 1.0).abs() > 1e-4 {
                    paint.insert("circle-stroke-opacity".into(), json!(stroke.opacity));
                }
            }
            obj.insert("paint".into(), Value::Object(paint));
        }
        other => {
            obj.insert("type".into(), Value::String("symbol".into()));
            attach_common_layer_props(&mut obj, source_id, source_layer, filter, minzoom, maxzoom);
            let mut layout = Map::new();
            let icon_val = if let Some(expr) = &g.icon_expr {
                emit_maplibre_expr(expr, &format!("{path}/icon"), report)
            } else {
                let icon_name = match other {
                    MarkKind::WellKnown(wk) => format!("marker-{}", wk.as_str()),
                    MarkKind::Wkt(_) => {
                        report.push_coded(
                            ConversionSeverity::Approximated,
                            codes::WKT_MARK_APPROXIMATED,
                            path,
                            "SLD WKT geometry mark approximated as baked sprite icon reference in MapLibre.",
                        );
                        format!("wkt-mark-{base_id}")
                    }
                    MarkKind::SvgInline(_) => format!("inline-svg-{base_id}"),
                    MarkKind::ExternalImage { href, .. } => strip_icon_id(href),
                };
                Value::String(icon_name)
            };
            layout.insert("icon-image".into(), icon_val);
            layout.insert("icon-size".into(), json!(round2(f64::from(g.size) / 24.0)));
            if g.rotation_deg.abs() > f32::EPSILON {
                layout.insert("icon-rotate".into(), json!(g.rotation_deg));
            }
            obj.insert("layout".into(), Value::Object(layout));
            if (g.opacity - 1.0).abs() > 1e-4 {
                obj.insert("paint".into(), json!({ "icon-opacity": g.opacity }));
            }
        }
    }

    Value::Object(obj)
}

fn strip_icon_id(href: &str) -> String {
    let fname = href.rsplit('/').next().unwrap_or(href);
    fname
        .strip_suffix(".svg")
        .or_else(|| fname.strip_suffix(".png"))
        .unwrap_or(fname)
        .to_owned()
}

#[allow(clippy::too_many_arguments)]
fn emit_text_layer(
    base_id: &str,
    source_id: &str,
    source_layer: Option<&str>,
    filter: Option<&Value>,
    minzoom: Option<f64>,
    maxzoom: Option<f64>,
    t: &TextSpec,
    path: &str,
    report: &mut ConversionReport,
) -> Value {
    let mut obj = Map::new();
    obj.insert("id".into(), Value::String(base_id.to_owned()));
    obj.insert("type".into(), Value::String("symbol".into()));
    attach_common_layer_props(&mut obj, source_id, source_layer, filter, minzoom, maxzoom);

    let mut layout = Map::new();
    let mut paint = Map::new();

    layout.insert(
        "text-field".into(),
        emit_maplibre_expr(&t.label_expr, &format!("{path}/Label"), report),
    );
    layout.insert("text-font".into(), json!(t.font_family));
    if let Some(expr) = &t.font_size_expr {
        layout.insert(
            "text-size".into(),
            emit_maplibre_expr(expr, &format!("{path}/Font/size"), report),
        );
    } else {
        layout.insert("text-size".into(), json!(t.font_size));
    }

    if t.follow_line || matches!(t.placement, TextPlacement::Line(_)) {
        layout.insert("symbol-placement".into(), Value::String("line".into()));
    }
    if let TextPlacement::Point(pp) = &t.placement {
        if pp.displacement[0].abs() > f32::EPSILON || pp.displacement[1].abs() > f32::EPSILON {
            let em_x = round2(f64::from(pp.displacement[0] / t.font_size.max(1.0)));
            let em_y = round2(f64::from(pp.displacement[1] / t.font_size.max(1.0)));
            layout.insert("text-offset".into(), json!([em_x, em_y]));
        }
        layout.insert(
            "text-anchor".into(),
            Value::String(xy_to_maplibre_anchor(pp.anchor).into()),
        );
        if pp.rotation_deg.abs() > f32::EPSILON {
            layout.insert("text-rotate".into(), json!(pp.rotation_deg));
        }
    }

    if let Some(rep) = t.repeat {
        layout.insert("symbol-spacing".into(), json!(rep));
    }
    if let Some(aw) = t.auto_wrap {
        layout.insert(
            "text-max-width".into(),
            json!(round2(f64::from(aw / t.font_size.max(1.0)))),
        );
    }
    if let Some(sa) = t.space_around {
        layout.insert("text-padding".into(), json!(sa));
    }
    if let Some(cr) = t.conflict_resolution {
        layout.insert("text-allow-overlap".into(), Value::Bool(!cr));
    }
    if let Some(prio) = &t.priority_expr {
        layout.insert(
            "symbol-sort-key".into(),
            emit_maplibre_expr(prio, &format!("{path}/Priority"), report),
        );
    }

    if let Some(shield) = &t.shield {
        let icon_name = match &shield.graphic.mark {
            MarkKind::ExternalImage { href, .. } => strip_icon_id(href),
            MarkKind::WellKnown(wk) => format!("marker-{}", wk.as_str()),
            _ => format!("shield-{base_id}"),
        };
        layout.insert("icon-image".into(), Value::String(icon_name));
        layout.insert("icon-text-fit".into(), Value::String("both".into()));
        report.push_coded(
            ConversionSeverity::Approximated,
            codes::LABEL_SHIELD_APPROXIMATED,
            format!("{path}/Shield"),
            "SLD label graphic shield approximated via MapLibre icon-text-fit.",
        );
    }

    // Report vendor options that have no direct MapLibre equivalent.
    if t.group {
        report.push_coded(
            ConversionSeverity::Approximated,
            codes::VENDOR_OPTION_APPROXIMATED,
            format!("{path}/VendorOption[@name='group']"),
            "SLD VendorOption 'group' has no exact client MapLibre equivalent.",
        );
    }
    if t.max_displacement.is_some() {
        report.push_coded(
            ConversionSeverity::Approximated,
            codes::VENDOR_OPTION_APPROXIMATED,
            format!("{path}/VendorOption[@name='maxDisplacement']"),
            "SLD VendorOption 'maxDisplacement' has no direct MapLibre symbol equivalent.",
        );
    }
    if t.goodness_of_fit.is_some() || t.partials.is_some() || t.label_all_group.is_some() {
        report.push_coded(
            ConversionSeverity::Unsupported,
            codes::VENDOR_OPTION_UNSUPPORTED,
            format!("{path}/VendorOption"),
            "SLD vendor options (goodnessOfFit/partials/labelAllGroup) are server-render only.",
        );
    }

    if let Some(expr) = &t.fill_color_expr {
        paint.insert(
            "text-color".into(),
            emit_maplibre_expr(expr, &format!("{path}/Fill"), report),
        );
    } else {
        paint.insert("text-color".into(), Value::String(t.fill_color.to_css()));
    }
    if (t.fill_opacity - 1.0).abs() > 1e-4 {
        paint.insert("text-opacity".into(), json!(t.fill_opacity));
    }
    if let Some(halo) = &t.halo {
        paint.insert(
            "text-halo-color".into(),
            Value::String(halo.color.with_alpha(halo.opacity).to_css()),
        );
        paint.insert("text-halo-width".into(), json!(halo.radius));
    }

    obj.insert("layout".into(), Value::Object(layout));
    obj.insert("paint".into(), Value::Object(paint));
    Value::Object(obj)
}

fn xy_to_maplibre_anchor(anchor: [f32; 2]) -> &'static str {
    let x = anchor[0];
    let y = anchor[1];
    match (x < 0.25, x > 0.75, y < 0.25, y > 0.75) {
        (true, _, true, _) => "bottom-left",
        (false, true, true, _) => "bottom-right",
        (true, _, _, true) => "top-left",
        (false, true, _, true) => "top-right",
        (true, _, _, _) => "left",
        (false, true, _, _) => "right",
        (_, _, true, _) => "bottom",
        (_, _, _, true) => "top",
        _ => "center",
    }
}

fn emit_raster_layer(
    base_id: &str,
    source_id: &str,
    minzoom: Option<f64>,
    maxzoom: Option<f64>,
    r: &RasterSpec,
    path: &str,
    report: &mut ConversionReport,
) -> Value {
    if r.color_map.is_some() {
        report.push_coded(
            ConversionSeverity::Unsupported,
            codes::RASTER_COLORMAP_UNSUPPORTED_IN_MAPLIBRE,
            format!("{path}/ColorMap"),
            "Dynamic SLD Raster ColorMap cannot be natively expressed in MapLibre raster layers; saved in geoserver-rs:colormap metadata for server-side WMS/OGC API Maps rendering.",
        );
    }
    if r.channel_selection.is_some() {
        report.push_coded(
            ConversionSeverity::Unsupported,
            codes::RASTER_CHANNEL_SELECTION_SERVER_ONLY,
            format!("{path}/ChannelSelection"),
            "SLD Raster ChannelSelection is server-only and cannot be applied client-side in MapLibre.",
        );
    }
    if r.contrast_enhancement.is_some() {
        report.push_coded(
            ConversionSeverity::Unsupported,
            codes::RASTER_CONTRAST_ENHANCEMENT_SERVER_ONLY,
            format!("{path}/ContrastEnhancement"),
            "SLD Raster ContrastEnhancement is server-only and cannot be applied client-side in MapLibre.",
        );
    }

    let mut obj = Map::new();
    obj.insert("id".into(), Value::String(base_id.to_owned()));

    if let Some(sr) = &r.shaded_relief {
        if r.color_map.is_none() {
            report.push_coded(
                ConversionSeverity::Approximated,
                codes::HILLSHADE_APPROXIMATED,
                format!("{path}/ShadedRelief"),
                "SLD ShadedRelief approximated as MapLibre hillshade layer.",
            );
            obj.insert("type".into(), Value::String("hillshade".into()));
            attach_common_layer_props(&mut obj, source_id, None, None, minzoom, maxzoom);
            obj.insert(
                "paint".into(),
                json!({
                    "hillshade-illumination-direction": sr.azimuth_deg.unwrap_or(315.0),
                    "hillshade-exaggeration": sr.relief_factor.clamp(0.0, 1.0)
                }),
            );
            return Value::Object(obj);
        }
        report.push_coded(
            ConversionSeverity::Approximated,
            codes::HILLSHADE_APPROXIMATED,
            format!("{path}/ShadedRelief"),
            "SLD combined ColorMap + ShadedRelief exported as MapLibre raster layer (apply relief server-side via WMS).",
        );
    }

    obj.insert("type".into(), Value::String("raster".into()));
    attach_common_layer_props(&mut obj, source_id, None, None, minzoom, maxzoom);
    let mut paint = Map::new();
    paint.insert("raster-opacity".into(), json!(r.opacity));
    if let Some(bmin) = r.brightness_min {
        paint.insert("raster-brightness-min".into(), json!(bmin));
    }
    if let Some(bmax) = r.brightness_max {
        paint.insert("raster-brightness-max".into(), json!(bmax));
    }
    if let Some(sat) = r.saturation {
        paint.insert("raster-saturation".into(), json!(sat));
    }
    if let Some(con) = r.contrast {
        paint.insert("raster-contrast".into(), json!(con));
    }
    if let Some(res) = &r.resampling {
        paint.insert("raster-resampling".into(), Value::String(res.clone()));
    }
    obj.insert("paint".into(), Value::Object(paint));
    Value::Object(obj)
}

#[allow(clippy::too_many_arguments)]
fn emit_heatmap_layer(
    base_id: &str,
    source_id: &str,
    source_layer: Option<&str>,
    filter: Option<&Value>,
    minzoom: Option<f64>,
    maxzoom: Option<f64>,
    hm: &HeatmapSpec,
    path: &str,
    report: &mut ConversionReport,
) -> Value {
    let mut obj = Map::new();
    obj.insert("id".into(), Value::String(base_id.to_owned()));
    obj.insert("type".into(), Value::String("heatmap".into()));
    attach_common_layer_props(&mut obj, source_id, source_layer, filter, minzoom, maxzoom);
    let mut paint = Map::new();
    if let Some(w) = &hm.weight {
        paint.insert(
            "heatmap-weight".into(),
            emit_maplibre_expr(w, &format!("{path}/weight"), report),
        );
    }
    if let Some(i) = &hm.intensity {
        paint.insert(
            "heatmap-intensity".into(),
            emit_maplibre_expr(i, &format!("{path}/intensity"), report),
        );
    }
    if let Some(c) = &hm.color {
        paint.insert(
            "heatmap-color".into(),
            emit_maplibre_expr(c, &format!("{path}/color"), report),
        );
    }
    if let Some(r) = &hm.radius {
        paint.insert(
            "heatmap-radius".into(),
            emit_maplibre_expr(r, &format!("{path}/radius"), report),
        );
    }
    paint.insert("heatmap-opacity".into(), json!(hm.opacity));
    obj.insert("paint".into(), Value::Object(paint));
    Value::Object(obj)
}

#[allow(clippy::too_many_arguments)]
fn emit_fill_extrusion_layer(
    base_id: &str,
    source_id: &str,
    source_layer: Option<&str>,
    filter: Option<&Value>,
    minzoom: Option<f64>,
    maxzoom: Option<f64>,
    fe: &FillExtrusionSpec,
    path: &str,
    report: &mut ConversionReport,
) -> Value {
    let mut obj = Map::new();
    obj.insert("id".into(), Value::String(base_id.to_owned()));
    obj.insert("type".into(), Value::String("fill-extrusion".into()));
    attach_common_layer_props(&mut obj, source_id, source_layer, filter, minzoom, maxzoom);
    let mut paint = Map::new();
    if let Some(expr) = &fe.fill.color_expr {
        paint.insert(
            "fill-extrusion-color".into(),
            emit_maplibre_expr(expr, &format!("{path}/color"), report),
        );
    } else if let Some(c) = fe.fill.color {
        paint.insert("fill-extrusion-color".into(), Value::String(c.to_css()));
    }
    paint.insert("fill-extrusion-opacity".into(), json!(fe.fill.opacity));
    if let Some(h) = &fe.height {
        paint.insert(
            "fill-extrusion-height".into(),
            emit_maplibre_expr(h, &format!("{path}/height"), report),
        );
    }
    if let Some(b) = &fe.base {
        paint.insert(
            "fill-extrusion-base".into(),
            emit_maplibre_expr(b, &format!("{path}/base"), report),
        );
    }
    obj.insert("paint".into(), Value::Object(paint));
    Value::Object(obj)
}

fn colormap_to_metadata_json(cm: &ColorMapSpec) -> Value {
    let stops: Vec<Value> = cm
        .entries
        .iter()
        .map(|e| {
            let mut m = Map::new();
            m.insert("value".into(), json!(e.quantity));
            m.insert("color".into(), Value::String(e.color.to_hex()));
            m.insert("opacity".into(), json!(e.opacity));
            if let Some(lbl) = &e.label {
                m.insert("label".into(), Value::String(lbl.clone()));
            }
            Value::Object(m)
        })
        .collect();
    let mut obj = Map::new();
    obj.insert("type".into(), Value::String(cm.kind.as_str().to_owned()));
    if let Some(nd) = cm.nodata {
        obj.insert("nodata".into(), json!(nd));
    }
    obj.insert("stops".into(), Value::Array(stops));
    Value::Object(obj)
}
