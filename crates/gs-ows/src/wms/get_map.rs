//! WMS 1.1.1 & 1.3.0 `GetMap` handler (`WMS-04`..`WMS-07`, `WMS-16`, `WMS-17`, `TILE-15`).
//!
//! Handles all standard KVP parameters, exact 1.3.0 EPSG:4326 Lat/Lon axis-order flipping,
//! LayerGroup expansion, remote SLD fetch via `OutboundUrlGuard`, ACL filtering,
//! `TILED=true` fast-path routing through `TileCacheEngine`, and `MapRenderer` execution.

use crate::axis::parse_wms_bbox;
use crate::common::enforce_layer_acl;
use crate::common::kvp::{
    parse_dimensions, parse_filter_expr, parse_semicolon_kv, split_layer_cql_filters,
};
use crate::state::{OwsAppState, OwsServiceConfig};
use crate::wmts::gridset::{match_wms_bbox_to_tile, resolve_gridset};
use crate::OwsRequest;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use gs_catalog::{
    CatalogSnapshot, LayerGroupInfo, LayerGroupTarget, LayerInfo, PublishedRef, StyleInfo,
};
use gs_cql2::{Expr, FilterDialect, Literal};
use gs_crs::CrsRef;
use gs_kernel::{GsError, GsResult, LayerId, RequestContext, StyleId};
use gs_render::{RenderFormat, RenderLayerSpec, RenderRequest};
use gs_security::AccessMode;
use gs_store_api::DimensionSlice;
use gs_style::{
    FeatureTypeStyleIr, RgbaColor, ScaleRange, StyleCompiler, StyleFormat, StyleIR, StyleRule,
    Symbolizer, UnifiedStyleCompiler,
};
use gs_tilecache::TileCacheKey;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

/// Parsed WMS `GetMap` request ready for rendering or `GetFeatureInfo`.
#[derive(Debug, Clone)]
pub struct ParsedGetMap {
    pub render_request: RenderRequest,
    pub resolved_layers: Vec<(LayerId, String, String)>, // (id, pub_name, style_name)
    pub tiled: bool,
    pub tiles_origin: Option<(f64, f64)>,
    pub has_custom_filter_or_sld: bool,
}

/// Handle WMS 1.1.1 / 1.3.0 `GetMap` request.
pub async fn handle_get_map(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
    svc_cfg: &OwsServiceConfig,
) -> GsResult<Response> {
    let parsed = parse_get_map_request(state, snapshot, ctx, req, svc_cfg, true).await?;

    // Check memory budget reservation (WMS-07)
    let est_bytes = (parsed.render_request.width as usize)
        .saturating_mul(parsed.render_request.height as usize)
        .saturating_mul(4);
    if est_bytes > svc_cfg.wms_max_memory_bytes {
        return Err(GsError::MemoryBudgetExceeded {
            requested_bytes: est_bytes,
            available_bytes: svc_cfg.wms_max_memory_bytes,
        });
    }
    let _reservation = state.memory_budget.try_acquire(est_bytes)?;

    // Fast path: TILED=true single-layer grid-aligned request -> TileCacheEngine (TILE-15)
    if parsed.tiled
        && !parsed.has_custom_filter_or_sld
        && parsed.resolved_layers.len() == 1
        && parsed.render_request.angle_deg.abs() < f64::EPSILON
    {
        if let Some(ref cache) = state.tile_cache {
            let (layer_id, _, ref style_name) = parsed.resolved_layers[0];
            let crs_code = parsed.render_request.crs.as_auth_code();
            let grid_match = {
                let gs_map = state.gridsets.read();
                resolve_gridset(&gs_map, &crs_code).and_then(|gs| {
                    match_wms_bbox_to_tile(
                        gs,
                        parsed.render_request.bbox,
                        parsed.render_request.width,
                        parsed.render_request.height,
                    )
                    .map(|coord| (gs.name.clone(), coord))
                })
            };
            if let Some((gridset_name, coord)) = grid_match {
                let params_hash = compute_tile_params_hash(ctx, req);
                let key = TileCacheKey {
                    layer_id,
                    style_name: style_name.clone(),
                    gridset_name,
                    coord,
                    format: parsed.render_request.format,
                    params_hash,
                };
                if let Ok(tile) = cache.get_or_render_tile(ctx, &key).await {
                    let mut resp = (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, tile.content_type)],
                        tile.bytes,
                    )
                        .into_response();
                    if let Ok(etag) = HeaderValue::from_str(&tile.etag) {
                        resp.headers_mut().insert(header::ETAG, etag);
                    }
                    let tier_str = format!("{:?}", tile.cache_tier);
                    if let Ok(tier) = HeaderValue::from_str(&tier_str) {
                        resp.headers_mut().insert("x-geoserver-cache-tier", tier);
                    }
                    let standard_hdr = match tile.cache_tier {
                        gs_tilecache::TileCacheTier::L1Memory => "HIT (L1)",
                        gs_tilecache::TileCacheTier::L2Storage => "HIT (L2)",
                        gs_tilecache::TileCacheTier::PreTiledSource => "HIT (PreTiled)",
                        gs_tilecache::TileCacheTier::RenderedMiss => "MISS",
                    };
                    if let Ok(hv) = HeaderValue::from_str(standard_hdr) {
                        resp.headers_mut().insert("x-tile-cache", hv);
                    }
                    return Ok(resp);
                }
            }
        }
    }

    // Standard MapRenderer path
    let output = state
        .renderer
        .render_map(ctx, &parsed.render_request)
        .await?;
    let mut resp = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, output.content_type)],
        output.bytes,
    )
        .into_response();
    if let Ok(v) = HeaderValue::from_str(&format!(
        "query={}ms; render={}ms; encode={}ms",
        output.query_ms, output.render_ms, output.encode_ms
    )) {
        resp.headers_mut().insert("x-render-timing", v);
    }
    Ok(resp)
}

