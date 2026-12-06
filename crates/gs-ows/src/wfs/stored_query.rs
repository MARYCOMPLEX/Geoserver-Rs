//! WFS 2.0 Stored Queries (`WFS-10`):
//! `ListStoredQueries`, `DescribeStoredQueries`, `GetFeatureById`, `CreateStoredQuery`, `DropStoredQuery`.

use crate::state::{OwsAppState, StoredQueryDefinition, StoredQueryParameter};
use crate::OwsRequest;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use gs_kernel::{xml_escape, GsError, GsResult};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::fmt::Write as _;

/// Handle `ListStoredQueries` (WFS 2.0 §14.3).
pub fn handle_list_stored_queries(state: &OwsAppState) -> GsResult<Response> {
    let list = state.stored_queries.list();
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <wfs:ListStoredQueriesResponse xmlns:wfs=\"http://www.opengis.net/wfs/2.0\">\n",
    );
    for sq in list {
        let _ = writeln!(xml, "  <wfs:StoredQuery id=\"{}\">", xml_escape(&sq.id));
        let _ = writeln!(xml, "    <wfs:Title>{}</wfs:Title>", xml_escape(&sq.title));
        for rft in &sq.return_feature_types {
            let _ = writeln!(
                xml,
                "    <wfs:ReturnFeatureType>{}</wfs:ReturnFeatureType>",
                xml_escape(rft)
            );
        }
        let _ = writeln!(xml, "  </wfs:StoredQuery>");
    }
    xml.push_str("</wfs:ListStoredQueriesResponse>\n");
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        xml,
    )
        .into_response())
}

/// Handle `DescribeStoredQueries` (WFS 2.0 §14.4).
pub fn handle_describe_stored_queries(state: &OwsAppState, req: &OwsRequest) -> GsResult<Response> {
    let mut requested_ids: Vec<String> = Vec::new();
    if let Some(raw) = req
        .kvp
        .get("STOREDQUERY_ID")
        .filter(|s| !s.trim().is_empty())
    {
        for id in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            requested_ids.push(id.to_owned());
        }
    } else if let Some(ref body) = req.xml_body {
        requested_ids.extend(parse_stored_query_ids(body));
    }

    let defs = if requested_ids.is_empty() {
        state.stored_queries.list()
    } else {
        let mut out = Vec::new();
        for id in &requested_ids {
            let sq = state
                .stored_queries
                .get(id)
                .ok_or_else(|| GsError::not_found("StoredQuery", id))?;
            out.push(sq);
        }
        out
    };

    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <wfs:DescribeStoredQueriesResponse xmlns:wfs=\"http://www.opengis.net/wfs/2.0\" xmlns:xs=\"http://www.w3.org/2001/XMLSchema\">\n",
    );
    for sq in defs {
        let _ = writeln!(
            xml,
            "  <wfs:StoredQueryDescription id=\"{}\">",
            xml_escape(&sq.id)
        );
        let _ = writeln!(xml, "    <wfs:Title>{}</wfs:Title>", xml_escape(&sq.title));
        if let Some(ref abs) = sq.abstract_text {
            let _ = writeln!(xml, "    <wfs:Abstract>{}</wfs:Abstract>", xml_escape(abs));
        }
        for param in &sq.parameters {
            let _ = writeln!(
                xml,
                "    <wfs:Parameter name=\"{}\" type=\"{}\"/>",
                xml_escape(&param.name),
                xml_escape(&param.param_type)
            );
        }
        let rfts = sq.return_feature_types.join(" ");
        let _ = writeln!(
            xml,
            "    <wfs:QueryExpressionText returnFeatureTypes=\"{}\" language=\"urn:ogc:def:queryLanguage:OGC-WFS::WFS_QueryExpression\" isPrivate=\"false\">{}</wfs:QueryExpressionText>",
            xml_escape(&rfts),
            sq.query_expression_xml
        );
        let _ = writeln!(xml, "  </wfs:StoredQueryDescription>");
    }
    xml.push_str("</wfs:DescribeStoredQueriesResponse>\n");
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        xml,
    )
        .into_response())
}

