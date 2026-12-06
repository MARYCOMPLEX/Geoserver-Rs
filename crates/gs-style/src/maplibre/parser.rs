//! Clean-room MapLibre Style Specification v8 JSON parser (`MBS-01`, `MBS-02`, `MBS-03`, `MBS-08`).

use crate::diagnostics::codes;
use crate::ir::{
    project_rich_to_core_symbolizer, BackgroundSpec, ColorMapEntry, ColorMapSpec, ColorMapType,
    FillExtrusionSpec, FillSpec, FontWeight, GraphicFillSpec, GraphicSpec, HeatmapSpec, LineCap,
    LineJoin, LinePlacement, LineSpec, MarkKind, PointPlacement, PolygonSpec, RasterSpec,
    RenderingTransform, RichPassData, RichRuleData, RichSymbolizer, ShadedReliefSpec,
    ShieldResizeMode, SourceKind, SourceSpec, StrokeSpec, StyleExpr, StyleExtensions, TextHalo,
    TextPlacement, TextShield, TextSpec, WellKnownMark, LOCAL_IDEOGRAPH_FONT_META_KEY,
};
use crate::maplibre::expr::{parse_maplibre_expr, parse_maplibre_filter};
use crate::scale::{zoom_range_to_scale_range, ScaleConversionConfig};
use crate::{
    ConversionReport, ConversionSeverity, FeatureTypeStyleIr, RgbaColor, ScaleRange, StyleFormat,
    StyleIR, StyleRule,
};
use gs_kernel::{GsError, GsResult};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Maximum raw MapLibre Style JSON input size (4 MiB).
pub const MAX_MAPLIBRE_STYLE_BYTES: usize = 4 * 1024 * 1024;

/// Parse a MapLibre Style Spec v8 JSON document into [`StyleIR`] and [`ConversionReport`].
pub fn parse_maplibre(raw: &str) -> GsResult<(StyleIR, ConversionReport)> {
    parse_maplibre_with_scale_config(raw, &ScaleConversionConfig::maplibre_512())
}

