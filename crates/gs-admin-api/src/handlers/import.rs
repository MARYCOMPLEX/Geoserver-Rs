//! Zero-copy local registration & chunked resumable upload with SHA-256 checksum,
//! zip-bomb/path-traversal safe extraction, and magic-byte format sniffing (`IMP-01`..`IMP-11`).

use crate::dto::{
    ImportReportDto, LocalZeroCopyRegisterRequest, PublishLayerRequest, UploadChunkResponse,
    UploadCompleteRequest, UploadInitRequest, UploadInitResponse,
};
use crate::error::{ApiError, ApiResult};
use crate::handlers::catalog::{
    batch_publish_internal, parse_store_kind, replay_cached_response, resolve_workspace_id,
    sanitize_identifier, store_category_for_kind,
};
use crate::pagination::{extract_idempotency_key, sha256_hex};
use crate::security::AdminCaller;
use crate::state::{AdminState, ChunkedUploadSession, StoreMeta};
use axum::body::Bytes;
use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use gs_catalog::StoreInfo;
use gs_kernel::{validate_safe_relative_path, CatalogEvent, ChangeOp, WorkspaceId};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

/// Default chunk size for resumable uploads (4 MiB).
pub const DEFAULT_UPLOAD_CHUNK_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum allowed chunk size (64 MiB).
pub const MAX_UPLOAD_CHUNK_BYTES: u64 = 64 * 1024 * 1024;

/* -------------------------------------------------------------------------- */
/* Zero-Copy Local Registration (`IMP-01`, `IMP-04`, `IMP-08`, `SEC-08`)      */
/* -------------------------------------------------------------------------- */

/// Register one or more local files/directories with zero file copies, strictly guarded
/// by `AdminConfig.allowed_local_roots` (`POST /api/v1/import/local-register` & `/register-local`).
#[utoipa::path(
    post,
    path = "/api/v1/import/register-local",
    tag = "Import",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = LocalZeroCopyRegisterRequest,
    responses(
        (status = 200, description = "Zero-copy registration report", body = ImportReportDto),
        (status = 403, description = "Path outside allowed_local_roots")
    )
)]
pub async fn register_local_paths(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    headers: HeaderMap,
    Json(req): Json<LocalZeroCopyRegisterRequest>,
) -> ApiResult<Response> {
    let payload_bytes = serde_json::to_vec(&req).unwrap_or_default();
    if let Some(idem_key) = extract_idempotency_key(&headers) {
        if let Some(cached) = state.check_idempotency(
            caller.actor(),
            "POST",
            "/api/v1/import/local-register",
            &idem_key,
            &payload_bytes,
        )? {
            return Ok(replay_cached_response(cached));
        }
    }

    if req.paths.is_empty() {
        return Err(ApiError::bad_request("paths list must not be empty"));
    }

    let snap = state.catalog.snapshot();
    let ws_id = resolve_workspace_id(&snap, &req.workspace_id)?;
    caller.require_workspace_write(Some(ws_id))?;

    // Validate EVERY path against allowed_local_roots before creating any store
    let mut resolved_files = Vec::new();
    for raw in &req.paths {
        let canon = state.validate_local_path_allowed(raw)?;
        if canon.is_dir() {
            collect_importable_files_in_dir(&canon, &mut resolved_files);
        } else if canon.is_file() {
            resolved_files.push(canon);
        }
    }

    let report = register_files_as_stores(
        &state,
        &caller,
        ws_id,
        &resolved_files,
        req.auto_publish.unwrap_or(true),
        req.declared_srs.as_deref(),
        None,
    )
    .await?;

    if let Some(idem_key) = extract_idempotency_key(&headers) {
        let body = serde_json::to_vec(&report).unwrap_or_default();
        state.store_idempotency(
            caller.actor(),
            "POST",
            "/api/v1/import/local-register",
            &idem_key,
            &payload_bytes,
            StatusCode::OK,
            body,
            None,
        );
    }

    Ok((StatusCode::OK, Json(report)).into_response())
}

