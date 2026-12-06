//! Dynamic XML Schema (XSD) `DescribeFeatureType` generator for WFS 1.1.0 & 2.0.0 (`WFS-03`).

use crate::common::{enforce_layer_acl, layer_visible_in_capabilities};
use crate::state::OwsAppState;
use crate::OwsRequest;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use gs_catalog::{CatalogSnapshot, LayerInfo, PublishedRef, ResourceKind, WorkspaceInfo};
use gs_geo::GeometryType;
use gs_kernel::{xml_escape, GsError, GsResult, RequestContext};
use gs_security::AccessMode;
use gs_store_api::FieldType;
use quick_xml::events::Event;
use quick_xml::Reader;
use std::fmt::Write as _;

/// Generate dynamic XSD `DescribeFeatureType` response for one or more vector feature types.
pub async fn handle_describe_feature_type(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
) -> GsResult<Response> {
    let version = req.version.as_deref().unwrap_or("2.0.0");
    let is_200 = version.starts_with("2.");

    let mut type_names: Vec<String> = Vec::new();
    if let Some(raw) = req
        .kvp
        .get("TYPENAMES")
        .or_else(|| req.kvp.get("TYPENAME"))
        .filter(|s| !s.trim().is_empty())
    {
        for t in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            type_names.push(t.to_owned());
        }
    } else if let Some(ref xml_body) = req.xml_body {
        type_names.extend(parse_type_names_from_xml(xml_body));
    }

    let resolved: Vec<(&WorkspaceInfo, &LayerInfo)> = if type_names.is_empty() {
        let mut all = Vec::new();
        for layer in snapshot.layers_by_id.values() {
            let Some(ws) = snapshot.workspaces_by_id.get(&layer.workspace_id) else {
                continue;
            };
            let Some(res) = snapshot.resources_by_id.get(&layer.resource_id) else {
                continue;
            };
            if res.kind == ResourceKind::Vector
                && layer_visible_in_capabilities(state, snapshot, ctx, ws, layer, "WFS")
            {
                all.push((ws.as_ref(), layer.as_ref()));
            }
        }
        all.sort_by(|a, b| a.1.name.cmp(&b.1.name));
        all
    } else {
        let mut list = Vec::new();
        for raw_name in &type_names {
            let (ws, layer) = resolve_vector_layer(snapshot, ctx, raw_name)?;
            list.push((ws, layer));
        }
        list
    };

    let (gml_ns, gml_schema_loc) = if is_200 {
        (
            "http://www.opengis.net/gml/3.2",
            "http://schemas.opengis.net/gml/3.2.1/gml.xsd",
        )
    } else {
        (
            "http://www.opengis.net/gml",
            "http://schemas.opengis.net/gml/3.1.1/base/gml.xsd",
        )
    };

    let (target_ns, target_prefix) = resolved
        .first()
        .map(|(ws, _)| (ws.namespace_uri.as_str(), ws.name.as_str()))
        .unwrap_or(("http://geoserver-rs.local/wfs", "gs"));

    let mut xsd = String::with_capacity(4096);
    let _ = writeln!(xsd, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    let _ = writeln!(
        xsd,
        "<xsd:schema xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" \
         xmlns:gml=\"{gml_ns}\" \
         xmlns:{prefix}=\"{ns}\" \
         targetNamespace=\"{ns}\" \
         elementFormDefault=\"qualified\">",
        prefix = xml_escape(target_prefix),
        ns = xml_escape(target_ns)
    );
    let _ = writeln!(
        xsd,
        "  <xsd:import namespace=\"{gml_ns}\" schemaLocation=\"{gml_schema_loc}\"/>"
    );

    for (ws, layer) in resolved {
        let acl = enforce_layer_acl(
            state,
            snapshot,
            ctx,
            ws,
            layer,
            "WFS",
            "DescribeFeatureType",
            AccessMode::Read,
        )?;
        let res = snapshot
            .resources_by_id
            .get(&layer.resource_id)
            .ok_or_else(|| GsError::not_found("Resource", layer.resource_id.to_string()))?;
        let store = snapshot
            .stores_by_id
            .get(&res.store_id)
            .ok_or_else(|| GsError::not_found("Store", res.store_id.to_string()))?;
        let vector_store = state.data_provider.vector_store(ctx, store).await?;
        let mut schema = (*vector_store.schema(ctx, &res.native_name).await?).clone();
        if let Some(ref allowed) = acl.allowed_attributes {
            schema = schema.project(allowed, true);
        }

        let type_name = format!("{}Type", layer.name);
        let _ = writeln!(
            xsd,
            "  <xsd:complexType name=\"{}\">",
            xml_escape(&type_name)
        );
        let _ = writeln!(xsd, "    <xsd:complexContent>");
        let _ = writeln!(
            xsd,
            "      <xsd:extension base=\"gml:AbstractFeatureType\">"
        );
        let _ = writeln!(xsd, "        <xsd:sequence>");
        for field in &schema.fields {
            let xsd_type = field_type_to_xsd(&field.field_type, is_200);
            let min_occurs = if field.nullable { 0 } else { 1 };
            let nillable = if field.nullable { "true" } else { "false" };
            let _ = writeln!(
                xsd,
                "          <xsd:element name=\"{}\" type=\"{xsd_type}\" minOccurs=\"{min_occurs}\" maxOccurs=\"1\" nillable=\"{nillable}\"/>",
                xml_escape(&field.name)
            );
        }
        let _ = writeln!(xsd, "        </xsd:sequence>");
        let _ = writeln!(xsd, "      </xsd:extension>");
        let _ = writeln!(xsd, "    </xsd:complexContent>");
        let _ = writeln!(xsd, "  </xsd:complexType>");
        let _ = writeln!(
            xsd,
            "  <xsd:element name=\"{}\" type=\"{}:{}\" substitutionGroup=\"{}\"/>",
            xml_escape(&layer.name),
            xml_escape(target_prefix),
            xml_escape(&type_name),
            if is_200 {
                "gml:AbstractFeature"
            } else {
                "gml:_Feature"
            }
        );
    }

    let _ = writeln!(xsd, "</xsd:schema>");

    let content_type = if is_200 {
        "application/gml+xml; version=3.2; charset=utf-8"
    } else {
        "text/xml; subtype=gml/3.1.1; charset=utf-8"
    };
    Ok((StatusCode::OK, [(header::CONTENT_TYPE, content_type)], xsd).into_response())
}

