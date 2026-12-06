//! Offline CRS lookup & Managed Resource file (icons/fonts/templates/styles) upload/download
//! with strict path-traversal & symlink-escape protection (`API-15`, `API-16`, `PER-16`).

use crate::dto::{CrsInfoDto, ManagedResourceFileDto};
use crate::error::{ApiError, ApiResult};
use crate::security::AdminCaller;
use crate::state::AdminState;
use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use gs_crs::{AxisOrder, CrsDefinition, CrsRef, CrsUnit};
use gs_kernel::validate_safe_relative_path;
use serde::Deserialize;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

/* -------------------------------------------------------------------------- */
/* CRS Search & Lookup (`API-16`, `CRS-19`)                                   */
/* -------------------------------------------------------------------------- */

/// Query parameters for `GET /api/v1/crs`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CrsSearchQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Search embedded offline EPSG/CGCS2000/UTM coordinate reference systems (`GET /api/v1/crs`).
#[utoipa::path(
    get,
    path = "/api/v1/crs",
    tag = "CRS",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Matching CRS definitions", body = [CrsInfoDto]))
)]
pub async fn search_crs(
    State(state): State<Arc<AdminState>>,
    Query(query): Query<CrsSearchQuery>,
) -> Json<Vec<CrsInfoDto>> {
    let limit = query.limit.unwrap_or(30).clamp(1, 200);
    let q = query.q.as_deref().unwrap_or("").trim();

    if let Some(reg) = &state.crs_registry {
        let found: Vec<CrsInfoDto> = reg
            .search(q, limit)
            .into_iter()
            .map(crs_def_to_dto)
            .collect();
        return Json(found);
    }

    let term = q.to_ascii_lowercase();
    let results: Vec<CrsInfoDto> = builtin_crs_entries()
        .into_iter()
        .filter(|c| {
            term.is_empty()
                || c.code.to_ascii_lowercase().contains(&term)
                || c.name.to_ascii_lowercase().contains(&term)
        })
        .take(limit)
        .collect();
    Json(results)
}

/// Look up a single CRS by authority code (`GET /api/v1/crs/{code}`).
#[utoipa::path(
    get,
    path = "/api/v1/crs/{code}",
    tag = "CRS",
    params(("code" = String, Path, description = "CRS code such as EPSG:4326, EPSG:3857, EPSG:4490")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses(
        (status = 200, description = "CRS definition", body = CrsInfoDto),
        (status = 404, description = "Unknown CRS code")
    )
)]
pub async fn get_crs(
    State(state): State<Arc<AdminState>>,
    Path(code): Path<String>,
) -> ApiResult<Json<CrsInfoDto>> {
    let normalized_input = if code.chars().all(|c| c.is_ascii_digit()) {
        format!("EPSG:{code}")
    } else {
        code.clone()
    };
    let crs_ref = CrsRef::parse(&normalized_input)?;

    if let Some(reg) = &state.crs_registry {
        let def = reg.lookup(&crs_ref)?;
        return Ok(Json(crs_def_to_dto(def)));
    }

    let auth_code = crs_ref.as_auth_code();
    let found = builtin_crs_entries()
        .into_iter()
        .find(|c| c.code.eq_ignore_ascii_case(&auth_code))
        .ok_or_else(|| ApiError::not_found("crs", &auth_code))?;
    Ok(Json(found))
}

/* -------------------------------------------------------------------------- */
/* Managed Resources Upload / Download / Delete (`API-15`, `PER-16`)          */
/* -------------------------------------------------------------------------- */

/// Query params for listing managed resources.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ResourceListQuery {
    #[serde(default)]
    pub category: Option<String>,
}

/// Query params for resource upload/download/delete.
#[derive(Debug, Clone, Deserialize)]
pub struct ResourcePathQuery {
    pub path: String,
}

/// List managed resource files (`GET /api/v1/resources`).
#[utoipa::path(
    get,
    path = "/api/v1/resources",
    tag = "Resources",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Managed resource files", body = [ManagedResourceFileDto]))
)]
pub async fn list_resources(
    State(state): State<Arc<AdminState>>,
    Query(q): Query<ResourceListQuery>,
) -> ApiResult<Json<Vec<ManagedResourceFileDto>>> {
    let root = resources_root(&state)?;
    let mut files = Vec::new();
    collect_resource_files(&root, &root, &mut files)?;
    if let Some(cat) = q
        .category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        files.retain(|f| f.category.eq_ignore_ascii_case(cat));
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Json(files))
}

