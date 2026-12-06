//! WFS-T 1.1.0 & 2.0.0 Atomic `Transaction` handler (`WFST-01`..`WFST-10`).
//!
//! Supports `Insert`, `Update`, `Replace`, and `Delete` with:
//! - Single-store atomic transaction enforcement (`WFST-02`)
//! - Request CRS -> Native CRS coordinate transformation with URN axis-order awareness (`WFST-04`)
//! - Schema attribute type coercion & NOT NULL validation (`WFST-05`)
//! - ACL `AccessMode::Write` permission + `allowed_area` spatial write-fence enforcement (`WFST-09`)
//! - Read-only store rejection (`WFST-10`)
//! - Before/after [`crate::state::TransactionHook`] execution (`WFST-08`)
//! - Post-commit [`CatalogEvent::FeaturesMutated`] emission & tile cache invalidation (`WFST-07`)

use crate::axis::{swap_geometry_axes, transform_geometry, wfs_srs_uses_flipped_axis};
use crate::common::enforce_layer_acl;
use crate::common::kvp::parse_filter_expr;
use crate::state::{OwsAppState, OwsServiceConfig};
use crate::wfs::describe::resolve_vector_layer;
use crate::OwsRequest;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use geo::Contains;
use geo_types::{Coord, Geometry, LineString, Point, Polygon};
use gs_catalog::CatalogSnapshot;
use gs_cql2::{Expr, FilterDialect, Literal, SpatialOp};
use gs_crs::CrsRef;
use gs_kernel::{
    xml_escape, CatalogEvent, EventEnvelope, GsError, GsResult, LayerId, RequestContext, StoreId,
    WorkspaceId,
};
use gs_security::AccessMode;
use gs_store_api::{Feature, FeatureSchema, FieldType, PropertyValue, TransactionOp};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Raw parsed WFS-T action before catalog/schema/ACL validation.
#[derive(Debug, Clone)]
enum RawTxAction {
    Insert {
        type_name: String,
        srs_name: Option<String>,
        handle: Option<String>,
        properties: BTreeMap<String, String>,
        geometry: Option<(Geometry<f64>, Option<String>)>,
    },
    Update {
        type_name: String,
        srs_name: Option<String>,
        properties: BTreeMap<String, String>,
        geometry: Option<(Geometry<f64>, Option<String>)>,
        filter_xml: Option<String>,
    },
    Replace {
        type_name: String,
        srs_name: Option<String>,
        fid: Option<String>,
        properties: BTreeMap<String, String>,
        geometry: Option<(Geometry<f64>, Option<String>)>,
        filter_xml: Option<String>,
    },
    Delete {
        type_name: String,
        filter_xml: Option<String>,
    },
}