/// Parse all WMS `GetMap` parameters (also reused by `GetFeatureInfo`).
pub async fn parse_get_map_request(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
    svc_cfg: &OwsServiceConfig,
    require_format: bool,
) -> GsResult<ParsedGetMap> {
    let version = req.version.as_deref().unwrap_or("1.3.0");
    let is_130 = version.starts_with("1.3");

    // 1. CRS / SRS (1.3.0 uses CRS; 1.1.1 uses SRS)
    let raw_crs = if is_130 {
        req.kvp
            .get("CRS")
            .or_else(|| req.kvp.get("SRS"))
            .ok_or_else(|| {
                GsError::missing_param("CRS", "CRS parameter is required for WMS 1.3.0")
            })?
    } else {
        req.kvp
            .get("SRS")
            .or_else(|| req.kvp.get("CRS"))
            .ok_or_else(|| {
                GsError::missing_param("SRS", "SRS parameter is required for WMS 1.1.1")
            })?
    };
    let crs = CrsRef::parse(raw_crs)?;

    // 2. BBOX with exact WMS 1.3.0 EPSG:4326 Lat/Lon axis-order flip! (WMS-05)
    let raw_bbox = req
        .kvp
        .get("BBOX")
        .ok_or_else(|| GsError::missing_param("BBOX", "BBOX parameter is required"))?;
    let bbox = parse_wms_bbox(raw_bbox, &crs, version, state.crs_registry.as_deref())?;

    // 3. WIDTH & HEIGHT with bounds checks (WMS-07)
    let width: u32 = req
        .kvp
        .get("WIDTH")
        .ok_or_else(|| GsError::missing_param("WIDTH", "WIDTH parameter is required"))?
        .parse()
        .map_err(|_| GsError::invalid_param("WIDTH", "WIDTH must be a positive integer"))?;
    let height: u32 = req
        .kvp
        .get("HEIGHT")
        .ok_or_else(|| GsError::missing_param("HEIGHT", "HEIGHT parameter is required"))?
        .parse()
        .map_err(|_| GsError::invalid_param("HEIGHT", "HEIGHT must be a positive integer"))?;
    if width == 0 || height == 0 {
        return Err(GsError::invalid_param(
            "WIDTH/HEIGHT",
            "WIDTH and HEIGHT must be greater than 0",
        ));
    }
    if width > svc_cfg.wms_max_width || height > svc_cfg.wms_max_height {
        return Err(GsError::invalid_param(
            "WIDTH/HEIGHT",
            format!(
                "requested dimensions {width}x{height} exceed service limit {}x{}",
                svc_cfg.wms_max_width, svc_cfg.wms_max_height
            ),
        ));
    }

    // 4. FORMAT & FORMAT_OPTIONS
    let mut format_options = req
        .kvp
        .get("FORMAT_OPTIONS")
        .map(|s| parse_semicolon_kv(s))
        .unwrap_or_default();
    if let Some(interp) = req.kvp.get("INTERPOLATIONS") {
        format_options.insert("interpolations".to_owned(), interp.clone());
    }
    if let Some(vp) = req.kvp.get("VIEWPARAMS") {
        format_options.insert("viewparams".to_owned(), vp.clone());
    }

    let quality = format_options
        .get("quality")
        .and_then(|s| s.parse::<u8>().ok())
        .unwrap_or(85);
    let format = match req.kvp.get("FORMAT").map(String::as_str) {
        Some(f) => parse_render_format(f, quality)?,
        None if require_format => {
            return Err(GsError::missing_param(
                "FORMAT",
                "FORMAT parameter is required for GetMap",
            ));
        }
        None => RenderFormat::Png,
    };

    // 5. TRANSPARENT, BGCOLOR, DPI, ANTIALIAS, BUFFER, ANGLE, TILED, TILESORIGIN
    let transparent = req
        .kvp
        .get("TRANSPARENT")
        .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1");
    let bg_color = match req.kvp.get("BGCOLOR") {
        Some(hex) => parse_wms_bgcolor(hex, transparent)?,
        None => {
            if transparent {
                [255, 255, 255, 0]
            } else {
                [255, 255, 255, 255]
            }
        }
    };
    let dpi = format_options
        .get("dpi")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d > 0.0)
        .unwrap_or(90.714_285_714_285_71); // OGC standard 0.28 mm pixel
    let antialias = !format_options
        .get("antialias")
        .is_some_and(|v| v.eq_ignore_ascii_case("none") || v.eq_ignore_ascii_case("false"));
    let buffer_px = req
        .kvp
        .get("BUFFER")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let angle_deg = req
        .kvp
        .get("ANGLE")
        .map(|s| {
            s.parse::<f64>()
                .map_err(|_| GsError::invalid_param("ANGLE", format!("invalid angle '{s}'")))
        })
        .transpose()?
        .unwrap_or(0.0);
    let tiled = req
        .kvp
        .get("TILED")
        .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1");
    let tiles_origin = req
        .kvp
        .get("TILESORIGIN")
        .map(|raw| {
            let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
            if parts.len() != 2 {
                return Err(GsError::invalid_param(
                    "TILESORIGIN",
                    format!("TILESORIGIN must be 'x,y', got '{raw}'"),
                ));
            }
            let ox = parts[0]
                .parse::<f64>()
                .map_err(|_| GsError::invalid_param("TILESORIGIN", "invalid x origin"))?;
            let oy = parts[1]
                .parse::<f64>()
                .map_err(|_| GsError::invalid_param("TILESORIGIN", "invalid y origin"))?;
            Ok((ox, oy))
        })
        .transpose()?;

    // 6. Dimensions (TIME, ELEVATION, DIM_*)
    let dimensions = parse_dimensions(&req.kvp)?;

    // 7. Optional SLD_BODY or remote SLD (SSRF-guarded, WMS-06)
    let override_sld_style = resolve_inline_or_remote_sld(state, req).await?;

    // 8. Optional CQL_FILTER / FILTER / FEATUREID
    let cql_filters: Vec<Option<String>> = req
        .kvp
        .get("CQL_FILTER")
        .map(|raw| split_layer_cql_filters(raw))
        .unwrap_or_default();
    let global_fes_filter: Option<Expr> = match req.kvp.get("FILTER") {
        Some(raw) if !raw.trim().is_empty() => Some(parse_filter_expr(
            state.filter_engine.as_deref(),
            FilterDialect::Fes11Xml,
            raw,
        )?),
        _ => None,
    };
    let feature_id_filter: Option<Expr> = req.kvp.get("FEATUREID").and_then(|raw| {
        let items: Vec<Expr> = raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|id| Expr::Literal(Literal::String(id.to_owned())))
            .collect();
        if items.is_empty() {
            None
        } else {
            Some(Expr::InList {
                expr: Box::new(Expr::Property("@id".to_owned())),
                items,
                negated: false,
            })
        }
    });

    // 9. Resolve LAYERS & STYLES (expanding LayerGroups per WMS-16)
    let raw_layers = req.kvp.get("LAYERS").map(String::as_str).unwrap_or("");
    let layer_names: Vec<&str> = raw_layers
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if layer_names.is_empty() {
        return Err(GsError::missing_param(
            "LAYERS",
            "LAYERS parameter must specify at least one layer",
        ));
    }
    let style_names: Vec<&str> = req
        .kvp
        .get("STYLES")
        .map(|s| s.split(',').map(str::trim).collect())
        .unwrap_or_default();

    let mut render_layers = Vec::new();
    let mut resolved_layers = Vec::new();
    let mut has_custom_filter_or_sld = override_sld_style.is_some()
        || !cql_filters.is_empty()
        || global_fes_filter.is_some()
        || feature_id_filter.is_some();

    for (idx, raw_name) in layer_names.iter().enumerate() {
        let requested_style = style_names.get(idx).copied().filter(|s| !s.is_empty());
        let cql_for_layer = if cql_filters.len() == 1 {
            cql_filters[0].as_deref()
        } else {
            cql_filters.get(idx).and_then(|o| o.as_deref())
        };
        let mut combined_filter: Option<Expr> = None;
        if let Some(cql) = cql_for_layer {
            let expr = parse_filter_expr(state.filter_engine.as_deref(), FilterDialect::Ecql, cql)?;
            combined_filter = Some(expr);
        }
        if let Some(ref fes) = global_fes_filter {
            combined_filter = Some(match combined_filter {
                Some(prev) => prev.and(fes.clone()),
                None => fes.clone(),
            });
        }
        if let Some(ref fid_f) = feature_id_filter {
            combined_filter = Some(match combined_filter {
                Some(prev) => prev.and(fid_f.clone()),
                None => fid_f.clone(),
            });
        }

        let expanded = expand_published_layer(
            snapshot,
            ctx,
            raw_name,
            requested_style,
            &mut BTreeSet::new(),
        )?;

        for (layer_info, style_override_id, style_override_name) in expanded {
            let ws = snapshot
                .workspaces_by_id
                .get(&layer_info.workspace_id)
                .ok_or_else(|| {
                    GsError::not_found("Workspace", layer_info.workspace_id.to_string())
                })?;

            // ACL check (Hide/Mixed/Challenge + row filter injection)
            let acl = enforce_layer_acl(
                state,
                snapshot,
                ctx,
                ws,
                layer_info,
                "WMS",
                "GetMap",
                AccessMode::Read,
            )?;
            if acl.row_filter.is_some() || acl.allowed_area.is_some() {
                has_custom_filter_or_sld = true;
            }
            let mut layer_filter = combined_filter.clone();
            if let Some(acl_expr) = acl.row_filter {
                layer_filter = Some(match layer_filter {
                    Some(prev) => prev.and(acl_expr),
                    None => acl_expr,
                });
            }

            let (style_ir, resolved_style_name) = if let Some(ref sld) = override_sld_style {
                (sld.clone(), sld.name.clone())
            } else {
                resolve_layer_style_with_compiler(
                    snapshot,
                    layer_info,
                    style_override_id,
                    style_override_name.as_deref(),
                    state.style_compiler.as_deref(),
                )?
            };

            let layer_dims = apply_dimension_defaults(snapshot, layer_info, &dimensions);
            render_layers.push(RenderLayerSpec {
                layer_id: layer_info.id,
                style: style_ir,
                filter: layer_filter,
                dimensions: layer_dims,
            });
            resolved_layers.push((
                layer_info.id,
                format!("{}:{}", ws.name, layer_info.name),
                resolved_style_name,
            ));
        }
    }

    Ok(ParsedGetMap {
        render_request: RenderRequest {
            layers: render_layers,
            bbox,
            crs,
            width,
            height,
            dpi,
            transparent,
            bg_color,
            antialias,
            format,
            buffer_px,
            angle_deg,
            format_options,
        },
        resolved_layers,
        tiled,
        tiles_origin,
        has_custom_filter_or_sld,
    })
}

