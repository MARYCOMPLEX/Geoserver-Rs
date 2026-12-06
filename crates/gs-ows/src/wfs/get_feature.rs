//! Streaming WFS 1.1.0 & 2.0.0 `GetFeature` and `GetPropertyValue` handlers (`WFS-04`..`WFS-09`, `WFS-12`, `WFS-13`).

use crate::axis::{parse_wfs_bbox, wfs_srs_uses_flipped_axis};
use crate::common::kvp::{parse_filter_expr, ParsedKvp};
use crate::common::{enforce_layer_acl, PublicUrlBuilder};
use crate::state::{OwsAppState, OwsServiceConfig, STORED_QUERY_GET_FEATURE_BY_ID};
use crate::wfs::describe::resolve_vector_layer;
use crate::wfs::formats::{
    encode_feature_collection, property_to_plain_string, CollectionEncodingMeta,
    ExecutedFeatureSource, WfsOutputFormat,
};
use crate::OwsRequest;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use futures::StreamExt;
use gs_catalog::{CatalogSnapshot, ResourceKind};
use gs_cql2::{Expr, FilterDialect, Literal};
use gs_crs::CrsRef;
use gs_kernel::{xml_escape, GsError, GsResult, RequestContext};
use gs_security::AccessMode;
use gs_store_api::{SortSpec, VectorQuery};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

/// Parsed single query target inside a WFS `GetFeature` / `GetPropertyValue` request.
#[derive(Debug, Clone)]
struct ParsedWfsQuery {
    type_names: Vec<String>,
    property_names: Option<Vec<String>>,
    bbox: Option<String>,
    cql_filter: Option<String>,
    fes_filter: Option<String>,
    resource_ids: Vec<String>,
    sort_by: Vec<SortSpec>,
    srs_name: Option<String>,
}