/// Handle WFS-T 1.1.0 / 2.0.0 `Transaction` POST XML request.
pub async fn handle_transaction(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    req: &OwsRequest,
    svc_cfg: &OwsServiceConfig,
) -> GsResult<Response> {
    if !svc_cfg.wfs_transactional_enabled {
        return Err(GsError::Forbidden {
            message: "WFS-T transactions are disabled for this service".to_owned(),
        });
    }
    let version = req.version.as_deref().unwrap_or("2.0.0");
    let is_200 = version.starts_with("2.");
    let xml_body = req.xml_body.as_deref().ok_or_else(|| {
        GsError::missing_param("xml", "WFS-T Transaction requires an XML POST body")
    })?;

    let raw_actions = parse_transaction_xml(xml_body)?;
    if raw_actions.is_empty() {
        return Err(GsError::invalid_param(
            "Transaction",
            "Transaction contains no Insert, Update, Replace, or Delete actions",
        ));
    }

    // Track single-store atomic boundary (WFST-02): all actions in one Transaction must target one store.
    let mut target_store_id: Option<StoreId> = None;
    let mut mutated_layers: Vec<(WorkspaceId, LayerId, String)> = Vec::new();
    let mut tx_ops: Vec<TransactionOp> = Vec::with_capacity(raw_actions.len());
    let mut insert_handles: Vec<Option<String>> = Vec::new();

    for action in raw_actions {
        let type_name = match &action {
            RawTxAction::Insert { type_name, .. }
            | RawTxAction::Update { type_name, .. }
            | RawTxAction::Replace { type_name, .. }
            | RawTxAction::Delete { type_name, .. } => type_name.as_str(),
        };
        let (ws, layer) = resolve_vector_layer(snapshot, ctx, type_name)?;

        // 1. ACL Write Check (WFST-09)
        let acl = enforce_layer_acl(
            state,
            snapshot,
            ctx,
            ws,
            layer,
            "WFS",
            "Transaction",
            AccessMode::Write,
        )?;

        let res = snapshot
            .resources_by_id
            .get(&layer.resource_id)
            .ok_or_else(|| GsError::not_found("Resource", layer.resource_id.to_string()))?;
        let store_info = snapshot
            .stores_by_id
            .get(&res.store_id)
            .ok_or_else(|| GsError::not_found("Store", res.store_id.to_string()))?;

        // Enforce single-store atomicity (WFST-02)
        if let Some(prev_store_id) = target_store_id {
            if prev_store_id != store_info.id {
                return Err(GsError::UnsupportedOperation {
                    operation: "Transaction".to_owned(),
                    message: "cross-store atomic WFS-T transactions are not supported; split operations per store".to_owned(),
                });
            }
        } else {
            target_store_id = Some(store_info.id);
        }

        let vector_store = state.data_provider.vector_store(ctx, store_info).await?;
        // Check writable store capability (WFST-10)
        if vector_store.transaction_cap().is_none() {
            return Err(GsError::UnsupportedOperation {
                operation: "Transaction".to_owned(),
                message: format!(
                    "store '{}' (type '{}') is read-only and does not support WFS-T transactions",
                    store_info.name,
                    vector_store.store_type()
                ),
            });
        }

        let schema = vector_store.schema(ctx, &res.native_name).await?;
        let native_crs = schema
            .native_crs
            .clone()
            .unwrap_or_else(|| res.declared_crs.clone());

        // Align ACL spatial write fence to native CRS if present
        let native_fence: Option<Geometry<f64>> = match &acl.allowed_area {
            Some(fence) => {
                let fence_crs = acl.allowed_area_crs.as_ref().unwrap_or(&native_crs);
                Some(transform_geometry(
                    fence,
                    fence_crs,
                    &native_crs,
                    state.crs_registry.as_deref(),
                )?)
            }
            None => None,
        };

        if !mutated_layers.iter().any(|(_, lid, _)| *lid == layer.id) {
            mutated_layers.push((ws.id, layer.id, native_crs.as_auth_code()));
        }

        let filter_dialect = if is_200 {
            FilterDialect::Fes20Xml
        } else {
            FilterDialect::Fes11Xml
        };

        match action {
            RawTxAction::Insert {
                srs_name,
                handle,
                properties,
                geometry,
                ..
            } => {
                let geom_native = normalize_incoming_geometry(
                    geometry,
                    srs_name.as_deref(),
                    &native_crs,
                    state.crs_registry.as_deref(),
                )?;
                if let (Some(ref g), Some(ref fence)) = (&geom_native, &native_fence) {
                    verify_geometry_in_write_fence(g, fence)?;
                }
                let typed_props = coerce_and_validate_properties(
                    &schema,
                    &properties,
                    acl.allowed_attributes.as_deref(),
                    true,
                )?;
                let mut feat = Feature::new(
                    format!("{}.{}", layer.name, uuid::Uuid::now_v7()),
                    geom_native,
                );
                feat.properties = typed_props;
                insert_handles.push(handle);
                tx_ops.push(TransactionOp::Insert {
                    native_name: res.native_name.clone(),
                    features: vec![feat],
                });
            }
            RawTxAction::Update {
                srs_name,
                properties,
                geometry,
                filter_xml,
                ..
            } => {
                let geom_native = normalize_incoming_geometry(
                    geometry,
                    srs_name.as_deref(),
                    &native_crs,
                    state.crs_registry.as_deref(),
                )?;
                if let (Some(ref g), Some(ref fence)) = (&geom_native, &native_fence) {
                    verify_geometry_in_write_fence(g, fence)?;
                }
                let typed_props = coerce_and_validate_properties(
                    &schema,
                    &properties,
                    acl.allowed_attributes.as_deref(),
                    false,
                )?;
                let mut filter = match filter_xml {
                    Some(ref fx) => Some(parse_filter_expr(
                        state.filter_engine.as_deref(),
                        filter_dialect,
                        fx,
                    )?),
                    None => None,
                };
                // Inject ACL row filter & spatial fence filter on update targets
                if let Some(ref rf) = acl.row_filter {
                    filter = Some(match filter {
                        Some(prev) => prev.and(rf.clone()),
                        None => rf.clone(),
                    });
                }
                if let Some(ref fence) = native_fence {
                    let geom_col = schema
                        .geometry_column
                        .clone()
                        .unwrap_or_else(|| "geom".to_owned());
                    let fence_expr = Expr::Spatial {
                        op: SpatialOp::Within,
                        left: Box::new(Expr::Property(geom_col)),
                        right: Box::new(Expr::Literal(Literal::Geometry(fence.clone()))),
                        distance: None,
                        units: None,
                    };
                    filter = Some(match filter {
                        Some(prev) => prev.and(fence_expr),
                        None => fence_expr,
                    });
                }
                tx_ops.push(TransactionOp::Update {
                    native_name: res.native_name.clone(),
                    filter,
                    properties: typed_props,
                    geometry: geom_native,
                });
            }
            RawTxAction::Replace {
                srs_name,
                fid,
                properties,
                geometry,
                filter_xml,
                ..
            } => {
                let geom_native = normalize_incoming_geometry(
                    geometry,
                    srs_name.as_deref(),
                    &native_crs,
                    state.crs_registry.as_deref(),
                )?;
                if let (Some(ref g), Some(ref fence)) = (&geom_native, &native_fence) {
                    verify_geometry_in_write_fence(g, fence)?;
                }
                let typed_props = coerce_and_validate_properties(
                    &schema,
                    &properties,
                    acl.allowed_attributes.as_deref(),
                    true,
                )?;
                let target_fid = fid
                    .or_else(|| {
                        filter_xml
                            .as_deref()
                            .and_then(extract_single_rid_from_filter)
                    })
                    .ok_or_else(|| {
                        GsError::missing_param(
                            "ResourceId",
                            "Replace action requires a ResourceId or gml:id",
                        )
                    })?;
                let mut feat = Feature::new(target_fid.clone(), geom_native);
                feat.properties = typed_props;
                tx_ops.push(TransactionOp::Replace {
                    native_name: res.native_name.clone(),
                    fid: target_fid,
                    feature: feat,
                });
            }
            RawTxAction::Delete { filter_xml, .. } => {
                let mut fids = Vec::new();
                let mut filter = match filter_xml {
                    Some(ref fx) => {
                        fids.extend(extract_all_rids_from_filter(fx));
                        Some(parse_filter_expr(
                            state.filter_engine.as_deref(),
                            filter_dialect,
                            fx,
                        )?)
                    }
                    None => None,
                };
                if let Some(ref rf) = acl.row_filter {
                    filter = Some(match filter {
                        Some(prev) => prev.and(rf.clone()),
                        None => rf.clone(),
                    });
                }
                if let Some(ref fence) = native_fence {
                    let geom_col = schema
                        .geometry_column
                        .clone()
                        .unwrap_or_else(|| "geom".to_owned());
                    let fence_expr = Expr::Spatial {
                        op: SpatialOp::Within,
                        left: Box::new(Expr::Property(geom_col)),
                        right: Box::new(Expr::Literal(Literal::Geometry(fence.clone()))),
                        distance: None,
                        units: None,
                    };
                    filter = Some(match filter {
                        Some(prev) => prev.and(fence_expr),
                        None => fence_expr,
                    });
                }
                tx_ops.push(TransactionOp::Delete {
                    native_name: res.native_name.clone(),
                    filter,
                    fids,
                });
            }
        }
    }

    let store_id = target_store_id.ok_or_else(|| {
        GsError::invalid_param("Transaction", "could not resolve target data store")
    })?;
    let store_info = snapshot
        .stores_by_id
        .get(&store_id)
        .ok_or_else(|| GsError::not_found("Store", store_id.to_string()))?;
    let vector_store = state.data_provider.vector_store(ctx, store_info).await?;
    let tx_cap = vector_store
        .transaction_cap()
        .ok_or_else(|| GsError::UnsupportedOperation {
            operation: "Transaction".to_owned(),
            message: format!("store '{}' is read-only", store_info.name),
        })?;

    // Run before_transaction hooks (WFST-08)
    let hooks = state.transaction_hooks.read().clone();
    for (ws_id, layer_id, _) in &mutated_layers {
        for hook in &hooks {
            hook.before_transaction(ctx, *ws_id, *layer_id, &tx_ops)
                .await?;
        }
    }

    // Execute atomic transaction on backing store
    let tx_result = tx_cap.execute_transaction(ctx, tx_ops).await?;

    // Run after_transaction hooks (WFST-08)
    for (ws_id, layer_id, _) in &mutated_layers {
        for hook in &hooks {
            hook.after_transaction(ctx, *ws_id, *layer_id, &tx_result)
                .await;
        }
    }

    // Emit CatalogEvent::FeaturesMutated & invalidate TileCache (WFST-07)
    for (ws_id, layer_id, crs_code) in &mutated_layers {
        state.events.publish(EventEnvelope::new(
            snapshot.revision,
            ctx.principal.username.clone(),
            CatalogEvent::FeaturesMutated {
                workspace_id: *ws_id,
                layer_id: *layer_id,
                affected_bbox: tx_result.affected_bbox,
                crs_code: Some(crs_code.clone()),
            },
        ));
        if let Some(ref cache) = state.tile_cache {
            let _ = cache
                .invalidate_bbox(*layer_id, tx_result.affected_bbox)
                .await;
        }
    }

    // Format WFS 1.1.0 or 2.0.0 TransactionResponse XML (WFST-01, WFST-03)
    let mut xml = String::with_capacity(1024);
    let _ = writeln!(xml, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    if is_200 {
        let _ = writeln!(
            xml,
            "<wfs:TransactionResponse version=\"2.0.0\" \
             xmlns:wfs=\"http://www.opengis.net/wfs/2.0\" \
             xmlns:fes=\"http://www.opengis.net/fes/2.0\">"
        );
        let _ = writeln!(xml, "  <wfs:TransactionSummary>");
        let _ = writeln!(
            xml,
            "    <wfs:totalInserted>{}</wfs:totalInserted>",
            tx_result.inserted_fids.len()
        );
        let _ = writeln!(
            xml,
            "    <wfs:totalUpdated>{}</wfs:totalUpdated>",
            tx_result.updated_count
        );
        let _ = writeln!(
            xml,
            "    <wfs:totalReplaced>{}</wfs:totalReplaced>",
            tx_result.replaced_count
        );
        let _ = writeln!(
            xml,
            "    <wfs:totalDeleted>{}</wfs:totalDeleted>",
            tx_result.deleted_count
        );
        let _ = writeln!(xml, "  </wfs:TransactionSummary>");
        if !tx_result.inserted_fids.is_empty() {
            let _ = writeln!(xml, "  <wfs:InsertResults>");
            for (idx, fid) in tx_result.inserted_fids.iter().enumerate() {
                let handle_attr = insert_handles
                    .get(idx)
                    .and_then(|h| h.as_deref())
                    .map(|h| format!(" handle=\"{}\"", xml_escape(h)))
                    .unwrap_or_default();
                let _ = writeln!(
                    xml,
                    "    <wfs:Feature{handle_attr}><fes:ResourceId rid=\"{}\"/></wfs:Feature>",
                    xml_escape(fid)
                );
            }
            let _ = writeln!(xml, "  </wfs:InsertResults>");
        }
        let _ = writeln!(xml, "</wfs:TransactionResponse>");
    } else {
        let _ = writeln!(
            xml,
            "<wfs:TransactionResponse version=\"1.1.0\" \
             xmlns:wfs=\"http://www.opengis.net/wfs\" \
             xmlns:ogc=\"http://www.opengis.net/ogc\">"
        );
        let _ = writeln!(xml, "  <wfs:TransactionSummary>");
        let _ = writeln!(
            xml,
            "    <wfs:totalInserted>{}</wfs:totalInserted>",
            tx_result.inserted_fids.len()
        );
        let _ = writeln!(
            xml,
            "    <wfs:totalUpdated>{}</wfs:totalUpdated>",
            tx_result.updated_count
        );
        let _ = writeln!(
            xml,
            "    <wfs:totalDeleted>{}</wfs:totalDeleted>",
            tx_result.deleted_count
        );
        let _ = writeln!(xml, "  </wfs:TransactionSummary>");
        if !tx_result.inserted_fids.is_empty() {
            let _ = writeln!(xml, "  <wfs:InsertResults>");
            for (idx, fid) in tx_result.inserted_fids.iter().enumerate() {
                let handle_attr = insert_handles
                    .get(idx)
                    .and_then(|h| h.as_deref())
                    .map(|h| format!(" handle=\"{}\"", xml_escape(h)))
                    .unwrap_or_default();
                let _ = writeln!(
                    xml,
                    "    <wfs:Feature{handle_attr}><ogc:FeatureId fid=\"{}\"/></wfs:Feature>",
                    xml_escape(fid)
                );
            }
            let _ = writeln!(xml, "  </wfs:InsertResults>");
        }
        let _ = writeln!(xml, "</wfs:TransactionResponse>");
    }

    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        xml,
    )
        .into_response())
}

