//! OGC API Common Part 1 & 2 models: Landing Page, Conformance, Collections,
//! Queryables, Sortables, and collection resolution (`OAC-02`, `OAC-09`, `OAC-10`).

use crate::common::crs::{crs_to_ogc_uri, default_supported_crs_uris, CRS84_URI};
use crate::common::links::{link, self_and_alternate_links};
use crate::common::negotiation::ResponseFormat;
use crate::state::{OgcApiAppState, ResolvedCollection};
use crate::{OgcApiKind, OgcLink};
use compact_str::CompactString;
use gs_catalog::{CatalogSnapshot, PublishedRef, ResourceKind, WorkspaceInfo};
use gs_geo::GeometryType;
use gs_kernel::{GsError, GsResult, RequestContext, WorkspaceId};
use gs_security::AccessMode;
use gs_store_api::{FeatureSchema, FieldType, StoreHandle};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::sync::Arc;

/// OGC API Landing Page document (`OAC-02`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LandingPage {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub links: Vec<OgcLink>,
}

/// OGC API Conformance Declaration (`OAC-02`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConformanceDeclaration {
    pub conforms_to: Vec<String>,
}

/// Spatial extent of a collection (`OAC-09`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpatialExtent {
    pub bbox: Vec<[f64; 4]>,
    pub crs: String,
}

/// Temporal extent of a collection (`OAC-09`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemporalExtent {
    pub interval: Vec<[Option<String>; 2]>,
    pub trs: String,
}

/// Combined spatial & temporal extent (`OAC-09`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Extent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spatial: Option<SpatialExtent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temporal: Option<TemporalExtent>,
}

/// Single OGC API Collection metadata object (`OAC-09`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionInfo {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub links: Vec<OgcLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extent: Option<Extent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_type: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage_crs: Option<String>,
}

/// OGC API `/collections` response payload (`OAC-09`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionsResponse {
    pub links: Vec<OgcLink>,
    pub collections: Vec<CollectionInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crs: Vec<String>,
}

/// Resolve an optional workspace path parameter against the catalog snapshot.
pub fn resolve_workspace_scope(
    snapshot: &CatalogSnapshot,
    workspace_param: Option<&str>,
) -> GsResult<Option<Arc<WorkspaceInfo>>> {
    let Some(ws_name) = workspace_param else {
        return Ok(None);
    };
    let ws_id = snapshot
        .workspaces_by_name
        .get(ws_name)
        .copied()
        .ok_or_else(|| GsError::not_found("workspace", ws_name))?;
    let ws = snapshot
        .workspaces_by_id
        .get(&ws_id)
        .cloned()
        .ok_or_else(|| GsError::not_found("workspace", ws_name))?;
    Ok(Some(ws))
}

/// Format public collection ID: `"layer"` inside a workspace scope, or `"ws:layer"` globally.
#[must_use]
pub fn format_collection_id(
    workspace_name: &str,
    layer_name: &str,
    scope_ws: Option<WorkspaceId>,
) -> String {
    if scope_ws.is_some() {
        layer_name.to_owned()
    } else {
        format!("{workspace_name}:{layer_name}")
    }
}