/// Handle WFS 1.1.0 / 2.0.0 `GetFeature` (KVP and XML POST).
#[allow(clippy::too_many_arguments)]
pub async fn handle_get_feature(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
    _all_kvp: &ParsedKvp,
    url_builder: &PublicUrlBuilder,
    svc_cfg: &OwsServiceConfig,
) -> GsResult<Response> {
    let version = req.version.as_deref().unwrap_or("2.0.0");
    let is_200 = version.starts_with("2.");
    let format = WfsOutputFormat::parse(req.kvp.get("OUTPUTFORMAT").map(String::as_str), version)?;
    let result_type_hits = req
        .kvp
        .get("RESULTTYPE")
        .is_some_and(|v| v.eq_ignore_ascii_case("hits"));

    let start_index = req
        .kvp
        .get("STARTINDEX")
        .map(|s| {
            s.parse::<u64>()
                .map_err(|_| GsError::invalid_param("STARTINDEX", format!("invalid integer '{s}'")))
        })
        .transpose()?
        .unwrap_or(0);

    let requested_count = req
        .kvp
        .get("COUNT")
        .or_else(|| req.kvp.get("MAXFEATURES"))
        .map(|s| {
            s.parse::<u64>().map_err(|_| {
                GsError::invalid_param("COUNT", format!("invalid positive integer '{s}'"))
            })
        })
        .transpose()?;

    let count_limit = requested_count
        .map(|c| c.min(svc_cfg.wfs_max_features))
        .unwrap_or(svc_cfg.wfs_max_features);

    // Resolve query from StoredQuery, XML POST, or KVP
    let parsed_queries = build_wfs_queries(state, snapshot, ctx, req)?;
    if parsed_queries.is_empty() {
        return Err(GsError::missing_param(
            "TYPENAMES",
            "TYPENAMES (or STOREDQUERY_ID) is required for GetFeature",
        ));
    }

    let mut total_matched: u64 = 0;
    let mut executed_sources: Vec<ExecutedFeatureSource> = Vec::new();
    let mut remaining_offset = start_index;
    let mut remaining_limit = count_limit;

    for pq in &parsed_queries {
        for raw_type in &pq.type_names {
            let (ws, layer) = resolve_vector_layer(snapshot, ctx, raw_type)?;
            let acl = enforce_layer_acl(
                state,
                snapshot,
                ctx,
                ws,
                layer,
                "WFS",
                "GetFeature",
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
            let raw_schema = vector_store.schema(ctx, &res.native_name).await?;
            let native_crs = raw_schema
                .native_crs
                .clone()
                .unwrap_or_else(|| res.declared_crs.clone());

            let target_crs = match pq.srs_name.as_deref() {
                Some(raw_srs) => CrsRef::parse(raw_srs)?,
                None => native_crs.clone(),
            };
            let flip_gml_axes = wfs_srs_uses_flipped_axis(
                pq.srs_name.as_deref(),
                &target_crs,
                state.crs_registry.as_deref(),
            );

            let mut query = VectorQuery::new(&res.native_name);
            if let Some(ref bbox_raw) = pq.bbox {
                let (bbox, bbox_crs) =
                    parse_wfs_bbox(bbox_raw, &native_crs, state.crs_registry.as_deref())?;
                query = query.with_bbox(bbox, Some(bbox_crs));
            }
            if let Some(ref cql_raw) = pq.cql_filter {
                let expr = parse_filter_expr(
                    state.filter_engine.as_deref(),
                    FilterDialect::Ecql,
                    cql_raw,
                )?;
                query.and_filter(expr);
            }
            if let Some(ref fes_raw) = pq.fes_filter {
                let dialect = if is_200 {
                    FilterDialect::Fes20Xml
                } else {
                    FilterDialect::Fes11Xml
                };
                let expr = parse_filter_expr(state.filter_engine.as_deref(), dialect, fes_raw)?;
                query.and_filter(expr);
            }
            if !pq.resource_ids.is_empty() {
                let items = pq
                    .resource_ids
                    .iter()
                    .map(|id| Expr::Literal(Literal::String(id.clone())))
                    .collect();
                query.and_filter(Expr::InList {
                    expr: Box::new(Expr::Property("@id".to_owned())),
                    items,
                    negated: false,
                });
            }
            if let Some(ref props) = pq.property_names {
                query.properties = Some(props.clone());
            }
            query.sort_by = pq.sort_by.clone();
            query.target_crs = Some(target_crs.clone());

            // Inject ACL row filters, column masks, and spatial fence!
            let can_match = state.acl_engine.rewrite_vector_query(&acl, &mut query)?;
            if !can_match {
                continue;
            }

            let count_for_type = vector_store.count_features(ctx, &query).await?;
            total_matched = total_matched.saturating_add(count_for_type);

            if result_type_hits {
                continue;
            }

            // Apply pagination offset & limit across multi-type sources
            if remaining_offset >= count_for_type {
                remaining_offset -= count_for_type;
                continue;
            }
            if remaining_limit == 0 {
                continue;
            }
            if remaining_offset > 0 {
                query.offset = Some(remaining_offset);
                remaining_offset = 0;
            }
            let take_here = (count_for_type - query.offset.unwrap_or(0)).min(remaining_limit);
            query.limit = Some(take_here);
            remaining_limit = remaining_limit.saturating_sub(take_here);

            let effective_schema = match &query.properties {
                Some(props) => Arc::new(raw_schema.project(props, true)),
                None => raw_schema,
            };
            let stream = vector_store.query_features(ctx, &query).await?;

            executed_sources.push(ExecutedFeatureSource {
                workspace_name: ws.name.clone(),
                namespace_uri: ws.namespace_uri.clone(),
                layer_name: layer.name.clone(),
                native_crs,
                target_crs,
                flip_gml_axes,
                schema: effective_schema,
                stream,
            });
        }
    }

    // resultType=hits fast path (WFS-05)
    if result_type_hits {
        let ts = Utc::now().to_rfc3339();
        if format == WfsOutputFormat::GeoJson {
            let body = serde_json::json!({
                "type": "FeatureCollection",
                "timeStamp": ts,
                "numberMatched": total_matched,
                "numberReturned": 0,
                "features": [],
            });
            return Ok((
                StatusCode::OK,
                [(
                    header::CONTENT_TYPE,
                    WfsOutputFormat::GeoJson.content_type(),
                )],
                body.to_string(),
            )
                .into_response());
        }
        let xml = if is_200 {
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                 <wfs:FeatureCollection xmlns:wfs=\"http://www.opengis.net/wfs/2.0\" \
                 timeStamp=\"{ts}\" numberMatched=\"{total_matched}\" numberReturned=\"0\"/>\n"
            )
        } else {
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                 <wfs:FeatureCollection xmlns:wfs=\"http://www.opengis.net/wfs\" \
                 timeStamp=\"{ts}\" numberOfFeatures=\"{total_matched}\"/>\n"
            )
        };
        return Ok((
            StatusCode::OK,
            [(header::CONTENT_TYPE, format.content_type())],
            xml,
        )
            .into_response());
    }

    // Build WFS 2.0 pagination next / previous URLs (WFS-06)
    let wfs_url = url_builder.service_url("wfs");
    let (next_url, previous_url) = if is_200 {
        let next = if start_index.saturating_add(count_limit) < total_matched {
            Some(build_paging_url(
                &wfs_url,
                &req.kvp,
                start_index.saturating_add(count_limit),
                count_limit,
            ))
        } else {
            None
        };
        let prev = if start_index > 0 {
            Some(build_paging_url(
                &wfs_url,
                &req.kvp,
                start_index.saturating_sub(count_limit),
                count_limit,
            ))
        } else {
            None
        };
        (next, prev)
    } else {
        (None, None)
    };

    let meta = CollectionEncodingMeta {
        wfs_version: version.to_owned(),
        number_matched: total_matched,
        count_limit,
        next_url,
        previous_url,
        raw_srs_name: parsed_queries.first().and_then(|q| q.srs_name.clone()),
    };

    encode_feature_collection(
        ctx.clone(),
        format,
        meta,
        executed_sources,
        state.crs_registry.clone(),
    )
    .await
}

