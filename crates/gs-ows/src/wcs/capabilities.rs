//! WCS 2.0.1 `GetCapabilities` XML generator (`WCS-01`, Decision D-14).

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
use gs_catalog::{CatalogSnapshot, LayerInfo, ResourceKind};
use gs_kernel::{xml_escape, BBox2D, GsResult, RequestContext};
use std::fmt::Write as _;

const WCS_201_PROFILES: &[&str] = &[
    "http://www.opengis.net/spec/WCS/2.0/conf/core",
    "http://www.opengis.net/spec/WCS_protocol-binding_get-kvp/1.0/conf/get-kvp",
    "http://www.opengis.net/spec/WCS_protocol-binding_post-xml/1.0/conf/post-xml",
    "http://www.opengis.net/spec/WCS_service-extension_scaling/1.0/conf/scaling",
    "http://www.opengis.net/spec/WCS_service-extension_interpolation/1.0/conf/interpolation",
    "http://www.opengis.net/spec/WCS_service-extension_range-subsetting/1.0/conf/record-subsetting",
    "http://www.opengis.net/spec/WCS_service-extension_crs/1.0/conf/crs",
    "http://www.opengis.net/spec/WCS_coverage-encoding_geotiff/1.0/conf/geotiff",
];

/// Generate WCS 2.0.1 `GetCapabilities` XML response.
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
    let wcs_url = url_builder.service_url("wcs");

    let mut xml = String::with_capacity(8192);
    let _ = writeln!(xml, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    let _ = writeln!(
        xml,
        "<wcs:Capabilities version=\"2.0.1\" updateSequence=\"{}\" \
         xmlns:wcs=\"http://www.opengis.net/wcs/2.0\" \
         xmlns:ows=\"http://www.opengis.net/ows/2.0\" \
         xmlns:gml=\"http://www.opengis.net/gml/3.2\" \
         xmlns:crs=\"http://www.opengis.net/wcs/crs/1.0\" \
         xmlns:int=\"http://www.opengis.net/wcs/interpolation/1.0\" \
         xmlns:xlink=\"http://www.w3.org/1999/xlink\">",
        snapshot.revision
    );

    write_ows_service_identification(
        &mut xml,
        "OGC WCS",
        &["2.0.1"],
        WCS_201_PROFILES,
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
        &wcs_url,
        true,
        true,
        &[("AcceptVersions", &["2.0.1"])],
    );
    write_ows_operation(&mut xml, "DescribeCoverage", &wcs_url, true, true, &[]);
    write_ows_operation(
        &mut xml,
        "GetCoverage",
        &wcs_url,
        true,
        true,
        &[(
            "format",
            &[
                "image/tiff",
                "image/geotiff",
                "image/tiff; application=geotiff; profile=cloud-optimized",
                "image/png",
                "image/jpeg",
            ],
        )],
    );
    let _ = writeln!(xml, "  </ows:OperationsMetadata>");

    // <wcs:ServiceMetadata>
    let _ = writeln!(xml, "  <wcs:ServiceMetadata>");
    for fmt in [
        "image/tiff",
        "image/geotiff",
        "image/tiff; application=geotiff; profile=cloud-optimized",
        "image/png",
        "image/jpeg",
    ] {
        let _ = writeln!(xml, "    <wcs:formatSupported>{fmt}</wcs:formatSupported>");
    }
    let _ = writeln!(xml, "    <wcs:Extension>");
    let _ = writeln!(xml, "      <crs:CrsMetadata>");
    for uri in [
        "http://www.opengis.net/def/crs/EPSG/0/4326",
        "http://www.opengis.net/def/crs/EPSG/0/3857",
        "http://www.opengis.net/def/crs/EPSG/0/4490",
        "http://www.opengis.net/def/crs/OGC/1.3/CRS84",
    ] {
        let _ = writeln!(xml, "        <crs:crsSupported>{uri}</crs:crsSupported>");
    }
    let _ = writeln!(xml, "      </crs:CrsMetadata>");
    let _ = writeln!(xml, "      <int:InterpolationMetadata>");
    for interp in [
        "http://www.opengis.net/def/interpolation/OGC/1/nearest-neighbour",
        "http://www.opengis.net/def/interpolation/OGC/1/linear",
        "http://www.opengis.net/def/interpolation/OGC/1/cubic",
    ] {
        let _ = writeln!(
            xml,
            "        <int:interpolationSupported>{interp}</int:interpolationSupported>"
        );
    }
    let _ = writeln!(xml, "      </int:InterpolationMetadata>");
    let _ = writeln!(xml, "    </wcs:Extension>");
    let _ = writeln!(xml, "  </wcs:ServiceMetadata>");

    // <wcs:Contents> (only raster coverages)
    let _ = writeln!(xml, "  <wcs:Contents>");
    let mut coverages: Vec<(&LayerInfo, String)> = Vec::new();
    for layer in snapshot.layers_by_id.values() {
        let Some(ws) = snapshot.workspaces_by_id.get(&layer.workspace_id) else {
            continue;
        };
        let Some(res) = snapshot.resources_by_id.get(&layer.resource_id) else {
            continue;
        };
        if res.kind != ResourceKind::Raster {
            continue;
        }
        if !layer_visible_in_capabilities(state, snapshot, ctx, ws, layer, "WCS") {
            continue;
        }
        let pub_name = scoped_layer_name(ctx.virtual_scope, ws, layer);
        coverages.push((layer.as_ref(), pub_name));
    }
    coverages.sort_by(|a, b| a.1.cmp(&b.1));

    for (layer, pub_name) in coverages {
        let default_title = layer.title.as_deref().unwrap_or(&pub_name);
        let title = select_localized(
            &layer.localized_titles,
            default_title,
            preferred_lang.as_deref(),
        );
        let ll = snapshot
            .resources_by_id
            .get(&layer.resource_id)
            .and_then(|r| r.latlon_bbox)
            .unwrap_or_else(BBox2D::world_wgs84);

        // WCS 2.0 CoverageIds conventionally replace ':' with '__' when needed, while we accept both
        let _ = writeln!(xml, "    <wcs:CoverageSummary>");
        let _ = writeln!(xml, "      <ows:Title>{}</ows:Title>", xml_escape(title));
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
            "      <wcs:CoverageId>{}</wcs:CoverageId>",
            xml_escape(&pub_name)
        );
        let _ = writeln!(
            xml,
            "      <wcs:CoverageSubtype>RectifiedGridCoverage</wcs:CoverageSubtype>"
        );
        let _ = writeln!(xml, "    </wcs:CoverageSummary>");
    }
    let _ = writeln!(xml, "  </wcs:Contents>");
    let _ = writeln!(xml, "</wcs:Capabilities>");

    let etag = format!("W/\"wcs-2.0.1-rev-{}\"", snapshot.revision);
    Ok(capabilities_xml_response(
        headers,
        xml,
        "application/xml; charset=utf-8",
        &etag,
        ctx,
    ))
}