/// Upload a managed resource (icon, font, template, style asset) with strict path-traversal guard (`PUT /api/v1/resources/upload?path=...`).
#[utoipa::path(
    put,
    path = "/api/v1/resources/upload",
    tag = "Resources",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 200, description = "Resource uploaded", body = ManagedResourceFileDto),
        (status = 403, description = "Path traversal forbidden")
    )
)]
pub async fn upload_resource(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Query(q): Query<ResourcePathQuery>,
    body: Bytes,
) -> ApiResult<Json<ManagedResourceFileDto>> {
    caller.require_admin()?;
    if (body.len() as u64) > state.config.max_resource_file_bytes {
        return Err(ApiError::new(gs_kernel::GsError::PayloadTooLarge {
            limit_bytes: state.config.max_resource_file_bytes,
        }));
    }

    let rel = validate_safe_relative_path(&q.path)?;
    let root = resources_root(&state)?;
    let dest = safe_join_inside(&root, &rel)?;

    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            ApiError::new(gs_kernel::GsError::internal(format!(
                "failed to create resource directory: {e}"
            )))
        })?;
    }
    // Re-check canonicalized parent does not escape via symlink
    if let Some(parent) = dest.parent() {
        let canon_root = std::fs::canonicalize(&root)
            .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
        let canon_parent = std::fs::canonicalize(parent)
            .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
        if !canon_parent.starts_with(&canon_root) {
            return Err(ApiError::forbidden(
                "symlink escape outside resources directory",
            ));
        }
    }

    std::fs::write(&dest, &body).map_err(|e| {
        ApiError::new(gs_kernel::GsError::internal(format!(
            "failed to write resource file: {e}"
        )))
    })?;

    let rel_str = rel.to_string_lossy().replace('\\', "/");
    let dto = ManagedResourceFileDto {
        path: rel_str.clone(),
        category: infer_resource_category(&rel_str).to_owned(),
        size_bytes: body.len() as u64,
        mime_type: mime_guess::from_path(&dest)
            .first_or_octet_stream()
            .essence_str()
            .to_owned(),
        updated_at: Utc::now(),
    };

    state.record_audit(
        caller.actor(),
        "resource.upload",
        "resource",
        Some(rel_str),
        Some(caller.client_ip_str()),
        format!(
            "Uploaded resource '{}' ({} bytes)",
            dto.path, dto.size_bytes
        ),
        None,
        serde_json::to_value(&dto).ok(),
    );

    Ok(Json(dto))
}

/// Download a managed resource via query param (`GET /api/v1/resources/download?path=...`).
#[utoipa::path(
    get,
    path = "/api/v1/resources/download",
    tag = "Resources",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Raw resource bytes"))
)]
pub async fn download_resource_query(
    State(state): State<Arc<AdminState>>,
    Query(q): Query<ResourcePathQuery>,
) -> ApiResult<Response> {
    download_resource_inner(&state, &q.path)
}

/// Download a managed resource via wildcard path (`GET /api/v1/resources/{*path}`).
#[utoipa::path(
    get,
    path = "/api/v1/resources/{path}",
    tag = "Resources",
    params(("path" = String, Path, description = "Relative resource path")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Raw resource bytes"))
)]
pub async fn download_resource_path(
    State(state): State<Arc<AdminState>>,
    Path(path): Path<String>,
) -> ApiResult<Response> {
    download_resource_inner(&state, &path)
}

fn download_resource_inner(state: &AdminState, raw_path: &str) -> ApiResult<Response> {
    let rel = validate_safe_relative_path(raw_path)?;
    let root = resources_root(state)?;
    let target = safe_join_inside(&root, &rel)?;
    if !target.is_file() {
        return Err(ApiError::not_found("resource", raw_path));
    }
    let canon_root = std::fs::canonicalize(&root)
        .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
    let canon_target =
        std::fs::canonicalize(&target).map_err(|_| ApiError::not_found("resource", raw_path))?;
    if !canon_target.starts_with(&canon_root) {
        return Err(ApiError::forbidden("path escapes resources directory"));
    }

    let bytes = std::fs::read(&canon_target)
        .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
    let mime = mime_guess::from_path(&canon_target)
        .first_or_octet_stream()
        .essence_str()
        .to_owned();
    let mut resp = (StatusCode::OK, bytes).into_response();
    if let Ok(hv) = HeaderValue::from_str(&mime) {
        resp.headers_mut().insert(header::CONTENT_TYPE, hv);
    }
    Ok(resp)
}