/// Handle WFS 2.0 `GetPropertyValue` (`WFS-09`).
#[allow(clippy::too_many_arguments)]
pub async fn handle_get_property_value(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
    svc_cfg: &OwsServiceConfig,
) -> GsResult<Response> {
    let value_ref = req
        .kvp
        .get("VALUEREFERENCE")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            GsError::missing_param(
                "VALUEREFERENCE",
                "VALUEREFERENCE parameter is required for GetPropertyValue",
            )
        })?
        .trim_start_matches('/')
        .to_owned();

    let count_limit = req
        .kvp
        .get("COUNT")
        .and_then(|s| s.parse::<u64>().ok())
        .map(|c| c.min(svc_cfg.wfs_max_features))
        .unwrap_or(svc_cfg.wfs_max_features);
    let start_index = req
        .kvp
        .get("STARTINDEX")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);

    let parsed_queries = build_wfs_queries(state, snapshot, ctx, req)?;
    let mut values: Vec<(String, String, String)> = Vec::new(); // (ws_name, prop, val)
    let mut total_matched: u64 = 0;

    for pq in &parsed_queries {
        for raw_type in &pq.type_names {
            let (ws, layer) = resolve_vector_layer(snapshot, ctx, raw_type)?;
            let acl = enforce_layer_acl(
                state,
                snapshot,
                ctx,
                ws,
                layer,
                "WFS",
                "GetPropertyValue",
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

            let mut query = VectorQuery::new(&res.native_name);
            query.properties = Some(vec![value_ref.clone()]);
            query.offset = if start_index > 0 {
                Some(start_index)
            } else {
                None
            };
            query.limit = Some(count_limit);
            if let Some(ref cql) = pq.cql_filter {
                query.and_filter(parse_filter_expr(
                    state.filter_engine.as_deref(),
                    FilterDialect::Ecql,
                    cql,
                )?);
            }
            if !state.acl_engine.rewrite_vector_query(&acl, &mut query)? {
                continue;
            }
            total_matched += vector_store.count_features(ctx, &query).await?;
            let mut stream = vector_store.query_features(ctx, &query).await?;
            while let Some(batch_res) = stream.next().await {
                ctx.check_cancelled()?;
                let batch = batch_res?;
                for feat in batch.features {
                    if values.len() as u64 >= count_limit {
                        break;
                    }
                    if let Some(pv) = feat.properties.get(&value_ref) {
                        values.push((
                            ws.name.clone(),
                            value_ref.clone(),
                            property_to_plain_string(pv),
                        ));
                    }
                }
            }
        }
    }

    let ts = Utc::now().to_rfc3339();
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <wfs:ValueCollection xmlns:wfs=\"http://www.opengis.net/wfs/2.0\" \
         timeStamp=\"{ts}\" numberMatched=\"{total_matched}\" numberReturned=\"{}\">\n",
        values.len()
    );
    for (ws_name, prop, val) in values {
        let _ = writeln!(
            xml,
            "  <wfs:member><{ws}:{p}>{v}</{ws}:{p}></wfs:member>",
            ws = xml_escape(&ws_name),
            p = xml_escape(&prop),
            v = xml_escape(&val)
        );
    }
    xml.push_str("</wfs:ValueCollection>\n");
    Ok((
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            "application/gml+xml; version=3.2; charset=utf-8",
        )],
        xml,
    )
        .into_response())
}