/* -------------------------------------------------------------------------- */
/* Chunked Resumable Upload (`IMP-02`..`IMP-06`, `SEC-09`)                    */
/* -------------------------------------------------------------------------- */

/// Initialize a resumable chunked upload session (`POST /api/v1/import/uploads` & `/upload`).
#[utoipa::path(
    post,
    path = "/api/v1/import/uploads",
    tag = "Import",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = UploadInitRequest,
    responses((status = 201, description = "Upload session initialized", body = UploadInitResponse))
)]
pub async fn init_upload(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    headers: HeaderMap,
    Json(req): Json<UploadInitRequest>,
) -> ApiResult<Response> {
    let payload_bytes = serde_json::to_vec(&req).unwrap_or_default();
    if let Some(idem_key) = extract_idempotency_key(&headers) {
        if let Some(cached) = state.check_idempotency(
            caller.actor(),
            "POST",
            "/api/v1/import/uploads",
            &idem_key,
            &payload_bytes,
        )? {
            return Ok(replay_cached_response(cached));
        }
    }

    if req.size_bytes == 0 {
        return Err(ApiError::bad_request("size_bytes must be > 0"));
    }
    if req.size_bytes > state.config.max_upload_bytes {
        return Err(ApiError::new(gs_kernel::GsError::PayloadTooLarge {
            limit_bytes: state.config.max_upload_bytes,
        }));
    }
    let clean_name = validate_safe_relative_path(&req.filename)?
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .ok_or_else(|| ApiError::bad_request("invalid upload filename"))?;

    let expected_sha = req.sha256.trim().to_ascii_lowercase();
    if expected_sha.len() != 64 || !expected_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiError::bad_request(
            "sha256 must be a 64-character lowercase hexadecimal digest",
        ));
    }

    let snap = state.catalog.snapshot();
    let ws_id = resolve_workspace_id(&snap, &req.workspace_id)?;
    caller.require_workspace_write(Some(ws_id))?;

    let chunk_size = req
        .chunk_size_bytes
        .unwrap_or(DEFAULT_UPLOAD_CHUNK_BYTES)
        .clamp(1024, MAX_UPLOAD_CHUNK_BYTES);

    // Resume matching unfinished upload for the same workspace + filename + sha256 if present
    if let Some(existing) = state.uploads.iter().find(|e| {
        let s = e.value();
        !s.completed
            && s.workspace_id == ws_id.to_string()
            && s.filename == clean_name
            && s.expected_sha256 == expected_sha
            && s.expected_size_bytes == req.size_bytes
    }) {
        let resp = UploadInitResponse {
            upload_id: existing.upload_id.to_string(),
            chunk_size_bytes: existing.chunk_size_bytes,
            uploaded_chunks: existing.uploaded_chunks.iter().copied().collect(),
        };
        return Ok((StatusCode::OK, Json(resp)).into_response());
    }

    let upload_id = Uuid::now_v7();
    let staging_dir = state
        .config
        .data_dir
        .join("tmp")
        .join("uploads")
        .join(upload_id.to_string());
    std::fs::create_dir_all(&staging_dir).map_err(|e| {
        ApiError::new(gs_kernel::GsError::internal(format!(
            "failed to create upload staging dir: {e}"
        )))
    })?;

    state.uploads.insert(
        upload_id,
        ChunkedUploadSession {
            upload_id,
            filename: clean_name,
            expected_size_bytes: req.size_bytes,
            expected_sha256: expected_sha,
            chunk_size_bytes: chunk_size,
            workspace_id: ws_id.to_string(),
            staging_dir,
            uploaded_chunks: BTreeSet::new(),
            created_at: Utc::now(),
            completed: false,
        },
    );

    let resp = UploadInitResponse {
        upload_id: upload_id.to_string(),
        chunk_size_bytes: chunk_size,
        uploaded_chunks: Vec::new(),
    };
    if let Some(idem_key) = extract_idempotency_key(&headers) {
        let body = serde_json::to_vec(&resp).unwrap_or_default();
        state.store_idempotency(
            caller.actor(),
            "POST",
            "/api/v1/import/uploads",
            &idem_key,
            &payload_bytes,
            StatusCode::CREATED,
            body,
            None,
        );
    }

    Ok((StatusCode::CREATED, Json(resp)).into_response())
}

