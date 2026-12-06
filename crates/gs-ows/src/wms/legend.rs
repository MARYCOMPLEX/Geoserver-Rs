//! WMS `GetLegendGraphic`, `DescribeLayer`, and `GetStyles` handlers (`WMS-13`, `WMS-14`, `WMS-15`, `LEG-05`).

use crate::common::kvp::parse_semicolon_kv;
use crate::common::{enforce_layer_acl, PublicUrlBuilder};
use crate::state::OwsAppState;
use crate::wms::get_map::{
    expand_published_layer, parse_render_format, resolve_layer_style_with_compiler,
};
use crate::OwsRequest;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use gs_catalog::{CatalogSnapshot, ResourceKind};
use gs_kernel::{xml_escape, GsError, GsResult, RequestContext};
use gs_render::LegendRequest;
use gs_security::AccessMode;
use gs_style::StyleFormat;
use std::collections::BTreeSet;
use std::fmt::Write as _;

/// Handle WMS `GetLegendGraphic` (`WMS-13`, `LEG-01`..`LEG-05`).
pub async fn handle_get_legend_graphic(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
) -> GsResult<Response> {
    let layer_name = req
        .kvp
        .get("LAYER")
        .or_else(|| req.kvp.get("LAYERS"))
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            GsError::missing_param("LAYER", "LAYER parameter is required for GetLegendGraphic")
        })?;

    let expanded = expand_published_layer(
        snapshot,
        ctx,
        layer_name,
        req.kvp.get("STYLE").map(String::as_str),
        &mut BTreeSet::new(),
    )?;
    let (layer_info, override_sid, style_name) = expanded
        .first()
        .ok_or_else(|| GsError::not_found("Layer", layer_name))?;
    let ws = snapshot
        .workspaces_by_id
        .get(&layer_info.workspace_id)
        .ok_or_else(|| GsError::not_found("Workspace", layer_info.workspace_id.to_string()))?;
    enforce_layer_acl(
        state,
        snapshot,
        ctx,
        ws,
        layer_info,
        "WMS",
        "GetLegendGraphic",
        AccessMode::Read,
    )?;

    let (mut style_ir, resolved_style_name) = resolve_layer_style_with_compiler(
        snapshot,
        layer_info,
        *override_sid,
        style_name.as_deref(),
        state.style_compiler.as_deref(),
    )?;

    // Optional RULE filter
    if let Some(rule_name) = req.kvp.get("RULE").filter(|s| !s.trim().is_empty()) {
        for fts in &mut style_ir.feature_type_styles {
            fts.rules.retain(|r| r.name == *rule_name);
        }
    }

    let scale_denominator = req
        .kvp
        .get("SCALE")
        .map(|s| {
            s.parse::<f64>()
                .map_err(|_| GsError::invalid_param("SCALE", format!("invalid SCALE '{s}'")))
        })
        .transpose()?;

    let format_raw = req
        .kvp
        .get("FORMAT")
        .map(String::as_str)
        .unwrap_or("image/png");

    // JSON Legend metadata output (LEG-05)
    if format_raw.eq_ignore_ascii_case("application/json") {
        let rules: Vec<serde_json::Value> = style_ir
            .feature_type_styles
            .iter()
            .flat_map(|fts| fts.rules.iter())
            .filter(|r| match scale_denominator {
                Some(sc) => {
                    r.scale_range.min_denominator.is_none_or(|min| sc >= min)
                        && r.scale_range.max_denominator.is_none_or(|max| sc < max)
                }
                None => true,
            })
            .map(|r| {
                serde_json::json!({
                    "name": r.name,
                    "title": r.title,
                    "symbolizers": r.symbolizers,
                })
            })
            .collect();
        let body = serde_json::json!({
            "Legend": [{
                "layerName": format!("{}:{}", ws.name, layer_info.name),
                "title": layer_info.title.as_deref().unwrap_or(&layer_info.name),
                "styleName": resolved_style_name,
                "rules": rules,
            }]
        });
        return Ok((
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            body.to_string(),
        )
            .into_response());
    }

    let width = req
        .kvp
        .get("WIDTH")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(20)
        .clamp(8, 1024);
    let height = req
        .kvp
        .get("HEIGHT")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(20)
        .clamp(8, 1024);
    let legend_opts = req
        .kvp
        .get("LEGEND_OPTIONS")
        .map(|s| parse_semicolon_kv(s))
        .unwrap_or_default();
    let show_labels = !legend_opts
        .get("forcelabels")
        .is_some_and(|v| v.eq_ignore_ascii_case("off"));

    let format = parse_render_format(format_raw, 90)?;
    let legend_req = LegendRequest {
        style: style_ir,
        width,
        height,
        scale_denominator,
        format,
        show_labels,
    };
    let output = state.renderer.render_legend(ctx, &legend_req).await?;
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, output.content_type)],
        output.bytes,
    )
        .into_response())
}