/// Expanded leaf layer entry: `(layer_info, override_style_id, requested_style_name)`.
pub type ResolvedLayerEntry<'a> = (&'a LayerInfo, Option<StyleId>, Option<String>);

/// Expand a layer name or LayerGroup into ordered leaf [`ResolvedLayerEntry`] items.
pub fn expand_published_layer<'a>(
    snapshot: &'a CatalogSnapshot,
    ctx: &RequestContext,
    raw_name: &str,
    requested_style: Option<&str>,
    visited_groups: &mut BTreeSet<gs_kernel::LayerGroupId>,
) -> GsResult<Vec<ResolvedLayerEntry<'a>>> {
    // Enforce Layer virtual scope if active
    if let gs_kernel::VirtualServiceScope::Layer { layer_id, .. } = ctx.virtual_scope {
        let scoped_layer = snapshot
            .layers_by_id
            .get(&layer_id)
            .ok_or_else(|| GsError::not_found("Layer", raw_name))?;
        let scoped_ws = snapshot.workspaces_by_id.get(&scoped_layer.workspace_id);
        let qname = scoped_ws
            .map(|ws| format!("{}:{}", ws.name, scoped_layer.name))
            .unwrap_or_else(|| scoped_layer.name.clone());
        if raw_name != scoped_layer.name && raw_name != qname {
            return Err(GsError::not_found("Layer", raw_name));
        }
        return Ok(vec![(
            scoped_layer.as_ref(),
            None,
            requested_style.map(ToOwned::to_owned),
        )]);
    }

    if let Some(pub_ref) = snapshot.resolve_published(ctx.virtual_scope.workspace_id(), raw_name) {
        return match pub_ref {
            PublishedRef::Layer(lid) => {
                let l = snapshot
                    .layers_by_id
                    .get(&lid)
                    .ok_or_else(|| GsError::not_found("Layer", raw_name))?;
                Ok(vec![(
                    l.as_ref(),
                    None,
                    requested_style.map(ToOwned::to_owned),
                )])
            }
            PublishedRef::LayerGroup(gid) => {
                let group = snapshot
                    .layer_groups_by_id
                    .get(&gid)
                    .ok_or_else(|| GsError::not_found("LayerGroup", raw_name))?;
                expand_group(snapshot, group, visited_groups)
            }
        };
    }

    // Also allow global (workspace_id = None) LayerGroups
    if let Some(group) = snapshot.layer_groups_by_id.values().find(|g| {
        g.enabled
            && g.name == raw_name
            && (g.workspace_id.is_none() || g.workspace_id == ctx.virtual_scope.workspace_id())
    }) {
        return expand_group(snapshot, group, visited_groups);
    }

    Err(GsError::not_found("Layer", raw_name))
}