/// Upload one numbered chunk for a resumable upload (`PUT /api/v1/import/uploads/{upload_id}/chunks/{chunk_index}`).
#[utoipa::path(
    put,
    path = "/api/v1/import/uploads/{upload_id}/chunks/{chunk_index}",
    tag = "Import",
    params(
        ("upload_id" = String, Path, description = "Upload session UUID"),
        ("chunk_index" = usize, Path, description = "Zero-based chunk index")
    ),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 200, description = "Chunk received", body = UploadChunkResponse))
)]
pub async fn upload_chunk(
    State(state): State<Arc<AdminState>>,
    Extension(_caller): Extension<AdminCaller>,
    Path((upload_id_str, chunk_index)): Path<(String, usize)>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<UploadChunkResponse>> {
    let upload_id =
        Uuid::parse_str(&upload_id_str).map_err(|_| ApiError::not_found("upload", &upload_id_str))?;

    // Optional per-chunk SHA-256 integrity check (IMP-03)
    if let Some(expected_chunk_sha) = headers
        .get("x-chunk-sha256")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let actual = sha256_hex(&body);
        if !actual.eq_ignore_ascii_case(expected_chunk_sha) {
            return Err(ApiError::bad_request(format!(
                "chunk {chunk_index} SHA-256 mismatch: expected {expected_chunk_sha}, got {actual}"
            )));
        }
    }

    let mut session = state
        .uploads
        .get_mut(&upload_id)
        .ok_or_else(|| ApiError::not_found("upload", &upload_id_str))?;
    if session.completed {
        return Err(ApiError::conflict("upload session is already completed"));
    }
    if (body.len() as u64) > session.chunk_size_bytes {
        return Err(ApiError::new(gs_kernel::GsError::PayloadTooLarge {
            limit_bytes: session.chunk_size_bytes,
        }));
    }

    let chunk_path = session.staging_dir.join(format!("chunk_{chunk_index:08}.part"));
    std::fs::write(&chunk_path, &body).map_err(|e| {
        ApiError::new(gs_kernel::GsError::internal(format!(
            "failed to write chunk {chunk_index}: {e}"
        )))
    })?;
    session.uploaded_chunks.insert(chunk_index);
    let uploaded: Vec<usize> = session.uploaded_chunks.iter().copied().collect();

    Ok(Json(UploadChunkResponse {
        received: body.len(),
        chunk_index,
        uploaded_chunks: uploaded,
    }))
}