/// Resolve a vector feature type name (qualified `ws:name` or scoped local `name`) from `CatalogSnapshot`.
pub fn resolve_vector_layer<'a>(
    snapshot: &'a CatalogSnapshot,
    ctx: &RequestContext,
    raw_name: &str,
) -> GsResult<(&'a WorkspaceInfo, &'a LayerInfo)> {
    // Enforce Layer virtual scope if active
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
            .ok_or_else(|| GsError::not_found("Layer", raw_name))?;
        let qname = format!("{}:{}", ws.name, layer.name);
        if raw_name != layer.name && raw_name != qname {
            return Err(GsError::not_found("FeatureType", raw_name));
        }
        return Ok((ws.as_ref(), layer.as_ref()));
    }

    let pub_ref = snapshot
        .resolve_published(ctx.virtual_scope.workspace_id(), raw_name)
        .ok_or_else(|| GsError::not_found("FeatureType", raw_name))?;
    let PublishedRef::Layer(layer_id) = pub_ref else {
        return Err(GsError::invalid_param(
            "TYPENAMES",
            format!("'{raw_name}' is a layer group, not a WFS feature type"),
        ));
    };
    let layer = snapshot
        .layers_by_id
        .get(&layer_id)
        .ok_or_else(|| GsError::not_found("FeatureType", raw_name))?;
    let ws = snapshot
        .workspaces_by_id
        .get(&layer.workspace_id)
        .ok_or_else(|| GsError::not_found("Workspace", layer.workspace_id.to_string()))?;
    let res = snapshot
        .resources_by_id
        .get(&layer.resource_id)
        .ok_or_else(|| GsError::not_found("Resource", layer.resource_id.to_string()))?;
    if res.kind != ResourceKind::Vector {
        return Err(GsError::invalid_param(
            "TYPENAMES",
            format!("layer '{raw_name}' is not a vector feature type"),
        ));
    }
    Ok((ws.as_ref(), layer.as_ref()))
}

fn field_type_to_xsd(ft: &FieldType, gml32: bool) -> &'static str {
    match ft {
        FieldType::Boolean => "xsd:boolean",
        FieldType::Int32 => "xsd:int",
        FieldType::Int64 => "xsd:long",
        FieldType::Float32 => "xsd:float",
        FieldType::Float64 => "xsd:double",
        FieldType::Decimal => "xsd:decimal",
        FieldType::String | FieldType::Uuid | FieldType::Json | FieldType::Array { .. } => {
            "xsd:string"
        }
        FieldType::Binary => "xsd:base64Binary",
        FieldType::Date => "xsd:date",
        FieldType::DateTime => "xsd:dateTime",
        FieldType::Geometry { geometry_type } => match (geometry_type, gml32) {
            (GeometryType::Point, _) => "gml:PointPropertyType",
            (GeometryType::LineString, true) => "gml:CurvePropertyType",
            (GeometryType::LineString, false) => "gml:LineStringPropertyType",
            (GeometryType::Polygon, true) => "gml:SurfacePropertyType",
            (GeometryType::Polygon, false) => "gml:PolygonPropertyType",
            (GeometryType::MultiPoint, _) => "gml:MultiPointPropertyType",
            (GeometryType::MultiLineString, true) => "gml:MultiCurvePropertyType",
            (GeometryType::MultiLineString, false) => "gml:MultiLineStringPropertyType",
            (GeometryType::MultiPolygon, true) => "gml:MultiSurfacePropertyType",
            (GeometryType::MultiPolygon, false) => "gml:MultiPolygonPropertyType",
            (GeometryType::GeometryCollection, _) => "gml:MultiGeometryPropertyType",
            (GeometryType::Geometry, _) => "gml:GeometryPropertyType",
        },
    }
}

fn parse_type_names_from_xml(xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut out = Vec::new();
    let mut in_type_name = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if e.local_name().into_inner().eq_ignore_ascii_case("TypeName") {
                    in_type_name = true;
                }
            }
            Ok(Event::Text(t)) if in_type_name => {
                let s = t.xml10_content().trim().to_owned();
                if !s.is_empty() {
                    out.push(s);
                }
            }
            Ok(Event::End(e)) => {
                if e.local_name().into_inner().eq_ignore_ascii_case("TypeName") {
                    in_type_name = false;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}