fn normalize_incoming_geometry(
    geom_and_srs: Option<(Geometry<f64>, Option<String>)>,
    parent_srs: Option<&str>,
    native_crs: &CrsRef,
    crs_registry: Option<&dyn gs_crs::CrsRegistry>,
) -> GsResult<Option<Geometry<f64>>> {
    let Some((mut geom, geom_srs)) = geom_and_srs else {
        return Ok(None);
    };
    let raw_srs = geom_srs.as_deref().or(parent_srs);
    if let Some(srs_str) = raw_srs {
        let src_crs = CrsRef::parse(srs_str)?;
        if wfs_srs_uses_flipped_axis(Some(srs_str), &src_crs, crs_registry) {
            geom = swap_geometry_axes(&geom);
        }
        geom = transform_geometry(&geom, &src_crs, native_crs, crs_registry)?;
    }
    Ok(Some(geom))
}

fn verify_geometry_in_write_fence(geom: &Geometry<f64>, fence: &Geometry<f64>) -> GsResult<()> {
    let inside = match fence {
        Geometry::Polygon(poly) => match geom {
            Geometry::Point(p) => poly.contains(p),
            Geometry::LineString(ls) => poly.contains(ls),
            Geometry::Polygon(gpoly) => poly.contains(gpoly),
            _ => {
                if let (Some(fb), Some(gb)) =
                    (gs_geo::geometry_bbox(fence), gs_geo::geometry_bbox(geom))
                {
                    gb.min_x >= fb.min_x
                        && gb.max_x <= fb.max_x
                        && gb.min_y >= fb.min_y
                        && gb.max_y <= fb.max_y
                } else {
                    false
                }
            }
        },
        Geometry::MultiPolygon(mpoly) => match geom {
            Geometry::Point(p) => mpoly.contains(p),
            Geometry::LineString(ls) => mpoly.contains(ls),
            Geometry::Polygon(gpoly) => mpoly.contains(gpoly),
            _ => false,
        },
        _ => {
            if let (Some(fb), Some(gb)) =
                (gs_geo::geometry_bbox(fence), gs_geo::geometry_bbox(geom))
            {
                gb.min_x >= fb.min_x
                    && gb.max_x <= fb.max_x
                    && gb.min_y >= fb.min_y
                    && gb.max_y <= fb.max_y
            } else {
                false
            }
        }
    };
    if !inside {
        return Err(GsError::Forbidden {
            message:
                "WFS-T write rejected: feature geometry falls outside ACL allowed spatial fence"
                    .to_owned(),
        });
    }
    Ok(())
}