/// Finalize a chunked upload: reassemble, verify full SHA-256, safely extract ZIP if applicable,
/// sniff format, and commit stores/layers (`POST /api/v1/import/uploads/{upload_id}/complete`).
#[utoipa::path(
    post,
    path = "/api/v1/import/uploads/{upload_id}/complete",
    tag = "Import",
    params(("upload_id" = String, Path, description = "Upload session UUID")),
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = UploadCompleteRequest,
    responses(
        (status = 200, description = "Upload verified and imported", body = ImportReportDto),
        (status = 400, description = "Checksum mismatch, missing chunk, or unsafe ZIP")
    )
)]
pub async fn complete_upload(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path(upload_id_str): Path<String>,
    body: Option<Json<UploadCompleteRequest>>,
) -> ApiResult<Json<ImportReportDto>> {
    let opts = body.map(|Json(v)| v).unwrap_or_default();
    let upload_id =
        Uuid::parse_str(&upload_id_str).map_err(|_| ApiError::not_found("upload", &upload_id_str))?;

    let session_snapshot = state
        .uploads
        .get(&upload_id)
        .map(|s| s.clone())
        .ok_or_else(|| ApiError::not_found("upload", &upload_id_str))?;

    if session_snapshot.completed {
        return Err(ApiError::conflict("upload session already completed"));
    }

    let target_ws_str = opts
        .workspace_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&session_snapshot.workspace_id);
    let snap = state.catalog.snapshot();
    let ws_id = resolve_workspace_id(&snap, target_ws_str)?;
    caller.require_workspace_write(Some(ws_id))?;

    // Compute expected chunk count
    let expected_chunks = session_snapshot
        .expected_size_bytes
        .div_ceil(session_snapshot.chunk_size_bytes) as usize;
    for idx in 0..expected_chunks {
        if !session_snapshot.uploaded_chunks.contains(&idx) {
            return Err(ApiError::bad_request(format!(
                "missing upload chunk {idx} of {expected_chunks}"
            )));
        }
    }

    // Reassemble into data_dir/resources/imports/<upload_id>/<filename> while computing SHA-256
    let import_dir = state
        .config
        .data_dir
        .join("resources")
        .join("imports")
        .join(upload_id.to_string());
    std::fs::create_dir_all(&import_dir).map_err(|e| {
        ApiError::new(gs_kernel::GsError::internal(format!(
            "failed to create import directory: {e}"
        )))
    })?;
    let assembled_path = import_dir.join(&session_snapshot.filename);
    let mut out_file = File::create(&assembled_path).map_err(|e| {
        ApiError::new(gs_kernel::GsError::internal(format!(
            "failed to create assembled upload file: {e}"
        )))
    })?;
    let mut hasher = Sha256::new();
    let mut total_written: u64 = 0;

    for idx in 0..expected_chunks {
        let chunk_path = session_snapshot
            .staging_dir
            .join(format!("chunk_{idx:08}.part"));
        let data = std::fs::read(&chunk_path).map_err(|e| {
            ApiError::new(gs_kernel::GsError::internal(format!(
                "failed to read chunk {idx}: {e}"
            )))
        })?;
        total_written = total_written.saturating_add(data.len() as u64);
        if total_written > state.config.max_upload_bytes {
            let _ = std::fs::remove_file(&assembled_path);
            return Err(ApiError::new(gs_kernel::GsError::PayloadTooLarge {
                limit_bytes: state.config.max_upload_bytes,
            }));
        }
        hasher.update(&data);
        out_file.write_all(&data).map_err(|e| {
            ApiError::new(gs_kernel::GsError::internal(format!(
                "failed to write assembled file: {e}"
            )))
        })?;
    }
    drop(out_file);

    let actual_sha = hex::encode(hasher.finalize());
    if actual_sha != session_snapshot.expected_sha256 {
        let _ = std::fs::remove_file(&assembled_path);
        return Err(ApiError::bad_request(format!(
            "upload SHA-256 checksum mismatch: expected {}, got {actual_sha}",
            session_snapshot.expected_sha256
        )));
    }
    if total_written != session_snapshot.expected_size_bytes {
        let _ = std::fs::remove_file(&assembled_path);
        return Err(ApiError::bad_request(format!(
            "upload size mismatch: expected {} bytes, got {total_written}",
            session_snapshot.expected_size_bytes
        )));
    }

    // If ZIP (by extension or PK\x03\x04 magic), safely extract guarding against zip bombs & traversal (IMP-05)
    let is_zip = session_snapshot
        .filename
        .to_ascii_lowercase()
        .ends_with(".zip")
        || has_zip_magic(&assembled_path);

    let target_files = if is_zip {
        let extract_dir = import_dir.join("extracted");
        safe_extract_zip(
            &assembled_path,
            &extract_dir,
            state.config.max_zip_uncompressed_bytes,
            state.config.max_zip_entries,
            state.config.max_zip_compression_ratio,
        )?;
        let mut found = Vec::new();
        collect_importable_files_in_dir(&extract_dir, &mut found);
        found
    } else {
        vec![assembled_path.clone()]
    };

    let report = register_files_as_stores(
        &state,
        &caller,
        ws_id,
        &target_files,
        opts.auto_publish.unwrap_or(true),
        opts.declared_srs.as_deref(),
        opts.store_name.as_deref(),
    )
    .await?;

    if let Some(mut s) = state.uploads.get_mut(&upload_id) {
        s.completed = true;
    }
    let _ = std::fs::remove_dir_all(&session_snapshot.staging_dir);

    state.record_audit(
        caller.actor(),
        "import.upload.complete",
        "upload",
        Some(upload_id.to_string()),
        Some(caller.client_ip_str()),
        format!(
            "Completed upload '{}' ({} stores, {} layers)",
            session_snapshot.filename,
            report.imported_stores.len(),
            report.published_layers.len()
        ),
        None,
        serde_json::to_value(&report).ok(),
    );

    Ok(Json(report))
}