/// Parse a MapLibre Style Spec v8 JSON document using an explicit [`ScaleConversionConfig`].
pub fn parse_maplibre_with_scale_config(
    raw: &str,
    scale_cfg: &ScaleConversionConfig,
) -> GsResult<(StyleIR, ConversionReport)> {
    if raw.len() > MAX_MAPLIBRE_STYLE_BYTES {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: MAX_MAPLIBRE_STYLE_BYTES as u64,
        });
    }

    let doc: Value = serde_json::from_str(raw).map_err(|e| GsError::Style {
        message: format!(
            "invalid MapLibre JSON at line {}, col {}: {e}",
            e.line(),
            e.column()
        ),
    })?;

    let root = doc.as_object().ok_or_else(|| GsError::Style {
        message: "MapLibre Style JSON root must be a JSON object".into(),
    })?;

    let version = root.get("version").and_then(Value::as_u64).unwrap_or(0);
    if version != 8 {
        return Err(GsError::Style {
            message: format!("unsupported MapLibre Style Spec version '{version}' (expected 8)"),
        });
    }

    let mut report = ConversionReport::new(Some(StyleFormat::MaplibreJson), None);
    let name = root
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("maplibre_style")
        .to_owned();

    let mut metadata: BTreeMap<String, Value> = BTreeMap::new();
    let mut metadata_colormap: Option<ColorMapSpec> = None;
    let mut local_ideograph_font_family: Option<String> = None;

    if let Some(meta_obj) = root.get("metadata").and_then(Value::as_object) {
        for (k, v) in meta_obj {
            if k == "geoserver-rs:colormap" {
                metadata_colormap = parse_metadata_colormap(v);
            }
            if k == LOCAL_IDEOGRAPH_FONT_META_KEY {
                local_ideograph_font_family = v.as_str().map(str::to_owned);
            }
            metadata.insert(k.clone(), v.clone());
        }
    }

    let sprite_url = root
        .get("sprite")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let glyphs_url = root
        .get("glyphs")
        .and_then(Value::as_str)
        .map(str::to_owned);

    let mut sources = BTreeMap::new();
    if let Some(src_map) = root.get("sources").and_then(Value::as_object) {
        for (src_id, src_val) in src_map {
            if let Some(spec) = parse_source(src_val) {
                sources.insert(src_id.clone(), spec);
            }
        }
    }

    let layers = root
        .get("layers")
        .and_then(Value::as_array)
        .ok_or_else(|| GsError::Style {
            message: "MapLibre Style JSON is missing required 'layers' array".into(),
        })?;

    let mut background: Option<BackgroundSpec> = None;
    let mut feature_type_styles: Vec<FeatureTypeStyleIr> = Vec::new();
    let mut rich_passes: Vec<RichPassData> = Vec::new();

    for (idx, layer_val) in layers.iter().enumerate() {
        let Some(layer) = layer_val.as_object() else {
            continue;
        };
        let layer_id = layer
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("unnamed")
            .to_owned();
        let layer_type = layer
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let layer_path = format!("layers[{idx}]({layer_id})");

        let paint = layer.get("paint").and_then(Value::as_object);
        let layout = layer.get("layout").and_then(Value::as_object);

        let minzoom = layer.get("minzoom").and_then(Value::as_f64);
        let maxzoom = layer.get("maxzoom").and_then(Value::as_f64);
        let scale_range = if minzoom.is_some() || maxzoom.is_some() {
            report.push_coded(
                ConversionSeverity::Approximated,
                codes::SCALE_LATITUDE_DEPENDENT,
                format!("{layer_path}/zoom"),
                format!(
                    "Converted MapLibre zoom bounds (minzoom={minzoom:?}, maxzoom={maxzoom:?}) to OGC ScaleRange ({}px tile, equator reference); scale varies with cos(lat) in Web Mercator.",
                    scale_cfg.tile_size_px
                ),
            );
            zoom_range_to_scale_range(minzoom, maxzoom, scale_cfg)
        } else {
            ScaleRange::default()
        };

        let filter = layer
            .get("filter")
            .and_then(|f| parse_maplibre_filter(f, &format!("{layer_path}/filter"), &mut report));
        let source_id = layer
            .get("source")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let source_layer = layer
            .get("source-layer")
            .and_then(Value::as_str)
            .map(str::to_owned);

        let mut render_transform: Option<Value> = None;
        let mut rich_syms: Vec<RichSymbolizer> = Vec::new();

        match layer_type {
            "background" => {
                let bg = parse_background_layer(paint, &layer_path, &mut report);
                background = Some(bg);
                continue;
            }
            "fill" => {
                let poly = parse_fill_layer(paint, &layer_path, &mut report);
                rich_syms.push(RichSymbolizer::Polygon(poly));
            }
            "line" => {
                let line = parse_line_layer(paint, layout, &layer_path, &mut report);
                rich_syms.push(RichSymbolizer::Line(line));
            }
            "circle" => {
                let pt = parse_circle_layer(paint, &layer_path, &mut report);
                rich_syms.push(RichSymbolizer::Point(pt));
            }
            "symbol" => {
                let (pt_opt, txt_opt) =
                    parse_symbol_layer(paint, layout, &layer_path, &mut report);
                if let Some(pt) = pt_opt {
                    rich_syms.push(RichSymbolizer::Point(pt));
                }
                if let Some(txt) = txt_opt {
                    rich_syms.push(RichSymbolizer::Text(txt));
                }
            }
            "raster" => {
                let mut r = parse_raster_layer(paint);
                if r.color_map.is_none() {
                    r.color_map = metadata_colormap.clone();
                }
                rich_syms.push(RichSymbolizer::Raster(r));
            }
            "hillshade" => {
                let r = parse_hillshade_layer(paint);
                report.push_coded(
                    ConversionSeverity::Approximated,
                    codes::HILLSHADE_APPROXIMATED,
                    &layer_path,
                    "MapLibre hillshade layer mapped to RasterSymbolizer ShadedRelief (approximate illumination model).",
                );
                rich_syms.push(RichSymbolizer::Raster(r));
            }
            "heatmap" => {
                let hm = parse_heatmap_layer(paint, &layer_path, &mut report);
                let mut params = BTreeMap::new();
                if let Some(rad) = hm
                    .radius
                    .as_ref()
                    .and_then(StyleExpr::static_fallback)
                    .and_then(|v| v.as_f64())
                {
                    params.insert("radiusPixels".into(), json!(rad));
                }
                if let Some(intensity) = hm
                    .intensity
                    .as_ref()
                    .and_then(StyleExpr::static_fallback)
                    .and_then(|v| v.as_f64())
                {
                    params.insert("intensity".into(), json!(intensity));
                }
                let rt = RenderingTransform {
                    process_id: "vec:Heatmap".into(),
                    params,
                };
                render_transform = serde_json::to_value(rt).ok();
                report.push_coded(
                    ConversionSeverity::Approximated,
                    codes::HEATMAP_APPROXIMATED,
                    &layer_path,
                    "MapLibre heatmap layer approximated using RenderingTransform 'vec:Heatmap'.",
                );
                rich_syms.push(RichSymbolizer::Heatmap(hm));
            }
            "fill-extrusion" => {
                let fe = parse_fill_extrusion_layer(paint, &layer_path, &mut report);
                report.push_coded(
                    ConversionSeverity::Approximated,
                    codes::FILL_EXTRUSION_DOWNGRADED,
                    &layer_path,
                    "MapLibre fill-extrusion (3D buildings) downgraded to 2D flat PolygonSymbolizer for server-side CPU rendering.",
                );
                rich_syms.push(RichSymbolizer::FillExtrusion(fe));
            }
            other => {
                report.push_coded(
                    ConversionSeverity::Unsupported,
                    codes::UNSUPPORTED_MAPLIBRE_LAYER,
                    &layer_path,
                    format!("Unsupported MapLibre layer type '{other}' skipped."),
                );
                continue;
            }
        }

        let core_syms = rich_syms
            .iter()
            .filter_map(project_rich_to_core_symbolizer)
            .collect();

        let rule = StyleRule {
            name: layer_id.clone(),
            title: Some(layer_id.clone()),
            filter,
            else_filter: false,
            scale_range,
            symbolizers: core_syms,
        };
        let rich_rule = RichRuleData {
            source_id,
            source_layer,
            minzoom,
            maxzoom,
            rich_symbolizers: rich_syms,
        };

        feature_type_styles.push(FeatureTypeStyleIr {
            name: Some(layer_id),
            rules: vec![rule],
            render_transform,
        });
        rich_passes.push(RichPassData {
            rules: vec![rich_rule],
        });
    }

    let mut style = StyleIR {
        name: name.clone(),
        title: Some(name),
        abstract_text: None,
        feature_type_styles,
        metadata,
    };

    let ext = StyleExtensions {
        named_layer: sources.keys().next().cloned(),
        is_user_layer: false,
        sprite_url,
        glyphs_url,
        local_ideograph_font_family,
        background,
        sources,
        passes: rich_passes,
    };
    style.set_extensions(&ext);

    Ok((style, report))
}