fn expand_group<'a>(
    snapshot: &'a CatalogSnapshot,
    group: &'a LayerGroupInfo,
    visited: &mut BTreeSet<gs_kernel::LayerGroupId>,
) -> GsResult<Vec<ResolvedLayerEntry<'a>>> {
    if !group.enabled {
        return Err(GsError::not_found("LayerGroup", &group.name));
    }
    if !visited.insert(group.id) {
        return Err(GsError::Validation {
            message: format!("cyclic LayerGroup reference detected at '{}'", group.name),
            locator: Some("LAYERS".to_owned()),
        });
    }
    let mut out = Vec::new();
    for item in &group.items {
        match item {
            LayerGroupTarget::Layer {
                layer_id,
                override_style_id,
            } => {
                if let Some(l) = snapshot.layers_by_id.get(layer_id) {
                    out.push((l.as_ref(), *override_style_id, None));
                }
            }
            LayerGroupTarget::Group { group_id } => {
                if let Some(nested) = snapshot.layer_groups_by_id.get(group_id) {
                    out.extend(expand_group(snapshot, nested, visited)?);
                }
            }
        }
    }
    Ok(out)
}

/// Resolve a layer's [`StyleIR`] from explicit name, group override ID, default style, or fallback default.
pub fn resolve_layer_style(
    snapshot: &CatalogSnapshot,
    layer: &LayerInfo,
    override_style_id: Option<StyleId>,
    requested_name: Option<&str>,
) -> GsResult<(StyleIR, String)> {
    resolve_layer_style_with_compiler(snapshot, layer, override_style_id, requested_name, None)
}