/* -------------------------------------------------------------------------- */
/* Format Sniffing & Safe ZIP Extraction (`IMP-04`, `IMP-05`)                 */
/* -------------------------------------------------------------------------- */

/// Detect geospatial store kind from both magic bytes and file extension (`IMP-04`).
#[must_use]
pub fn sniff_geospatial_format(path: &FsPath) -> Option<&'static str> {
    let mut magic = [0u8; 64];
    let n = File::open(path)
        .and_then(|mut f| f.read(&mut magic))
        .unwrap_or(0);
    let head = &magic[..n];

    // Magic-byte sniffing first
    if head.len() >= 16 && &head[..16] == b"SQLite format 3\0" {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "mbtiles" {
            return Some("MBTILES");
        }
        return Some("GPKG");
    }
    if head.len() >= 4
        && (&head[..4] == b"II*\0"
            || &head[..4] == b"MM\0*"
            || &head[..4] == b"II+\0"
            || &head[..4] == b"MM\0+")
    {
        return Some("COG");
    }
    if head.len() >= 4 && head[..4] == [0x00, 0x00, 0x27, 0x0A] {
        return Some("SHP");
    }
    if head.len() >= 4 && &head[..4] == b"fgb\x03" {
        return Some("FLATGEOBUF");
    }
    if head.len() >= 4 && &head[..4] == b"PAR1" {
        return Some("GEOPARQUET");
    }
    if head.len() >= 7 && &head[..7] == b"PMTiles" {
        return Some("PMTILES");
    }

    // Extension fallback
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "gpkg" => Some("GPKG"),
        "shp" => Some("SHP"),
        "geojson" | "json" | "geojsonl" => Some("GEOJSON"),
        "fgb" => Some("FLATGEOBUF"),
        "parquet" | "geoparquet" => Some("GEOPARQUET"),
        "csv" => Some("CSV"),
        "tif" | "tiff" => Some("COG"),
        "pmtiles" => Some("PMTILES"),
        "mbtiles" => Some("MBTILES"),
        _ => None,
    }
}

fn has_zip_magic(path: &FsPath) -> bool {
    let mut head = [0u8; 4];
    File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok_and(|()| head == [0x50, 0x4B, 0x03, 0x04])
}

