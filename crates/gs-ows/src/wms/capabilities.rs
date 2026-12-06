//! WMS 1.1.1 & 1.3.0 `GetCapabilities` XML generator (`WMS-01`, `WMS-02`, `WMS-03`, `WMS-16`, `WMS-17`).

use crate::axis::format_wms_bbox;
use crate::common::{
    capabilities_xml_response, check_update_sequence, layer_visible_in_capabilities,
    resolve_preferred_language, scoped_layer_name, select_localized, PublicUrlBuilder,
};
use crate::state::{OwsAppState, OwsServiceConfig, ServiceProviderMetadata};
use crate::OwsRequest;
use axum::http::HeaderMap;
use axum::response::Response;
use gs_catalog::{CatalogSnapshot, LayerGroupInfo, LayerGroupMode, LayerGroupTarget, LayerInfo};
use gs_crs::CrsRef;
use gs_kernel::{xml_escape, BBox2D, GsResult, RequestContext};
use std::collections::BTreeSet;
use std::fmt::Write as _;

/// Generate WMS 1.1.1 or 1.3.0 `GetCapabilities` XML response.
#[allow(clippy::too_many_arguments)]
pub fn handle_get_capabilities(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
    headers: &HeaderMap,
    url_builder: &PublicUrlBuilder,
    svc_cfg: &OwsServiceConfig,
    provider: &ServiceProviderMetadata,
) -> GsResult<Response> {
    check_update_sequence(
        req.kvp.get("UPDATESEQUENCE").map(String::as_str),
        snapshot.revision,
    )?;

    let version = req.version.as_deref().unwrap_or("1.3.0");
    let is_130 = version.starts_with("1.3");
    let preferred_lang =
        resolve_preferred_language(req.kvp.get("LANGUAGE").map(String::as_str), ctx);
    let service_url = url_builder.service_url("wms");
    let escaped_url = xml_escape(&service_url);

    let title = select_localized(
        &svc_cfg.localized_titles,
        &svc_cfg.title,
        preferred_lang.as_deref(),
    );
    let abs = select_localized(
        &svc_cfg.localized_abstracts,
        &svc_cfg.abstract_text,
        preferred_lang.as_deref(),
    );

    let mut xml = String::with_capacity(8192);
    let _ = writeln!(xml, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    if is_130 {
        let _ = writeln!(
            xml,
            "<WMS_Capabilities version=\"1.3.0\" updateSequence=\"{}\" \
             xmlns=\"http://www.opengis.net/wms\" \
             xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
             xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">",
            snapshot.revision
        );
    } else {
        let _ = writeln!(
            xml,
            "<WMT_MS_Capabilities version=\"1.1.1\" updateSequence=\"{}\">",
            snapshot.revision
        );
    }

    // <Service>
    let _ = writeln!(xml, "  <Service>");
    let _ = writeln!(
        xml,
        "    <Name>{}</Name>",
        if is_130 { "WMS" } else { "OGC:WMS" }
    );
    let _ = writeln!(xml, "    <Title>{}</Title>", xml_escape(title));
    let _ = writeln!(xml, "    <Abstract>{}</Abstract>", xml_escape(abs));
    if !svc_cfg.keywords.is_empty() {
        let _ = writeln!(xml, "    <KeywordList>");
        for kw in &svc_cfg.keywords {
            let _ = writeln!(xml, "      <Keyword>{}</Keyword>", xml_escape(kw));
        }
        let _ = writeln!(xml, "    </KeywordList>");
    }
    let _ = writeln!(
        xml,
        "    <OnlineResource xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink:type=\"simple\" xlink:href=\"{escaped_url}\"/>"
    );
    let _ = writeln!(xml, "    <ContactInformation>");
    let _ = writeln!(xml, "      <ContactPersonPrimary>");
    let _ = writeln!(
        xml,
        "        <ContactPerson>{}</ContactPerson>",
        xml_escape(provider.contact_person.as_deref().unwrap_or(""))
    );
    let _ = writeln!(
        xml,
        "        <ContactOrganization>{}</ContactOrganization>",
        xml_escape(&provider.provider_name)
    );
    let _ = writeln!(xml, "      </ContactPersonPrimary>");
    if let Some(ref email) = provider.contact_email {
        let _ = writeln!(
            xml,
            "      <ContactElectronicMailAddress>{}</ContactElectronicMailAddress>",
            xml_escape(email)
        );
    }
    let _ = writeln!(xml, "    </ContactInformation>");
    let _ = writeln!(xml, "    <Fees>{}</Fees>", xml_escape(&provider.fees));
    let _ = writeln!(
        xml,
        "    <AccessConstraints>{}</AccessConstraints>",
        xml_escape(&provider.access_constraints)
    );
    if is_130 {
        let _ = writeln!(xml, "    <MaxWidth>{}</MaxWidth>", svc_cfg.wms_max_width);
        let _ = writeln!(xml, "    <MaxHeight>{}</MaxHeight>", svc_cfg.wms_max_height);
    }
    let _ = writeln!(xml, "  </Service>");

    // <Capability>
    let _ = writeln!(xml, "  <Capability>");
    let _ = writeln!(xml, "    <Request>");
    write_wms_request_op(
        &mut xml,
        "GetCapabilities",
        if is_130 {
            &["text/xml"]
        } else {
            &["application/vnd.ogc.wms_xml", "text/xml"]
        },
        &escaped_url,
    );
    write_wms_request_op(
        &mut xml,
        "GetMap",
        &[
            "image/png",
            "image/png; mode=8bit",
            "image/jpeg",
            "image/vnd.jpeg-png",
            "image/webp",
            "image/gif",
            "image/tiff",
            "image/svg+xml",
            "application/vnd.mapbox-vector-tile",
        ],
        &escaped_url,
    );
    write_wms_request_op(
        &mut xml,
        "GetFeatureInfo",
        &[
            "text/plain",
            "text/html",
            "application/json",
            "application/vnd.ogc.gml",
            "application/vnd.ogc.gml/3.1.1",
            "text/xml",
        ],
        &escaped_url,
    );
    write_wms_request_op(
        &mut xml,
        "DescribeLayer",
        &["application/vnd.ogc.wms_xml", "text/xml"],
        &escaped_url,
    );
    write_wms_request_op(
        &mut xml,
        "GetLegendGraphic",
        &["image/png", "image/jpeg", "application/json"],
        &escaped_url,
    );
    let _ = writeln!(xml, "    </Request>");

    // <Exception>
    let _ = writeln!(xml, "    <Exception>");
    if is_130 {
        let _ = writeln!(xml, "      <Format>XML</Format>");
        let _ = writeln!(xml, "      <Format>INIMAGE</Format>");
        let _ = writeln!(xml, "      <Format>BLANK</Format>");
        let _ = writeln!(xml, "      <Format>JSON</Format>");
    } else {
        let _ = writeln!(xml, "      <Format>application/vnd.ogc.se_xml</Format>");
        let _ = writeln!(xml, "      <Format>application/vnd.ogc.se_inimage</Format>");
        let _ = writeln!(xml, "      <Format>application/vnd.ogc.se_blank</Format>");
        let _ = writeln!(xml, "      <Format>application/json</Format>");
    }
    let _ = writeln!(xml, "    </Exception>");

    // Root <Layer>
    let _ = writeln!(xml, "    <Layer>");
    let _ = writeln!(xml, "      <Title>{}</Title>", xml_escape(title));
    let _ = writeln!(xml, "      <Abstract>{}</Abstract>", xml_escape(abs));
    let crs_tag = if is_130 { "CRS" } else { "SRS" };
    for crs_code in &svc_cfg.wms_srs_allowlist {
        let _ = writeln!(xml, "      <{crs_tag}>{}</{crs_tag}>", xml_escape(crs_code));
    }
    write_layer_bounds(
        &mut xml,
        BBox2D::world_wgs84(),
        &CrsRef::epsg(4326),
        is_130,
        state.crs_registry.as_deref(),
        "      ",
    );

    // Deterministic sorted list of visible layers
    let mut visible_layers: Vec<(&LayerInfo, String)> = Vec::new();
    for layer in snapshot.layers_by_id.values() {
        let Some(ws) = snapshot.workspaces_by_id.get(&layer.workspace_id) else {
            continue;
        };
        if !layer_visible_in_capabilities(state, snapshot, ctx, ws, layer, "WMS") {
            continue;
        }
        let pub_name = scoped_layer_name(ctx.virtual_scope, ws, layer);
        visible_layers.push((layer.as_ref(), pub_name));
    }
    visible_layers.sort_by(|a, b| a.1.cmp(&b.1));

    // Track layers hidden inside OPAQUE layer groups
    let mut opaque_hidden = BTreeSet::new();
    let mut visible_groups: Vec<&LayerGroupInfo> = snapshot
        .layer_groups_by_id
        .values()
        .map(std::sync::Arc::as_ref)
        .filter(|g| {
            g.enabled
                && g.advertised
                && match ctx.virtual_scope.workspace_id() {
                    Some(ws_id) => g.workspace_id == Some(ws_id),
                    None => true,
                }
        })
        .collect();
    visible_groups.sort_by(|a, b| a.name.cmp(&b.name));
    for g in &visible_groups {
        if g.mode == LayerGroupMode::Opaque {
            for item in &g.items {
                if let LayerGroupTarget::Layer { layer_id, .. } = item {
                    opaque_hidden.insert(*layer_id);
                }
            }
        }
    }

    for (layer, pub_name) in &visible_layers {
        if opaque_hidden.contains(&layer.id) {
            continue;
        }
        write_published_layer(
            &mut xml,
            state,
            snapshot,
            layer,
            pub_name,
            is_130,
            preferred_lang.as_deref(),
            &service_url,
            "      ",
        );
    }

    // Layer Groups (WMS-16)
    for group in visible_groups {
        write_layer_group(
            &mut xml,
            state,
            snapshot,
            ctx,
            group,
            is_130,
            preferred_lang.as_deref(),
            &service_url,
            "      ",
        );
    }

    let _ = writeln!(xml, "    </Layer>");
    let _ = writeln!(xml, "  </Capability>");
    if is_130 {
        let _ = writeln!(xml, "</WMS_Capabilities>");
    } else {
        let _ = writeln!(xml, "</WMT_MS_Capabilities>");
    }

    let content_type = if is_130 {
        "text/xml; charset=utf-8"
    } else {
        "application/vnd.ogc.wms_xml; charset=utf-8"
    };
    let etag = format!(
        "W/\"wms-{}-rev-{}-{}\"",
        version,
        snapshot.revision,
        preferred_lang.as_deref().unwrap_or("default")
    );
    Ok(capabilities_xml_response(
        headers,
        xml,
        content_type,
        &etag,
        ctx,
    ))
}

fn write_wms_request_op(xml: &mut String, op_name: &str, formats: &[&str], escaped_url: &str) {
    let _ = writeln!(xml, "      <{op_name}>");
    for fmt in formats {
        let _ = writeln!(xml, "        <Format>{}</Format>", xml_escape(fmt));
    }
    let _ = writeln!(xml, "        <DCPType><HTTP>");
    let _ = writeln!(
        xml,
        "          <Get><OnlineResource xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink:type=\"simple\" xlink:href=\"{escaped_url}\"/></Get>"
    );
    let _ = writeln!(
        xml,
        "          <Post><OnlineResource xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink:type=\"simple\" xlink:href=\"{escaped_url}\"/></Post>"
    );
    let _ = writeln!(xml, "        </HTTP></DCPType>");
    let _ = writeln!(xml, "      </{op_name}>");
}

#[allow(clippy::too_many_arguments)]
fn write_published_layer(
    xml: &mut String,
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    layer: &LayerInfo,
    pub_name: &str,
    is_130: bool,
    preferred_lang: Option<&str>,
    service_url: &str,
    indent: &str,
) {
    let q = if layer.queryable { 1 } else { 0 };
    let o = if layer.opaque { 1 } else { 0 };
    let _ = writeln!(xml, "{indent}<Layer queryable=\"{q}\" opaque=\"{o}\">");
    let _ = writeln!(xml, "{indent}  <Name>{}</Name>", xml_escape(pub_name));
    let default_title = layer.title.as_deref().unwrap_or(pub_name);
    let title = select_localized(&layer.localized_titles, default_title, preferred_lang);
    let _ = writeln!(xml, "{indent}  <Title>{}</Title>", xml_escape(title));
    let default_abs = layer.abstract_text.as_deref().unwrap_or("");
    let abs = select_localized(&layer.localized_abstracts, default_abs, preferred_lang);
    if !abs.is_empty() {
        let _ = writeln!(xml, "{indent}  <Abstract>{}</Abstract>", xml_escape(abs));
    }
    if !layer.keywords.is_empty() {
        let _ = writeln!(xml, "{indent}  <KeywordList>");
        for kw in &layer.keywords {
            let _ = writeln!(xml, "{indent}    <Keyword>{}</Keyword>", xml_escape(kw));
        }
        let _ = writeln!(xml, "{indent}  </KeywordList>");
    }

    if let Some(res) = snapshot.resources_by_id.get(&layer.resource_id) {
        let crs_tag = if is_130 { "CRS" } else { "SRS" };
        let _ = writeln!(
            xml,
            "{indent}  <{crs_tag}>{}</{crs_tag}>",
            xml_escape(&res.declared_crs.as_auth_code())
        );
        let ll_bbox = res.latlon_bbox.unwrap_or_else(BBox2D::world_wgs84);
        write_layer_bounds(
            xml,
            ll_bbox,
            &res.declared_crs,
            is_130,
            state.crs_registry.as_deref(),
            &format!("{indent}  "),
        );
        if let Some(native_bbox) = res.native_bbox {
            let ver = if is_130 { "1.3.0" } else { "1.1.1" };
            let wire = format_wms_bbox(
                native_bbox,
                &res.declared_crs,
                ver,
                state.crs_registry.as_deref(),
            );
            let attr = if is_130 { "CRS" } else { "SRS" };
            let _ = writeln!(
                xml,
                "{indent}  <BoundingBox {attr}=\"{}\" minx=\"{}\" miny=\"{}\" maxx=\"{}\" maxy=\"{}\"/>",
                xml_escape(&res.declared_crs.as_auth_code()),
                wire[0],
                wire[1],
                wire[2],
                wire[3]
            );
        }

        // Dimensions (WMS-17)
        for dim in &res.dimensions {
            let units = dim.units.as_deref().unwrap_or("ISO8601");
            let extent_text = dim.extent_values.join(",");
            if is_130 {
                let default_attr = dim
                    .default_value
                    .as_deref()
                    .map(|d| format!(" default=\"{}\"", xml_escape(d)))
                    .unwrap_or_default();
                let nearest_attr = if dim.nearest_match {
                    " nearestValue=\"1\""
                } else {
                    ""
                };
                let _ = writeln!(
                    xml,
                    "{indent}  <Dimension name=\"{}\" units=\"{}\"{default_attr}{nearest_attr}>{}</Dimension>",
                    xml_escape(&dim.name),
                    xml_escape(units),
                    xml_escape(&extent_text)
                );
            } else {
                let _ = writeln!(
                    xml,
                    "{indent}  <Dimension name=\"{}\" units=\"{}\"/>",
                    xml_escape(&dim.name),
                    xml_escape(units)
                );
                let default_attr = dim
                    .default_value
                    .as_deref()
                    .map(|d| format!(" default=\"{}\"", xml_escape(d)))
                    .unwrap_or_default();
                let _ = writeln!(
                    xml,
                    "{indent}  <Extent name=\"{}\"{default_attr}>{}</Extent>",
                    xml_escape(&dim.name),
                    xml_escape(&extent_text)
                );
            }
        }
    }

    // Styles + LegendURL
    let mut style_ids = Vec::new();
    if let Some(def_id) = layer.default_style_id {
        style_ids.push(def_id);
    }
    for alt_id in &layer.alternate_style_ids {
        if !style_ids.contains(alt_id) {
            style_ids.push(*alt_id);
        }
    }
    for sid in style_ids {
        if let Some(style) = snapshot.styles_by_id.get(&sid) {
            let legend_url = format!(
                "{service_url}?REQUEST=GetLegendGraphic&VERSION={}&FORMAT=image/png&WIDTH=20&HEIGHT=20&LAYER={}&STYLE={}",
                if is_130 { "1.3.0" } else { "1.1.1" },
                pub_name,
                style.name
            );
            let _ = writeln!(xml, "{indent}  <Style>");
            let _ = writeln!(xml, "{indent}    <Name>{}</Name>", xml_escape(&style.name));
            let _ = writeln!(
                xml,
                "{indent}    <Title>{}</Title>",
                xml_escape(&style.name)
            );
            let _ = writeln!(xml, "{indent}    <LegendURL width=\"20\" height=\"20\">");
            let _ = writeln!(xml, "{indent}      <Format>image/png</Format>");
            let _ = writeln!(
                xml,
                "{indent}      <OnlineResource xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink:type=\"simple\" xlink:href=\"{}\"/>",
                xml_escape(&legend_url)
            );
            let _ = writeln!(xml, "{indent}    </LegendURL>");
            let _ = writeln!(xml, "{indent}  </Style>");
        }
    }

    let _ = writeln!(xml, "{indent}</Layer>");
}

#[allow(clippy::too_many_arguments)]
fn write_layer_group(
    xml: &mut String,
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    group: &LayerGroupInfo,
    is_130: bool,
    preferred_lang: Option<&str>,
    service_url: &str,
    indent: &str,
) {
    let group_pub_name = match (ctx.virtual_scope, group.workspace_id) {
        (gs_kernel::VirtualServiceScope::Global, Some(ws_id)) => snapshot
            .workspaces_by_id
            .get(&ws_id)
            .map(|ws| format!("{}:{}", ws.name, group.name))
            .unwrap_or_else(|| group.name.clone()),
        _ => group.name.clone(),
    };
    let is_container = group.mode == LayerGroupMode::Container;
    let is_opaque = group.mode == LayerGroupMode::Opaque;
    let _ = writeln!(
        xml,
        "{indent}<Layer queryable=\"{}\" opaque=\"{}\">",
        if is_container { 0 } else { 1 },
        if is_opaque { 1 } else { 0 }
    );
    if !is_container {
        let _ = writeln!(
            xml,
            "{indent}  <Name>{}</Name>",
            xml_escape(&group_pub_name)
        );
    }
    let title = group.title.as_deref().unwrap_or(&group_pub_name);
    let _ = writeln!(xml, "{indent}  <Title>{}</Title>", xml_escape(title));
    if let Some(ref abs) = group.abstract_text {
        let _ = writeln!(xml, "{indent}  <Abstract>{}</Abstract>", xml_escape(abs));
    }
    let bounds = group.bounds.unwrap_or_else(BBox2D::world_wgs84);
    let crs = group
        .bounds_crs
        .clone()
        .unwrap_or_else(|| CrsRef::epsg(4326));
    write_layer_bounds(
        xml,
        bounds,
        &crs,
        is_130,
        state.crs_registry.as_deref(),
        &format!("{indent}  "),
    );

    // Emit nested children for Named / Container / EarthObservation modes
    if matches!(
        group.mode,
        LayerGroupMode::Named | LayerGroupMode::Container | LayerGroupMode::EarthObservation
    ) {
        let child_indent = format!("{indent}  ");
        for item in &group.items {
            if let LayerGroupTarget::Layer { layer_id, .. } = item {
                if let Some(layer) = snapshot.layers_by_id.get(layer_id) {
                    if let Some(ws) = snapshot.workspaces_by_id.get(&layer.workspace_id) {
                        if layer_visible_in_capabilities(state, snapshot, ctx, ws, layer, "WMS") {
                            let child_name = scoped_layer_name(ctx.virtual_scope, ws, layer);
                            write_published_layer(
                                xml,
                                state,
                                snapshot,
                                layer,
                                &child_name,
                                is_130,
                                preferred_lang,
                                service_url,
                                &child_indent,
                            );
                        }
                    }
                }
            }
        }
    }
    let _ = writeln!(xml, "{indent}</Layer>");
}

fn write_layer_bounds(
    xml: &mut String,
    latlon_bbox: BBox2D,
    _declared_crs: &CrsRef,
    is_130: bool,
    registry: Option<&dyn gs_crs::CrsRegistry>,
    indent: &str,
) {
    if is_130 {
        let _ = writeln!(xml, "{indent}<EX_GeographicBoundingBox>");
        let _ = writeln!(
            xml,
            "{indent}  <westBoundLongitude>{}</westBoundLongitude>",
            latlon_bbox.min_x
        );
        let _ = writeln!(
            xml,
            "{indent}  <eastBoundLongitude>{}</eastBoundLongitude>",
            latlon_bbox.max_x
        );
        let _ = writeln!(
            xml,
            "{indent}  <southBoundLatitude>{}</southBoundLatitude>",
            latlon_bbox.min_y
        );
        let _ = writeln!(
            xml,
            "{indent}  <northBoundLatitude>{}</northBoundLatitude>",
            latlon_bbox.max_y
        );
        let _ = writeln!(xml, "{indent}</EX_GeographicBoundingBox>");
        let wire4326 = format_wms_bbox(latlon_bbox, &CrsRef::epsg(4326), "1.3.0", registry);
        let _ = writeln!(
            xml,
            "{indent}<BoundingBox CRS=\"EPSG:4326\" minx=\"{}\" miny=\"{}\" maxx=\"{}\" maxy=\"{}\"/>",
            wire4326[0], wire4326[1], wire4326[2], wire4326[3]
        );
    } else {
        let _ = writeln!(
            xml,
            "{indent}<LatLonBoundingBox minx=\"{}\" miny=\"{}\" maxx=\"{}\" maxy=\"{}\"/>",
            latlon_bbox.min_x, latlon_bbox.min_y, latlon_bbox.max_x, latlon_bbox.max_y
        );
        let _ = writeln!(
            xml,
            "{indent}<BoundingBox SRS=\"EPSG:4326\" minx=\"{}\" miny=\"{}\" maxx=\"{}\" maxy=\"{}\"/>",
            latlon_bbox.min_x, latlon_bbox.min_y, latlon_bbox.max_x, latlon_bbox.max_y
        );
    }
}
