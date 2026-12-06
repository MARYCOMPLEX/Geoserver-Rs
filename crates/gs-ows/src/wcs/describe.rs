//! WCS 2.0.1 `DescribeCoverage` XML generator (`WCS-02`).

use crate::axis::format_crs_uri;
use crate::common::enforce_layer_acl;
use crate::state::OwsAppState;
use crate::OwsRequest;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use gs_catalog::{
    CatalogSnapshot, LayerInfo, PublishedRef, ResourceInfo, ResourceKind, WorkspaceInfo,
};
use gs_kernel::{xml_escape, GsError, GsResult, RequestContext};
use gs_security::AccessMode;
use quick_xml::events::Event;
use quick_xml::Reader;
use std::fmt::Write as _;

/// Handle WCS 2.0.1 `DescribeCoverage` (KVP `COVERAGEID=` or XML POST).
pub async fn handle_describe_coverage(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
) -> GsResult<Response> {
    let mut coverage_ids: Vec<String> = Vec::new();
    if let Some(raw) = req.kvp.get("COVERAGEID").filter(|s| !s.trim().is_empty()) {
        for id in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            coverage_ids.push(id.to_owned());
        }
    } else if let Some(ref xml_body) = req.xml_body {
        coverage_ids.extend(parse_coverage_ids_from_xml(xml_body));
    }

    if coverage_ids.is_empty() {
        return Err(GsError::missing_param(
            "COVERAGEID",
            "COVERAGEID parameter is required for DescribeCoverage",
        ));
    }

    let mut xml = String::with_capacity(4096);
    let _ = writeln!(xml, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    let _ = writeln!(
        xml,
        "<wcs:CoverageDescriptions \
         xmlns:wcs=\"http://www.opengis.net/wcs/2.0\" \
         xmlns:gml=\"http://www.opengis.net/gml/3.2\" \
         xmlns:gmlcov=\"http://www.opengis.net/gmlcov/1.0\" \
         xmlns:swe=\"http://www.opengis.net/swe/2.0\">"
    );

    for raw_id in &coverage_ids {
        let (ws, layer, res) = resolve_coverage_layer(snapshot, ctx, raw_id)?;
        enforce_layer_acl(
            state,
            snapshot,
            ctx,
            ws,
            layer,
            "WCS",
            "DescribeCoverage",
            AccessMode::Read,
        )?;
        let store = snapshot
            .stores_by_id
            .get(&res.store_id)
            .ok_or_else(|| GsError::not_found("Store", res.store_id.to_string()))?;
        let reader = state.data_provider.coverage_reader(ctx, store, res).await?;
        let meta = reader.metadata();
        let crs_uri = format_crs_uri(&meta.crs);
        let safe_gml_id = raw_id.replace(':', "__");
        let uom = if meta.crs.epsg_code() == Some(4326) || meta.crs.epsg_code() == Some(4490) {
            "deg"
        } else {
            "m"
        };

        let _ = writeln!(
            xml,
            "  <wcs:CoverageDescription gml:id=\"{}\">",
            xml_escape(&safe_gml_id)
        );
        let _ = writeln!(xml, "    <gml:boundedBy>");
        let _ = writeln!(
            xml,
            "      <gml:Envelope srsName=\"{}\" axisLabels=\"x y\" uomLabels=\"{uom} {uom}\" srsDimension=\"2\">",
            xml_escape(&crs_uri)
        );
        let _ = writeln!(
            xml,
            "        <gml:lowerCorner>{} {}</gml:lowerCorner>",
            meta.bounds.min_x, meta.bounds.min_y
        );
        let _ = writeln!(
            xml,
            "        <gml:upperCorner>{} {}</gml:upperCorner>",
            meta.bounds.max_x, meta.bounds.max_y
        );
        let _ = writeln!(xml, "      </gml:Envelope>");
        let _ = writeln!(xml, "    </gml:boundedBy>");
        let _ = writeln!(
            xml,
            "    <wcs:CoverageId>{}</wcs:CoverageId>",
            xml_escape(raw_id)
        );

        // DomainSet: RectifiedGrid
        let high_x = meta.width.saturating_sub(1);
        let high_y = meta.height.saturating_sub(1);
        let origin_x = meta.bounds.min_x + meta.pixel_size_x.abs() * 0.5;
        let origin_y = meta.bounds.max_y - meta.pixel_size_y.abs() * 0.5;

        let _ = writeln!(xml, "    <gml:domainSet>");
        let _ = writeln!(
            xml,
            "      <gml:RectifiedGrid dimension=\"2\" gml:id=\"{}.grid\">",
            xml_escape(&safe_gml_id)
        );
        let _ = writeln!(
            xml,
            "        <gml:limits><gml:GridEnvelope><gml:low>0 0</gml:low><gml:high>{high_x} {high_y}</gml:high></gml:GridEnvelope></gml:limits>"
        );
        let _ = writeln!(xml, "        <gml:axisLabels>i j</gml:axisLabels>");
        let _ = writeln!(
            xml,
            "        <gml:origin><gml:Point gml:id=\"{}.origin\" srsName=\"{}\"><gml:pos>{origin_x} {origin_y}</gml:pos></gml:Point></gml:origin>",
            xml_escape(&safe_gml_id),
            xml_escape(&crs_uri)
        );
        let _ = writeln!(
            xml,
            "        <gml:offsetVector srsName=\"{}\">{} 0</gml:offsetVector>",
            xml_escape(&crs_uri),
            meta.pixel_size_x.abs()
        );
        let _ = writeln!(
            xml,
            "        <gml:offsetVector srsName=\"{}\">0 -{}</gml:offsetVector>",
            xml_escape(&crs_uri),
            meta.pixel_size_y.abs()
        );
        let _ = writeln!(xml, "      </gml:RectifiedGrid>");
        let _ = writeln!(xml, "    </gml:domainSet>");

        // RangeType: swe:DataRecord
        let _ = writeln!(xml, "    <gmlcov:rangeType>");
        let _ = writeln!(xml, "      <swe:DataRecord>");
        for band in &meta.bands {
            let _ = writeln!(
                xml,
                "        <swe:field name=\"{}\">",
                xml_escape(&band.name)
            );
            let _ = writeln!(
                xml,
                "          <swe:Quantity definition=\"http://www.opengis.net/def/property/OGC/0/Quantity\">"
            );
            let _ = writeln!(
                xml,
                "            <swe:description>{} ({:?})</swe:description>",
                xml_escape(&band.name),
                band.data_type
            );
            if let Some(nd) = band.nodata {
                let _ = writeln!(
                    xml,
                    "            <swe:nilValues><swe:NilValues><swe:nilValue reason=\"http://www.opengis.net/def/nil/OGC/0/unknown\">{nd}</swe:nilValue></swe:NilValues></swe:nilValues>"
                );
            }
            let _ = writeln!(xml, "            <swe:uom code=\"W.m-2.Sr-1\"/>");
            if let (Some(mn), Some(mx)) = (band.min_value, band.max_value) {
                let _ = writeln!(
                    xml,
                    "            <swe:constraint><swe:AllowedValues><swe:interval>{mn} {mx}</swe:interval></swe:AllowedValues></swe:constraint>"
                );
            }
            let _ = writeln!(xml, "          </swe:Quantity>");
            let _ = writeln!(xml, "        </swe:field>");
        }
        let _ = writeln!(xml, "      </swe:DataRecord>");
        let _ = writeln!(xml, "    </gmlcov:rangeType>");

        // Dimensions metadata (TIME / ELEVATION / custom, WCS-02 / WCS-11)
        let dims = if !meta.dimensions.is_empty() {
            &meta.dimensions
        } else {
            &res.dimensions
        };
        if !dims.is_empty() {
            let _ = writeln!(xml, "    <gmlcov:metadata><gmlcov:Extension>");
            for dim in dims {
                let _ = writeln!(
                    xml,
                    "      <wcs:Dimension name=\"{}\" default=\"{}\">{}</wcs:Dimension>",
                    xml_escape(&dim.name),
                    xml_escape(dim.default_value.as_deref().unwrap_or("")),
                    xml_escape(&dim.extent_values.join(","))
                );
            }
            let _ = writeln!(xml, "    </gmlcov:Extension></gmlcov:metadata>");
        }

        let _ = writeln!(xml, "    <wcs:ServiceParameters>");
        let _ = writeln!(
            xml,
            "      <wcs:CoverageSubtype>RectifiedGridCoverage</wcs:CoverageSubtype>"
        );
        let _ = writeln!(xml, "      <wcs:nativeFormat>image/tiff</wcs:nativeFormat>");
        let _ = writeln!(xml, "    </wcs:ServiceParameters>");
        let _ = writeln!(xml, "  </wcs:CoverageDescription>");
    }

    let _ = writeln!(xml, "</wcs:CoverageDescriptions>");
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        xml,
    )
        .into_response())
}