/// Safely extract a ZIP archive enforcing zip-bomb limits and path-traversal rejection (`IMP-05`).
pub fn safe_extract_zip(
    zip_path: &FsPath,
    dest_dir: &FsPath,
    max_uncompressed_bytes: u64,
    max_entries: usize,
    max_ratio: u64,
) -> ApiResult<Vec<PathBuf>> {
    let file = File::open(zip_path).map_err(|e| {
        ApiError::bad_request(format!("failed to open zip archive: {e}"))
    })?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| ApiError::bad_request(format!("invalid zip archive: {e}")))?;

    if archive.len() > max_entries {
        return Err(ApiError::bad_request(format!(
            "zip archive exceeds maximum entry limit ({} > {max_entries})",
            archive.len()
        )));
    }

    std::fs::create_dir_all(dest_dir).map_err(|e| {
        ApiError::new(gs_kernel::GsError::internal(format!(
            "failed to create zip extraction dir: {e}"
        )))
    })?;

    let mut total_extracted: u64 = 0;
    let mut extracted_files = Vec::new();

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| ApiError::bad_request(format!("corrupt zip entry #{i}: {e}")))?;
        let raw_name = entry.name().to_owned();

        // Reject symbolic links inside ZIP
        if entry
            .unix_mode()
            .is_some_and(|m| (m & 0o170_000) == 0o120_000)
        {
            return Err(ApiError::forbidden(format!(
                "zip entry '{raw_name}' is a symlink, which is forbidden"
            )));
        }

        // Strict path traversal check (blocks ../, absolute paths, drive prefixes, NUL)
        let rel = validate_safe_relative_path(&raw_name).map_err(|_| {
            ApiError::forbidden(format!(
                "zip entry '{raw_name}' contains forbidden path traversal"
            ))
        })?;
        let out_path = dest_dir.join(&rel);
        if !out_path.starts_with(dest_dir) {
            return Err(ApiError::forbidden(format!(
                "zip entry '{raw_name}' escapes extraction directory"
            )));
        }

        if entry.is_dir() {
            std::fs::create_dir_all(&out_path).map_err(|e| {
                ApiError::new(gs_kernel::GsError::internal(e.to_string()))
            })?;
            continue;
        }

        // Declared compression ratio check (zip-bomb defense)
        let declared_uncompressed = entry.size();
        let compressed = entry.compressed_size().max(1);
        if declared_uncompressed > max_uncompressed_bytes {
            return Err(ApiError::bad_request(format!(
                "zip entry '{raw_name}' exceeds uncompressed size limit ({declared_uncompressed} > {max_uncompressed_bytes})"
            )));
        }
        if declared_uncompressed > 1024 * 1024 && (declared_uncompressed / compressed) > max_ratio {
            return Err(ApiError::bad_request(format!(
                "zip bomb suspected in '{raw_name}': compression ratio exceeds {max_ratio}x"
            )));
        }

        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                ApiError::new(gs_kernel::GsError::internal(e.to_string()))
            })?;
        }

        // Bounded streaming copy (never trusts ZIP header declared size alone!)
        let mut out_f = File::create(&out_path).map_err(|e| {
            ApiError::new(gs_kernel::GsError::internal(e.to_string()))
        })?;
        let mut buf = [0u8; 16_384];
        let mut entry_bytes: u64 = 0;
        loop {
            let n = entry
                .read(&mut buf)
                .map_err(|e| ApiError::bad_request(format!("failed decompressing '{raw_name}': {e}")))?;
            if n == 0 {
                break;
            }
            entry_bytes = entry_bytes.saturating_add(n as u64);
            total_extracted = total_extracted.saturating_add(n as u64);
            if total_extracted > max_uncompressed_bytes {
                let _ = std::fs::remove_dir_all(dest_dir);
                return Err(ApiError::bad_request(format!(
                    "zip extraction aborted: total uncompressed size exceeds {max_uncompressed_bytes} bytes"
                )));
            }
            if entry_bytes > 1024 * 1024 && (entry_bytes / compressed) > max_ratio {
                let _ = std::fs::remove_dir_all(dest_dir);
                return Err(ApiError::bad_request(format!(
                    "zip bomb aborted while decompressing '{raw_name}': ratio exceeds {max_ratio}x"
                )));
            }
            out_f.write_all(&buf[..n]).map_err(|e| {
                ApiError::new(gs_kernel::GsError::internal(e.to_string()))
            })?;
        }
        extracted_files.push(out_path);
    }

    Ok(extracted_files)
}

