//! WMTS 1.0.0 `GetCapabilities` XML generator (KVP + REST ResourceURLs + Dimensions, `WMTS-01`, `WMTS-04`, `WMTS-10`).

use crate::axis::format_crs_urn;
use crate::common::capabilities::{
    capabilities_xml_response, check_update_sequence, layer_visible_in_capabilities,
    resolve_preferred_language, scoped_layer_name, select_localized, write_ows_operation,
    write_ows_service_identification, write_ows_service_provider,
};
use crate::common::PublicUrlBuilder;
use crate::state::{OwsAppState, OwsServiceConfig, ServiceProviderMetadata};
use crate::OwsRequest;
use axum::http::HeaderMap;
use axum::response::Response;
use gs_catalog::{CatalogSnapshot, LayerInfo};
use gs_kernel::{xml_escape, BBox2D, GsResult, RequestContext};
use std::fmt::Write as _;

/// Generate WMTS 1.0.0 `GetCapabilities` XML response.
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

    let preferred_lang =
        resolve_preferred_language(req.kvp.get("LANGUAGE").map(String::as_str), ctx);
    let wmts_url = url_builder.service_url("gwc/service/wmts");
    let rest_base = url_builder.service_url("gwc/service/wmts/rest");

    let mut xml = String::with_capacity(12288);
    let _ = writeln!(xml, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    let _ = writeln!(
        xml,
        "<Capabilities version=\"1.0.0\" updateSequence=\"{}\" \
         xmlns=\"http://www.opengis.net/wmts/1.0\" \
         xmlns:ows=\"http://www.opengis.net/ows/1.1\" \
         xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">",
        snapshot.revision
    );

    write_ows_service_identification(
        &mut xml,
        "OGC WMTS",
        &["1.0.0"],
        &[],
        svc_cfg,
        provider,
        preferred_lang.as_deref(),
    );
    write_ows_service_provider(&mut xml, provider);

    // <ows:OperationsMetadata>
    let _ = writeln!(xml, "  <ows:OperationsMetadata>");
    write_ows_operation(
        &mut xml,
        "GetCapabilities",
        &wmts_url,
        true,
        false,
        &[("GetEncoding", &["KVP", "RESTful"])],
    );
    write_ows_operation(
        &mut xml,
        "GetTile",
        &wmts_url,
        true,
        false,
        &[("GetEncoding", &["KVP", "RESTful"])],
    );
    write_ows_operation(
        &mut xml,
        "GetFeatureInfo",
        &wmts_url,
        true,
        false,
        &[("GetEncoding", &["KVP", "RESTful"])],
    );
    let _ = writeln!(xml, "  </ows:OperationsMetadata>");

    let gridsets: Vec<gs_tilecache::GridSet> = state.gridsets.read().values().cloned().collect();

    // <Contents>
    let _ = writeln!(xml, "  <Contents>");

    let mut visible_layers: Vec<(&LayerInfo, String)> = Vec::new();
    for layer in snapshot.layers_by_id.values() {
        let Some(ws) = snapshot.workspaces_by_id.get(&layer.workspace_id) else {
            continue;
        };
        if !layer_visible_in_capabilities(state, snapshot, ctx, ws, layer, "WMTS") {
            continue;
        }
        let pub_name = scoped_layer_name(ctx.virtual_scope, ws, layer);
        visible_layers.push((layer.as_ref(), pub_name));
    }
    visible_layers.sort_by(|a, b| a.1.cmp(&b.1));

    for (layer, pub_name) in visible_layers {
        let default_title = layer.title.as_deref().unwrap_or(&pub_name);
        let title = select_localized(
            &layer.localized_titles,
            default_title,
            preferred_lang.as_deref(),
        );
        let default_abs = layer.abstract_text.as_deref().unwrap_or("");
        let abs = select_localized(
            &layer.localized_abstracts,
            default_abs,
            preferred_lang.as_deref(),
        );
        let res = snapshot.resources_by_id.get(&layer.resource_id);
        let ll = res
            .and_then(|r| r.latlon_bbox)
            .unwrap_or_else(BBox2D::world_wgs84);

        let _ = writeln!(xml, "    <Layer>");
        let _ = writeln!(xml, "      <ows:Title>{}</ows:Title>", xml_escape(title));
        if !abs.is_empty() {
            let _ = writeln!(
                xml,
                "      <ows:Abstract>{}</ows:Abstract>",
                xml_escape(abs)
            );
        }
        let _ = writeln!(xml, "      <ows:WGS84BoundingBox>");
        let _ = writeln!(
            xml,
            "        <ows:LowerCorner>{} {}</ows:LowerCorner>",
            ll.min_x, ll.min_y
        );
        let _ = writeln!(
            xml,
            "        <ows:UpperCorner>{} {}</ows:UpperCorner>",
            ll.max_x, ll.max_y
        );
        let _ = writeln!(xml, "      </ows:WGS84BoundingBox>");
        let _ = writeln!(
            xml,
            "      <ows:Identifier>{}</ows:Identifier>",
            xml_escape(&pub_name)
        );

        let default_style_name = layer
            .default_style_id
            .and_then(|sid| snapshot.styles_by_id.get(&sid))
            .map(|s| s.name.as_str())
            .unwrap_or("default");
        let _ = writeln!(
            xml,
            "      <Style isDefault=\"true\"><ows:Identifier>{}</ows:Identifier></Style>",
            xml_escape(default_style_name)
        );
        for alt_sid in &layer.alternate_style_ids {
            if Some(*alt_sid) != layer.default_style_id {
                if let Some(st) = snapshot.styles_by_id.get(alt_sid) {
                    let _ = writeln!(
                        xml,
                        "      <Style isDefault=\"false\"><ows:Identifier>{}</ows:Identifier></Style>",
                        xml_escape(&st.name)
                    );
                }
            }
        }

        for fmt in [
            "image/png",
            "image/jpeg",
            "image/webp",
            "image/vnd.jpeg-png",
            "application/vnd.mapbox-vector-tile",
        ] {
            let _ = writeln!(xml, "      <Format>{fmt}</Format>");
        }
        for info_fmt in ["text/plain", "text/html", "application/json"] {
            let _ = writeln!(xml, "      <InfoFormat>{info_fmt}</InfoFormat>");
        }

        // Layer dimensions (WMTS-04)
        if let Some(resource) = res {
            for dim in &resource.dimensions {
                let _ = writeln!(xml, "      <Dimension>");
                let _ = writeln!(
                    xml,
                    "        <ows:Identifier>{}</ows:Identifier>",
                    xml_escape(&dim.name)
                );
                if let Some(ref def) = dim.default_value {
                    let _ = writeln!(xml, "        <Default>{}</Default>", xml_escape(def));
                }
                for val in &dim.extent_values {
                    let _ = writeln!(xml, "        <Value>{}</Value>", xml_escape(val));
                }
                let _ = writeln!(xml, "      </Dimension>");
            }
        }

        for gs in &gridsets {
            let _ = writeln!(
                xml,
                "      <TileMatrixSetLink><TileMatrixSet>{}</TileMatrixSet></TileMatrixSetLink>",
                xml_escape(&gs.name)
            );
        }

        // RESTful ResourceURL templates (WMTS-01)
        for (mime, ext) in [
            ("image/png", "image/png"),
            ("image/jpeg", "image/jpeg"),
            (
                "application/vnd.mapbox-vector-tile",
                "application/vnd.mapbox-vector-tile",
            ),
        ] {
            let tpl = format!(
                "{rest_base}/{}/{{style}}/{{TileMatrixSet}}/{{TileMatrix}}/{{TileRow}}/{{TileCol}}?format={ext}",
                pub_name
            );
            let _ = writeln!(
                xml,
                "      <ResourceURL format=\"{mime}\" resourceType=\"tile\" template=\"{}\"/>",
                xml_escape(&tpl)
            );
        }
        let fi_tpl = format!(
            "{rest_base}/{}/{{style}}/{{TileMatrixSet}}/{{TileMatrix}}/{{TileRow}}/{{TileCol}}/{{J}}/{{I}}?format=application/json",
            pub_name
        );
        let _ = writeln!(
            xml,
            "      <ResourceURL format=\"application/json\" resourceType=\"FeatureInfo\" template=\"{}\"/>",
            xml_escape(&fi_tpl)
        );
        let _ = writeln!(xml, "    </Layer>");
    }

    // <TileMatrixSet> definitions
    for gs in &gridsets {
        let _ = writeln!(xml, "    <TileMatrixSet>");
        let _ = writeln!(
            xml,
            "      <ows:Identifier>{}</ows:Identifier>",
            xml_escape(&gs.name)
        );
        let _ = writeln!(
            xml,
            "      <ows:SupportedCRS>{}</ows:SupportedCRS>",
            xml_escape(&format_crs_urn(&gs.crs))
        );
        for m in &gs.matrices {
            let _ = writeln!(xml, "      <TileMatrix>");
            let _ = writeln!(
                xml,
                "        <ows:Identifier>{}</ows:Identifier>",
                xml_escape(&m.identifier)
            );
            let _ = writeln!(
                xml,
                "        <ScaleDenominator>{}</ScaleDenominator>",
                m.scale_denominator
            );
            let _ = writeln!(
                xml,
                "        <TopLeftCorner>{} {}</TopLeftCorner>",
                m.top_left_x, m.top_left_y
            );
            let _ = writeln!(xml, "        <TileWidth>{}</TileWidth>", m.tile_width);
            let _ = writeln!(xml, "        <TileHeight>{}</TileHeight>", m.tile_height);
            let _ = writeln!(xml, "        <MatrixWidth>{}</MatrixWidth>", m.matrix_width);
            let _ = writeln!(
                xml,
                "        <MatrixHeight>{}</MatrixHeight>",
                m.matrix_height
            );
            let _ = writeln!(xml, "      </TileMatrix>");
        }
        let _ = writeln!(xml, "    </TileMatrixSet>");
    }

    let _ = writeln!(xml, "  </Contents>");
    let _ = writeln!(
        xml,
        "  <ServiceMetadataURL xlink:href=\"{}\"/>",
        xml_escape(&format!("{wmts_url}?REQUEST=GetCapabilities"))
    );
    let _ = writeln!(xml, "</Capabilities>");

    let etag = format!("W/\"wmts-1.0.0-rev-{}\"", snapshot.revision);
    Ok(capabilities_xml_response(
        headers,
        xml,
        "application/xml; charset=utf-8",
        &etag,
        ctx,
    ))
}