/// Resolve a WCS `coverageId` (`ws:name`, `ws__name`, or scoped `name`) to a raster layer + resource.
pub fn resolve_coverage_layer<'a>(
    snapshot: &'a CatalogSnapshot,
    ctx: &RequestContext,
    raw_id: &str,
) -> GsResult<(&'a WorkspaceInfo, &'a LayerInfo, &'a ResourceInfo)> {
    let normalized = if !raw_id.contains(':') && raw_id.contains("__") {
        raw_id.replacen("__", ":", 1)
    } else {
        raw_id.to_owned()
    };

    if let gs_kernel::VirtualServiceScope::Layer {
        workspace_id,
        layer_id,
    } = ctx.virtual_scope
    {
        let ws = snapshot
            .workspaces_by_id
            .get(&workspace_id)
            .ok_or_else(|| GsError::not_found("Workspace", workspace_id.to_string()))?;
        let layer = snapshot
            .layers_by_id
            .get(&layer_id)
            .ok_or_else(|| GsError::not_found("Coverage", raw_id))?;
        let qname = format!("{}:{}", ws.name, layer.name);
        if normalized != layer.name && normalized != qname {
            return Err(GsError::not_found("Coverage", raw_id));
        }
        let res = snapshot
            .resources_by_id
            .get(&layer.resource_id)
            .ok_or_else(|| GsError::not_found("Resource", layer.resource_id.to_string()))?;
        if res.kind != ResourceKind::Raster {
            return Err(GsError::invalid_param(
                "COVERAGEID",
                format!("'{raw_id}' is not a raster coverage"),
            ));
        }
        return Ok((ws.as_ref(), layer.as_ref(), res.as_ref()));
    }

    let pub_ref = snapshot
        .resolve_published(ctx.virtual_scope.workspace_id(), &normalized)
        .or_else(|| snapshot.resolve_published(ctx.virtual_scope.workspace_id(), raw_id))
        .ok_or_else(|| GsError::not_found("Coverage", raw_id))?;
    let PublishedRef::Layer(layer_id) = pub_ref else {
        return Err(GsError::invalid_param(
            "COVERAGEID",
            format!("'{raw_id}' is a layer group, not a coverage"),
        ));
    };
    let layer = snapshot
        .layers_by_id
        .get(&layer_id)
        .ok_or_else(|| GsError::not_found("Coverage", raw_id))?;
    let ws = snapshot
        .workspaces_by_id
        .get(&layer.workspace_id)
        .ok_or_else(|| GsError::not_found("Workspace", layer.workspace_id.to_string()))?;
    let res = snapshot
        .resources_by_id
        .get(&layer.resource_id)
        .ok_or_else(|| GsError::not_found("Resource", layer.resource_id.to_string()))?;
    if res.kind != ResourceKind::Raster {
        return Err(GsError::invalid_param(
            "COVERAGEID",
            format!("'{raw_id}' is not a raster coverage"),
        ));
    }
    Ok((ws.as_ref(), layer.as_ref(), res.as_ref()))
}

fn parse_coverage_ids_from_xml(xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut ids = Vec::new();
    let mut in_id = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if e.local_name()
                    .into_inner()
                    .eq_ignore_ascii_case("CoverageId")
                {
                    in_id = true;
                }
            }
            Ok(Event::Text(t)) if in_id => {
                let s = t.xml10_content().trim().to_owned();
                if !s.is_empty() {
                    ids.push(s);
                }
            }
            Ok(Event::End(e)) => {
                if e.local_name()
                    .into_inner()
                    .eq_ignore_ascii_case("CoverageId")
                {
                    in_id = false;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    ids
}