/// List all visible, enabled, advertised, ACL-permitted collections for an API & workspace scope.
pub fn list_visible_collections(
    state: &OgcApiAppState,
    ctx: &RequestContext,
    snapshot: &CatalogSnapshot,
    scope_ws: Option<&WorkspaceInfo>,
    kind_filter: Option<&[ResourceKind]>,
    service: &str,
) -> Vec<ResolvedCollection> {
    let mut results = Vec::new();
    let scope_ws_id = scope_ws.map(|w| w.id);

    for layer in snapshot.layers_by_id.values() {
        if !layer.enabled || !layer.advertised {
            continue;
        }
        let Some(ws) = snapshot.workspaces_by_id.get(&layer.workspace_id) else {
            continue;
        };
        // Workspace scope & isolated workspace rules (`CAT-17`).
        if let Some(target_ws_id) = scope_ws_id {
            if ws.id != target_ws_id {
                continue;
            }
        } else if ws.isolated {
            continue;
        }
        let Some(resource) = snapshot.resources_by_id.get(&layer.resource_id) else {
            continue;
        };
        if let Some(allowed_kinds) = kind_filter {
            if !allowed_kinds.contains(&resource.kind) {
                continue;
            }
        }
        let Some(store) = snapshot.stores_by_id.get(&resource.store_id) else {
            continue;
        };
        if !store.enabled {
            continue;
        }
        let Ok(decision) = state.evaluate_acl(
            ctx,
            snapshot,
            &ws.name,
            &layer.name,
            service,
            "collections",
            AccessMode::Read,
        ) else {
            continue;
        };
        if !decision.allowed {
            continue;
        }
        let collection_id = format_collection_id(&ws.name, &layer.name, scope_ws_id);
        results.push(ResolvedCollection {
            collection_id,
            workspace: Arc::clone(ws),
            store: Arc::clone(store),
            resource: Arc::clone(resource),
            layer: Arc::clone(layer),
            acl_decision: decision,
        });
    }

    results.sort_by(|a, b| a.collection_id.cmp(&b.collection_id));
    results
}

/// Resolve a single collection by ID, enforcing virtual-service scope, isolation, and ACL.
#[allow(clippy::too_many_arguments)]
pub fn resolve_collection(
    state: &OgcApiAppState,
    ctx: &RequestContext,
    snapshot: &CatalogSnapshot,
    scope_ws: Option<&WorkspaceInfo>,
    raw_id: &str,
    service: &str,
    operation: &str,
    mode: AccessMode,
) -> GsResult<ResolvedCollection> {
    let scope_ws_id = scope_ws.map(|w| w.id);

    let layer_id =
        if let Some(PublishedRef::Layer(lid)) = snapshot.resolve_published(scope_ws_id, raw_id) {
            lid
        } else if let Some(ws_id) = scope_ws_id {
            snapshot
                .published_by_qname
                .get(&(ws_id, CompactString::new(raw_id)))
                .and_then(|r| match *r {
                    PublishedRef::Layer(lid) => Some(lid),
                    PublishedRef::LayerGroup(_) => None,
                })
                .ok_or_else(|| GsError::not_found("collection", raw_id))?
        } else {
            // Fallback: search by unique local layer name across non-isolated workspaces.
            let mut matched = None;
            for layer in snapshot.layers_by_id.values() {
                if layer.name == raw_id {
                    if let Some(ws) = snapshot.workspaces_by_id.get(&layer.workspace_id) {
                        if !ws.isolated {
                            matched = Some(layer.id);
                            break;
                        }
                    }
                }
            }
            matched.ok_or_else(|| GsError::not_found("collection", raw_id))?
        };

    let layer = snapshot
        .layers_by_id
        .get(&layer_id)
        .cloned()
        .ok_or_else(|| GsError::not_found("collection", raw_id))?;

    if !layer.enabled {
        return Err(GsError::not_found("collection", raw_id));
    }

    let workspace = snapshot
        .workspaces_by_id
        .get(&layer.workspace_id)
        .cloned()
        .ok_or_else(|| GsError::not_found("collection", raw_id))?;

    if let Some(target_ws_id) = scope_ws_id {
        if workspace.id != target_ws_id {
            return Err(GsError::not_found("collection", raw_id));
        }
    } else if workspace.isolated {
        return Err(GsError::not_found("collection", raw_id));
    }

    let resource = snapshot
        .resources_by_id
        .get(&layer.resource_id)
        .cloned()
        .ok_or_else(|| GsError::not_found("collection", raw_id))?;

    let store = snapshot
        .stores_by_id
        .get(&resource.store_id)
        .cloned()
        .ok_or_else(|| GsError::not_found("collection", raw_id))?;

    if !store.enabled {
        return Err(GsError::not_found("collection", raw_id));
    }

    let decision = state.evaluate_acl(
        ctx,
        snapshot,
        &workspace.name,
        &layer.name,
        service,
        operation,
        mode,
    )?;
    state.enforce_acl(ctx, &decision, "collection", raw_id)?;

    let collection_id = format_collection_id(&workspace.name, &layer.name, scope_ws_id);
    Ok(ResolvedCollection {
        collection_id,
        workspace,
        store,
        resource,
        layer,
        acl_decision: decision,
    })
}

