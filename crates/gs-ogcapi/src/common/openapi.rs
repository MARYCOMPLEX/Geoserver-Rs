//! OpenAPI 3.1.0 document generator and multi-API fragment merger (`OAC-02`, `OAC-12`).
//!
//! Produces valid OpenAPI 3.1.0 JSON for each individual OGC API module as well as
//! a merged multi-API OpenAPI specification document.

use crate::OgcApiKind;
use serde_json::{json, Map, Value};

/// Build an OpenAPI 3.1.0 document for a single [`OgcApiKind`] mounted at `server_url`.
#[must_use]
pub fn build_openapi_document(
    kind: OgcApiKind,
    server_url: &str,
    title: &str,
    description: &str,
    api_version: &str,
) -> Value {
    let mut paths = common_paths(kind);
    let extra = api_specific_paths(kind);
    for (k, v) in extra {
        paths.insert(k, v);
    }

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": format!("{title} — {}", api_display_name(kind)),
            "description": description,
            "version": api_version,
            "license": {
                "name": "Apache-2.0 OR MIT"
            }
        },
        "servers": [
            {
                "url": server_url,
                "description": format!("GeoServer-RS {} endpoint", api_display_name(kind))
            }
        ],
        "paths": Value::Object(paths),
        "components": shared_components()
    })
}

/// Merge OpenAPI 3.1.0 fragments from all 6 OGC APIs into a single unified specification (`OAC-12`).
#[must_use]
pub fn build_merged_openapi_document(
    base_ogc_url: &str,
    title: &str,
    description: &str,
    api_version: &str,
) -> Value {
    let all_kinds = [
        OgcApiKind::Features,
        OgcApiKind::Tiles,
        OgcApiKind::Maps,
        OgcApiKind::Styles,
        OgcApiKind::Coverages,
        OgcApiKind::Processes,
    ];

    let mut merged_paths = Map::new();
    for kind in all_kinds {
        let prefix = format!("/{}/v1", api_slug(kind));
        let mut api_paths = common_paths(kind);
        for (k, v) in api_specific_paths(kind) {
            api_paths.insert(k, v);
        }
        for (p, item) in api_paths {
            let full_path = if p == "/" {
                prefix.clone()
            } else {
                format!("{prefix}{p}")
            };
            merged_paths.insert(full_path, item);
        }
    }

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": format!("{title} — Unified OGC API Suite"),
            "description": description,
            "version": api_version,
            "license": {
                "name": "Apache-2.0 OR MIT"
            }
        },
        "servers": [
            {
                "url": base_ogc_url,
                "description": "GeoServer-RS Unified OGC API root"
            }
        ],
        "paths": Value::Object(merged_paths),
        "components": shared_components()
    })
}

/// Human-readable OGC API module name.
#[must_use]
pub const fn api_display_name(kind: OgcApiKind) -> &'static str {
    match kind {
        OgcApiKind::Features => "OGC API - Features",
        OgcApiKind::Tiles => "OGC API - Tiles",
        OgcApiKind::Maps => "OGC API - Maps",
        OgcApiKind::Styles => "OGC API - Styles",
        OgcApiKind::Coverages => "OGC API - Coverages",
        OgcApiKind::Processes => "OGC API - Processes",
    }
}

/// URL path slug for an [`OgcApiKind`].
#[must_use]
pub const fn api_slug(kind: OgcApiKind) -> &'static str {
    match kind {
        OgcApiKind::Features => "features",
        OgcApiKind::Tiles => "tiles",
        OgcApiKind::Maps => "maps",
        OgcApiKind::Styles => "styles",
        OgcApiKind::Coverages => "coverages",
        OgcApiKind::Processes => "processes",
    }
}

/// Extract a flat summary of endpoints for offline HTML OpenAPI documentation rendering.
#[must_use]
pub fn summarize_openapi_endpoints(spec: &Value) -> Vec<Value> {
    let mut rows = Vec::new();
    if let Some(paths) = spec.get("paths").and_then(Value::as_object) {
        for (path, ops) in paths {
            if let Some(op_map) = ops.as_object() {
                let mut methods = Vec::new();
                let mut summary = String::new();
                for method in ["get", "post", "put", "patch", "delete"] {
                    if let Some(op) = op_map.get(method) {
                        methods.push(method.to_ascii_uppercase());
                        if summary.is_empty() {
                            if let Some(s) = op.get("summary").and_then(Value::as_str) {
                                summary = s.to_owned();
                            }
                        }
                    }
                }
                rows.push(json!({
                    "path": path,
                    "methods": methods,
                    "summary": summary
                }));
            }
        }
    }
    rows
}