/// Handle `CreateStoredQuery` (WFS 2.0 §14.5).
pub fn handle_create_stored_query(state: &OwsAppState, req: &OwsRequest) -> GsResult<Response> {
    let body = req.xml_body.as_deref().ok_or_else(|| {
        GsError::missing_param(
            "xml",
            "CreateStoredQuery requires an XML POST body containing StoredQueryDefinition",
        )
    })?;
    let defs = parse_create_stored_query_xml(body)?;
    if defs.is_empty() {
        return Err(GsError::invalid_param(
            "StoredQueryDefinition",
            "no StoredQueryDefinition found in CreateStoredQuery request",
        ));
    }
    for def in defs {
        state.stored_queries.create(def)?;
    }
    let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
               <wfs:CreateStoredQueryResponse xmlns:wfs=\"http://www.opengis.net/wfs/2.0\" status=\"OK\"/>\n";
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        xml,
    )
        .into_response())
}

/// Handle `DropStoredQuery` (WFS 2.0 §14.6).
pub fn handle_drop_stored_query(state: &OwsAppState, req: &OwsRequest) -> GsResult<Response> {
    let id = req
        .kvp
        .get("ID")
        .or_else(|| req.kvp.get("STOREDQUERY_ID"))
        .cloned()
        .or_else(|| req.xml_body.as_deref().and_then(parse_drop_stored_query_id))
        .ok_or_else(|| {
            GsError::missing_param("ID", "ID parameter is required for DropStoredQuery")
        })?;
    state.stored_queries.drop_query(&id)?;
    let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
               <wfs:DropStoredQueryResponse xmlns:wfs=\"http://www.opengis.net/wfs/2.0\" status=\"OK\"/>\n";
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        xml,
    )
        .into_response())
}