/// Resolve a layer's [`StyleIR`] with an optional on-the-fly [`gs_style::StyleCompiler`] fallback.
pub fn resolve_layer_style_with_compiler(
    snapshot: &CatalogSnapshot,
    layer: &LayerInfo,
    override_style_id: Option<StyleId>,
    requested_name: Option<&str>,
    compiler: Option<&dyn StyleCompiler>,
) -> GsResult<(StyleIR, String)> {
    if let Some(name) = requested_name.filter(|s| !s.is_empty()) {
        let matched = if let Some((ws_prefix, local_name)) = name.split_once(':') {
            let ws_id = snapshot.workspaces_by_name.get(ws_prefix).copied();
            snapshot
                .styles_by_id
                .values()
                .find(|s| s.name == local_name && s.workspace_id == ws_id)
                .or_else(|| {
                    snapshot.styles_by_id.values().find(|s| {
                        s.name == local_name
                            && (s.workspace_id.is_none()
                                || s.workspace_id == Some(layer.workspace_id))
                    })
                })
        } else {
            snapshot
                .styles_by_id
                .values()
                .find(|s| s.name == name && s.workspace_id == Some(layer.workspace_id))
                .or_else(|| {
                    snapshot
                        .styles_by_id
                        .values()
                        .find(|s| s.name == name && s.workspace_id.is_none())
                })
        };
        let style = matched.ok_or_else(|| GsError::not_found("Style", name))?;
        return Ok((style_info_to_ir(style, compiler), style.name.clone()));
    }
    if let Some(sid) = override_style_id.or(layer.default_style_id) {
        if let Some(style) = snapshot.styles_by_id.get(&sid) {
            return Ok((style_info_to_ir(style, compiler), style.name.clone()));
        }
    }
    Ok((default_fallback_style(&layer.name), "default".to_owned()))
}