fn collect_importable_files_in_dir(dir: &FsPath, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                collect_importable_files_in_dir(&p, out);
            } else if p.is_file() && sniff_geospatial_format(&p).is_some() {
                out.push(p);
            }
        }
    }
    out.sort();
}

async fn register_files_as_stores(
    state: &AdminState,
    caller: &AdminCaller,
    ws_id: WorkspaceId,
    files: &[PathBuf],
    auto_publish: bool,
    declared_srs: Option<&str>,
    override_store_name: Option<&str>,
) -> ApiResult<ImportReportDto> {
    let mut imported_stores = Vec::new();
    let mut published_layers = Vec::new();
    let mut warnings = Vec::new();
    let mut errors = Vec::new();

    if files.is_empty() {
        warnings.push("No recognized geospatial files found to import".to_owned());
    }

    for file_path in files {
        let Some(ui_kind) = sniff_geospatial_format(file_path) else {
            warnings.push(format!(
                "Skipped unrecognized file '{}'",
                file_path.display()
            ));
            continue;
        };

        let stem = file_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("dataset");
        let base_name = override_store_name
            .filter(|_| files.len() == 1)
            .unwrap_or(stem);
        let mut store_name = sanitize_identifier(base_name);

        let snap = state.catalog.snapshot();
        if snap
            .stores_by_id
            .values()
            .any(|s| s.workspace_id == ws_id && s.name == store_name)
        {
            store_name = format!("{store_name}_{}", &Uuid::now_v7().to_string()[..6]);
        }

        let now = Utc::now();
        let params = json!({
            "path": file_path.to_string_lossy().to_string()
        });
        let mut store = StoreInfo::new(
            ws_id,
            store_name.clone(),
            ui_kind.to_ascii_lowercase(),
            parse_store_kind(ui_kind),
            params.clone(),
        );
        store.description = Some(format!("Imported from {}", file_path.display()));
        store.updated_at = now;
        let store_id = store.id;

        let rev = state
            .catalog
            .repository()
            .upsert_store(&caller.ctx, &store)
            .await?;
        let mut next = (*snap).clone();
        next.revision = rev;
        next.stores_by_id.insert(store_id, Arc::new(store));
        state.catalog.swap_snapshot(next);
        state.catalog_meta.write().stores.insert(
            store_id,
            StoreMeta {
                ui_kind: ui_kind.to_owned(),
                category: store_category_for_kind(ui_kind).to_owned(),
                health_status: "healthy".to_owned(),
                created_at: now,
                encrypted_params: params,
            },
        );
        state.emit_catalog_event(
            rev,
            caller.actor(),
            CatalogEvent::StoreChanged {
                op: ChangeOp::Added,
                workspace_id: ws_id,
                store_id,
            },
        );
        imported_stores.push(store_name.clone());

        if auto_publish {
            let pub_req = PublishLayerRequest {
                workspace_id: ws_id.to_string(),
                store_id: store_id.to_string(),
                native_name: stem.to_owned(),
                name: Some(store_name.clone()),
                title: Some(stem.to_owned()),
                abstract_text: None,
                declared_srs: declared_srs.map(ToOwned::to_owned),
                projection_policy: None,
                default_style_id: None,
                enabled: Some(true),
                advertised: Some(true),
                queryable: Some(true),
                tile_cache_enabled: Some(true),
                sql_view: None,
            };
            match batch_publish_internal(state, caller, Some(store_id), vec![pub_req]).await {
                Ok(layers) => {
                    for ly in layers {
                        published_layers.push(ly.qualified_name);
                    }
                }
                Err(err) => {
                    errors.push(format!("failed to publish '{stem}': {}", err.inner()));
                }
            }
        }
    }

    Ok(ImportReportDto {
        task_id: None,
        imported_stores,
        published_layers,
        warnings,
        errors,
    })
}