/// Handle WMS `DescribeLayer` (SLD 1.1.0, `WMS-14`).
pub fn handle_describe_layer(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
    url_builder: &PublicUrlBuilder,
) -> GsResult<Response> {
    let raw_layers = req
        .kvp
        .get("LAYERS")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            GsError::missing_param("LAYERS", "LAYERS parameter is required for DescribeLayer")
        })?;

    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <DescribeLayerResponse xmlns=\"http://www.opengis.net/sld\" version=\"1.1.0\">\n",
    );
    for raw_name in raw_layers
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let expanded = expand_published_layer(snapshot, ctx, raw_name, None, &mut BTreeSet::new())?;
        for (layer_info, _, _) in expanded {
            let ws = snapshot
                .workspaces_by_id
                .get(&layer_info.workspace_id)
                .ok_or_else(|| {
                    GsError::not_found("Workspace", layer_info.workspace_id.to_string())
                })?;
            enforce_layer_acl(
                state,
                snapshot,
                ctx,
                ws,
                layer_info,
                "WMS",
                "DescribeLayer",
                AccessMode::Read,
            )?;
            let kind = snapshot
                .resources_by_id
                .get(&layer_info.resource_id)
                .map(|r| r.kind)
                .unwrap_or(ResourceKind::Vector);
            let (ows_type, ows_url) = match kind {
                ResourceKind::Raster => ("WCS", url_builder.service_url("wcs")),
                _ => ("WFS", url_builder.service_url("wfs")),
            };
            let qname = format!("{}:{}", ws.name, layer_info.name);
            let _ = writeln!(xml, "  <LayerDescription>");
            let _ = writeln!(xml, "    <owsType>{ows_type}</owsType>");
            let _ = writeln!(
                xml,
                "    <seOnlineResource xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink:type=\"simple\" xlink:href=\"{}\"/>",
                xml_escape(&ows_url)
            );
            let _ = writeln!(xml, "    <TypeName>");
            if ows_type == "WCS" {
                let _ = writeln!(
                    xml,
                    "      <CoverageName>{}</CoverageName>",
                    xml_escape(&qname)
                );
            } else {
                let _ = writeln!(
                    xml,
                    "      <FeatureTypeName>{}</FeatureTypeName>",
                    xml_escape(&qname)
                );
            }
            let _ = writeln!(xml, "    </TypeName>");
            let _ = writeln!(xml, "  </LayerDescription>");
        }
    }
    xml.push_str("</DescribeLayerResponse>\n");
    Ok((
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            "application/vnd.ogc.wms_xml; charset=utf-8",
        )],
        xml,
    )
        .into_response())
}

/// Handle optional WMS `GetStyles` (`WMS-15`).
pub fn handle_get_styles(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
) -> GsResult<Response> {
    let raw_layers = req
        .kvp
        .get("LAYERS")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            GsError::missing_param("LAYERS", "LAYERS parameter is required for GetStyles")
        })?;
    let first_name = raw_layers.split(',').next().unwrap_or(raw_layers).trim();
    let expanded = expand_published_layer(snapshot, ctx, first_name, None, &mut BTreeSet::new())?;
    let (layer_info, _, _) = expanded
        .first()
        .ok_or_else(|| GsError::not_found("Layer", first_name))?;
    let ws = snapshot
        .workspaces_by_id
        .get(&layer_info.workspace_id)
        .ok_or_else(|| GsError::not_found("Workspace", layer_info.workspace_id.to_string()))?;
    enforce_layer_acl(
        state,
        snapshot,
        ctx,
        ws,
        layer_info,
        "WMS",
        "GetStyles",
        AccessMode::Read,
    )?;

    if let Some(sid) = layer_info.default_style_id {
        if let Some(style) = snapshot.styles_by_id.get(&sid) {
            if matches!(style.format, StyleFormat::Sld10 | StyleFormat::Sld11)
                && !style.raw_content.trim().is_empty()
            {
                return Ok((
                    StatusCode::OK,
                    [(
                        header::CONTENT_TYPE,
                        "application/vnd.ogc.sld+xml; charset=utf-8",
                    )],
                    style.raw_content.clone(),
                )
                    .into_response());
            }
            if let Some(ref compiler) = state.style_compiler {
                let compiled = style.compiled_ir.clone().or_else(|| {
                    (!style.raw_content.trim().is_empty())
                        .then(|| {
                            compiler
                                .parse(style.format, &style.raw_content)
                                .ok()
                                .map(|(ir, _)| ir)
                        })
                        .flatten()
                });
                if let Some(ref ir) = compiled {
                    if let Ok((sld_xml, _)) = compiler.emit(ir, StyleFormat::Sld10) {
                        return Ok((
                            StatusCode::OK,
                            [(
                                header::CONTENT_TYPE,
                                "application/vnd.ogc.sld+xml; charset=utf-8",
                            )],
                            sld_xml,
                        )
                            .into_response());
                    }
                }
            }
        }
    }

    let fallback = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <StyledLayerDescriptor version=\"1.0.0\" xmlns=\"http://www.opengis.net/sld\">\n  \
           <NamedLayer><Name>{}:{}</Name></NamedLayer>\n\
         </StyledLayerDescriptor>\n",
        xml_escape(&ws.name),
        xml_escape(&layer_info.name)
    );
    Ok((
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            "application/vnd.ogc.sld+xml; charset=utf-8",
        )],
        fallback,
    )
        .into_response())
}