/// Delete a managed resource (`DELETE /api/v1/resources?path=...`).
#[utoipa::path(
    delete,
    path = "/api/v1/resources",
    tag = "Resources",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 204, description = "Resource deleted"))
)]
pub async fn delete_resource(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Query(q): Query<ResourcePathQuery>,
) -> ApiResult<StatusCode> {
    caller.require_admin()?;
    let rel = validate_safe_relative_path(&q.path)?;
    let root = resources_root(&state)?;
    let target = safe_join_inside(&root, &rel)?;
    if !target.is_file() {
        return Err(ApiError::not_found("resource", &q.path));
    }
    let canon_root = std::fs::canonicalize(&root)
        .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
    let canon_target =
        std::fs::canonicalize(&target).map_err(|_| ApiError::not_found("resource", &q.path))?;
    if !canon_target.starts_with(&canon_root) {
        return Err(ApiError::forbidden("path escapes resources directory"));
    }
    std::fs::remove_file(&canon_target)
        .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;

    state.record_audit(
        caller.actor(),
        "resource.delete",
        "resource",
        Some(q.path.clone()),
        Some(caller.client_ip_str()),
        format!("Deleted resource '{}'", q.path),
        None,
        None,
    );
    Ok(StatusCode::NO_CONTENT)
}

/* -------------------------------------------------------------------------- */
/* Helpers                                                                    */
/* -------------------------------------------------------------------------- */

fn resources_root(state: &AdminState) -> ApiResult<PathBuf> {
    let dir = state.config.data_dir.join("resources");
    std::fs::create_dir_all(&dir).map_err(|e| {
        ApiError::new(gs_kernel::GsError::internal(format!(
            "failed to prepare resources directory: {e}"
        )))
    })?;
    Ok(dir)
}

fn safe_join_inside(root: &FsPath, rel: &FsPath) -> ApiResult<PathBuf> {
    let joined = root.join(rel);
    if !joined.starts_with(root) {
        return Err(ApiError::forbidden("path escapes resources directory"));
    }
    Ok(joined)
}

fn infer_resource_category(rel_path: &str) -> &'static str {
    let first = rel_path.split('/').next().unwrap_or("");
    match first.to_ascii_lowercase().as_str() {
        "icons" => "icons",
        "fonts" => "fonts",
        "templates" => "templates",
        "styles" => "styles",
        _ => "other",
    }
}

fn collect_resource_files(
    root: &FsPath,
    dir: &FsPath,
    out: &mut Vec<ManagedResourceFileDto>,
) -> ApiResult<()> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_resource_files(root, &p, out)?;
        } else if p.is_file() {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            let meta = entry.metadata().ok();
            let size_bytes = meta.as_ref().map_or(0, std::fs::Metadata::len);
            let updated_at: DateTime<Utc> = meta
                .and_then(|m| m.modified().ok())
                .map(DateTime::<Utc>::from)
                .unwrap_or_else(Utc::now);
            out.push(ManagedResourceFileDto {
                category: infer_resource_category(&rel).to_owned(),
                mime_type: mime_guess::from_path(&p)
                    .first_or_octet_stream()
                    .essence_str()
                    .to_owned(),
                path: rel,
                size_bytes,
                updated_at,
            });
        }
    }
    Ok(())
}

fn crs_def_to_dto(def: CrsDefinition) -> CrsInfoDto {
    let axis_order = match def.axis_order {
        AxisOrder::En => "EN",
        AxisOrder::Ne => "NE",
    };
    let unit = match def.unit {
        CrsUnit::Degree => "degree",
        CrsUnit::Metre => "metre",
        CrsUnit::Foot => "foot",
        CrsUnit::UsSurveyFoot => "us_survey_foot",
    };
    CrsInfoDto {
        code: def.crs.as_auth_code(),
        name: def.name,
        axis_order: axis_order.to_owned(),
        unit: unit.to_owned(),
        is_geographic: def.is_geographic,
        area_bbox: def.area_bbox.map(|b| b.to_array()),
        proj4: Some(def.proj4),
        wkt2: None,
    }
}