fn coerce_and_validate_properties(
    schema: &FeatureSchema,
    raw_props: &BTreeMap<String, String>,
    allowed_attributes: Option<&[String]>,
    enforce_not_null: bool,
) -> GsResult<BTreeMap<String, PropertyValue>> {
    if let Some(allowed) = allowed_attributes {
        let allowed_set: BTreeSet<&str> = allowed.iter().map(String::as_str).collect();
        for key in raw_props.keys() {
            if !allowed_set.contains(key.as_str()) {
                return Err(GsError::Forbidden {
                    message: format!(
                        "WFS-T write rejected: attribute '{key}' is not writable under ACL"
                    ),
                });
            }
        }
    }

    let mut typed = BTreeMap::new();
    for (k, raw_v) in raw_props {
        let Some(field) = schema.field(k) else {
            // Accept unknown attributes only as string if schema is schemaless; otherwise validate
            if !schema.fields.is_empty() {
                return Err(GsError::Validation {
                    message: format!(
                        "unknown attribute '{k}' for feature type '{}'",
                        schema.native_name
                    ),
                    locator: Some(k.clone()),
                });
            }
            typed.insert(k.clone(), PropertyValue::String(raw_v.clone()));
            continue;
        };
        if field.field_type.is_geometry() {
            continue;
        }
        let val = coerce_field_value(&field.name, &field.field_type, raw_v)?;
        typed.insert(k.clone(), val);
    }

    if enforce_not_null {
        for field in &schema.fields {
            if field.field_type.is_geometry()
                || field.nullable
                || schema.primary_key.as_deref() == Some(field.name.as_str())
            {
                continue;
            }
            match typed.get(&field.name) {
                None | Some(PropertyValue::Null) => {
                    return Err(GsError::Validation {
                        message: format!(
                            "required non-null attribute '{}' is missing in WFS-T feature",
                            field.name
                        ),
                        locator: Some(field.name.clone()),
                    });
                }
                _ => {}
            }
        }
    }

    Ok(typed)
}