fn style_info_to_ir(style: &StyleInfo, compiler: Option<&dyn StyleCompiler>) -> StyleIR {
    if let Some(ref ir) = style.compiled_ir {
        return ir.clone();
    }
    if !style.raw_content.trim().is_empty() {
        if let Some(comp) = compiler {
            if let Ok((ir, _)) = comp.parse(style.format, &style.raw_content) {
                return ir;
            }
        } else if let Ok((ir, _)) =
            UnifiedStyleCompiler::new().parse(style.format, &style.raw_content)
        {
            return ir;
        }
    }
    default_fallback_style(&style.name)
}

/// Fallback clean-room [`StyleIR`] covering Polygon, Line, Point, and Raster layers when no explicit style is bound.
#[must_use]
pub fn default_fallback_style(name: &str) -> StyleIR {
    StyleIR {
        name: name.to_owned(),
        title: Some(name.to_owned()),
        abstract_text: None,
        feature_type_styles: vec![FeatureTypeStyleIr {
            name: Some("default".to_owned()),
            rules: vec![StyleRule {
                name: "default".to_owned(),
                title: Some("Default".to_owned()),
                filter: None,
                else_filter: false,
                scale_range: ScaleRange::default(),
                symbolizers: vec![
                    Symbolizer::Polygon {
                        fill_color: Some(RgbaColor {
                            r: 0.25,
                            g: 0.52,
                            b: 0.85,
                            a: 0.6,
                        }),
                        fill_opacity: 0.6,
                        stroke_color: Some(RgbaColor {
                            r: 0.1,
                            g: 0.2,
                            b: 0.4,
                            a: 1.0,
                        }),
                        stroke_width: 1.5,
                        dash_array: Vec::new(),
                    },
                    Symbolizer::Line {
                        stroke_color: RgbaColor {
                            r: 0.12,
                            g: 0.35,
                            b: 0.72,
                            a: 1.0,
                        },
                        stroke_width: 2.0,
                        stroke_opacity: 1.0,
                        dash_array: Vec::new(),
                        line_cap: "round".to_owned(),
                        line_join: "round".to_owned(),
                        offset: 0.0,
                    },
                    Symbolizer::Point {
                        mark_shape: "circle".to_owned(),
                        size: 10.0,
                        fill_color: Some(RgbaColor {
                            r: 0.85,
                            g: 0.22,
                            b: 0.22,
                            a: 1.0,
                        }),
                        stroke_color: Some(RgbaColor {
                            r: 1.0,
                            g: 1.0,
                            b: 1.0,
                            a: 1.0,
                        }),
                        stroke_width: 1.5,
                        rotation_deg: 0.0,
                        icon_href: None,
                    },
                    Symbolizer::Raster {
                        opacity: 1.0,
                        band_indices: Vec::new(),
                        colormap: Vec::new(),
                        colormap_mode: "ramp".to_owned(),
                        hillshade_azimuth: None,
                        hillshade_altitude: None,
                    },
                ],
            }],
            render_transform: None,
        }],
        metadata: BTreeMap::new(),
    }
}