fn builtin_crs_entries() -> Vec<CrsInfoDto> {
    vec![
        CrsInfoDto {
            code: "EPSG:4326".to_owned(),
            name: "WGS 84".to_owned(),
            axis_order: "NE".to_owned(),
            unit: "degree".to_owned(),
            is_geographic: true,
            area_bbox: Some([-180.0, -90.0, 180.0, 90.0]),
            proj4: Some("+proj=longlat +datum=WGS84 +no_defs".to_owned()),
            wkt2: None,
        },
        CrsInfoDto {
            code: "OGC:CRS84".to_owned(),
            name: "WGS 84 (longitude-latitude)".to_owned(),
            axis_order: "EN".to_owned(),
            unit: "degree".to_owned(),
            is_geographic: true,
            area_bbox: Some([-180.0, -90.0, 180.0, 90.0]),
            proj4: Some("+proj=longlat +datum=WGS84 +no_defs".to_owned()),
            wkt2: None,
        },
        CrsInfoDto {
            code: "EPSG:3857".to_owned(),
            name: "WGS 84 / Pseudo-Mercator".to_owned(),
            axis_order: "EN".to_owned(),
            unit: "metre".to_owned(),
            is_geographic: false,
            area_bbox: Some([-180.0, -85.06, 180.0, 85.06]),
            proj4: Some("+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +no_defs".to_owned()),
            wkt2: None,
        },
        CrsInfoDto {
            code: "EPSG:4490".to_owned(),
            name: "CGCS2000".to_owned(),
            axis_order: "NE".to_owned(),
            unit: "degree".to_owned(),
            is_geographic: true,
            area_bbox: Some([73.62, 16.7, 134.77, 53.56]),
            proj4: Some("+proj=longlat +ellps=GRS80 +no_defs".to_owned()),
            wkt2: None,
        },
        CrsInfoDto {
            code: "EPSG:4527".to_owned(),
            name: "CGCS2000 / 3-degree Gauss-Kruger zone 39".to_owned(),
            axis_order: "NE".to_owned(),
            unit: "metre".to_owned(),
            is_geographic: false,
            area_bbox: Some([115.5, 22.0, 118.5, 49.0]),
            proj4: Some("+proj=tmerc +lat_0=0 +lon_0=117 +k=1 +x_0=39500000 +y_0=0 +ellps=GRS80 +units=m +no_defs".to_owned()),
            wkt2: None,
        },
        CrsInfoDto {
            code: "EPSG:4547".to_owned(),
            name: "CGCS2000 / 3-degree Gauss-Kruger CM 114E".to_owned(),
            axis_order: "NE".to_owned(),
            unit: "metre".to_owned(),
            is_geographic: false,
            area_bbox: Some([112.5, 22.0, 115.5, 46.0]),
            proj4: Some("+proj=tmerc +lat_0=0 +lon_0=114 +k=1 +x_0=500000 +y_0=0 +ellps=GRS80 +units=m +no_defs".to_owned()),
            wkt2: None,
        },
        CrsInfoDto {
            code: "EPSG:4548".to_owned(),
            name: "CGCS2000 / 3-degree Gauss-Kruger CM 117E".to_owned(),
            axis_order: "NE".to_owned(),
            unit: "metre".to_owned(),
            is_geographic: false,
            area_bbox: Some([115.5, 22.0, 118.5, 49.0]),
            proj4: Some("+proj=tmerc +lat_0=0 +lon_0=117 +k=1 +x_0=500000 +y_0=0 +ellps=GRS80 +units=m +no_defs".to_owned()),
            wkt2: None,
        },
        CrsInfoDto {
            code: "EPSG:4214".to_owned(),
            name: "Beijing 1954".to_owned(),
            axis_order: "NE".to_owned(),
            unit: "degree".to_owned(),
            is_geographic: true,
            area_bbox: Some([73.62, 16.7, 134.77, 53.56]),
            proj4: Some("+proj=longlat +ellps=krass +no_defs".to_owned()),
            wkt2: None,
        },
        CrsInfoDto {
            code: "EPSG:4610".to_owned(),
            name: "Xian 1980".to_owned(),
            axis_order: "NE".to_owned(),
            unit: "degree".to_owned(),
            is_geographic: true,
            area_bbox: Some([73.62, 16.7, 134.77, 53.56]),
            proj4: Some("+proj=longlat +a=6378140 +rf=298.257 +no_defs".to_owned()),
            wkt2: None,
        },
        CrsInfoDto {
            code: "EPSG:32650".to_owned(),
            name: "WGS 84 / UTM zone 50N".to_owned(),
            axis_order: "EN".to_owned(),
            unit: "metre".to_owned(),
            is_geographic: false,
            area_bbox: Some([114.0, 0.0, 120.0, 84.0]),
            proj4: Some("+proj=utm +zone=50 +datum=WGS84 +units=m +no_defs".to_owned()),
            wkt2: None,
        },
        CrsInfoDto {
            code: "EPSG:32651".to_owned(),
            name: "WGS 84 / UTM zone 51N".to_owned(),
            axis_order: "EN".to_owned(),
            unit: "metre".to_owned(),
            is_geographic: false,
            area_bbox: Some([120.0, 0.0, 126.0, 84.0]),
            proj4: Some("+proj=utm +zone=51 +datum=WGS84 +units=m +no_defs".to_owned()),
            wkt2: None,
        },
    ]
}