/// Build an OGC [`CollectionInfo`] metadata descriptor with links tailored to `api_kind`.
#[must_use]
pub fn build_collection_info(
    col: &ResolvedCollection,
    api_root: &str,
    api_kind: OgcApiKind,
    current_format: ResponseFormat,
) -> CollectionInfo {
    let col_href = format!("{api_root}/collections/{}", col.collection_id);
    let title = col
        .layer
        .title
        .clone()
        .unwrap_or_else(|| col.collection_id.clone());

    let mut links = self_and_alternate_links(
        &col_href,
        &[],
        current_format,
        &[ResponseFormat::Json, ResponseFormat::Html],
        &title,
    );

    match api_kind {
        OgcApiKind::Features => {
            links.push(link(
                format!("{col_href}/items?f=geojson"),
                "items",
                Some(ResponseFormat::GeoJson.media_type()),
                Some(format!("{title} items (GeoJSON)")),
            ));
            links.push(link(
                format!("{col_href}/items?f=jsonfg"),
                "items",
                Some(ResponseFormat::JsonFg.media_type()),
                Some(format!("{title} items (JSON-FG)")),
            ));
            links.push(link(
                format!("{col_href}/items?f=html"),
                "items",
                Some(ResponseFormat::Html.media_type()),
                Some(format!("{title} items (HTML)")),
            ));
            links.push(link(
                format!("{col_href}/queryables"),
                "http://www.opengis.net/def/rel/ogc/1.0/queryables",
                Some(ResponseFormat::SchemaJson.media_type()),
                Some("Queryables"),
            ));
            links.push(link(
                format!("{col_href}/sortables"),
                "http://www.opengis.net/def/rel/ogc/1.0/sortables",
                Some(ResponseFormat::SchemaJson.media_type()),
                Some("Sortables"),
            ));
            links.push(link(
                format!("{col_href}/schema"),
                "http://www.opengis.net/def/rel/ogc/1.0/schema",
                Some(ResponseFormat::SchemaJson.media_type()),
                Some("Feature Schema"),
            ));
        }
        OgcApiKind::Tiles => {
            let rel = if col.resource.kind == ResourceKind::Vector {
                "http://www.opengis.net/def/rel/ogc/1.0/tilesets-vector"
            } else {
                "http://www.opengis.net/def/rel/ogc/1.0/tilesets-map"
            };
            links.push(link(
                format!("{col_href}/tiles"),
                rel,
                Some(ResponseFormat::Json.media_type()),
                Some(format!("{title} tilesets")),
            ));
        }
        OgcApiKind::Maps => {
            links.push(link(
                format!("{col_href}/map?f=png"),
                "http://www.opengis.net/def/rel/ogc/1.0/map",
                Some(ResponseFormat::Png.media_type()),
                Some(format!("{title} map (PNG)")),
            ));
            links.push(link(
                format!("{col_href}/map/legend?f=png"),
                "http://www.opengis.net/def/rel/ogc/1.0/legend",
                Some(ResponseFormat::Png.media_type()),
                Some(format!("{title} legend")),
            ));
        }
        OgcApiKind::Styles => {
            links.push(link(
                format!("{col_href}/styles"),
                "http://www.opengis.net/def/rel/ogc/1.0/styles",
                Some(ResponseFormat::Json.media_type()),
                Some(format!("{title} styles")),
            ));
        }
        OgcApiKind::Coverages => {
            links.push(link(
                format!("{col_href}/coverage"),
                "http://www.opengis.net/def/rel/ogc/1.0/coverage",
                Some(ResponseFormat::GeoTiff.media_type()),
                Some(format!("{title} coverage (GeoTIFF/COG)")),
            ));
            links.push(link(
                format!("{col_href}/coverage/domainset"),
                "http://www.opengis.net/def/rel/ogc/1.0/coverage-domainset",
                Some(ResponseFormat::Json.media_type()),
                Some("DomainSet"),
            ));
            links.push(link(
                format!("{col_href}/coverage/rangetype"),
                "http://www.opengis.net/def/rel/ogc/1.0/coverage-rangetype",
                Some(ResponseFormat::Json.media_type()),
                Some("RangeType"),
            ));
        }
        OgcApiKind::Processes => {}
    }

    let spatial = col
        .resource
        .latlon_bbox
        .or(col.resource.native_bbox)
        .map(|b| SpatialExtent {
            bbox: vec![b.to_array()],
            crs: if col.resource.latlon_bbox.is_some() {
                CRS84_URI.to_owned()
            } else {
                crs_to_ogc_uri(&col.resource.declared_crs)
            },
        });

    let temporal = col
        .resource
        .dimensions
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case("time"))
        .map(|d| {
            let start = d.extent_values.first().cloned();
            let end = d.extent_values.last().cloned();
            TemporalExtent {
                interval: vec![[start, end]],
                trs: "http://www.opengis.net/def/uom/ISO-8601/0/Gregorian".to_owned(),
            }
        });

    let extent = if spatial.is_some() || temporal.is_some() {
        Some(Extent { spatial, temporal })
    } else {
        None
    };

    let item_type = match col.resource.kind {
        ResourceKind::Vector => Some("feature".to_owned()),
        ResourceKind::Raster => Some("coverage".to_owned()),
        ResourceKind::Tile | ResourceKind::WmtsLayer => Some("tile".to_owned()),
        ResourceKind::WmsLayer => Some("map".to_owned()),
    };

    let storage_crs = Some(crs_to_ogc_uri(&col.resource.declared_crs));
    let crs = default_supported_crs_uris(Some(&col.resource.declared_crs));

    CollectionInfo {
        id: col.collection_id.clone(),
        title: Some(title),
        description: col.layer.abstract_text.clone(),
        links,
        extent,
        item_type,
        crs,
        storage_crs,
    }
}

