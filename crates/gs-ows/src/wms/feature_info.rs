//! WMS 1.1.1 & 1.3.0 `GetFeatureInfo` handler (`WMS-08`..`WMS-12`).
//!
//! Supports `text/plain`, `text/html` (via `minijinja`), `application/json` (GeoJSON),
//! GML 2 (`application/vnd.ogc.gml`), and GML 3.1.1 (`application/vnd.ogc.gml/3.1.1`, `text/xml`),
//! plus raster band sampling + RAT fallback via [`CoverageReader::sample_point`].

use crate::axis::transform_coord;
use crate::common::enforce_layer_acl;
use crate::state::{OwsAppState, OwsServiceConfig};
use crate::wms::get_map::{expand_published_layer, parse_get_map_request};
use crate::OwsRequest;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use geo_types::Coord;
use gs_catalog::{CatalogSnapshot, ResourceKind};
use gs_kernel::{xml_escape, GsError, GsResult, RequestContext};
use gs_render::{FeatureInfoHit, FeatureInfoRequest};
use gs_security::AccessMode;
use gs_store_api::PropertyValue;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Handle WMS 1.1.1 (`X`/`Y`) & 1.3.0 (`I`/`J`) `GetFeatureInfo`.
pub async fn handle_get_feature_info(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
    svc_cfg: &OwsServiceConfig,
) -> GsResult<Response> {
    let version = req.version.as_deref().unwrap_or("1.3.0");
    let is_130 = version.starts_with("1.3");

    let mut parsed_map = parse_get_map_request(state, snapshot, ctx, req, svc_cfg, false).await?;

    // Validate QUERY_LAYERS & queryable flag
    let raw_query_layers = req
        .kvp
        .get("QUERY_LAYERS")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            GsError::missing_param(
                "QUERY_LAYERS",
                "QUERY_LAYERS parameter is required for GetFeatureInfo",
            )
        })?;

    let mut query_layer_ids = BTreeSet::new();
    let mut allowed_attrs_by_layer: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for raw_name in raw_query_layers
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let expanded = expand_published_layer(snapshot, ctx, raw_name, None, &mut BTreeSet::new())?;
        for (layer_info, _, _) in expanded {
            if !layer_info.queryable {
                return Err(GsError::Validation {
                    message: format!("layer '{}' is not queryable", layer_info.name),
                    locator: Some("QUERY_LAYERS".to_owned()),
                });
            }
            let ws = snapshot
                .workspaces_by_id
                .get(&layer_info.workspace_id)
                .ok_or_else(|| {
                    GsError::not_found("Workspace", layer_info.workspace_id.to_string())
                })?;
            let acl = enforce_layer_acl(
                state,
                snapshot,
                ctx,
                ws,
                layer_info,
                "WMS",
                "GetFeatureInfo",
                AccessMode::Read,
            )?;
            if let Some(attrs) = acl.allowed_attributes {
                allowed_attrs_by_layer.insert(layer_info.name.clone(), attrs.clone());
                allowed_attrs_by_layer.insert(format!("{}:{}", ws.name, layer_info.name), attrs);
            }
            query_layer_ids.insert(layer_info.id);
        }
    }

    // Restrict render layers to queried layers
    parsed_map
        .render_request
        .layers
        .retain(|l| query_layer_ids.contains(&l.layer_id));

    // Pixel coordinates (I/J for 1.3.0, X/Y for 1.1.1)
    let (px_key, py_key) = if is_130 { ("I", "J") } else { ("X", "Y") };
    let px_raw = req
        .kvp
        .get(px_key)
        .or_else(|| req.kvp.get(if is_130 { "X" } else { "I" }))
        .ok_or_else(|| {
            GsError::missing_param(px_key, format!("{px_key} coordinate is required"))
        })?;
    let py_raw = req
        .kvp
        .get(py_key)
        .or_else(|| req.kvp.get(if is_130 { "Y" } else { "J" }))
        .ok_or_else(|| {
            GsError::missing_param(py_key, format!("{py_key} coordinate is required"))
        })?;
    let pixel_x: u32 = px_raw.parse().map_err(|_| {
        GsError::invalid_param(px_key, format!("invalid pixel coordinate '{px_raw}'"))
    })?;
    let pixel_y: u32 = py_raw.parse().map_err(|_| {
        GsError::invalid_param(py_key, format!("invalid pixel coordinate '{py_raw}'"))
    })?;

    if pixel_x >= parsed_map.render_request.width || pixel_y >= parsed_map.render_request.height {
        return Err(GsError::invalid_param(
            px_key,
            format!(
                "point ({pixel_x}, {pixel_y}) is outside image dimensions {}x{}",
                parsed_map.render_request.width, parsed_map.render_request.height
            ),
        ));
    }

    let max_features: usize = req
        .kvp
        .get("FEATURE_COUNT")
        .map(|s| {
            s.parse::<usize>().map_err(|_| {
                GsError::invalid_param("FEATURE_COUNT", format!("invalid integer '{s}'"))
            })
        })
        .transpose()?
        .unwrap_or(1)
        .clamp(1, 1000);

    let buffer_px = req.kvp.get("BUFFER").and_then(|s| s.parse::<u32>().ok());
    let info_format = req
        .kvp
        .get("INFO_FORMAT")
        .map(String::as_str)
        .unwrap_or("text/plain");

    let fi_req = FeatureInfoRequest {
        render: parsed_map.render_request.clone(),
        pixel_x,
        pixel_y,
        max_features,
        buffer_px,
    };

    let mut hits = state.renderer.get_feature_info(ctx, &fi_req).await?;

    // Raster point sample fallback (WMS-10) when MapRenderer didn't synthesize raster pixel hits
    if hits.is_empty() {
        let map_bbox = parsed_map.render_request.bbox;
        let map_x = map_bbox.min_x
            + ((f64::from(pixel_x) + 0.5) / f64::from(parsed_map.render_request.width))
                * map_bbox.width();
        let map_y = map_bbox.max_y
            - ((f64::from(pixel_y) + 0.5) / f64::from(parsed_map.render_request.height))
                * map_bbox.height();

        for spec in &parsed_map.render_request.layers {
            if hits.len() >= max_features {
                break;
            }
            let Some(layer) = snapshot.layers_by_id.get(&spec.layer_id) else {
                continue;
            };
            let Some(res) = snapshot.resources_by_id.get(&layer.resource_id) else {
                continue;
            };
            if res.kind != ResourceKind::Raster {
                continue;
            }
            let Some(store) = snapshot.stores_by_id.get(&res.store_id) else {
                continue;
            };
            if let Ok(reader) = state.data_provider.coverage_reader(ctx, store, res).await {
                let native_crs = &reader.metadata().crs;
                if let Ok(native_coord) = transform_coord(
                    Coord { x: map_x, y: map_y },
                    &parsed_map.render_request.crs,
                    native_crs,
                    state.crs_registry.as_deref(),
                ) {
                    if let Ok(Some(sample)) = reader
                        .sample_point(ctx, native_coord, &spec.dimensions)
                        .await
                    {
                        let mut props = BTreeMap::new();
                        for (bname, val) in sample.band_names.iter().zip(sample.values.iter()) {
                            let pv = val.map_or(PropertyValue::Null, PropertyValue::Float);
                            props.insert(bname.clone(), pv);
                        }
                        if let Some(rat) = sample.rat_attributes {
                            for (k, v) in rat {
                                props.insert(k, v);
                            }
                        }
                        hits.push(FeatureInfoHit {
                            layer_name: layer.name.clone(),
                            feature_id: Some(format!("pixel_{}_{}", sample.col, sample.row)),
                            properties: props,
                        });
                    }
                }
            }
        }
    }

    // Enforce ACL column whitelist (`ACL-08`) on all GetFeatureInfo property maps
    if !allowed_attrs_by_layer.is_empty() {
        for hit in &mut hits {
            if let Some(allowed) = allowed_attrs_by_layer.get(&hit.layer_name) {
                hit.properties
                    .retain(|k, _| allowed.iter().any(|a| a.eq_ignore_ascii_case(k)));
            }
        }
    }

    hits.truncate(max_features);
    format_feature_info_response(state, &hits, info_format)
}