fn build_wfs_queries(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
) -> GsResult<Vec<ParsedWfsQuery>> {
    // 1. Handle WFS 2.0 StoredQuery KVP execution (STOREDQUERY_ID=...)
    if let Some(sq_id) = req
        .kvp
        .get("STOREDQUERY_ID")
        .or_else(|| req.kvp.get("STOREDQUERYID"))
        .filter(|s| !s.trim().is_empty())
    {
        return resolve_stored_query_kvp(state, snapshot, ctx, sq_id, &req.kvp);
    }

    // 2. Handle XML POST <wfs:GetFeature> / <wfs:GetPropertyValue>
    if let Some(ref xml_body) = req.xml_body {
        let xml_queries = parse_get_feature_xml(state, snapshot, ctx, xml_body)?;
        if !xml_queries.is_empty() {
            return Ok(xml_queries);
        }
    }

    // 3. Standard KVP GetFeature
    let mut type_names: Vec<String> = req
        .kvp
        .get("TYPENAMES")
        .or_else(|| req.kvp.get("TYPENAME"))
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let resource_ids: Vec<String> = req
        .kvp
        .get("RESOURCEID")
        .or_else(|| req.kvp.get("FEATUREID"))
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();

    // If RESOURCEID is given without TYPENAMES (e.g. `cities.1`), infer typeName prefix before '.'
    if type_names.is_empty() && !resource_ids.is_empty() {
        for rid in &resource_ids {
            if let Some((prefix, _)) = rid.rsplit_once('.') {
                if !type_names.contains(&prefix.to_owned()) {
                    type_names.push(prefix.to_owned());
                }
            }
        }
    }
    if type_names.is_empty() {
        return Ok(Vec::new());
    }

    let property_names = req
        .kvp
        .get("PROPERTYNAME")
        .filter(|s| !s.trim().is_empty())
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        });

    let sort_by = req
        .kvp
        .get("SORTBY")
        .map(|raw| parse_sort_by(raw))
        .transpose()?
        .unwrap_or_default();

    Ok(vec![ParsedWfsQuery {
        type_names,
        property_names,
        bbox: req.kvp.get("BBOX").cloned(),
        cql_filter: req.kvp.get("CQL_FILTER").cloned(),
        fes_filter: req.kvp.get("FILTER").cloned(),
        resource_ids,
        sort_by,
        srs_name: req.kvp.get("SRSNAME").cloned(),
    }])
}

fn resolve_stored_query_kvp(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    sq_id: &str,
    kvp: &BTreeMap<String, String>,
) -> GsResult<Vec<ParsedWfsQuery>> {
    let def = state
        .stored_queries
        .get(sq_id)
        .ok_or_else(|| GsError::not_found("StoredQuery", sq_id))?;

    if sq_id == STORED_QUERY_GET_FEATURE_BY_ID {
        let id = kvp
            .get("ID")
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                GsError::missing_param("ID", "ID parameter is required for GetFeatureById")
            })?;
        // Infer typeName from `layer.id` prefix, or search all scoped vector layers
        let type_names = if let Some((prefix, _)) = id.rsplit_once('.') {
            if snapshot
                .resolve_published(ctx.virtual_scope.workspace_id(), prefix)
                .is_some()
            {
                vec![prefix.to_owned()]
            } else {
                all_scoped_vector_type_names(snapshot, ctx)
            }
        } else {
            all_scoped_vector_type_names(snapshot, ctx)
        };
        return Ok(vec![ParsedWfsQuery {
            type_names,
            property_names: None,
            bbox: None,
            cql_filter: None,
            fes_filter: None,
            resource_ids: vec![id.clone()],
            sort_by: Vec::new(),
            srs_name: kvp.get("SRSNAME").cloned(),
        }]);
    }

    // Substitute `${PARAM}` placeholders in the stored query XML expression
    let mut expanded_xml = def.query_expression_xml.clone();
    for p in &def.parameters {
        let val = kvp.get(&p.name.to_ascii_uppercase()).ok_or_else(|| {
            GsError::missing_param(
                &p.name,
                format!("stored query '{sq_id}' requires parameter '{}'", p.name),
            )
        })?;
        expanded_xml = expanded_xml.replace(&format!("${{{}}}", p.name), &xml_escape(val));
    }
    let wrapped = format!("<wfs:GetFeature>{expanded_xml}</wfs:GetFeature>");
    parse_get_feature_xml(state, snapshot, ctx, &wrapped)
}