/// Load a collection's [`FeatureSchema`] if backed by a vector store, applying ACL attribute masking.
pub async fn load_collection_schema(
    state: &OgcApiAppState,
    ctx: &RequestContext,
    col: &ResolvedCollection,
) -> GsResult<Arc<FeatureSchema>> {
    let handle = state.stores.resolve_store(ctx, &col.store).await?;
    let StoreHandle::Vector(vs) = handle else {
        return Err(GsError::UnsupportedOperation {
            operation: "schema".to_owned(),
            message: format!(
                "collection '{}' is not a vector feature collection",
                col.collection_id
            ),
        });
    };
    let schema = vs.schema(ctx, &col.resource.native_name).await?;
    if let Some(ref allowed) = col.acl_decision.allowed_attributes {
        Ok(Arc::new(schema.project(allowed, true)))
    } else {
        Ok(schema)
    }
}

/// Generate OGC API `/queryables` JSON Schema 2020-12 document (`OAC-10`).
#[must_use]
pub fn build_queryables_schema(
    collection_id: &str,
    schema_href: &str,
    schema: &FeatureSchema,
) -> Value {
    let mut properties = Map::new();
    for field in &schema.fields {
        properties.insert(
            field.name.clone(),
            field_type_to_json_schema(&field.field_type, field.description.as_deref()),
        );
    }
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": schema_href,
        "type": "object",
        "title": format!("Queryables for {collection_id}"),
        "properties": properties,
        "additionalProperties": false
    })
}