fn parse_stored_query_ids(xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut out = Vec::new();
    let mut in_id = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if e.local_name()
                    .into_inner()
                    .eq_ignore_ascii_case("StoredQueryId")
                {
                    in_id = true;
                }
            }
            Ok(Event::Text(t)) if in_id => {
                let s = t.xml10_content().trim().to_owned();
                if !s.is_empty() {
                    out.push(s);
                }
            }
            Ok(Event::End(e)) => {
                if e.local_name()
                    .into_inner()
                    .eq_ignore_ascii_case("StoredQueryId")
                {
                    in_id = false;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn parse_drop_stored_query_id(xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if e.local_name()
                    .into_inner()
                    .eq_ignore_ascii_case("DropStoredQuery")
                {
                    for attr in e.attributes().flatten() {
                        if attr
                            .key
                            .local_name()
                            .into_inner()
                            .eq_ignore_ascii_case("id")
                        {
                            if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            {
                                return Some(v.into_owned());
                            }
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    None
}

fn parse_create_stored_query_xml(xml: &str) -> GsResult<Vec<StoredQueryDefinition>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut defs = Vec::new();
    let mut current: Option<StoredQueryDefinition> = None;
    let mut current_tag = String::new();
    let mut capturing_qet = false;
    let mut qet_buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let local = e.local_name().into_inner().to_owned();
                if capturing_qet {
                    let _ = write!(qet_buf, "<{}", e.name().into_inner());
                    for attr in e.attributes().flatten() {
                        if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                            let _ = write!(
                                qet_buf,
                                " {}=\"{}\"",
                                attr.key.into_inner(),
                                xml_escape(&v)
                            );
                        }
                    }
                    qet_buf.push('>');
                    continue;
                }
                match local.as_str() {
                    "StoredQueryDefinition" => {
                        let mut id = String::new();
                        for attr in e.attributes().flatten() {
                            if attr.key.local_name().into_inner() == "id" {
                                if let Ok(v) =
                                    attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                {
                                    id = v.into_owned();
                                }
                            }
                        }
                        current = Some(StoredQueryDefinition {
                            id,
                            title: String::new(),
                            abstract_text: None,
                            parameters: Vec::new(),
                            return_feature_types: Vec::new(),
                            query_expression_xml: String::new(),
                            cql_template: None,
                            is_builtin: false,
                        });
                    }
                    "Parameter" => {
                        if let Some(ref mut def) = current {
                            let mut pname = String::new();
                            let mut ptype = "xs:string".to_owned();
                            for attr in e.attributes().flatten() {
                                let k = attr.key.local_name().into_inner();
                                if let Ok(v) =
                                    attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                {
                                    if k == "name" {
                                        pname = v.into_owned();
                                    } else if k == "type" {
                                        ptype = v.into_owned();
                                    }
                                }
                            }
                            if !pname.is_empty() {
                                def.parameters.push(StoredQueryParameter {
                                    name: pname,
                                    param_type: ptype,
                                });
                            }
                        }
                    }
                    "QueryExpressionText" => {
                        if let Some(ref mut def) = current {
                            for attr in e.attributes().flatten() {
                                if attr.key.local_name().into_inner() == "returnFeatureTypes" {
                                    if let Ok(v) =
                                        attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                    {
                                        def.return_feature_types =
                                            v.split_whitespace().map(ToOwned::to_owned).collect();
                                    }
                                }
                            }
                        }
                        capturing_qet = true;
                        qet_buf.clear();
                    }
                    _ => current_tag = local,
                }
            }
            Ok(Event::Empty(e)) => {
                let local = e.local_name().into_inner();
                if capturing_qet {
                    let _ = write!(qet_buf, "<{}", e.name().into_inner());
                    for attr in e.attributes().flatten() {
                        if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                            let _ = write!(
                                qet_buf,
                                " {}=\"{}\"",
                                attr.key.into_inner(),
                                xml_escape(&v)
                            );
                        }
                    }
                    qet_buf.push_str("/>");
                    continue;
                }
                if local == "Parameter" {
                    if let Some(ref mut def) = current {
                        let mut pname = String::new();
                        let mut ptype = "xs:string".to_owned();
                        for attr in e.attributes().flatten() {
                            let k = attr.key.local_name().into_inner();
                            if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            {
                                if k == "name" {
                                    pname = v.into_owned();
                                } else if k == "type" {
                                    ptype = v.into_owned();
                                }
                            }
                        }
                        if !pname.is_empty() {
                            def.parameters.push(StoredQueryParameter {
                                name: pname,
                                param_type: ptype,
                            });
                        }
                    }
                }
            }
            Ok(Event::Text(t)) => {
                let txt = t.xml10_content();
                if capturing_qet {
                    qet_buf.push_str(&xml_escape(&txt));
                } else if let Some(ref mut def) = current {
                    match current_tag.as_str() {
                        "Title" => def.title = txt.trim().to_owned(),
                        "Abstract" => def.abstract_text = Some(txt.trim().to_owned()),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(e)) => {
                let local = e.local_name().into_inner();
                if capturing_qet {
                    if local == "QueryExpressionText" {
                        capturing_qet = false;
                        if let Some(ref mut def) = current {
                            def.query_expression_xml = qet_buf.trim().to_owned();
                        }
                    } else {
                        let _ = write!(qet_buf, "</{}>", e.name().into_inner());
                    }
                    continue;
                }
                if local == "StoredQueryDefinition" {
                    if let Some(mut def) = current.take() {
                        if def.title.is_empty() {
                            def.title = def.id.clone();
                        }
                        defs.push(def);
                    }
                }
                current_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(GsError::invalid_param(
                    "xml",
                    format!("malformed CreateStoredQuery XML: {err}"),
                ));
            }
            _ => {}
        }
    }
    Ok(defs)
}