fn coerce_field_value(name: &str, ft: &FieldType, raw: &str) -> GsResult<PropertyValue> {
    let trimmed = raw.trim();
    match ft {
        FieldType::Boolean => {
            if trimmed.eq_ignore_ascii_case("true") || trimmed == "1" {
                Ok(PropertyValue::Bool(true))
            } else if trimmed.eq_ignore_ascii_case("false") || trimmed == "0" {
                Ok(PropertyValue::Bool(false))
            } else {
                Err(GsError::Validation {
                    message: format!("attribute '{name}' expects boolean, got '{raw}'"),
                    locator: Some(name.to_owned()),
                })
            }
        }
        FieldType::Int32 | FieldType::Int64 => trimmed
            .parse::<i64>()
            .map(PropertyValue::Int)
            .map_err(|_| GsError::Validation {
                message: format!("attribute '{name}' expects integer, got '{raw}'"),
                locator: Some(name.to_owned()),
            }),
        FieldType::Float32 | FieldType::Float64 | FieldType::Decimal => trimmed
            .parse::<f64>()
            .map(PropertyValue::Float)
            .map_err(|_| GsError::Validation {
                message: format!("attribute '{name}' expects float, got '{raw}'"),
                locator: Some(name.to_owned()),
            }),
        FieldType::Date => chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
            .map(PropertyValue::Date)
            .map_err(|_| GsError::Validation {
                message: format!("attribute '{name}' expects YYYY-MM-DD date, got '{raw}'"),
                locator: Some(name.to_owned()),
            }),
        FieldType::DateTime => gs_kernel::parse_iso8601_instant(trimmed)
            .map(PropertyValue::DateTime)
            .map_err(|_| GsError::Validation {
                message: format!("attribute '{name}' expects ISO 8601 timestamp, got '{raw}'"),
                locator: Some(name.to_owned()),
            }),
        FieldType::Uuid => uuid::Uuid::parse_str(trimmed)
            .map(PropertyValue::Uuid)
            .map_err(|_| GsError::Validation {
                message: format!("attribute '{name}' expects UUID, got '{raw}'"),
                locator: Some(name.to_owned()),
            }),
        _ => Ok(PropertyValue::String(raw.to_owned())),
    }
}