fn parse_source(val: &Value) -> Option<SourceSpec> {
    let obj = val.as_object()?;
    let kind = match obj.get("type").and_then(Value::as_str)? {
        "vector" => SourceKind::Vector,
        "raster" => SourceKind::Raster,
        "raster-dem" => SourceKind::RasterDem,
        "geojson" => SourceKind::Geojson,
        "image" => SourceKind::Image,
        "video" => SourceKind::Video,
        _ => return None,
    };
    let tiles = obj
        .get("tiles")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some(SourceSpec {
        kind,
        url: obj.get("url").and_then(Value::as_str).map(str::to_owned),
        tiles,
        data: obj.get("data").cloned(),
        tile_size: obj
            .get("tileSize")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok()),
        minzoom: obj
            .get("minzoom")
            .and_then(Value::as_u64)
            .and_then(|v| u8::try_from(v).ok()),
        maxzoom: obj
            .get("maxzoom")
            .and_then(Value::as_u64)
            .and_then(|v| u8::try_from(v).ok()),
        attribution: obj
            .get("attribution")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

fn parse_background_layer(
    paint: Option<&serde_json::Map<String, Value>>,
    path: &str,
    report: &mut ConversionReport,
) -> BackgroundSpec {
    let color_expr = paint
        .and_then(|p| p.get("background-color"))
        .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/background-color"), report));
    let color = color_expr
        .as_ref()
        .and_then(StyleExpr::static_fallback)
        .and_then(|v| v.as_color());
    let opacity = paint
        .and_then(|p| p.get("background-opacity"))
        .and_then(Value::as_f64)
        .map_or(1.0, |v| (v as f32).clamp(0.0, 1.0));
    let pattern = paint
        .and_then(|p| p.get("background-pattern"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    BackgroundSpec {
        color,
        color_expr: color_expr.filter(|e| !matches!(e, StyleExpr::Literal(_))),
        opacity,
        pattern,
    }
}

fn parse_fill_layer(
    paint: Option<&serde_json::Map<String, Value>>,
    path: &str,
    report: &mut ConversionReport,
) -> PolygonSpec {
    let color_expr = paint
        .and_then(|p| p.get("fill-color"))
        .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/fill-color"), report));
    let color = color_expr
        .as_ref()
        .and_then(StyleExpr::static_fallback)
        .and_then(|v| v.as_color())
        .or(Some(RgbaColor::BLACK));
    let opacity_expr = paint
        .and_then(|p| p.get("fill-opacity"))
        .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/fill-opacity"), report));
    let opacity = opacity_expr
        .as_ref()
        .and_then(StyleExpr::static_fallback)
        .and_then(|v| v.as_f64())
        .map_or(1.0, |v| (v as f32).clamp(0.0, 1.0));

    let graphic_fill = paint
        .and_then(|p| p.get("fill-pattern"))
        .and_then(Value::as_str)
        .map(|pat| GraphicFillSpec {
            graphic: Box::new(GraphicSpec {
                mark: MarkKind::ExternalImage {
                    href: pat.to_owned(),
                    format: Some("image/png".into()),
                },
                size: 16.0,
                size_expr: None,
                opacity: 1.0,
                rotation_deg: 0.0,
                rotation_expr: None,
                fill: None,
                stroke: None,
                anchor: [0.5, 0.5],
                displacement: [0.0, 0.0],
                icon_expr: None,
            }),
            pattern_name: Some(pat.to_owned()),
            spacing: None,
            explicit_size: None,
        });

    let fill = Some(FillSpec {
        color,
        color_expr: color_expr.filter(|e| !matches!(e, StyleExpr::Literal(_))),
        opacity,
        opacity_expr: opacity_expr.filter(|e| !matches!(e, StyleExpr::Literal(_))),
        graphic_fill,
    });

    let stroke = paint.and_then(|p| p.get("fill-outline-color")).map(|v| {
        let expr = parse_maplibre_expr(v, &format!("{path}/paint/fill-outline-color"), report);
        let c = expr
            .static_fallback()
            .and_then(|sv| sv.as_color())
            .unwrap_or(RgbaColor::BLACK);
        StrokeSpec {
            color: c,
            color_expr: if matches!(expr, StyleExpr::Literal(_)) {
                None
            } else {
                Some(expr)
            },
            width: 1.0,
            ..StrokeSpec::default()
        }
    });

    PolygonSpec {
        fill,
        stroke,
        perpendicular_offset: 0.0,
        displacement: [0.0, 0.0],
        vendor_options: BTreeMap::new(),
    }
}

fn parse_line_layer(
    paint: Option<&serde_json::Map<String, Value>>,
    layout: Option<&serde_json::Map<String, Value>>,
    path: &str,
    report: &mut ConversionReport,
) -> LineSpec {
    let color_expr = paint
        .and_then(|p| p.get("line-color"))
        .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/line-color"), report));
    let color = color_expr
        .as_ref()
        .and_then(StyleExpr::static_fallback)
        .and_then(|v| v.as_color())
        .unwrap_or(RgbaColor::BLACK);

    let width_expr = paint
        .and_then(|p| p.get("line-width"))
        .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/line-width"), report));
    let width = width_expr
        .as_ref()
        .and_then(StyleExpr::static_fallback)
        .and_then(|v| v.as_f64())
        .map_or(1.0, |v| (v as f32).max(0.0));

    let opacity_expr = paint
        .and_then(|p| p.get("line-opacity"))
        .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/line-opacity"), report));
    let opacity = opacity_expr
        .as_ref()
        .and_then(StyleExpr::static_fallback)
        .and_then(|v| v.as_f64())
        .map_or(1.0, |v| (v as f32).clamp(0.0, 1.0));

    let dash_array = paint
        .and_then(|p| p.get("line-dasharray"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_f64)
                .map(|n| (n as f32).max(0.0))
                .collect()
        })
        .unwrap_or_default();

    let perpendicular_offset = paint
        .and_then(|p| p.get("line-offset"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;

    let line_cap = layout
        .and_then(|l| l.get("line-cap"))
        .and_then(Value::as_str)
        .map(LineCap::from_name)
        .unwrap_or_default();

    let line_join = layout
        .and_then(|l| l.get("line-join"))
        .and_then(Value::as_str)
        .map(LineJoin::from_name)
        .unwrap_or_default();

    LineSpec {
        stroke: StrokeSpec {
            color,
            color_expr: color_expr.filter(|e| !matches!(e, StyleExpr::Literal(_))),
            width,
            width_expr: width_expr.filter(|e| !matches!(e, StyleExpr::Literal(_))),
            opacity,
            opacity_expr: opacity_expr.filter(|e| !matches!(e, StyleExpr::Literal(_))),
            line_cap,
            line_join,
            dash_array,
            dash_offset: 0.0,
            perpendicular_offset,
            graphic_stroke: None,
            additional_strokes: Vec::new(),
        },
        vendor_options: BTreeMap::new(),
    }
}

fn parse_circle_layer(
    paint: Option<&serde_json::Map<String, Value>>,
    path: &str,
    report: &mut ConversionReport,
) -> GraphicSpec {
    let radius_expr = paint
        .and_then(|p| p.get("circle-radius"))
        .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/circle-radius"), report));
    let radius = radius_expr
        .as_ref()
        .and_then(StyleExpr::static_fallback)
        .and_then(|v| v.as_f64())
        .unwrap_or(5.0) as f32;
    let size = (radius * 2.0).max(0.0);

    let color_expr = paint
        .and_then(|p| p.get("circle-color"))
        .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/circle-color"), report));
    let fill_color = color_expr
        .as_ref()
        .and_then(StyleExpr::static_fallback)
        .and_then(|v| v.as_color())
        .unwrap_or(RgbaColor::BLACK);
    let fill_opacity = paint
        .and_then(|p| p.get("circle-opacity"))
        .and_then(Value::as_f64)
        .map_or(1.0, |v| (v as f32).clamp(0.0, 1.0));

    let stroke = paint
        .and_then(|p| p.get("circle-stroke-color"))
        .map(|v| {
            let expr = parse_maplibre_expr(v, &format!("{path}/paint/circle-stroke-color"), report);
            let sc = expr
                .static_fallback()
                .and_then(|sv| sv.as_color())
                .unwrap_or(RgbaColor::WHITE);
            let sw = paint
                .and_then(|p| p.get("circle-stroke-width"))
                .and_then(Value::as_f64)
                .unwrap_or(1.0) as f32;
            let so = paint
                .and_then(|p| p.get("circle-stroke-opacity"))
                .and_then(Value::as_f64)
                .map_or(1.0, |n| (n as f32).clamp(0.0, 1.0));
            StrokeSpec {
                color: sc,
                color_expr: if matches!(expr, StyleExpr::Literal(_)) {
                    None
                } else {
                    Some(expr)
                },
                width: sw.max(0.0),
                opacity: so,
                ..StrokeSpec::default()
            }
        });

    GraphicSpec {
        mark: MarkKind::WellKnown(WellKnownMark::Circle),
        size,
        size_expr: radius_expr.filter(|e| !matches!(e, StyleExpr::Literal(_))),
        opacity: fill_opacity,
        rotation_deg: 0.0,
        rotation_expr: None,
        fill: Some(FillSpec {
            color: Some(fill_color),
            color_expr: color_expr.filter(|e| !matches!(e, StyleExpr::Literal(_))),
            opacity: fill_opacity,
            opacity_expr: None,
            graphic_fill: None,
        }),
        stroke,
        anchor: [0.5, 0.5],
        displacement: [0.0, 0.0],
        icon_expr: None,
    }
}

fn parse_symbol_layer(
    paint: Option<&serde_json::Map<String, Value>>,
    layout: Option<&serde_json::Map<String, Value>>,
    path: &str,
    report: &mut ConversionReport,
) -> (Option<GraphicSpec>, Option<TextSpec>) {
    let icon_spec = layout.and_then(|l| l.get("icon-image")).map(|v| {
        let icon_expr = parse_maplibre_expr(v, &format!("{path}/layout/icon-image"), report);
        let href = icon_expr
            .static_fallback()
            .and_then(|sv| sv.as_string())
            .unwrap_or_default();
        let icon_size = layout
            .and_then(|l| l.get("icon-size"))
            .and_then(Value::as_f64)
            .unwrap_or(1.0) as f32;
        let rot = layout
            .and_then(|l| l.get("icon-rotate"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32;
        let opacity = paint
            .and_then(|p| p.get("icon-opacity"))
            .and_then(Value::as_f64)
            .map_or(1.0, |n| (n as f32).clamp(0.0, 1.0));
        GraphicSpec {
            mark: MarkKind::ExternalImage {
                href,
                format: Some("image/svg+xml".into()),
            },
            size: (icon_size * 24.0).max(1.0),
            size_expr: None,
            opacity,
            rotation_deg: rot,
            rotation_expr: None,
            fill: None,
            stroke: None,
            anchor: [0.5, 0.5],
            displacement: [0.0, 0.0],
            icon_expr: if matches!(icon_expr, StyleExpr::Literal(_)) {
                None
            } else {
                Some(icon_expr)
            },
        }
    });

    let text_spec = layout.and_then(|l| l.get("text-field")).map(|v| {
        let label_expr = parse_maplibre_expr(v, &format!("{path}/layout/text-field"), report);
        let font_family: Vec<String> = layout
            .and_then(|l| l.get("text-font"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .filter(|v: &Vec<String>| !v.is_empty())
            .unwrap_or_else(|| vec!["Noto Sans Regular".to_owned()]);
        let font_weight = if font_family
            .iter()
            .any(|f| f.to_ascii_lowercase().contains("bold"))
        {
            FontWeight::Bold
        } else {
            FontWeight::Normal
        };

        let size_expr = layout
            .and_then(|l| l.get("text-size"))
            .map(|s| parse_maplibre_expr(s, &format!("{path}/layout/text-size"), report));
        let font_size = size_expr
            .as_ref()
            .and_then(StyleExpr::static_fallback)
            .and_then(|sv| sv.as_f64())
            .unwrap_or(12.0) as f32;

        let color_expr = paint
            .and_then(|p| p.get("text-color"))
            .map(|c| parse_maplibre_expr(c, &format!("{path}/paint/text-color"), report));
        let fill_color = color_expr
            .as_ref()
            .and_then(StyleExpr::static_fallback)
            .and_then(|sv| sv.as_color())
            .unwrap_or(RgbaColor::BLACK);
        let fill_opacity = paint
            .and_then(|p| p.get("text-opacity"))
            .and_then(Value::as_f64)
            .map_or(1.0, |n| (n as f32).clamp(0.0, 1.0));

        let halo = paint.and_then(|p| p.get("text-halo-color")).map(|hc| {
            let hc_expr = parse_maplibre_expr(hc, &format!("{path}/paint/text-halo-color"), report);
            let color = hc_expr
                .static_fallback()
                .and_then(|sv| sv.as_color())
                .unwrap_or(RgbaColor::WHITE);
            let radius = paint
                .and_then(|p| p.get("text-halo-width"))
                .and_then(Value::as_f64)
                .unwrap_or(1.0) as f32;
            TextHalo {
                color,
                opacity: color.a,
                radius: radius.max(0.0),
            }
        });

        let follow_line = layout
            .and_then(|l| l.get("symbol-placement"))
            .and_then(Value::as_str)
            .is_some_and(|p| p == "line" || p == "line-center");

        let repeat = layout
            .and_then(|l| l.get("symbol-spacing"))
            .and_then(Value::as_f64)
            .map(|n| n as f32);

        let auto_wrap = layout
            .and_then(|l| l.get("text-max-width"))
            .and_then(Value::as_f64)
            .map(|ems| (ems as f32) * font_size);

        let space_around = layout
            .and_then(|l| l.get("text-padding"))
            .and_then(Value::as_f64)
            .map(|n| n as f32);

        let priority_expr = layout
            .and_then(|l| l.get("symbol-sort-key"))
            .map(|sk| parse_maplibre_expr(sk, &format!("{path}/layout/symbol-sort-key"), report));

        let anchor = layout
            .and_then(|l| l.get("text-anchor"))
            .and_then(Value::as_str)
            .map(maplibre_anchor_to_xy)
            .unwrap_or([0.5, 0.5]);

        let displacement = layout
            .and_then(|l| l.get("text-offset"))
            .and_then(Value::as_array)
            .filter(|a| a.len() >= 2)
            .map(|a| {
                [
                    (a[0].as_f64().unwrap_or(0.0) as f32) * font_size,
                    (a[1].as_f64().unwrap_or(0.0) as f32) * font_size,
                ]
            })
            .unwrap_or([0.0, 0.0]);

        let rotation_deg = layout
            .and_then(|l| l.get("text-rotate"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32;

        let placement = if follow_line {
            TextPlacement::Line(LinePlacement {
                is_repeated: repeat.is_some(),
                gap: repeat.unwrap_or(0.0),
                ..LinePlacement::default()
            })
        } else {
            TextPlacement::Point(PointPlacement {
                anchor,
                displacement,
                rotation_deg,
            })
        };

        let shield = layout
            .and_then(|l| l.get("icon-text-fit"))
            .and_then(Value::as_str)
            .filter(|fit| *fit != "none")
            .and_then(|fit| {
                icon_spec.clone().map(|graphic| TextShield {
                    graphic,
                    margin: [2.0, 4.0, 2.0, 4.0],
                    resize_mode: if fit == "both" {
                        ShieldResizeMode::Stretch
                    } else {
                        ShieldResizeMode::Proportional
                    },
                })
            });

        TextSpec {
            label_expr,
            font_family,
            font_size: font_size.max(1.0),
            font_size_expr: size_expr.filter(|e| !matches!(e, StyleExpr::Literal(_))),
            font_weight,
            font_style: crate::ir::FontStyle::Normal,
            fill_color,
            fill_color_expr: color_expr.filter(|e| !matches!(e, StyleExpr::Literal(_))),
            fill_opacity,
            halo,
            placement,
            follow_line,
            priority_expr,
            group: false,
            repeat,
            auto_wrap,
            space_around,
            max_displacement: None,
            conflict_resolution: layout
                .and_then(|l| l.get("text-allow-overlap"))
                .and_then(Value::as_bool)
                .map(|allow| !allow),
            goodness_of_fit: None,
            partials: None,
            label_all_group: None,
            shield,
            vendor_options: BTreeMap::new(),
        }
    });

    (icon_spec, text_spec)
}

fn maplibre_anchor_to_xy(anchor: &str) -> [f32; 2] {
    match anchor {
        "left" => [0.0, 0.5],
        "right" => [1.0, 0.5],
        "top" => [0.5, 1.0],
        "bottom" => [0.5, 0.0],
        "top-left" => [0.0, 1.0],
        "top-right" => [1.0, 1.0],
        "bottom-left" => [0.0, 0.0],
        "bottom-right" => [1.0, 0.0],
        _ => [0.5, 0.5],
    }
}

fn parse_raster_layer(paint: Option<&serde_json::Map<String, Value>>) -> RasterSpec {
    RasterSpec {
        opacity: paint
            .and_then(|p| p.get("raster-opacity"))
            .and_then(Value::as_f64)
            .map_or(1.0, |v| (v as f32).clamp(0.0, 1.0)),
        channel_selection: None,
        color_map: None,
        contrast_enhancement: None,
        shaded_relief: None,
        brightness_min: paint
            .and_then(|p| p.get("raster-brightness-min"))
            .and_then(Value::as_f64)
            .map(|v| v as f32),
        brightness_max: paint
            .and_then(|p| p.get("raster-brightness-max"))
            .and_then(Value::as_f64)
            .map(|v| v as f32),
        saturation: paint
            .and_then(|p| p.get("raster-saturation"))
            .and_then(Value::as_f64)
            .map(|v| v as f32),
        contrast: paint
            .and_then(|p| p.get("raster-contrast"))
            .and_then(Value::as_f64)
            .map(|v| v as f32),
        resampling: paint
            .and_then(|p| p.get("raster-resampling"))
            .and_then(Value::as_str)
            .map(str::to_owned),
    }
}

fn parse_hillshade_layer(paint: Option<&serde_json::Map<String, Value>>) -> RasterSpec {
    let azimuth = paint
        .and_then(|p| p.get("hillshade-illumination-direction"))
        .and_then(Value::as_f64)
        .unwrap_or(335.0);
    let exaggeration = paint
        .and_then(|p| p.get("hillshade-exaggeration"))
        .and_then(Value::as_f64)
        .unwrap_or(0.5);
    RasterSpec {
        opacity: 1.0,
        channel_selection: None,
        color_map: None,
        contrast_enhancement: None,
        shaded_relief: Some(ShadedReliefSpec {
            brightness_only: false,
            relief_factor: exaggeration,
            azimuth_deg: Some(azimuth),
            altitude_deg: Some(45.0),
        }),
        brightness_min: None,
        brightness_max: None,
        saturation: None,
        contrast: None,
        resampling: None,
    }
}

fn parse_heatmap_layer(
    paint: Option<&serde_json::Map<String, Value>>,
    path: &str,
    report: &mut ConversionReport,
) -> HeatmapSpec {
    HeatmapSpec {
        weight: paint
            .and_then(|p| p.get("heatmap-weight"))
            .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/heatmap-weight"), report)),
        intensity: paint
            .and_then(|p| p.get("heatmap-intensity"))
            .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/heatmap-intensity"), report)),
        color: paint
            .and_then(|p| p.get("heatmap-color"))
            .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/heatmap-color"), report)),
        radius: paint
            .and_then(|p| p.get("heatmap-radius"))
            .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/heatmap-radius"), report)),
        opacity: paint
            .and_then(|p| p.get("heatmap-opacity"))
            .and_then(Value::as_f64)
            .map_or(1.0, |v| (v as f32).clamp(0.0, 1.0)),
    }
}

fn parse_fill_extrusion_layer(
    paint: Option<&serde_json::Map<String, Value>>,
    path: &str,
    report: &mut ConversionReport,
) -> FillExtrusionSpec {
    let color_expr = paint
        .and_then(|p| p.get("fill-extrusion-color"))
        .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/fill-extrusion-color"), report));
    let color = color_expr
        .as_ref()
        .and_then(StyleExpr::static_fallback)
        .and_then(|sv| sv.as_color())
        .or(Some(RgbaColor::from_u8(170, 170, 170, 255)));
    let opacity = paint
        .and_then(|p| p.get("fill-extrusion-opacity"))
        .and_then(Value::as_f64)
        .map_or(1.0, |v| (v as f32).clamp(0.0, 1.0));
    FillExtrusionSpec {
        fill: FillSpec {
            color,
            color_expr: color_expr.filter(|e| !matches!(e, StyleExpr::Literal(_))),
            opacity,
            opacity_expr: None,
            graphic_fill: None,
        },
        height: paint
            .and_then(|p| p.get("fill-extrusion-height"))
            .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/fill-extrusion-height"), report)),
        base: paint
            .and_then(|p| p.get("fill-extrusion-base"))
            .map(|v| parse_maplibre_expr(v, &format!("{path}/paint/fill-extrusion-base"), report)),
    }
}

fn parse_metadata_colormap(val: &Value) -> Option<ColorMapSpec> {
    let obj = val.as_object()?;
    let kind = obj
        .get("type")
        .and_then(Value::as_str)
        .map(ColorMapType::from_name)
        .unwrap_or(ColorMapType::Ramp);
    let nodata = obj.get("nodata").and_then(Value::as_f64);
    let stops = obj.get("stops").and_then(Value::as_array)?;
    let mut entries = Vec::new();
    for s in stops {
        let Some(so) = s.as_object() else {
            continue;
        };
        let Some(quantity) = so.get("value").and_then(Value::as_f64) else {
            continue;
        };
        let color = so
            .get("color")
            .and_then(Value::as_str)
            .and_then(|c| RgbaColor::parse_css(c).ok())
            .unwrap_or(RgbaColor::BLACK);
        let opacity = so
            .get("opacity")
            .and_then(Value::as_f64)
            .map_or(1.0, |v| (v as f32).clamp(0.0, 1.0));
        let label = so.get("label").and_then(Value::as_str).map(str::to_owned);
        entries.push(ColorMapEntry {
            quantity,
            color,
            opacity,
            label,
        });
    }
    Some(ColorMapSpec {
        kind,
        extended: false,
        nodata,
        entries,
    })
}