fn all_scoped_vector_type_names(snapshot: &CatalogSnapshot, ctx: &RequestContext) -> Vec<String> {
    let mut out = Vec::new();
    for layer in snapshot.layers_by_id.values() {
        let Some(ws) = snapshot.workspaces_by_id.get(&layer.workspace_id) else {
            continue;
        };
        let Some(res) = snapshot.resources_by_id.get(&layer.resource_id) else {
            continue;
        };
        if res.kind != ResourceKind::Vector || !layer.enabled {
            continue;
        }
        if crate::common::layer_in_scope(ctx.virtual_scope, ws, layer) {
            out.push(format!("{}:{}", ws.name, layer.name));
        }
    }
    out.sort();
    out
}

fn parse_get_feature_xml(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    xml: &str,
) -> GsResult<Vec<ParsedWfsQuery>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut queries = Vec::new();
    let mut current: Option<ParsedWfsQuery> = None;
    let mut in_filter = false;
    let mut filter_depth = 0_usize;
    let mut filter_buf = String::new();
    let mut in_stored_query_id: Option<String> = None;
    let mut sq_params: BTreeMap<String, String> = BTreeMap::new();
    let mut current_sq_param: Option<String> = None;
    let mut in_prop_name = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let local = e.local_name().into_inner().to_owned();
                if in_filter {
                    filter_depth += 1;
                    let _ = write!(filter_buf, "<{}", e.name().into_inner());
                    for attr in e.attributes().flatten() {
                        if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                            let _ = write!(
                                filter_buf,
                                " {}=\"{}\"",
                                attr.key.into_inner(),
                                xml_escape(&v)
                            );
                        }
                    }
                    filter_buf.push('>');
                    continue;
                }
                match local.as_str() {
                    "Query" => {
                        let mut type_names = Vec::new();
                        let mut srs_name = None;
                        for attr in e.attributes().flatten() {
                            let k = attr.key.local_name().into_inner();
                            if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            {
                                if k.eq_ignore_ascii_case("typeNames")
                                    || k.eq_ignore_ascii_case("typeName")
                                {
                                    type_names = v
                                        .split(|c: char| c == ',' || c.is_whitespace())
                                        .filter(|s| !s.is_empty())
                                        .map(ToOwned::to_owned)
                                        .collect();
                                } else if k.eq_ignore_ascii_case("srsName") {
                                    srs_name = Some(v.into_owned());
                                }
                            }
                        }
                        current = Some(ParsedWfsQuery {
                            type_names,
                            property_names: None,
                            bbox: None,
                            cql_filter: None,
                            fes_filter: None,
                            resource_ids: Vec::new(),
                            sort_by: Vec::new(),
                            srs_name,
                        });
                    }
                    "Filter" => {
                        in_filter = true;
                        filter_depth = 1;
                        filter_buf.clear();
                        filter_buf.push_str("<Filter>");
                    }
                    "PropertyName" => {
                        in_prop_name = true;
                    }
                    "StoredQuery" => {
                        for attr in e.attributes().flatten() {
                            if attr
                                .key
                                .local_name()
                                .into_inner()
                                .eq_ignore_ascii_case("id")
                            {
                                if let Ok(v) =
                                    attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                {
                                    in_stored_query_id = Some(v.into_owned());
                                    sq_params.clear();
                                }
                            }
                        }
                    }
                    "Parameter" if in_stored_query_id.is_some() => {
                        for attr in e.attributes().flatten() {
                            if attr
                                .key
                                .local_name()
                                .into_inner()
                                .eq_ignore_ascii_case("name")
                            {
                                if let Ok(v) =
                                    attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                {
                                    current_sq_param = Some(v.to_ascii_uppercase());
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if in_filter {
                    let _ = write!(filter_buf, "<{}", e.name().into_inner());
                    for attr in e.attributes().flatten() {
                        if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                            let _ = write!(
                                filter_buf,
                                " {}=\"{}\"",
                                attr.key.into_inner(),
                                xml_escape(&v)
                            );
                        }
                    }
                    filter_buf.push_str("/>");
                    continue;
                }
                let local = e.local_name().into_inner();
                if local == "Query" {
                    let mut type_names = Vec::new();
                    let mut srs_name = None;
                    for attr in e.attributes().flatten() {
                        let k = attr.key.local_name().into_inner();
                        if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                            if k.eq_ignore_ascii_case("typeNames")
                                || k.eq_ignore_ascii_case("typeName")
                            {
                                type_names = v
                                    .split(|c: char| c == ',' || c.is_whitespace())
                                    .filter(|s| !s.is_empty())
                                    .map(ToOwned::to_owned)
                                    .collect();
                            } else if k.eq_ignore_ascii_case("srsName") {
                                srs_name = Some(v.into_owned());
                            }
                        }
                    }
                    if !type_names.is_empty() {
                        queries.push(ParsedWfsQuery {
                            type_names,
                            property_names: None,
                            bbox: None,
                            cql_filter: None,
                            fes_filter: None,
                            resource_ids: Vec::new(),
                            sort_by: Vec::new(),
                            srs_name,
                        });
                    }
                }
            }
            Ok(Event::Text(t)) => {
                let txt = t.xml10_content();
                if in_filter {
                    filter_buf.push_str(&xml_escape(&txt));
                } else if in_prop_name {
                    let p = txt.trim().to_owned();
                    if !p.is_empty() {
                        if let Some(ref mut q) = current {
                            q.property_names.get_or_insert_with(Vec::new).push(p);
                        }
                    }
                } else if let Some(ref pname) = current_sq_param {
                    sq_params.insert(pname.clone(), txt.trim().to_owned());
                }
            }
            Ok(Event::End(e)) => {
                let local = e.local_name().into_inner();
                if in_filter {
                    filter_depth = filter_depth.saturating_sub(1);
                    if filter_depth == 0 {
                        filter_buf.push_str("</Filter>");
                        in_filter = false;
                        if let Some(ref mut q) = current {
                            q.fes_filter = Some(filter_buf.clone());
                        }
                    } else {
                        let _ = write!(filter_buf, "</{}>", e.name().into_inner());
                    }
                    continue;
                }
                match local {
                    "Query" => {
                        if let Some(q) = current.take() {
                            queries.push(q);
                        }
                    }
                    "PropertyName" => in_prop_name = false,
                    "Parameter" => current_sq_param = None,
                    "StoredQuery" => {
                        if let Some(sq_id) = in_stored_query_id.take() {
                            let resolved =
                                resolve_stored_query_kvp(state, snapshot, ctx, &sq_id, &sq_params)?;
                            queries.extend(resolved);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(GsError::invalid_param(
                    "xml",
                    format!("malformed WFS GetFeature XML: {err}"),
                ));
            }
            _ => {}
        }
    }
    Ok(queries)
}

fn parse_sort_by(raw: &str) -> GsResult<Vec<SortSpec>> {
    let mut specs = Vec::new();
    for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let mut parts = item.split_whitespace();
        let field = parts
            .next()
            .ok_or_else(|| GsError::invalid_param("SORTBY", format!("invalid SORTBY '{raw}'")))?;
        let dir = parts.next().unwrap_or("A");
        if dir.eq_ignore_ascii_case("D") || dir.eq_ignore_ascii_case("DESC") {
            specs.push(SortSpec::desc(field));
        } else if dir.eq_ignore_ascii_case("A") || dir.eq_ignore_ascii_case("ASC") {
            specs.push(SortSpec::asc(field));
        } else {
            return Err(GsError::invalid_param(
                "SORTBY",
                format!("invalid sort direction '{dir}' in SORTBY"),
            ));
        }
    }
    Ok(specs)
}

fn build_paging_url(
    base_wfs_url: &str,
    kvp: &BTreeMap<String, String>,
    start_index: u64,
    count: u64,
) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    serializer.append_pair("service", "WFS");
    serializer.append_pair("version", "2.0.0");
    serializer.append_pair("request", "GetFeature");
    for (k, v) in kvp {
        if matches!(
            k.as_str(),
            "SERVICE" | "VERSION" | "REQUEST" | "STARTINDEX" | "COUNT" | "MAXFEATURES"
        ) {
            continue;
        }
        serializer.append_pair(k, v);
    }
    serializer.append_pair("startIndex", &start_index.to_string());
    serializer.append_pair("count", &count.to_string());
    format!("{base_wfs_url}?{}", serializer.finish())
}