/// Generate OGC API `/sortables` JSON Schema 2020-12 document (`OAC-10`, excluding non-sortable geometry/binary fields).
#[must_use]
pub fn build_sortables_schema(
    collection_id: &str,
    schema_href: &str,
    schema: &FeatureSchema,
) -> Value {
    let mut properties = Map::new();
    for field in &schema.fields {
        if field.field_type.is_geometry()
            || matches!(
                field.field_type,
                FieldType::Binary | FieldType::Json | FieldType::Array { .. }
            )
        {
            continue;
        }
        properties.insert(
            field.name.clone(),
            field_type_to_json_schema(&field.field_type, field.description.as_deref()),
        );
    }
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": schema_href,
        "type": "object",
        "title": format!("Sortables for {collection_id}"),
        "properties": properties,
        "additionalProperties": false
    })
}

/// Generate OGC API - Features Part 5 `/schema` JSON Schema 2020-12 document (`OAF-06`).
#[must_use]
pub fn build_part5_feature_schema(
    collection_id: &str,
    schema_href: &str,
    schema: &FeatureSchema,
) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();

    for (seq, field) in (1u32..).zip(schema.fields.iter()) {
        let mut prop =
            match field_type_to_json_schema(&field.field_type, field.description.as_deref()) {
                Value::Object(m) => m,
                _ => Map::new(),
            };
        prop.insert("x-ogc-propertySeq".to_owned(), json!(seq));

        if schema.primary_key.as_deref() == Some(field.name.as_str()) {
            prop.insert("x-ogc-role".to_owned(), json!("id"));
        } else if schema.geometry_column.as_deref() == Some(field.name.as_str()) {
            prop.insert("x-ogc-role".to_owned(), json!("primary-geometry"));
        }
        if let Some(max_len) = field.max_length {
            prop.insert("maxLength".to_owned(), json!(max_len));
        }
        if !field.nullable {
            required.push(Value::String(field.name.clone()));
        }
        properties.insert(field.name.clone(), Value::Object(prop));
    }

    let mut doc = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": schema_href,
        "type": "object",
        "title": format!("Feature Schema for {collection_id}"),
        "properties": properties,
    });
    if !required.is_empty() {
        doc["required"] = Value::Array(required);
    }
    doc
}

fn field_type_to_json_schema(ft: &FieldType, description: Option<&str>) -> Value {
    let mut obj = match ft {
        FieldType::Boolean => json!({ "type": "boolean" }),
        FieldType::Int32 | FieldType::Int64 => json!({ "type": "integer" }),
        FieldType::Float32 | FieldType::Float64 | FieldType::Decimal => json!({ "type": "number" }),
        FieldType::String => json!({ "type": "string" }),
        FieldType::Binary => json!({ "type": "string", "contentEncoding": "base64" }),
        FieldType::Date => json!({ "type": "string", "format": "date" }),
        FieldType::DateTime => json!({ "type": "string", "format": "date-time" }),
        FieldType::Uuid => json!({ "type": "string", "format": "uuid" }),
        FieldType::Json => json!({ "type": "object" }),
        FieldType::Array { element_type } => json!({
            "type": "array",
            "items": field_type_to_json_schema(element_type, None)
        }),
        FieldType::Geometry { geometry_type } => {
            let format = match geometry_type {
                GeometryType::Point => "geometry-point",
                GeometryType::LineString => "geometry-linestring",
                GeometryType::Polygon => "geometry-polygon",
                GeometryType::MultiPoint => "geometry-multipoint",
                GeometryType::MultiLineString => "geometry-multilinestring",
                GeometryType::MultiPolygon => "geometry-multipolygon",
                GeometryType::GeometryCollection => "geometry-geometrycollection",
                GeometryType::Geometry => "geometry-any",
            };
            json!({
                "format": format,
                "x-ogc-role": "primary-geometry"
            })
        }
    };
    if let (Some(desc), Some(map)) = (description, obj.as_object_mut()) {
        map.insert("description".to_owned(), Value::String(desc.to_owned()));
    }
    obj
}