async fn resolve_inline_or_remote_sld(
    state: &OwsAppState,
    req: &OwsRequest,
) -> GsResult<Option<StyleIR>> {
    let raw_sld = if let Some(body) = req.kvp.get("SLD_BODY").filter(|s| !s.trim().is_empty()) {
        Some(body.clone())
    } else if let Some(sld_url_raw) = req.kvp.get("SLD").filter(|s| !s.trim().is_empty()) {
        let parsed_url = Url::parse(sld_url_raw).map_err(|_| {
            GsError::invalid_param("SLD", format!("invalid remote SLD URL '{sld_url_raw}'"))
        })?;
        // Strict SSRF check via OutboundUrlGuard (WMS-06, SEC-05)
        if let Some(ref guard) = state.url_guard {
            guard.validate_url(&parsed_url)?;
        } else {
            return Err(GsError::Security {
                message: "remote SLD fetching requires an active OutboundUrlGuard".to_owned(),
            });
        }
        let resp = state
            .http_client
            .get(parsed_url)
            .send()
            .await
            .map_err(|e| GsError::ExternalService {
                message: format!("failed to fetch remote SLD: {e}"),
            })?;
        if !resp.status().is_success() {
            return Err(GsError::ExternalService {
                message: format!("remote SLD returned HTTP {}", resp.status()),
            });
        }
        let text = resp.text().await.map_err(|e| GsError::ExternalService {
            message: format!("failed to read remote SLD body: {e}"),
        })?;
        Some(text)
    } else {
        None
    };

    let Some(sld_xml) = raw_sld else {
        return Ok(None);
    };
    if sld_xml.to_ascii_uppercase().contains("<!DOCTYPE")
        || sld_xml.to_ascii_uppercase().contains("<!ENTITY")
    {
        return Err(GsError::Security {
            message: "SLD documents must not contain DOCTYPE or ENTITY declarations".to_owned(),
        });
    }
    if let Some(ref compiler) = state.style_compiler {
        let fmt = if sld_xml.contains("http://www.opengis.net/se") {
            StyleFormat::Sld11
        } else {
            StyleFormat::Sld10
        };
        let (ir, _report) = compiler.parse(fmt, &sld_xml)?;
        return Ok(Some(ir));
    }
    Ok(Some(default_fallback_style("inline_sld")))
}