/// Format [`FeatureInfoHit`] results in the requested `INFO_FORMAT` (also reused by WMTS `GetFeatureInfo`).
pub fn format_feature_info_response(
    state: &OwsAppState,
    hits: &[FeatureInfoHit],
    info_format: &str,
) -> GsResult<Response> {
    let lower = info_format.trim().to_ascii_lowercase();
    if lower == "text/plain" {
        let mut out = String::new();
        if hits.is_empty() {
            out.push_str("no features were found\n");
        } else {
            let _ = writeln!(out, "Results for FeatureType queries:");
            for hit in hits {
                let _ = writeln!(out, "--------------------------------------------");
                let _ = writeln!(
                    out,
                    "Layer: {} (fid={})",
                    hit.layer_name,
                    hit.feature_id.as_deref().unwrap_or("")
                );
                for (k, v) in &hit.properties {
                    let _ = writeln!(out, "{k} = {}", property_display(v));
                }
            }
        }
        return Ok((
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            out,
        )
            .into_response());
    }

    if lower == "text/html" {
        let tpl_src = state.feature_info_template.read().clone();
        let mut env = minijinja::Environment::new();
        env.add_template("feature_info", &tpl_src)
            .map_err(|e| GsError::Internal {
                message: format!("invalid GetFeatureInfo HTML template: {e}"),
            })?;
        let template_hits: Vec<serde_json::Value> = hits
            .iter()
            .map(|h| {
                let props: serde_json::Map<String, serde_json::Value> = h
                    .properties
                    .iter()
                    .map(|(k, v)| (k.clone(), v.to_json_value()))
                    .collect();
                serde_json::json!({
                    "layer_name": h.layer_name,
                    "feature_id": h.feature_id,
                    "properties": props,
                })
            })
            .collect();
        let html = env
            .get_template("feature_info")
            .and_then(|t| t.render(minijinja::context!(hits => template_hits)))
            .map_err(|e| GsError::Internal {
                message: format!("failed to render GetFeatureInfo HTML: {e}"),
            })?;
        return Ok((
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            html,
        )
            .into_response());
    }

    if lower == "application/json" || lower == "application/geo+json" {
        let features: Vec<serde_json::Value> = hits
            .iter()
            .map(|h| {
                let props: serde_json::Map<String, serde_json::Value> = h
                    .properties
                    .iter()
                    .map(|(k, v)| (k.clone(), v.to_json_value()))
                    .collect();
                serde_json::json!({
                    "type": "Feature",
                    "id": h.feature_id,
                    "geometry": null,
                    "properties": props,
                    "layer": h.layer_name,
                })
            })
            .collect();
        let fc = serde_json::json!({
            "type": "FeatureCollection",
            "numberReturned": features.len(),
            "features": features,
        });
        return Ok((
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            fc.to_string(),
        )
            .into_response());
    }

    if lower == "application/vnd.ogc.gml" || lower == "application/vnd.ogc.gml/2.1.2" {
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <wfs:FeatureCollection xmlns:wfs=\"http://www.opengis.net/wfs\" xmlns:gml=\"http://www.opengis.net/gml\">\n",
        );
        for hit in hits {
            let safe_layer = sanitize_xml_ncname(&hit.layer_name);
            let fid = hit.feature_id.as_deref().unwrap_or("");
            let _ = writeln!(xml, "  <gml:featureMember>");
            let _ = writeln!(xml, "    <{safe_layer} fid=\"{}\">", xml_escape(fid));
            for (k, v) in &hit.properties {
                let tag = sanitize_xml_ncname(k);
                let _ = writeln!(
                    xml,
                    "      <{tag}>{}</{tag}>",
                    xml_escape(&property_display(v))
                );
            }
            let _ = writeln!(xml, "    </{safe_layer}>");
            let _ = writeln!(xml, "  </gml:featureMember>");
        }
        xml.push_str("</wfs:FeatureCollection>\n");
        return Ok((
            StatusCode::OK,
            [(
                header::CONTENT_TYPE,
                "application/vnd.ogc.gml; charset=utf-8",
            )],
            xml,
        )
            .into_response());
    }

    if lower == "application/vnd.ogc.gml/3.1.1" || lower == "text/xml" || lower == "application/xml"
    {
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <wfs:FeatureCollection xmlns:wfs=\"http://www.opengis.net/wfs\" xmlns:gml=\"http://www.opengis.net/gml\">\n",
        );
        for hit in hits {
            let safe_layer = sanitize_xml_ncname(&hit.layer_name);
            let fid = hit.feature_id.as_deref().unwrap_or("");
            let _ = writeln!(xml, "  <gml:featureMember>");
            let _ = writeln!(xml, "    <{safe_layer} gml:id=\"{}\">", xml_escape(fid));
            for (k, v) in &hit.properties {
                let tag = sanitize_xml_ncname(k);
                let _ = writeln!(
                    xml,
                    "      <{tag}>{}</{tag}>",
                    xml_escape(&property_display(v))
                );
            }
            let _ = writeln!(xml, "    </{safe_layer}>");
            let _ = writeln!(xml, "  </gml:featureMember>");
        }
        xml.push_str("</wfs:FeatureCollection>\n");
        return Ok((
            StatusCode::OK,
            [(
                header::CONTENT_TYPE,
                if lower.contains("gml") {
                    "application/vnd.ogc.gml/3.1.1; charset=utf-8"
                } else {
                    "text/xml; charset=utf-8"
                },
            )],
            xml,
        )
            .into_response());
    }

    Err(GsError::UnsupportedFormat {
        format: info_format.to_owned(),
        message: format!("unsupported GetFeatureInfo INFO_FORMAT '{info_format}'"),
    })
}

fn property_display(v: &PropertyValue) -> String {
    match v {
        PropertyValue::Null => "null".to_owned(),
        PropertyValue::Bool(b) => b.to_string(),
        PropertyValue::Int(i) => i.to_string(),
        PropertyValue::Float(f) => f.to_string(),
        PropertyValue::String(s) => s.clone(),
        PropertyValue::Date(d) => d.format("%Y-%m-%d").to_string(),
        PropertyValue::DateTime(dt) => dt.to_rfc3339(),
        PropertyValue::Uuid(u) => u.to_string(),
        other => other.to_json_value().to_string(),
    }
}

fn sanitize_xml_ncname(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for (idx, ch) in name.chars().enumerate() {
        let ok = if idx == 0 {
            ch.is_ascii_alphabetic() || ch == '_'
        } else {
            ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '.'
        };
        out.push(if ok { ch } else { '_' });
    }
    if out.is_empty() {
        "item".to_owned()
    } else {
        out
    }
}
