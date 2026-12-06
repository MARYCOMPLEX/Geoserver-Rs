//! WFS 1.1.0 & 2.0.0 `GetCapabilities` XML generator (`WFS-01`, `WFS-02`, `WFST-06`).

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
use gs_catalog::{CatalogSnapshot, LayerInfo, ResourceKind};
use gs_kernel::{xml_escape, BBox2D, GsResult, RequestContext};
use std::fmt::Write as _;

/// Generate WFS 1.1.0 or 2.0.0 `GetCapabilities` XML response.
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

    let version = req.version.as_deref().unwrap_or("2.0.0");
    let is_200 = version.starts_with("2.");
    let preferred_lang =
        resolve_preferred_language(req.kvp.get("LANGUAGE").map(String::as_str), ctx);
    let wfs_url = url_builder.service_url("wfs");

    let mut xml = String::with_capacity(8192);
    let _ = writeln!(xml, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    if is_200 {
        let _ = writeln!(
            xml,
            "<wfs:WFS_Capabilities version=\"2.0.0\" updateSequence=\"{}\" \
             xmlns:wfs=\"http://www.opengis.net/wfs/2.0\" \
             xmlns:ows=\"http://www.opengis.net/ows/1.1\" \
             xmlns:fes=\"http://www.opengis.net/fes/2.0\" \
             xmlns:gml=\"http://www.opengis.net/gml/3.2\" \
             xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
             xmlns:xs=\"http://www.w3.org/2001/XMLSchema\">",
            snapshot.revision
        );
    } else {
        let _ = writeln!(
            xml,
            "<wfs:WFS_Capabilities version=\"1.1.0\" updateSequence=\"{}\" \
             xmlns:wfs=\"http://www.opengis.net/wfs\" \
             xmlns:ows=\"http://www.opengis.net/ows\" \
             xmlns:ogc=\"http://www.opengis.net/ogc\" \
             xmlns:gml=\"http://www.opengis.net/gml\" \
             xmlns:xlink=\"http://www.w3.org/1999/xlink\">",
            snapshot.revision
        );
    }

    write_ows_service_identification(
        &mut xml,
        "WFS",
        &["2.0.0", "1.1.0"],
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
        &wfs_url,
        true,
        true,
        &[("AcceptVersions", &["2.0.0", "1.1.0"])],
    );
    write_ows_operation(
        &mut xml,
        "DescribeFeatureType",
        &wfs_url,
        true,
        true,
        &[(
            "outputFormat",
            if is_200 {
                &[
                    "application/gml+xml; version=3.2",
                    "text/xml; subtype=gml/3.2",
                ]
            } else {
                &["text/xml; subtype=gml/3.1.1"]
            },
        )],
    );
    write_ows_operation(
        &mut xml,
        "GetFeature",
        &wfs_url,
        true,
        true,
        &[(
            "outputFormat",
            &[
                "application/gml+xml; version=3.2",
                "text/xml; subtype=gml/3.1.1",
                "text/xml; subtype=gml/2.1.2",
                "application/json",
                "text/csv",
                "shape-zip",
                "application/geopackage+sqlite3",
                "application/flatgeobuf",
            ],
        )],
    );
    if is_200 {
        write_ows_operation(&mut xml, "GetPropertyValue", &wfs_url, true, true, &[]);
        write_ows_operation(&mut xml, "ListStoredQueries", &wfs_url, true, true, &[]);
        write_ows_operation(&mut xml, "DescribeStoredQueries", &wfs_url, true, true, &[]);
        write_ows_operation(&mut xml, "CreateStoredQuery", &wfs_url, false, true, &[]);
        write_ows_operation(&mut xml, "DropStoredQuery", &wfs_url, true, true, &[]);
    }
    if svc_cfg.wfs_transactional_enabled {
        write_ows_operation(&mut xml, "Transaction", &wfs_url, false, true, &[]);
    }

    if is_200 {
        let count_str = svc_cfg.wfs_max_features.to_string();
        let tx_val = if svc_cfg.wfs_transactional_enabled {
            "TRUE"
        } else {
            "FALSE"
        };
        for (name, val) in [
            ("ImplementsBasicWFS", "TRUE"),
            ("ImplementsTransactionalWFS", tx_val),
            // Explicitly FALSE per WFST-06 (LockFeature not claimed)
            ("ImplementsLockingWFS", "FALSE"),
            ("KVPEncoding", "TRUE"),
            ("XMLEncoding", "TRUE"),
            ("SOAPEncoding", "FALSE"),
            ("ImplementsInheritance", "FALSE"),
            ("ImplementsRemoteResolve", "FALSE"),
            ("ImplementsResultPaging", "TRUE"),
            ("ImplementsStandardJoins", "FALSE"),
            ("ImplementsSpatialJoins", "FALSE"),
            ("ImplementsTemporalJoins", "FALSE"),
            ("ImplementsFeatureVersioning", "FALSE"),
            ("ManageStoredQueries", "TRUE"),
            ("CountDefault", count_str.as_str()),
        ] {
            let _ = writeln!(
                xml,
                "    <ows:Constraint name=\"{name}\"><ows:NoValues/><ows:DefaultValue>{val}</ows:DefaultValue></ows:Constraint>"
            );
        }
    }
    let _ = writeln!(xml, "  </ows:OperationsMetadata>");

    // <FeatureTypeList> (only vector layers)
    let _ = writeln!(xml, "  <wfs:FeatureTypeList>");
    let mut vec_layers: Vec<(&LayerInfo, String)> = Vec::new();
    for layer in snapshot.layers_by_id.values() {
        let Some(ws) = snapshot.workspaces_by_id.get(&layer.workspace_id) else {
            continue;
        };
        let Some(res) = snapshot.resources_by_id.get(&layer.resource_id) else {
            continue;
        };
        if res.kind != ResourceKind::Vector {
            continue;
        }
        if !layer_visible_in_capabilities(state, snapshot, ctx, ws, layer, "WFS") {
            continue;
        }
        let pub_name = scoped_layer_name(ctx.virtual_scope, ws, layer);
        vec_layers.push((layer.as_ref(), pub_name));
    }
    vec_layers.sort_by(|a, b| a.1.cmp(&b.1));

    for (layer, pub_name) in vec_layers {
        let Some(res) = snapshot.resources_by_id.get(&layer.resource_id) else {
            continue;
        };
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
        let ll = res.latlon_bbox.unwrap_or_else(BBox2D::world_wgs84);

        let _ = writeln!(xml, "    <wfs:FeatureType>");
        let _ = writeln!(xml, "      <wfs:Name>{}</wfs:Name>", xml_escape(&pub_name));
        let _ = writeln!(xml, "      <wfs:Title>{}</wfs:Title>", xml_escape(title));
        if !abs.is_empty() {
            let _ = writeln!(
                xml,
                "      <wfs:Abstract>{}</wfs:Abstract>",
                xml_escape(abs)
            );
        }
        if is_200 {
            let _ = writeln!(
                xml,
                "      <wfs:DefaultCRS>{}</wfs:DefaultCRS>",
                xml_escape(&format_crs_urn(&res.declared_crs))
            );
            let _ = writeln!(
                xml,
                "      <wfs:OtherCRS>urn:ogc:def:crs:EPSG::3857</wfs:OtherCRS>"
            );
            let _ = writeln!(
                xml,
                "      <wfs:OtherCRS>urn:ogc:def:crs:OGC:1.3:CRS84</wfs:OtherCRS>"
            );
        } else {
            let _ = writeln!(
                xml,
                "      <wfs:DefaultSRS>{}</wfs:DefaultSRS>",
                xml_escape(&format_crs_urn(&res.declared_crs))
            );
            let _ = writeln!(xml, "      <wfs:OtherSRS>EPSG:3857</wfs:OtherSRS>");
            let _ = writeln!(xml, "      <wfs:OtherSRS>EPSG:4326</wfs:OtherSRS>");
        }
        let _ = writeln!(xml, "      <wfs:OutputFormats>");
        let _ = writeln!(
            xml,
            "        <wfs:Format>application/gml+xml; version=3.2</wfs:Format>"
        );
        let _ = writeln!(xml, "        <wfs:Format>application/json</wfs:Format>");
        let _ = writeln!(xml, "        <wfs:Format>text/csv</wfs:Format>");
        let _ = writeln!(xml, "        <wfs:Format>shape-zip</wfs:Format>");
        let _ = writeln!(
            xml,
            "        <wfs:Format>application/geopackage+sqlite3</wfs:Format>"
        );
        let _ = writeln!(
            xml,
            "        <wfs:Format>application/flatgeobuf</wfs:Format>"
        );
        let _ = writeln!(xml, "      </wfs:OutputFormats>");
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
        let _ = writeln!(xml, "    </wfs:FeatureType>");
    }
    let _ = writeln!(xml, "  </wfs:FeatureTypeList>");

    // Filter Capabilities
    if is_200 {
        let _ = writeln!(xml, "  <fes:Filter_Capabilities>");
        let _ = writeln!(xml, "    <fes:Conformance>");
        for name in [
            "ImplementsQuery",
            "ImplementsAdHocQuery",
            "ImplementsMinStandardFilter",
            "ImplementsStandardFilter",
            "ImplementsMinSpatialFilter",
            "ImplementsSpatialFilter",
            "ImplementsMinTemporalFilter",
            "ImplementsSorting",
        ] {
            let _ = writeln!(
                xml,
                "      <fes:Constraint name=\"{name}\"><ows:NoValues/><ows:DefaultValue>TRUE</ows:DefaultValue></fes:Constraint>"
            );
        }
        let _ = writeln!(xml, "    </fes:Conformance>");
        let _ = writeln!(
            xml,
            "    <fes:Id_Capabilities><fes:ResourceIdentifier name=\"fes:ResourceId\"/></fes:Id_Capabilities>"
        );
        let _ = writeln!(
            xml,
            "    <fes:Scalar_Capabilities><fes:LogicalOperators/><fes:ComparisonOperators>"
        );
        for op in [
            "PropertyIsEqualTo",
            "PropertyIsNotEqualTo",
            "PropertyIsLessThan",
            "PropertyIsGreaterThan",
            "PropertyIsLessThanOrEqualTo",
            "PropertyIsGreaterThanOrEqualTo",
            "PropertyIsLike",
            "PropertyIsNull",
            "PropertyIsBetween",
        ] {
            let _ = writeln!(xml, "      <fes:ComparisonOperator name=\"{op}\"/>");
        }
        let _ = writeln!(
            xml,
            "    </fes:ComparisonOperators></fes:Scalar_Capabilities>"
        );
        let _ = writeln!(xml, "    <fes:Spatial_Capabilities><fes:GeometryOperands>");
        for g in ["gml:Envelope", "gml:Point", "gml:LineString", "gml:Polygon"] {
            let _ = writeln!(xml, "      <fes:GeometryOperand name=\"{g}\"/>");
        }
        let _ = writeln!(xml, "    </fes:GeometryOperands><fes:SpatialOperators>");
        for sp in [
            "BBOX",
            "Intersects",
            "Within",
            "Contains",
            "Disjoint",
            "Touches",
            "Overlaps",
            "Crosses",
            "Equals",
            "DWithin",
            "Beyond",
        ] {
            let _ = writeln!(xml, "      <fes:SpatialOperator name=\"{sp}\"/>");
        }
        let _ = writeln!(
            xml,
            "    </fes:SpatialOperators></fes:Spatial_Capabilities>"
        );
        let _ = writeln!(xml, "  </fes:Filter_Capabilities>");
    } else {
        let _ = writeln!(xml, "  <ogc:Filter_Capabilities>");
        let _ = writeln!(xml, "    <ogc:Spatial_Capabilities><ogc:GeometryOperands>");
        let _ = writeln!(
            xml,
            "      <ogc:GeometryOperand>gml:Envelope</ogc:GeometryOperand>"
        );
        let _ = writeln!(
            xml,
            "      <ogc:GeometryOperand>gml:Point</ogc:GeometryOperand>"
        );
        let _ = writeln!(
            xml,
            "      <ogc:GeometryOperand>gml:LineString</ogc:GeometryOperand>"
        );
        let _ = writeln!(
            xml,
            "      <ogc:GeometryOperand>gml:Polygon</ogc:GeometryOperand>"
        );
        let _ = writeln!(xml, "    </ogc:GeometryOperands><ogc:SpatialOperators>");
        let _ = writeln!(xml, "      <ogc:SpatialOperator name=\"BBOX\"/>");
        let _ = writeln!(xml, "      <ogc:SpatialOperator name=\"Intersects\"/>");
        let _ = writeln!(xml, "      <ogc:SpatialOperator name=\"Within\"/>");
        let _ = writeln!(xml, "      <ogc:SpatialOperator name=\"Contains\"/>");
        let _ = writeln!(
            xml,
            "    </ogc:SpatialOperators></ogc:Spatial_Capabilities>"
        );
        let _ = writeln!(
            xml,
            "    <ogc:Scalar_Capabilities><ogc:LogicalOperators/><ogc:ComparisonOperators>"
        );
        let _ = writeln!(
            xml,
            "      <ogc:ComparisonOperator>EqualTo</ogc:ComparisonOperator>"
        );
        let _ = writeln!(
            xml,
            "      <ogc:ComparisonOperator>NotEqualTo</ogc:ComparisonOperator>"
        );
        let _ = writeln!(
            xml,
            "      <ogc:ComparisonOperator>LessThan</ogc:ComparisonOperator>"
        );
        let _ = writeln!(
            xml,
            "      <ogc:ComparisonOperator>GreaterThan</ogc:ComparisonOperator>"
        );
        let _ = writeln!(
            xml,
            "      <ogc:ComparisonOperator>Like</ogc:ComparisonOperator>"
        );
        let _ = writeln!(
            xml,
            "      <ogc:ComparisonOperator>Between</ogc:ComparisonOperator>"
        );
        let _ = writeln!(
            xml,
            "      <ogc:ComparisonOperator>NullCheck</ogc:ComparisonOperator>"
        );
        let _ = writeln!(
            xml,
            "    </ogc:ComparisonOperators></ogc:Scalar_Capabilities>"
        );
        let _ = writeln!(
            xml,
            "    <ogc:Id_Capabilities><ogc:FID/></ogc:Id_Capabilities>"
        );
        let _ = writeln!(xml, "  </ogc:Filter_Capabilities>");
    }

    let _ = writeln!(xml, "</wfs:WFS_Capabilities>");
    let etag = format!("W/\"wfs-{}-rev-{}\"", version, snapshot.revision);
    Ok(capabilities_xml_response(
        headers,
        xml,
        "application/xml; charset=utf-8",
        &etag,
        ctx,
    ))
}