fn common_paths(kind: OgcApiKind) -> Map<String, Value> {
    let tag = api_display_name(kind);
    let mut m = Map::new();
    m.insert(
        "/".to_owned(),
        json!({
            "get": {
                "tags": [tag],
                "summary": "Landing page",
                "parameters": [{"$ref": "#/components/parameters/f"}],
                "responses": {
                    "200": { "description": "Landing page JSON or HTML" },
                    "406": { "$ref": "#/components/responses/Problem" }
                }
            }
        }),
    );
    m.insert(
        "/conformance".to_owned(),
        json!({
            "get": {
                "tags": [tag],
                "summary": "OGC API conformance declaration",
                "parameters": [{"$ref": "#/components/parameters/f"}],
                "responses": {
                    "200": { "description": "Conformance URIs" }
                }
            }
        }),
    );
    m.insert(
        "/api".to_owned(),
        json!({
            "get": {
                "tags": [tag],
                "summary": "OpenAPI 3.1 specification document",
                "parameters": [{"$ref": "#/components/parameters/f"}],
                "responses": {
                    "200": { "description": "OpenAPI 3.1 JSON or HTML documentation" }
                }
            }
        }),
    );
    m
}

fn api_specific_paths(kind: OgcApiKind) -> Map<String, Value> {
    let tag = api_display_name(kind);
    let mut m = Map::new();
    match kind {
        OgcApiKind::Features => {
            m.insert(
                "/collections".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "List feature collections", "responses": { "200": { "description": "Collections list" } } } }),
            );
            m.insert(
                "/collections/{collectionId}".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Describe feature collection", "responses": { "200": { "description": "Collection metadata" }, "404": { "$ref": "#/components/responses/Problem" } } } }),
            );
            m.insert(
                "/collections/{collectionId}/queryables".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Queryable properties JSON Schema (Part 3)", "responses": { "200": { "description": "JSON Schema" } } } }),
            );
            m.insert(
                "/collections/{collectionId}/sortables".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Sortable properties JSON Schema", "responses": { "200": { "description": "JSON Schema" } } } }),
            );
            m.insert(
                "/collections/{collectionId}/schema".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Feature schema (Part 5)", "responses": { "200": { "description": "JSON Schema 2020-12" } } } }),
            );
            m.insert(
                "/collections/{collectionId}/items".to_owned(),
                json!({
                    "get": {
                        "tags": [tag],
                        "summary": "Query features (GeoJSON, JSON-FG, HTML, CSV, FlatGeobuf)",
                        "parameters": [
                            { "name": "bbox", "in": "query", "schema": { "type": "string" } },
                            { "name": "bbox-crs", "in": "query", "schema": { "type": "string" } },
                            { "name": "crs", "in": "query", "schema": { "type": "string" } },
                            { "name": "datetime", "in": "query", "schema": { "type": "string" } },
                            { "name": "limit", "in": "query", "schema": { "type": "integer", "minimum": 1 } },
                            { "name": "offset", "in": "query", "schema": { "type": "integer", "minimum": 0 } },
                            { "name": "properties", "in": "query", "schema": { "type": "string" } },
                            { "name": "sortby", "in": "query", "schema": { "type": "string" } },
                            { "name": "filter", "in": "query", "schema": { "type": "string" } },
                            { "name": "filter-lang", "in": "query", "schema": { "type": "string", "enum": ["cql2-text", "cql2-json"] } },
                            { "name": "filter-crs", "in": "query", "schema": { "type": "string" } },
                            { "$ref": "#/components/parameters/f" }
                        ],
                        "responses": { "200": { "description": "Feature collection" } }
                    },
                    "post": {
                        "tags": [tag],
                        "summary": "Create a new feature (Part 4 Transactions)",
                        "responses": { "201": { "description": "Feature created" } }
                    }
                }),
            );
            m.insert(
                "/collections/{collectionId}/items/{featureId}".to_owned(),
                json!({
                    "get": { "tags": [tag], "summary": "Get single feature by ID", "responses": { "200": { "description": "Feature" }, "404": { "$ref": "#/components/responses/Problem" } } },
                    "put": { "tags": [tag], "summary": "Replace feature (Part 4)", "responses": { "204": { "description": "Replaced" } } },
                    "patch": { "tags": [tag], "summary": "Patch feature (Part 4)", "responses": { "204": { "description": "Updated" } } },
                    "delete": { "tags": [tag], "summary": "Delete feature (Part 4)", "responses": { "204": { "description": "Deleted" } } }
                }),
            );
        }
        OgcApiKind::Tiles => {
            m.insert(
                "/tileMatrixSets".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "List available TileMatrixSets", "responses": { "200": { "description": "TileMatrixSet list" } } } }),
            );
            m.insert(
                "/tileMatrixSets/{tileMatrixSetId}".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Get OGC 2D TileMatrixSet definition", "responses": { "200": { "description": "TileMatrixSet JSON" } } } }),
            );
            m.insert(
                "/tiles".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "List dataset multi-layer tilesets", "responses": { "200": { "description": "Tilesets list" } } } }),
            );
            m.insert(
                "/tiles/{tileMatrixSetId}".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Get dataset tileset metadata", "responses": { "200": { "description": "Tileset metadata" } } } }),
            );
            m.insert(
                "/tiles/{tileMatrixSetId}/{tileMatrix}/{tileRow}/{tileCol}".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Get multi-layer dataset vector or map tile", "responses": { "200": { "description": "MVT or PNG/JPEG tile" } } } }),
            );
            m.insert(
                "/collections".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "List tiled collections", "responses": { "200": { "description": "Collections list" } } } }),
            );
            m.insert(
                "/collections/{collectionId}".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Describe tiled collection", "responses": { "200": { "description": "Collection metadata" } } } }),
            );
            m.insert(
                "/collections/{collectionId}/tiles".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "List collection tilesets", "responses": { "200": { "description": "Tilesets list" } } } }),
            );
            m.insert(
                "/collections/{collectionId}/tiles/{tileMatrixSetId}".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Get collection tileset metadata", "responses": { "200": { "description": "Tileset metadata" } } } }),
            );
            m.insert(
                "/collections/{collectionId}/tiles/{tileMatrixSetId}/{tileMatrix}/{tileRow}/{tileCol}".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Fetch vector (MVT) or map raster tile", "responses": { "200": { "description": "Tile bytes" } } } }),
            );
        }
        OgcApiKind::Maps => {
            m.insert(
                "/map".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Render multi-layer dataset map image", "responses": { "200": { "description": "Rendered map image" } } } }),
            );
            m.insert(
                "/collections".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "List map collections", "responses": { "200": { "description": "Collections list" } } } }),
            );
            m.insert(
                "/collections/{collectionId}".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Describe map collection", "responses": { "200": { "description": "Collection metadata" } } } }),
            );
            m.insert(
                "/collections/{collectionId}/map".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Render collection map image", "responses": { "200": { "description": "PNG/JPEG/WebP/SVG map image" } } } }),
            );
            m.insert(
                "/collections/{collectionId}/map/legend".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Render collection map legend", "responses": { "200": { "description": "Legend image or JSON" } } } }),
            );
            m.insert(
                "/collections/{collectionId}/map/tiles/{tileMatrixSetId}/{tileMatrix}/{tileRow}/{tileCol}".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Fetch map raster tile for collection", "responses": { "200": { "description": "Map raster tile" } } } }),
            );
        }
        OgcApiKind::Styles => {
            m.insert(
                "/styles".to_owned(),
                json!({
                    "get": { "tags": [tag], "summary": "List available styles", "responses": { "200": { "description": "Style list" } } },
                    "post": { "tags": [tag], "summary": "Create a new style (SLD 1.0, SE 1.1, or MapLibre JSON)", "responses": { "201": { "description": "Style created" } } }
                }),
            );
            m.insert(
                "/styles/{styleId}".to_owned(),
                json!({
                    "get": { "tags": [tag], "summary": "Fetch stylesheet with encoding negotiation", "responses": { "200": { "description": "Stylesheet" } } },
                    "put": { "tags": [tag], "summary": "Replace stylesheet", "responses": { "204": { "description": "Replaced" } } },
                    "delete": { "tags": [tag], "summary": "Delete stylesheet", "responses": { "204": { "description": "Deleted" } } }
                }),
            );
            m.insert(
                "/styles/{styleId}/metadata".to_owned(),
                json!({
                    "get": { "tags": [tag], "summary": "Get style metadata", "responses": { "200": { "description": "Style metadata JSON" } } },
                    "put": { "tags": [tag], "summary": "Update style metadata", "responses": { "204": { "description": "Updated" } } }
                }),
            );
            m.insert(
                "/collections/{collectionId}/styles".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "List styles associated with a collection", "responses": { "200": { "description": "Collection styles" } } } }),
            );
        }
        OgcApiKind::Coverages => {
            m.insert(
                "/collections".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "List raster coverage collections", "responses": { "200": { "description": "Collections list" } } } }),
            );
            m.insert(
                "/collections/{collectionId}".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Describe coverage collection", "responses": { "200": { "description": "Collection metadata" } } } }),
            );
            m.insert(
                "/collections/{collectionId}/coverage".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Fetch coverage data (GeoTIFF/COG, CoverageJSON, PNG)", "responses": { "200": { "description": "Coverage payload" } } } }),
            );
            m.insert(
                "/collections/{collectionId}/coverage/domainset".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Get coverage CIS 1.1 DomainSet", "responses": { "200": { "description": "DomainSet JSON" } } } }),
            );
            m.insert(
                "/collections/{collectionId}/coverage/rangetype".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Get coverage CIS 1.1 RangeType", "responses": { "200": { "description": "RangeType JSON" } } } }),
            );
        }
        OgcApiKind::Processes => {
            m.insert(
                "/processes".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "List available spatial processes", "responses": { "200": { "description": "Processes list" } } } }),
            );
            m.insert(
                "/processes/{processId}".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Get process description", "responses": { "200": { "description": "Process description" } } } }),
            );
            m.insert(
                "/processes/{processId}/execution".to_owned(),
                json!({ "post": { "tags": [tag], "summary": "Execute process synchronously or asynchronously", "responses": { "200": { "description": "Sync result" }, "201": { "description": "Async job created" } } } }),
            );
            m.insert(
                "/jobs".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "List process jobs", "responses": { "200": { "description": "Job list" } } } }),
            );
            m.insert(
                "/jobs/{jobId}".to_owned(),
                json!({
                    "get": { "tags": [tag], "summary": "Get job status", "responses": { "200": { "description": "StatusInfo" } } },
                    "delete": { "tags": [tag], "summary": "Dismiss / cancel a job", "responses": { "200": { "description": "Dismissed StatusInfo" } } }
                }),
            );
            m.insert(
                "/jobs/{jobId}/results".to_owned(),
                json!({ "get": { "tags": [tag], "summary": "Retrieve completed job results", "responses": { "200": { "description": "Process results" } } } }),
            );
        }
    }
    m
}

fn shared_components() -> Value {
    json!({
        "parameters": {
            "f": {
                "name": "f",
                "in": "query",
                "description": "Response media format override (e.g. json, geojson, jsonfg, html, csv, fgb, png, geotiff)",
                "required": false,
                "schema": { "type": "string" }
            }
        },
        "schemas": {
            "OgcLink": {
                "type": "object",
                "required": ["href", "rel"],
                "properties": {
                    "href": { "type": "string", "format": "uri-reference" },
                    "rel": { "type": "string" },
                    "type": { "type": "string" },
                    "title": { "type": "string" },
                    "hreflang": { "type": "string" }
                }
            },
            "ProblemDetails": {
                "type": "object",
                "required": ["type", "title", "status", "detail"],
                "properties": {
                    "type": { "type": "string" },
                    "title": { "type": "string" },
                    "status": { "type": "integer" },
                    "detail": { "type": "string" },
                    "instance": { "type": "string" },
                    "code": { "type": "string" }
                }
            }
        },
        "responses": {
            "Problem": {
                "description": "RFC 7807 Problem Details error response",
                "content": {
                    "application/problem+json": {
                        "schema": { "$ref": "#/components/schemas/ProblemDetails" }
                    }
                }
            }
        }
    })
}