/// Parse a WMS MIME format string into a [`RenderFormat`].
pub fn parse_render_format(raw: &str, quality: u8) -> GsResult<RenderFormat> {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "image/png" | "png" => Ok(RenderFormat::Png),
        "image/png; mode=8bit" | "image/png8" | "png8" => Ok(RenderFormat::Png8),
        "image/jpeg" | "image/jpg" | "jpeg" | "jpg" => Ok(RenderFormat::Jpeg { quality }),
        "image/vnd.jpeg-png" | "image/vnd.jpeg-png8" => Ok(RenderFormat::JpegPng { quality }),
        "image/webp" | "webp" => Ok(RenderFormat::WebpLossless),
        "image/gif" | "gif" => Ok(RenderFormat::Gif),
        "image/tiff" | "image/geotiff" | "geotiff" => Ok(RenderFormat::GeoTiff),
        "image/svg+xml" | "svg" => Ok(RenderFormat::Svg),
        "application/vnd.mapbox-vector-tile" | "application/x-protobuf" | "mvt" | "pbf" => {
            Ok(RenderFormat::Mvt)
        }
        _ => Err(GsError::UnsupportedFormat {
            format: raw.to_owned(),
            message: format!("unsupported WMS output format '{raw}'"),
        }),
    }
}

fn parse_wms_bgcolor(raw: &str, transparent: bool) -> GsResult<[u8; 4]> {
    let hex = raw
        .trim()
        .strip_prefix("0x")
        .or_else(|| raw.trim().strip_prefix("0X"))
        .or_else(|| raw.trim().strip_prefix('#'))
        .unwrap_or(raw.trim());
    if hex.len() != 6 {
        return Err(GsError::invalid_param(
            "BGCOLOR",
            format!("BGCOLOR must be 6-digit hex (e.g. 0xFFFFFF), got '{raw}'"),
        ));
    }
    let r = u8::from_str_radix(&hex[0..2], 16)
        .map_err(|_| GsError::invalid_param("BGCOLOR", format!("invalid hex color '{raw}'")))?;
    let g = u8::from_str_radix(&hex[2..4], 16)
        .map_err(|_| GsError::invalid_param("BGCOLOR", format!("invalid hex color '{raw}'")))?;
    let b = u8::from_str_radix(&hex[4..6], 16)
        .map_err(|_| GsError::invalid_param("BGCOLOR", format!("invalid hex color '{raw}'")))?;
    Ok([r, g, b, if transparent { 0 } else { 255 }])
}

fn apply_dimension_defaults(
    snapshot: &CatalogSnapshot,
    layer: &LayerInfo,
    requested: &DimensionSlice,
) -> DimensionSlice {
    let mut out = requested.clone();
    let Some(res) = snapshot.resources_by_id.get(&layer.resource_id) else {
        return out;
    };
    for dim in &res.dimensions {
        let Some(ref default_val) = dim.default_value else {
            continue;
        };
        if dim.name.eq_ignore_ascii_case("time") && out.time.is_none() {
            if let Ok(dt) = gs_kernel::parse_iso8601_instant(default_val) {
                out.time = Some(gs_store_api::DimensionValue::Instant(dt));
            }
        } else if dim.name.eq_ignore_ascii_case("elevation") && out.elevation.is_none() {
            if let Ok(v) = default_val.parse::<f64>() {
                out.elevation = Some(gs_store_api::DimensionValue::Number(v));
            }
        } else if !dim.name.eq_ignore_ascii_case("time")
            && !dim.name.eq_ignore_ascii_case("elevation")
        {
            let key = dim.name.to_ascii_lowercase();
            out.custom
                .entry(key)
                .or_insert_with(|| gs_store_api::DimensionValue::Text(default_val.clone()));
        }
    }
    out
}

/// Deterministic SHA-256 hash partitioning tile cache keys by parameter filters & ACL roles (`TILE-05`, `TILE-18`).
#[must_use]
pub fn compute_tile_params_hash(ctx: &RequestContext, req: &OwsRequest) -> String {
    let mut hasher = Sha256::new();
    for key in [
        "TIME",
        "ELEVATION",
        "ENV",
        "CQL_FILTER",
        "TRANSPARENT",
        "BGCOLOR",
    ] {
        if let Some(v) = req.kvp.get(key) {
            hasher.update(key.as_bytes());
            hasher.update(b"=");
            hasher.update(v.as_bytes());
            hasher.update(b";");
        }
    }
    // Partition cache by caller roles to prevent cross-role ACL leakage (TILE-18)
    for role in &ctx.principal.roles {
        hasher.update(b"role:");
        hasher.update(role.as_bytes());
        hasher.update(b";");
    }
    hex::encode(hasher.finalize())[..16].to_owned()
}