/// Clean-room streaming parser for WFS 1.1.0 & 2.0.0 `<wfs:Transaction>` XML documents.
fn parse_transaction_xml(xml: &str) -> GsResult<Vec<RawTxAction>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut actions = Vec::new();

    #[derive(Debug)]
    enum Mode {
        Root,
        Insert {
            srs_name: Option<String>,
            handle: Option<String>,
            feature_type: Option<String>,
            feature_depth: usize,
            current_prop: Option<String>,
            properties: BTreeMap<String, String>,
            geometry: Option<(Geometry<f64>, Option<String>)>,
        },
        Update {
            type_name: String,
            srs_name: Option<String>,
            in_property: bool,
            prop_name: Option<String>,
            in_prop_name: bool,
            in_prop_value: bool,
            properties: BTreeMap<String, String>,
            geometry: Option<(Geometry<f64>, Option<String>)>,
            filter_xml: Option<String>,
        },
        Replace {
            srs_name: Option<String>,
            feature_type: Option<String>,
            fid: Option<String>,
            feature_depth: usize,
            current_prop: Option<String>,
            properties: BTreeMap<String, String>,
            geometry: Option<(Geometry<f64>, Option<String>)>,
            filter_xml: Option<String>,
        },
        Delete {
            type_name: String,
            filter_xml: Option<String>,
        },
    }

    let mut mode = Mode::Root;
    let mut depth: usize = 0;
    let mut in_filter = false;
    let mut filter_depth: usize = 0;
    let mut filter_buf = String::new();
    let mut gml_geom_kind: Option<String> = None;
    let mut gml_geom_srs: Option<String> = None;
    let mut gml_coords_buf = String::new();
    let mut in_gml_coords = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                let full_name = e.name().into_inner().to_owned();
                let local = e.local_name().into_inner().to_owned();

                if in_filter {
                    filter_depth += 1;
                    append_start_tag(&mut filter_buf, &e, false);
                    continue;
                }

                // Capture GML geometry elements inside Insert / Update Value / Replace
                if matches!(local.as_str(), "Point" | "LineString" | "Polygon")
                    && !matches!(mode, Mode::Root | Mode::Delete { .. })
                {
                    gml_geom_kind = Some(local);
                    gml_geom_srs = get_attr(&e, "srsName");
                    gml_coords_buf.clear();
                    continue;
                }
                if gml_geom_kind.is_some()
                    && matches!(local.as_str(), "pos" | "posList" | "coordinates")
                {
                    in_gml_coords = true;
                    continue;
                }
                if gml_geom_kind.is_some() {
                    continue;
                }

                // Filter inside Update / Replace / Delete
                if local == "Filter"
                    && matches!(
                        mode,
                        Mode::Update { .. } | Mode::Replace { .. } | Mode::Delete { .. }
                    )
                {
                    in_filter = true;
                    filter_depth = 1;
                    filter_buf.clear();
                    filter_buf.push_str("<Filter>");
                    continue;
                }

                match &mut mode {
                    Mode::Root => match local.as_str() {
                        "Insert" => {
                            mode = Mode::Insert {
                                srs_name: get_attr(&e, "srsName"),
                                handle: get_attr(&e, "handle"),
                                feature_type: None,
                                feature_depth: 0,
                                current_prop: None,
                                properties: BTreeMap::new(),
                                geometry: None,
                            };
                        }
                        "Update" => {
                            let tn = get_attr(&e, "typeName")
                                .or_else(|| get_attr(&e, "typeNames"))
                                .unwrap_or_default();
                            mode = Mode::Update {
                                type_name: tn,
                                srs_name: get_attr(&e, "srsName"),
                                in_property: false,
                                prop_name: None,
                                in_prop_name: false,
                                in_prop_value: false,
                                properties: BTreeMap::new(),
                                geometry: None,
                                filter_xml: None,
                            };
                        }
                        "Replace" => {
                            mode = Mode::Replace {
                                srs_name: get_attr(&e, "srsName"),
                                feature_type: None,
                                fid: None,
                                feature_depth: 0,
                                current_prop: None,
                                properties: BTreeMap::new(),
                                geometry: None,
                                filter_xml: None,
                            };
                        }
                        "Delete" => {
                            let tn = get_attr(&e, "typeName")
                                .or_else(|| get_attr(&e, "typeNames"))
                                .unwrap_or_default();
                            mode = Mode::Delete {
                                type_name: tn,
                                filter_xml: None,
                            };
                        }
                        _ => {}
                    },
                    Mode::Insert {
                        feature_type,
                        feature_depth,
                        current_prop,
                        ..
                    } => {
                        if feature_type.is_none() {
                            *feature_type = Some(full_name);
                            *feature_depth = depth;
                        } else if depth == *feature_depth + 1 {
                            *current_prop = Some(local);
                        }
                    }
                    Mode::Update {
                        in_property,
                        prop_name,
                        in_prop_name,
                        in_prop_value,
                        ..
                    } => match local.as_str() {
                        "Property" => {
                            *in_property = true;
                            *prop_name = None;
                        }
                        "Name" | "ValueReference" if *in_property => *in_prop_name = true,
                        "Value" if *in_property => *in_prop_value = true,
                        _ => {}
                    },
                    Mode::Replace {
                        feature_type,
                        fid,
                        feature_depth,
                        current_prop,
                        ..
                    } => {
                        if feature_type.is_none() {
                            *feature_type = Some(full_name);
                            *fid = get_attr(&e, "id");
                            *feature_depth = depth;
                        } else if depth == *feature_depth + 1 {
                            *current_prop = Some(local);
                        }
                    }
                    Mode::Delete { .. } => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if in_filter {
                    append_start_tag(&mut filter_buf, &e, true);
                }
            }
            Ok(Event::Text(t)) => {
                let txt = t.xml10_content();
                if in_filter {
                    filter_buf.push_str(&xml_escape(&txt));
                    continue;
                }
                if in_gml_coords {
                    if !gml_coords_buf.is_empty() {
                        gml_coords_buf.push(' ');
                    }
                    gml_coords_buf.push_str(txt.trim());
                    continue;
                }
                let trimmed = txt.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match &mut mode {
                    Mode::Insert {
                        current_prop: Some(prop),
                        properties,
                        ..
                    }
                    | Mode::Replace {
                        current_prop: Some(prop),
                        properties,
                        ..
                    } => {
                        properties.insert(prop.clone(), trimmed.to_owned());
                    }
                    Mode::Update {
                        prop_name,
                        in_prop_name,
                        in_prop_value,
                        properties,
                        ..
                    } => {
                        if *in_prop_name {
                            // Strip optional prefix e.g. `topp:name` -> `name`
                            let clean = trimmed.rsplit_once(':').map(|(_, l)| l).unwrap_or(trimmed);
                            *prop_name = Some(clean.to_owned());
                        } else if *in_prop_value {
                            if let Some(ref pn) = prop_name {
                                properties.insert(pn.clone(), trimmed.to_owned());
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let local = e.local_name().into_inner();
                if in_filter {
                    filter_depth = filter_depth.saturating_sub(1);
                    if filter_depth == 0 {
                        filter_buf.push_str("</Filter>");
                        in_filter = false;
                        match &mut mode {
                            Mode::Update { filter_xml, .. }
                            | Mode::Replace { filter_xml, .. }
                            | Mode::Delete { filter_xml, .. } => {
                                *filter_xml = Some(filter_buf.clone());
                            }
                            _ => {}
                        }
                    } else {
                        let _ = write!(filter_buf, "</{}>", e.name().into_inner());
                    }
                    depth = depth.saturating_sub(1);
                    continue;
                }

                if in_gml_coords && matches!(local, "pos" | "posList" | "coordinates") {
                    in_gml_coords = false;
                    depth = depth.saturating_sub(1);
                    continue;
                }

                if let Some(ref gkind) = gml_geom_kind {
                    if *gkind == local {
                        let parsed_geom = parse_gml_geometry_coords(gkind, &gml_coords_buf)?;
                        let g_entry = (parsed_geom, gml_geom_srs.take());
                        match &mut mode {
                            Mode::Insert { geometry, .. }
                            | Mode::Update { geometry, .. }
                            | Mode::Replace { geometry, .. } => {
                                *geometry = Some(g_entry);
                            }
                            _ => {}
                        }
                        gml_geom_kind = None;
                        gml_coords_buf.clear();
                        depth = depth.saturating_sub(1);
                        continue;
                    }
                    depth = depth.saturating_sub(1);
                    continue;
                }

                match &mut mode {
                    Mode::Insert {
                        srs_name,
                        handle,
                        feature_type,
                        feature_depth,
                        current_prop,
                        properties,
                        geometry,
                    } => {
                        if local == "Insert" {
                            if let Some(tn) = feature_type.take() {
                                actions.push(RawTxAction::Insert {
                                    type_name: tn,
                                    srs_name: srs_name.take(),
                                    handle: handle.take(),
                                    properties: std::mem::take(properties),
                                    geometry: geometry.take(),
                                });
                            }
                            mode = Mode::Root;
                        } else if depth == *feature_depth {
                            // Multiple features inside a single <wfs:Insert>
                            if let Some(tn) = feature_type.take() {
                                actions.push(RawTxAction::Insert {
                                    type_name: tn,
                                    srs_name: srs_name.clone(),
                                    handle: handle.clone(),
                                    properties: std::mem::take(properties),
                                    geometry: geometry.take(),
                                });
                            }
                            *current_prop = None;
                        } else if depth == *feature_depth + 1 {
                            *current_prop = None;
                        }
                    }
                    Mode::Update {
                        type_name,
                        srs_name,
                        in_property,
                        in_prop_name,
                        in_prop_value,
                        properties,
                        geometry,
                        filter_xml,
                        ..
                    } => match local {
                        "Update" => {
                            actions.push(RawTxAction::Update {
                                type_name: std::mem::take(type_name),
                                srs_name: srs_name.take(),
                                properties: std::mem::take(properties),
                                geometry: geometry.take(),
                                filter_xml: filter_xml.take(),
                            });
                            mode = Mode::Root;
                        }
                        "Property" => *in_property = false,
                        "Name" | "ValueReference" => *in_prop_name = false,
                        "Value" => *in_prop_value = false,
                        _ => {}
                    },
                    Mode::Replace {
                        srs_name,
                        feature_type,
                        fid,
                        feature_depth,
                        current_prop,
                        properties,
                        geometry,
                        filter_xml,
                    } => {
                        if local == "Replace" {
                            if let Some(tn) = feature_type.take() {
                                actions.push(RawTxAction::Replace {
                                    type_name: tn,
                                    srs_name: srs_name.take(),
                                    fid: fid.take(),
                                    properties: std::mem::take(properties),
                                    geometry: geometry.take(),
                                    filter_xml: filter_xml.take(),
                                });
                            }
                            mode = Mode::Root;
                        } else if depth == *feature_depth + 1 {
                            *current_prop = None;
                        }
                    }
                    Mode::Delete {
                        type_name,
                        filter_xml,
                    } => {
                        if local == "Delete" {
                            actions.push(RawTxAction::Delete {
                                type_name: std::mem::take(type_name),
                                filter_xml: filter_xml.take(),
                            });
                            mode = Mode::Root;
                        }
                    }
                    Mode::Root => {}
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(GsError::invalid_param(
                    "xml",
                    format!("malformed WFS-T Transaction XML: {err}"),
                ));
            }
            _ => {}
        }
    }

    Ok(actions)
}

fn parse_gml_geometry_coords(kind: &str, raw: &str) -> GsResult<Geometry<f64>> {
    let nums: Vec<f64> = raw
        .replace(',', " ")
        .split_whitespace()
        .map(|tok| {
            tok.parse::<f64>().map_err(|_| {
                GsError::invalid_param("gml", format!("invalid GML coordinate '{tok}'"))
            })
        })
        .collect::<GsResult<Vec<f64>>>()?;

    if nums.len() < 2 || nums.len() % 2 != 0 {
        return Err(GsError::invalid_param(
            "gml",
            format!("GML {kind} coordinate list must contain even pairs, got '{raw}'"),
        ));
    }
    let coords: Vec<Coord<f64>> = nums
        .chunks_exact(2)
        .map(|pair| Coord {
            x: pair[0],
            y: pair[1],
        })
        .collect();

    match kind {
        "Point" => Ok(Geometry::Point(Point::from(coords[0]))),
        "LineString" => Ok(Geometry::LineString(LineString::from(coords))),
        "Polygon" => Ok(Geometry::Polygon(Polygon::new(
            LineString::from(coords),
            Vec::new(),
        ))),
        _ => Err(GsError::invalid_param(
            "gml",
            format!("unsupported GML geometry type '{kind}'"),
        )),
    }
}

fn get_attr(e: &quick_xml::events::BytesStart<'_>, local_key: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr
            .key
            .local_name()
            .into_inner()
            .eq_ignore_ascii_case(local_key)
        {
            if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                return Some(v.into_owned());
            }
        }
    }
    None
}

fn append_start_tag(out: &mut String, e: &quick_xml::events::BytesStart<'_>, empty: bool) {
    let _ = write!(out, "<{}", e.name().into_inner());
    for attr in e.attributes().flatten() {
        if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
            let _ = write!(out, " {}=\"{}\"", attr.key.into_inner(), xml_escape(&v));
        }
    }
    if empty {
        out.push_str("/>");
    } else {
        out.push('>');
    }
}

fn extract_single_rid_from_filter(filter_xml: &str) -> Option<String> {
    extract_all_rids_from_filter(filter_xml).into_iter().next()
}

fn extract_all_rids_from_filter(filter_xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(filter_xml);
    let mut out = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let local = e.local_name().into_inner();
                if matches!(local, "ResourceId" | "FeatureId" | "GmlObjectId") {
                    if let Some(id) = get_attr(&e, "rid")
                        .or_else(|| get_attr(&e, "fid"))
                        .or_else(|| get_attr(&e, "id"))
                    {
                        out.push(id);
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}
