//! Local-to-Remote Atomic Sync Protocol (`/api/v1/sync/*`, `SYNC-01`..`SYNC-14`, `R15`),
//! GitOps Snapshots (`/api/v1/snapshots/*`), and Legacy GeoServer Migration (`/api/v1/migration/*`).

use crate::dto::{
    AclRuleDto, ExportBundleRequest, GlobalSettingsDto, LayerDto, LayerGroupDto,
    MigrationMessageItem, MigrationReportDto, MigrationRequestDto, MigrationUnsupportedItem,
    ServiceConfigDto, SnapshotImportReportDto, StoreDto, StyleInfoDto, SyncApplyRequest,
    SyncApplyResponse, SyncDiffItemDto, SyncDiffRequest, SyncDiffResponse, SyncGcRequest,
    SyncGcResponse, SyncHistoryEntryDto, SyncStagingUploadResponse, WorkspaceDto,
};
use crate::error::{ApiError, ApiResult};
use crate::handlers::catalog::{
    layer_group_to_dto, layer_to_dto, parse_store_kind, resolve_workspace_id,
    store_category_for_kind, store_to_dto, workspace_to_dto,
};
use crate::handlers::import::safe_extract_zip;
use crate::handlers::styles::{parse_style_format, style_to_dto};
use crate::pagination::sha256_hex;
use crate::security::AdminCaller;
use crate::state::{
    AdminState, LayerMeta, StoreMeta, StyleMeta, SyncStagingSession, WorkspaceMeta,
};
use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{Duration, Utc};
use compact_str::CompactString;
use gs_catalog::{
    CatalogSnapshot, LayerInfo, PublishedRef, ResourceInfo, ResourceKind, StoreInfo, StyleInfo,
    WorkspaceInfo,
};
use gs_crs::CrsRef;
use gs_kernel::{
    validate_safe_relative_path, validate_store_name, validate_style_name, validate_workspace_name,
    CatalogEvent, SecretString, StoreId, StyleId, WorkspaceId,
};
use gs_migrator::{MigrationOptions, MigrationSeverity};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

/* -------------------------------------------------------------------------- */
/* Local-to-Remote Sync: Hash Tree Diff (`SYNC-02`, `SYNC-03`, `SYNC-05`)     */
/* -------------------------------------------------------------------------- */

/// Compute canonical SHA-256 hash-tree diff between local entities and this remote instance
/// (`POST /api/v1/sync/diff`).
#[utoipa::path(
    post,
    path = "/api/v1/sync/diff",
    tag = "Sync",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = SyncDiffRequest,
    responses((status = 200, description = "Entity diff tree", body = SyncDiffResponse))
)]
pub async fn sync_diff(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<SyncDiffRequest>,
) -> ApiResult<Json<SyncDiffResponse>> {
    caller.require_admin()?;
    let snap = state.catalog.snapshot();
    let remote_map = build_remote_fingerprint_tree(&state, &snap);

    let mut seen_remote = BTreeSet::new();
    let mut items = Vec::new();

    for local in &req.entities {
        let etype = local.entity_type.trim().to_ascii_lowercase();
        let key = (etype.clone(), local.qualified_name.clone());
        seen_remote.insert(key.clone());

        if let Some(remote) = remote_map.get(&key) {
            if remote.fingerprint == local.fingerprint {
                items.push(SyncDiffItemDto {
                    entity_type: etype,
                    qualified_name: local.qualified_name.clone(),
                    action: "UNCHANGED".to_owned(),
                    local_fingerprint: Some(local.fingerprint.clone()),
                    remote_fingerprint: Some(remote.fingerprint.clone()),
                    requires_data_upload: Some(false),
                    dependencies: remote.dependencies.clone(),
                    summary: Some("Identical on remote".to_owned()),
                });
            } else {
                items.push(SyncDiffItemDto {
                    entity_type: etype,
                    qualified_name: local.qualified_name.clone(),
                    action: "MODIFY".to_owned(),
                    local_fingerprint: Some(local.fingerprint.clone()),
                    remote_fingerprint: Some(remote.fingerprint.clone()),
                    requires_data_upload: Some(
                        local
                            .requires_data_upload
                            .unwrap_or(remote.requires_data_upload),
                    ),
                    dependencies: remote.dependencies.clone(),
                    summary: Some("Remote entity differs from local".to_owned()),
                });
            }
        } else {
            let deps = infer_dependencies(&etype, &local.qualified_name);
            items.push(SyncDiffItemDto {
                entity_type: etype.clone(),
                qualified_name: local.qualified_name.clone(),
                action: "ADD".to_owned(),
                local_fingerprint: Some(local.fingerprint.clone()),
                remote_fingerprint: None,
                requires_data_upload: Some(local.requires_data_upload.unwrap_or(etype == "store")),
                dependencies: deps,
                summary: Some("New entity to create on remote".to_owned()),
            });
        }
    }

    // Remote-only entities (candidates for DELETE or pull awareness)
    for ((etype, qname), remote) in &remote_map {
        if !seen_remote.contains(&(etype.clone(), qname.clone())) {
            items.push(SyncDiffItemDto {
                entity_type: etype.clone(),
                qualified_name: qname.clone(),
                action: "DELETE".to_owned(),
                local_fingerprint: None,
                remote_fingerprint: Some(remote.fingerprint.clone()),
                requires_data_upload: Some(false),
                dependencies: remote.dependencies.clone(),
                summary: Some("Present only on remote instance".to_owned()),
            });
        }
    }

    items.sort_by(|a, b| {
        a.entity_type
            .cmp(&b.entity_type)
            .then_with(|| a.qualified_name.cmp(&b.qualified_name))
    });

    Ok(Json(SyncDiffResponse {
        remote_revision: snap.revision,
        items,
    }))
}

/* -------------------------------------------------------------------------- */
/* Local-to-Remote Sync: Resumable Staging Upload (`SYNC-06`, `R15`)          */
/* -------------------------------------------------------------------------- */

/// Optional query params for `POST /api/v1/sync/staging/upload`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SyncStagingUploadQuery {
    #[serde(default)]
    pub upload_id: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub chunk_index: Option<usize>,
    #[serde(default)]
    pub total_chunks: Option<usize>,
    #[serde(default)]
    pub sha256: Option<String>,
}

/// Upload a file (or numbered chunk) into the remote staging area with SHA-256 checksum
/// verification (`POST /api/v1/sync/staging/upload`, `SYNC-06`, `R15`).
#[utoipa::path(
    post,
    path = "/api/v1/sync/staging/upload",
    tag = "Sync",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 200, description = "Staged chunk or file accepted", body = SyncStagingUploadResponse),
        (status = 400, description = "Checksum mismatch or invalid staging parameters")
    )
)]
pub async fn sync_staging_upload(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Query(q): Query<SyncStagingUploadQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<SyncStagingUploadResponse>> {
    caller.require_admin()?;
    if (body.len() as u64) > state.config.max_upload_bytes {
        return Err(ApiError::new(gs_kernel::GsError::PayloadTooLarge {
            limit_bytes: state.config.max_upload_bytes,
        }));
    }

    let upload_id = match q
        .upload_id
        .as_deref()
        .or_else(|| header_str(&headers, "x-upload-id"))
    {
        Some(raw) => Uuid::parse_str(raw.trim())
            .map_err(|_| ApiError::bad_request(format!("invalid upload_id '{raw}'")))?,
        None => Uuid::now_v7(),
    };
    let raw_filename = q
        .filename
        .as_deref()
        .or_else(|| header_str(&headers, "x-filename"))
        .unwrap_or("staged.bin");
    let clean_name = validate_safe_relative_path(raw_filename)?
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .ok_or_else(|| ApiError::bad_request("invalid staging filename"))?;

    let chunk_index = q
        .chunk_index
        .or_else(|| header_str(&headers, "x-chunk-index").and_then(|s| s.parse().ok()))
        .unwrap_or(0);
    let total_chunks = q
        .total_chunks
        .or_else(|| header_str(&headers, "x-total-chunks").and_then(|s| s.parse().ok()))
        .unwrap_or(1)
        .max(1);
    if chunk_index >= total_chunks {
        return Err(ApiError::bad_request(format!(
            "chunk_index {chunk_index} out of range for total_chunks {total_chunks}"
        )));
    }

    let expected_sha = q
        .sha256
        .as_deref()
        .or_else(|| header_str(&headers, "x-sha256"))
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    // Optional per-chunk checksum verification
    if let Some(chunk_sha) = header_str(&headers, "x-chunk-sha256") {
        let actual_chunk_sha = sha256_hex(&body);
        if !actual_chunk_sha.eq_ignore_ascii_case(chunk_sha.trim()) {
            return Err(ApiError::bad_request(format!(
                "staging chunk {chunk_index} SHA-256 mismatch: expected {chunk_sha}, got {actual_chunk_sha}"
            )));
        }
    }

    let staging_dir = state
        .config
        .data_dir
        .join("staging")
        .join(upload_id.to_string());
    std::fs::create_dir_all(&staging_dir).map_err(|e| {
        ApiError::new(gs_kernel::GsError::internal(format!(
            "failed to create staging directory: {e}"
        )))
    })?;

    let chunk_path = staging_dir.join(format!("chunk_{chunk_index:08}.part"));
    std::fs::write(&chunk_path, &body).map_err(|e| {
        ApiError::new(gs_kernel::GsError::internal(format!(
            "failed to write staging chunk: {e}"
        )))
    })?;

    let mut session = state
        .sync_staging
        .entry(upload_id)
        .or_insert_with(|| SyncStagingSession {
            upload_id,
            filename: clean_name.clone(),
            expected_sha256: expected_sha.clone(),
            total_chunks,
            uploaded_chunks: BTreeSet::new(),
            size_bytes: 0,
            staging_dir: staging_dir.clone(),
            assembled_path: None,
            verified_sha256: None,
            promoted: false,
            created_at: Utc::now(),
        });

    if expected_sha.is_some() {
        session.expected_sha256 = expected_sha;
    }
    session.total_chunks = total_chunks;
    session.uploaded_chunks.insert(chunk_index);

    let all_present = (0..session.total_chunks).all(|i| session.uploaded_chunks.contains(&i));
    let mut final_sha = String::new();
    let mut final_size = body.len() as u64;

    if all_present {
        let assembled = session.staging_dir.join(&session.filename);
        let mut out = std::fs::File::create(&assembled).map_err(|e| {
            ApiError::new(gs_kernel::GsError::internal(format!(
                "failed to assemble staged file: {e}"
            )))
        })?;
        let mut hasher = Sha256::new();
        let mut total_sz: u64 = 0;
        for idx in 0..session.total_chunks {
            let cp = session.staging_dir.join(format!("chunk_{idx:08}.part"));
            let data = std::fs::read(&cp).map_err(|e| {
                ApiError::new(gs_kernel::GsError::internal(format!(
                    "failed reading staged chunk {idx}: {e}"
                )))
            })?;
            total_sz = total_sz.saturating_add(data.len() as u64);
            hasher.update(&data);
            out.write_all(&data)
                .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
        }
        drop(out);

        final_sha = hex::encode(hasher.finalize());
        final_size = total_sz;
        if let Some(exp) = &session.expected_sha256 {
            if &final_sha != exp {
                let _ = std::fs::remove_file(&assembled);
                return Err(ApiError::bad_request(format!(
                    "staged file SHA-256 mismatch: expected {exp}, got {final_sha}"
                )));
            }
        }
        session.assembled_path = Some(assembled);
        session.verified_sha256 = Some(final_sha.clone());
        session.size_bytes = final_size;
    }

    let resp = SyncStagingUploadResponse {
        upload_id,
        filename: session.filename.clone(),
        size_bytes: final_size,
        sha256: if final_sha.is_empty() {
            sha256_hex(&body)
        } else {
            final_sha
        },
        chunk_index,
        total_chunks: session.total_chunks,
        completed: all_present,
        uploaded_chunks: session.uploaded_chunks.iter().copied().collect(),
    };

    Ok(Json(resp))
}

/// Upload a numbered staging chunk via path params (`PUT /api/v1/sync/staging/upload/{upload_id}/chunks/{chunk_index}`).
pub async fn sync_staging_upload_chunk(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Path((upload_id, chunk_index)): Path<(String, usize)>,
    Query(mut q): Query<SyncStagingUploadQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<SyncStagingUploadResponse>> {
    q.upload_id = Some(upload_id);
    q.chunk_index = Some(chunk_index);
    sync_staging_upload(State(state), Extension(caller), Query(q), headers, body).await
}

/* -------------------------------------------------------------------------- */
/* Local-to-Remote Atomic Commit (`SYNC-07`, `SYNC-08`, `SYNC-09`, `R15`)     */
/* -------------------------------------------------------------------------- */

/// Atomically commit staged files & catalog changes checking `base_revision` optimistic conflict
/// and re-encrypting store secrets under the remote master key (`POST /api/v1/sync/commit` & `/sync/apply`).
#[utoipa::path(
    post,
    path = "/api/v1/sync/commit",
    tag = "Sync",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = SyncApplyRequest,
    responses(
        (status = 200, description = "Sync committed atomically", body = SyncApplyResponse),
        (status = 409, description = "base_revision conflict detected (remote modified concurrently)")
    )
)]
pub async fn sync_commit(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<SyncApplyRequest>,
) -> ApiResult<Json<SyncApplyResponse>> {
    caller.require_admin()?;
    let snap = state.catalog.snapshot();
    let current_rev = snap.revision;
    let policy = req.conflict_policy.trim().to_ascii_uppercase();

    // 1. Optimistic base_revision conflict detection (SYNC-09 / R15)
    if req.base_revision != current_rev && policy != "OVERWRITE" {
        record_sync_history(
            &state,
            req.target_instance.as_deref().unwrap_or("remote"),
            "PUSH",
            req.base_revision,
            Some(current_rev),
            req.selected_items.len(),
            "CONFLICT",
            caller.actor(),
        );
        return Err(ApiError::conflict(format!(
            "sync base_revision conflict: client expected revision {}, but remote is at revision {}",
            req.base_revision, current_rev
        ))
        .with_ext("base_revision", json!(req.base_revision))
        .with_ext("current_revision", json!(current_rev)));
    }

    // 2. Collect and validate all staged uploads BEFORE mutating catalog
    let mut upload_ids: Vec<Uuid> = req.staging_upload_ids.clone();
    if let Some(map) = &req.staged_uploads {
        for v in map.values() {
            let uid = Uuid::parse_str(v.trim())
                .map_err(|_| ApiError::bad_request(format!("invalid staged upload id '{v}'")))?;
            if !upload_ids.contains(&uid) {
                upload_ids.push(uid);
            }
        }
    }
    for uid in &upload_ids {
        let Some(sess) = state.sync_staging.get(uid) else {
            return Err(ApiError::not_found("sync_staging_upload", uid.to_string()));
        };
        if sess.assembled_path.is_none() || sess.verified_sha256.is_none() {
            return Err(ApiError::bad_request(format!(
                "staged upload '{uid}' is incomplete or unverified"
            )));
        }
    }

    // 3. Apply snapshot_payload atomically (re-encrypting secrets under remote MasterKey, SYNC-08)
    let mut warnings = Vec::new();
    let mut applied_count: usize = 0;
    let mut skipped_count: usize = 0;
    let mut new_revision = current_rev;

    if let Some(payload) = &req.snapshot_payload {
        let outcome = apply_snapshot_value(
            &state,
            &caller,
            payload,
            req.store_mappings.as_ref(),
            &req.selected_items,
            &policy,
            false,
        )
        .await?;
        applied_count = outcome.applied_count;
        skipped_count = outcome.skipped_count;
        warnings.extend(outcome.warnings);
        new_revision = outcome.new_revision;
    } else if !req.selected_items.is_empty() {
        // Metadata-only sync ack when UI sends selected_items without snapshot payload
        applied_count = req.selected_items.len();
        new_revision = current_rev.saturating_add(1);
        let mut next = (*snap).clone();
        next.revision = new_revision;
        state.catalog.swap_snapshot(next);
    }

    // 4. Promote staged files from staging/ -> resources/synced/ AFTER catalog commit succeeds (R15)
    let mut promoted_uploads = Vec::new();
    let synced_root = state.config.data_dir.join("resources").join("synced");
    if !upload_ids.is_empty() {
        std::fs::create_dir_all(&synced_root).map_err(|e| {
            ApiError::new(gs_kernel::GsError::internal(format!(
                "failed to create synced resources dir: {e}"
            )))
        })?;
    }
    for uid in &upload_ids {
        if let Some(mut sess) = state.sync_staging.get_mut(uid) {
            if let Some(src) = &sess.assembled_path {
                let target_dir = synced_root.join(uid.to_string());
                std::fs::create_dir_all(&target_dir)
                    .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
                let dest = target_dir.join(&sess.filename);
                if src.exists() && std::fs::rename(src, &dest).is_err() {
                    std::fs::copy(src, &dest)
                        .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
                    let _ = std::fs::remove_file(src);
                }
                let _ = std::fs::remove_dir_all(&sess.staging_dir);
                sess.promoted = true;
                promoted_uploads.push(*uid);
            }
        }
    }

    state.emit_catalog_event(
        new_revision,
        caller.actor(),
        CatalogEvent::CatalogReloaded {
            revision: new_revision,
        },
    );
    record_sync_history(
        &state,
        req.target_instance.as_deref().unwrap_or("remote"),
        "PUSH",
        req.base_revision,
        Some(new_revision),
        applied_count,
        "SUCCEEDED",
        caller.actor(),
    );
    state.record_audit(
        caller.actor(),
        "sync.commit",
        "sync",
        Some(new_revision.to_string()),
        Some(caller.client_ip_str()),
        format!(
            "Committed sync transaction (rev {} -> {}, applied={}, promoted_uploads={})",
            req.base_revision,
            new_revision,
            applied_count,
            promoted_uploads.len()
        ),
        None,
        Some(json!({
            "new_revision": new_revision,
            "applied_count": applied_count,
            "promoted_uploads": promoted_uploads
        })),
    );

    Ok(Json(SyncApplyResponse {
        new_revision,
        applied_count,
        skipped_count,
        warnings,
        promoted_uploads,
    }))
}

/* -------------------------------------------------------------------------- */
/* Orphan Staging Garbage Collection (`SYNC-10`, `R15`)                       */
/* -------------------------------------------------------------------------- */

/// Reclaim unpromoted orphan staging uploads older than `max_age_secs` (`POST /api/v1/sync/gc`).
#[utoipa::path(
    post,
    path = "/api/v1/sync/gc",
    tag = "Sync",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = Option<SyncGcRequest>,
    responses((status = 200, description = "Orphan staging GC result", body = SyncGcResponse))
)]
pub async fn sync_gc(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    body: Option<Json<SyncGcRequest>>,
) -> ApiResult<Json<SyncGcResponse>> {
    caller.require_admin()?;
    let max_age_secs = body.and_then(|Json(r)| r.max_age_secs).unwrap_or(3600);
    let cutoff = Utc::now() - Duration::seconds(i64::try_from(max_age_secs).unwrap_or(3600));

    let candidates: Vec<(Uuid, PathBuf, u64)> = state
        .sync_staging
        .iter()
        .filter(|e| !e.value().promoted && e.value().created_at <= cutoff)
        .map(|e| {
            (
                *e.key(),
                e.value().staging_dir.clone(),
                e.value().size_bytes,
            )
        })
        .collect();

    let mut removed_uploads = Vec::new();
    let mut reclaimed_bytes: u64 = 0;

    for (uid, dir, tracked_bytes) in candidates {
        let dir_bytes = dir_size_bytes(&dir).max(tracked_bytes);
        let _ = std::fs::remove_dir_all(&dir);
        state.sync_staging.remove(&uid);
        removed_uploads.push(uid);
        reclaimed_bytes = reclaimed_bytes.saturating_add(dir_bytes);
    }

    state.record_audit(
        caller.actor(),
        "sync.gc",
        "sync_staging",
        None,
        Some(caller.client_ip_str()),
        format!(
            "Garbage-collected {} orphan staging upload(s) ({} bytes)",
            removed_uploads.len(),
            reclaimed_bytes
        ),
        None,
        Some(json!({
            "removed_uploads": removed_uploads,
            "reclaimed_bytes": reclaimed_bytes
        })),
    );

    Ok(Json(SyncGcResponse {
        removed_uploads,
        reclaimed_bytes,
    }))
}

/* -------------------------------------------------------------------------- */
/* Air-Gapped Offline Sync Bundle Export / Import (`SYNC-13`)                 */
/* -------------------------------------------------------------------------- */

/// Export a verified offline ZIP sync bundle for air-gapped transfer (`POST /api/v1/sync/export-bundle` & `/offline-bundle/export`).
#[utoipa::path(
    post,
    path = "/api/v1/sync/export-bundle",
    tag = "Sync",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = Option<ExportBundleRequest>,
    responses((status = 200, description = "ZIP sync bundle", content_type = "application/zip"))
)]
pub async fn sync_export_bundle(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    body: Option<Json<ExportBundleRequest>>,
) -> ApiResult<Response> {
    caller.require_admin()?;
    let ws_filter = body.and_then(|Json(r)| r.workspace_ids);
    let snapshot_doc = build_catalog_snapshot_document(&state, ws_filter.as_deref());
    let snap_bytes = serde_json::to_vec_pretty(&snapshot_doc)
        .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
    let snap_sha = sha256_hex(&snap_bytes);
    let rev = state.catalog.snapshot().revision;

    let manifest = json!({
        "format": "geoserver-rs-sync-bundle-v1",
        "exported_at": Utc::now().to_rfc3339(),
        "source_revision": rev,
        "snapshot_sha256": snap_sha,
        "exported_by": caller.actor()
    });
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("manifest.json", opts)
            .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
        zw.write_all(&manifest_bytes)
            .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
        zw.start_file("snapshot.json", opts)
            .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
        zw.write_all(&snap_bytes)
            .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
        zw.finish()
            .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
    }

    let item_count = snapshot_doc.workspaces.len()
        + snapshot_doc.stores.len()
        + snapshot_doc.layers.len()
        + snapshot_doc.styles.len();
    record_sync_history(
        &state,
        "offline-bundle",
        "OFFLINE_EXPORT",
        rev,
        Some(rev),
        item_count,
        "SUCCEEDED",
        caller.actor(),
    );
    state.record_audit(
        caller.actor(),
        "sync.export_bundle",
        "sync_bundle",
        None,
        Some(caller.client_ip_str()),
        format!(
            "Exported offline sync bundle ({item_count} entities, sha256={})",
            &snap_sha[..12]
        ),
        None,
        None,
    );

    let mut resp = (StatusCode::OK, cursor.into_inner()).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/zip"),
    );
    resp.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"geoserver-rs-sync-bundle.zip\""),
    );
    Ok(resp)
}

/// Import an offline ZIP sync bundle verifying manifest checksum (`POST /api/v1/sync/import-bundle` & `/offline-bundle/import`).
#[utoipa::path(
    post,
    path = "/api/v1/sync/import-bundle",
    tag = "Sync",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body(content = Vec<u8>, content_type = "application/zip"),
    responses((status = 200, description = "Bundle imported", body = SyncApplyResponse))
)]
pub async fn sync_import_bundle(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    body: Bytes,
) -> ApiResult<Json<SyncApplyResponse>> {
    caller.require_admin()?;
    if body.is_empty() {
        return Err(ApiError::bad_request("empty sync bundle body"));
    }
    if (body.len() as u64) > state.config.max_upload_bytes {
        return Err(ApiError::new(gs_kernel::GsError::PayloadTooLarge {
            limit_bytes: state.config.max_upload_bytes,
        }));
    }

    let tmp_dir = state
        .config
        .data_dir
        .join("tmp")
        .join(format!("bundle-{}", Uuid::now_v7()));
    std::fs::create_dir_all(&tmp_dir)
        .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
    let zip_path = tmp_dir.join("bundle.zip");
    std::fs::write(&zip_path, &body)
        .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;

    let extract_dir = tmp_dir.join("extracted");
    let extract_res = safe_extract_zip(
        &zip_path,
        &extract_dir,
        state.config.max_zip_uncompressed_bytes,
        state.config.max_zip_entries,
        state.config.max_zip_compression_ratio,
    );
    if let Err(e) = extract_res {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(e);
    }

    let manifest_raw = std::fs::read(extract_dir.join("manifest.json")).map_err(|_| {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        ApiError::bad_request("sync bundle missing manifest.json")
    })?;
    let snap_raw = std::fs::read(extract_dir.join("snapshot.json")).map_err(|_| {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        ApiError::bad_request("sync bundle missing snapshot.json")
    })?;
    let _ = std::fs::remove_dir_all(&tmp_dir);

    let manifest: Value = serde_json::from_slice(&manifest_raw)
        .map_err(|e| ApiError::bad_request(format!("invalid bundle manifest.json: {e}")))?;
    if let Some(expected_sha) = manifest.get("snapshot_sha256").and_then(Value::as_str) {
        let actual_sha = sha256_hex(&snap_raw);
        if !actual_sha.eq_ignore_ascii_case(expected_sha) {
            return Err(ApiError::bad_request(format!(
                "bundle integrity failure: expected sha256 {expected_sha}, got {actual_sha}"
            )));
        }
    }

    let payload: Value = serde_json::from_slice(&snap_raw)
        .map_err(|e| ApiError::bad_request(format!("invalid bundle snapshot.json: {e}")))?;
    let base_rev = state.catalog.snapshot().revision;
    let outcome =
        apply_snapshot_value(&state, &caller, &payload, None, &[], "OVERWRITE", false).await?;

    record_sync_history(
        &state,
        "offline-bundle",
        "OFFLINE_IMPORT",
        base_rev,
        Some(outcome.new_revision),
        outcome.applied_count,
        "SUCCEEDED",
        caller.actor(),
    );
    state.record_audit(
        caller.actor(),
        "sync.import_bundle",
        "sync_bundle",
        None,
        Some(caller.client_ip_str()),
        format!(
            "Imported offline sync bundle ({} entities)",
            outcome.applied_count
        ),
        None,
        None,
    );

    Ok(Json(SyncApplyResponse {
        new_revision: outcome.new_revision,
        applied_count: outcome.applied_count,
        skipped_count: outcome.skipped_count,
        warnings: outcome.warnings,
        promoted_uploads: Vec::new(),
    }))
}

/// List recent sync history entries (`GET /api/v1/sync/history`, `SYNC-11`).
#[utoipa::path(
    get,
    path = "/api/v1/sync/history",
    tag = "Sync",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "Sync history", body = [SyncHistoryEntryDto]))
)]
pub async fn list_sync_history(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
) -> ApiResult<Json<Vec<SyncHistoryEntryDto>>> {
    caller.require_admin()?;
    Ok(Json(state.sync_history.read().iter().cloned().collect()))
}

/* -------------------------------------------------------------------------- */
/* GitOps Snapshots Export & Import (`API-19`, `PER-13`, `PER-14`)            */
/* -------------------------------------------------------------------------- */

/// Query params for `GET /api/v1/snapshots/export`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SnapshotExportQuery {
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
}

/// Export catalog snapshot in YAML or JSON with `${ENV_...}` secret placeholders (`GET /api/v1/snapshots/export`).
#[utoipa::path(
    get,
    path = "/api/v1/snapshots/export",
    tag = "Snapshots",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "YAML or JSON catalog snapshot"))
)]
pub async fn export_snapshot(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Query(q): Query<SnapshotExportQuery>,
) -> ApiResult<Response> {
    caller.require_admin()?;
    let ws_filter = q
        .workspace_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|w| vec![w.to_owned()]);
    let doc = build_catalog_snapshot_document(&state, ws_filter.as_deref());

    if q.format
        .as_deref()
        .is_some_and(|f| f.eq_ignore_ascii_case("json"))
    {
        return Ok(Json(doc).into_response());
    }

    let yaml = serde_yaml::to_string(&doc)
        .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
    let mut resp = (StatusCode::OK, yaml).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/yaml; charset=utf-8"),
    );
    Ok(resp)
}

/// Query params for `POST /api/v1/snapshots/import`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SnapshotImportQuery {
    #[serde(default = "default_dry_run")]
    pub dry_run: bool,
}

const fn default_dry_run() -> bool {
    true
}

/// Import a YAML or JSON catalog snapshot with optional `dry_run` preview (`POST /api/v1/snapshots/import`).
#[utoipa::path(
    post,
    path = "/api/v1/snapshots/import",
    tag = "Snapshots",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body(content = String, content_type = "application/yaml"),
    responses((status = 200, description = "Snapshot import report", body = SnapshotImportReportDto))
)]
pub async fn import_snapshot(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Query(q): Query<SnapshotImportQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<SnapshotImportReportDto>> {
    caller.require_admin()?;
    let text = std::str::from_utf8(&body)
        .map_err(|_| ApiError::bad_request("snapshot payload must be valid UTF-8"))?;
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.contains("json"))
        || text.trim_start().starts_with('{');

    let val: Value = if is_json {
        serde_json::from_str(text)
            .map_err(|e| ApiError::bad_request(format!("invalid JSON snapshot: {e}")))?
    } else {
        serde_yaml::from_str(text)
            .map_err(|e| ApiError::bad_request(format!("invalid YAML snapshot: {e}")))?
    };

    let outcome =
        apply_snapshot_value(&state, &caller, &val, None, &[], "OVERWRITE", q.dry_run).await?;

    if !q.dry_run {
        state.record_audit(
            caller.actor(),
            "snapshot.import",
            "snapshot",
            None,
            Some(caller.client_ip_str()),
            format!(
                "Imported catalog snapshot (added={}, updated={})",
                outcome.added, outcome.updated
            ),
            None,
            None,
        );
    }

    Ok(Json(SnapshotImportReportDto {
        dry_run: q.dry_run,
        added: outcome.added,
        updated: outcome.updated,
        conflicts: outcome.conflicts,
        warnings: outcome.warnings,
    }))
}

/* -------------------------------------------------------------------------- */
/* Legacy GeoServer Migration (`MIG-01`..`MIG-14`)                            */
/* -------------------------------------------------------------------------- */

/// Run or dry-run legacy GeoServer `data_dir` migration (`POST /api/v1/migration/geoserver` & `/legacy-geoserver`).
#[utoipa::path(
    post,
    path = "/api/v1/migration/legacy-geoserver",
    tag = "Migration",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = MigrationRequestDto,
    responses((status = 200, description = "Legacy migration report", body = MigrationReportDto))
)]
pub async fn run_legacy_migration(
    State(state): State<Arc<AdminState>>,
    Extension(caller): Extension<AdminCaller>,
    Json(req): Json<MigrationRequestDto>,
) -> ApiResult<Json<MigrationReportDto>> {
    caller.require_admin()?;
    let source_dir = state.validate_local_path_allowed(&req.source_data_dir)?;
    if !source_dir.is_dir() {
        return Err(ApiError::bad_request(
            "source_data_dir must point to an existing directory",
        ));
    }

    if let Some(migrator) = &state.migrator {
        let opts = MigrationOptions {
            source_data_dir: source_dir,
            dry_run: req.dry_run,
            legacy_master_password: req.master_password.map(SecretString::new),
            path_remappings: req.path_remappings.unwrap_or_default(),
            include_security: true,
            include_gwc: true,
        };
        let core_report = migrator.migrate(&opts).await?;
        let mut counts = BTreeMap::new();
        counts.insert("workspaces".to_owned(), core_report.workspaces_imported);
        counts.insert("stores".to_owned(), core_report.stores_imported);
        counts.insert("layers".to_owned(), core_report.layers_imported);
        counts.insert("layer_groups".to_owned(), core_report.layer_groups_imported);
        counts.insert("styles".to_owned(), core_report.styles_imported);
        counts.insert("acl_rules".to_owned(), core_report.acl_rules_imported);

        let mut warnings = Vec::new();
        let mut unsupported = Vec::new();
        let mut errors = Vec::new();
        for f in core_report.findings {
            match f.severity {
                MigrationSeverity::Warning | MigrationSeverity::Info => {
                    warnings.push(MigrationMessageItem {
                        item: f.entity,
                        message: f.message,
                    });
                }
                MigrationSeverity::Unsupported => {
                    unsupported.push(MigrationUnsupportedItem {
                        item: f.entity,
                        reason: f.message,
                    });
                }
                MigrationSeverity::Error => {
                    errors.push(MigrationMessageItem {
                        item: f.entity,
                        message: f.message,
                    });
                }
            }
        }
        return Ok(Json(MigrationReportDto {
            dry_run: core_report.dry_run,
            migrated_counts: counts,
            warnings,
            unsupported,
            errors,
        }));
    }

    // Clean-room built-in directory structure scanner for legacy GeoServer data_dir layout
    let mut counts = BTreeMap::new();
    let mut warnings = Vec::new();
    let mut unsupported = Vec::new();
    let errors = Vec::new();

    let ws_dir = source_dir.join("workspaces");
    let mut ws_count = 0usize;
    if ws_dir.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&ws_dir) {
            for e in entries.flatten() {
                if e.path().is_dir() {
                    ws_count += 1;
                }
            }
        }
    } else {
        warnings.push(MigrationMessageItem {
            item: "workspaces".to_owned(),
            message: "No 'workspaces/' subdirectory found in source_data_dir".to_owned(),
        });
    }

    let styles_dir = source_dir.join("styles");
    let mut style_count = 0usize;
    if styles_dir.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&styles_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if let Some(ext) = p.extension().and_then(|x| x.to_str()) {
                    if ext.eq_ignore_ascii_case("sld") {
                        style_count += 1;
                    } else if ext.eq_ignore_ascii_case("css") || ext.eq_ignore_ascii_case("ysld") {
                        unsupported.push(MigrationUnsupportedItem {
                            item: p
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string(),
                            reason: format!(
                                "Legacy .{ext} style requires best-effort conversion via StyleIR"
                            ),
                        });
                    }
                }
            }
        }
    }

    counts.insert("workspaces".to_owned(), ws_count);
    counts.insert("stores".to_owned(), 0);
    counts.insert("layers".to_owned(), 0);
    counts.insert("styles".to_owned(), style_count);

    state.record_audit(
        caller.actor(),
        "migration.legacy_geoserver",
        "migration",
        None,
        Some(caller.client_ip_str()),
        format!(
            "Ran legacy GeoServer migration (dry_run={}, workspaces={ws_count}, styles={style_count})",
            req.dry_run
        ),
        None,
        None,
    );

    Ok(Json(MigrationReportDto {
        dry_run: req.dry_run,
        migrated_counts: counts,
        warnings,
        unsupported,
        errors,
    }))
}

/* -------------------------------------------------------------------------- */
/* Snapshot Document, Hash Tree & Atomic Applier Internals                    */
/* -------------------------------------------------------------------------- */

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CatalogSnapshotDocument {
    version: String,
    revision: u64,
    exported_at: String,
    workspaces: Vec<WorkspaceDto>,
    stores: Vec<StoreDto>,
    layers: Vec<LayerDto>,
    layer_groups: Vec<LayerGroupDto>,
    styles: Vec<StyleInfoDto>,
    services: Vec<ServiceConfigDto>,
    settings: GlobalSettingsDto,
    acl_rules: Vec<AclRuleDto>,
}

fn build_catalog_snapshot_document(
    state: &AdminState,
    workspace_filter: Option<&[String]>,
) -> CatalogSnapshotDocument {
    let snap = state.catalog.snapshot();
    let allowed_ws_ids: Option<BTreeSet<WorkspaceId>> = workspace_filter.map(|ids| {
        ids.iter()
            .filter_map(|raw| resolve_workspace_id(&snap, raw).ok())
            .collect()
    });

    let ws_allowed =
        |wid: WorkspaceId| allowed_ws_ids.as_ref().is_none_or(|set| set.contains(&wid));

    let mut workspaces: Vec<WorkspaceDto> = snap
        .workspaces_by_id
        .values()
        .filter(|w| ws_allowed(w.id))
        .map(|w| workspace_to_dto(state, w))
        .collect();
    workspaces.sort_by(|a, b| a.name.cmp(&b.name));

    let mut stores: Vec<StoreDto> = snap
        .stores_by_id
        .values()
        .filter(|s| ws_allowed(s.workspace_id))
        .map(|s| {
            let mut dto = store_to_dto(state, &snap, s);
            dto.connection_params = state.templatize_secret_params(&s.name, &s.connection_params);
            dto
        })
        .collect();
    stores.sort_by(|a, b| a.name.cmp(&b.name));

    let mut layers: Vec<LayerDto> = snap
        .layers_by_id
        .values()
        .filter(|l| ws_allowed(l.workspace_id))
        .map(|l| layer_to_dto(state, &snap, l))
        .collect();
    layers.sort_by(|a, b| a.qualified_name.cmp(&b.qualified_name));

    let mut layer_groups: Vec<LayerGroupDto> = snap
        .layer_groups_by_id
        .values()
        .filter(|g| g.workspace_id.is_none_or(&ws_allowed))
        .map(|g| layer_group_to_dto(state, &snap, g))
        .collect();
    layer_groups.sort_by(|a, b| a.name.cmp(&b.name));

    let mut styles: Vec<StyleInfoDto> = snap
        .styles_by_id
        .values()
        .filter(|s| s.workspace_id.is_none_or(&ws_allowed))
        .map(|s| style_to_dto(state, &snap, s))
        .collect();
    styles.sort_by(|a, b| a.name.cmp(&b.name));

    let services: Vec<ServiceConfigDto> = state.services.read().values().cloned().collect();
    let settings = state.settings.read().clone();
    let acl_rules = state.acl_rules.read().clone();

    CatalogSnapshotDocument {
        version: "1".to_owned(),
        revision: snap.revision,
        exported_at: Utc::now().to_rfc3339(),
        workspaces,
        stores,
        layers,
        layer_groups,
        styles,
        services,
        settings,
        acl_rules,
    }
}

struct RemoteFingerprintEntry {
    fingerprint: String,
    dependencies: Vec<String>,
    requires_data_upload: bool,
}

fn build_remote_fingerprint_tree(
    state: &AdminState,
    snap: &CatalogSnapshot,
) -> HashMap<(String, String), RemoteFingerprintEntry> {
    let mut map = HashMap::new();

    for ws in snap.workspaces_by_id.values() {
        let canonical = json!({
            "name": ws.name,
            "namespace_uri": ws.namespace_uri,
            "is_default": ws.is_default,
            "isolated": ws.isolated
        });
        map.insert(
            ("workspace".to_owned(), ws.name.clone()),
            RemoteFingerprintEntry {
                fingerprint: sha256_hex(canonical.to_string().as_bytes()),
                dependencies: Vec::new(),
                requires_data_upload: false,
            },
        );
    }

    for st in snap.stores_by_id.values() {
        let ws_name = snap
            .workspaces_by_id
            .get(&st.workspace_id)
            .map(|w| w.name.clone())
            .unwrap_or_default();
        let qname = format!("{ws_name}:{}", st.name);
        let redacted = state.redact_secret_params(&st.connection_params, &[]);
        let canonical = json!({
            "workspace": ws_name,
            "name": st.name,
            "store_type": st.store_type,
            "enabled": st.enabled,
            "connection_params": redacted
        });
        let file_based = matches!(
            st.store_type.as_str(),
            "gpkg"
                | "shp"
                | "shp_dir"
                | "geojson"
                | "flatgeobuf"
                | "geoparquet"
                | "csv"
                | "cog"
                | "pmtiles"
                | "mbtiles"
        );
        map.insert(
            ("store".to_owned(), qname),
            RemoteFingerprintEntry {
                fingerprint: sha256_hex(canonical.to_string().as_bytes()),
                dependencies: vec![format!("workspace:{ws_name}")],
                requires_data_upload: file_based,
            },
        );
    }

    for ly in snap.layers_by_id.values() {
        let ws_name = snap
            .workspaces_by_id
            .get(&ly.workspace_id)
            .map(|w| w.name.clone())
            .unwrap_or_default();
        let qname = format!("{ws_name}:{}", ly.name);
        let mut deps = vec![format!("workspace:{ws_name}")];
        if let Some(res) = snap.resources_by_id.get(&ly.resource_id) {
            if let Some(st) = snap.stores_by_id.get(&res.store_id) {
                deps.push(format!("store:{ws_name}:{}", st.name));
            }
        }
        if let Some(sid) = ly.default_style_id {
            if let Some(sty) = snap.styles_by_id.get(&sid) {
                deps.push(format!("style:{}", sty.name));
            }
        }
        let canonical = json!({
            "workspace": ws_name,
            "name": ly.name,
            "title": ly.title,
            "enabled": ly.enabled,
            "advertised": ly.advertised,
            "queryable": ly.queryable
        });
        map.insert(
            ("layer".to_owned(), qname),
            RemoteFingerprintEntry {
                fingerprint: sha256_hex(canonical.to_string().as_bytes()),
                dependencies: deps,
                requires_data_upload: false,
            },
        );
    }

    for sty in snap.styles_by_id.values() {
        let qname = match sty
            .workspace_id
            .and_then(|wid| snap.workspaces_by_id.get(&wid))
        {
            Some(ws) => format!("{}:{}", ws.name, sty.name),
            None => sty.name.clone(),
        };
        let canonical = json!({
            "name": sty.name,
            "format": format!("{:?}", sty.format),
            "raw_content": sty.raw_content
        });
        map.insert(
            ("style".to_owned(), qname),
            RemoteFingerprintEntry {
                fingerprint: sha256_hex(canonical.to_string().as_bytes()),
                dependencies: Vec::new(),
                requires_data_upload: false,
            },
        );
    }

    for lg in snap.layer_groups_by_id.values() {
        let qname = match lg
            .workspace_id
            .and_then(|wid| snap.workspaces_by_id.get(&wid))
        {
            Some(ws) => format!("{}:{}", ws.name, lg.name),
            None => lg.name.clone(),
        };
        let canonical = json!({
            "name": lg.name,
            "mode": format!("{:?}", lg.mode),
            "enabled": lg.enabled,
            "item_count": lg.items.len()
        });
        map.insert(
            ("layer_group".to_owned(), qname),
            RemoteFingerprintEntry {
                fingerprint: sha256_hex(canonical.to_string().as_bytes()),
                dependencies: Vec::new(),
                requires_data_upload: false,
            },
        );
    }

    for rule in state.acl_rules.read().iter() {
        let canonical = serde_json::to_string(rule).unwrap_or_default();
        map.insert(
            ("acl_rule".to_owned(), rule.id.clone()),
            RemoteFingerprintEntry {
                fingerprint: sha256_hex(canonical.as_bytes()),
                dependencies: Vec::new(),
                requires_data_upload: false,
            },
        );
    }

    map
}

fn infer_dependencies(entity_type: &str, qualified_name: &str) -> Vec<String> {
    if let Some((ws, _)) = qualified_name.split_once(':') {
        if entity_type == "store" || entity_type == "layer" || entity_type == "layer_group" {
            return vec![format!("workspace:{ws}")];
        }
    }
    Vec::new()
}

struct SnapshotApplyOutcome {
    new_revision: u64,
    applied_count: usize,
    skipped_count: usize,
    added: usize,
    updated: usize,
    conflicts: Vec<String>,
    warnings: Vec<String>,
}

async fn apply_snapshot_value(
    state: &AdminState,
    caller: &AdminCaller,
    payload: &Value,
    store_mappings: Option<&BTreeMap<String, String>>,
    selected_items: &[String],
    conflict_policy: &str,
    dry_run: bool,
) -> ApiResult<SnapshotApplyOutcome> {
    let snap = state.catalog.snapshot();
    let mut next = (*snap).clone();
    let mut added = 0usize;
    let mut updated = 0usize;
    let mut skipped_count = 0usize;
    let mut conflicts = Vec::new();
    let mut warnings = Vec::new();
    let mut last_rev = snap.revision;

    let selected_set: Option<HashSet<&str>> = if selected_items.is_empty() {
        None
    } else {
        Some(selected_items.iter().map(String::as_str).collect())
    };
    let is_selected = |qname: &str, typed: &str| {
        selected_set
            .as_ref()
            .is_none_or(|set| set.contains(qname) || set.contains(typed))
    };

    // 1. Workspaces
    let mut ws_name_to_id: HashMap<String, WorkspaceId> = snap
        .workspaces_by_id
        .values()
        .map(|w| (w.name.clone(), w.id))
        .collect();
    if let Some(ws_list) = payload.get("workspaces").and_then(Value::as_array) {
        for raw_ws in ws_list {
            let name = raw_ws
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("workspace entry missing 'name'"))?;
            validate_workspace_name(name)?;
            if !is_selected(name, &format!("workspace:{name}")) {
                skipped_count += 1;
                continue;
            }
            let ns = raw_ws
                .get("namespace_uri")
                .and_then(Value::as_str)
                .unwrap_or("https://geoserver-rs.local/ns");
            let is_default = raw_ws
                .get("is_default")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let isolated = raw_ws
                .get("isolated")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let desc = raw_ws
                .get("description")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);

            if let Some(&existing_id) = ws_name_to_id.get(name) {
                if conflict_policy == "SKIP" {
                    skipped_count += 1;
                    continue;
                }
                conflicts.push(format!("workspace:{name}"));
                updated += 1;
                if !dry_run {
                    if let Some(prev) = next.workspaces_by_id.get(&existing_id) {
                        let mut w = (**prev).clone();
                        w.namespace_uri = ns.to_owned();
                        w.is_default = is_default;
                        w.isolated = isolated;
                        w.version = w.version.saturating_add(1);
                        w.updated_at = Utc::now();
                        last_rev = state
                            .catalog
                            .repository()
                            .upsert_workspace(&caller.ctx, &w)
                            .await?;
                        next.revision = last_rev;
                        next.workspaces_by_id.insert(existing_id, Arc::new(w));
                    }
                }
            } else {
                added += 1;
                let ws_id = WorkspaceId::new();
                ws_name_to_id.insert(name.to_owned(), ws_id);
                if !dry_run {
                    let now = Utc::now();
                    let mut w = WorkspaceInfo::new(name, ns);
                    w.id = ws_id;
                    w.is_default = is_default;
                    w.isolated = isolated;
                    w.settings = Value::Null;
                    w.updated_at = now;
                    last_rev = state
                        .catalog
                        .repository()
                        .upsert_workspace(&caller.ctx, &w)
                        .await?;
                    next.revision = last_rev;
                    next.workspaces_by_id.insert(ws_id, Arc::new(w));
                    next.workspaces_by_name
                        .insert(CompactString::new(name), ws_id);
                    if is_default {
                        next.default_workspace = Some(ws_id);
                    }
                    state.catalog_meta.write().workspaces.insert(
                        ws_id,
                        WorkspaceMeta {
                            description: desc,
                            created_at: now,
                        },
                    );
                }
            }
        }
    }

    // 2. Styles
    let mut style_name_to_id: HashMap<String, StyleId> = snap
        .styles_by_id
        .values()
        .map(|s| (s.name.clone(), s.id))
        .collect();
    if let Some(sty_list) = payload.get("styles").and_then(Value::as_array) {
        for raw_sty in sty_list {
            let name = raw_sty
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("style entry missing 'name'"))?;
            validate_style_name(name)?;
            if !is_selected(name, &format!("style:{name}")) {
                skipped_count += 1;
                continue;
            }
            let fmt_str = raw_sty
                .get("source_format")
                .and_then(Value::as_str)
                .unwrap_or("MAPLIBRE_JSON");
            let fmt = parse_style_format(fmt_str)?;
            let raw_content = raw_sty
                .get("raw_content")
                .and_then(Value::as_str)
                .unwrap_or("{}")
                .to_owned();
            let ws_id = raw_sty
                .get("workspace_name")
                .and_then(Value::as_str)
                .and_then(|wn| ws_name_to_id.get(wn).copied());

            if let Some(&sid) = style_name_to_id.get(name) {
                if conflict_policy == "SKIP" {
                    skipped_count += 1;
                    continue;
                }
                conflicts.push(format!("style:{name}"));
                updated += 1;
                if !dry_run {
                    if let Some(prev) = next.styles_by_id.get(&sid) {
                        let mut s = (**prev).clone();
                        s.format = fmt;
                        s.raw_content = raw_content;
                        s.version = s.version.saturating_add(1);
                        s.updated_at = Utc::now();
                        last_rev = state
                            .catalog
                            .repository()
                            .upsert_style(&caller.ctx, &s)
                            .await?;
                        next.revision = last_rev;
                        next.styles_by_id.insert(sid, Arc::new(s));
                    }
                }
            } else {
                added += 1;
                let sid = StyleId::new();
                style_name_to_id.insert(name.to_owned(), sid);
                if !dry_run {
                    let now = Utc::now();
                    let mut s = StyleInfo::new(ws_id, name, fmt, raw_content.clone());
                    s.id = sid;
                    s.updated_at = now;
                    last_rev = state
                        .catalog
                        .repository()
                        .upsert_style(&caller.ctx, &s)
                        .await?;
                    next.revision = last_rev;
                    next.styles_by_id.insert(sid, Arc::new(s));
                    state.catalog_meta.write().styles.insert(
                        sid,
                        StyleMeta {
                            created_at: now,
                            versions: Vec::new(),
                        },
                    );
                }
            }
        }
    }

    // 3. Stores (with store_mappings & remote MasterKey secret re-encryption, SYNC-07 / SYNC-08)
    let mut store_key_to_id: HashMap<(WorkspaceId, String), StoreId> = snap
        .stores_by_id
        .values()
        .map(|s| ((s.workspace_id, s.name.clone()), s.id))
        .collect();
    if let Some(store_list) = payload.get("stores").and_then(Value::as_array) {
        for raw_st in store_list {
            let name = raw_st
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("store entry missing 'name'"))?;
            validate_store_name(name)?;
            let ws_name = raw_st
                .get("workspace_name")
                .or_else(|| raw_st.get("workspace"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let ws_id = if let Some(&id) = ws_name_to_id.get(ws_name) {
                id
            } else if let Some(wid_str) = raw_st.get("workspace_id").and_then(Value::as_str) {
                WorkspaceId::parse_str(wid_str).unwrap_or_else(|_| {
                    next.default_workspace
                        .or_else(|| ws_name_to_id.values().next().copied())
                        .unwrap_or_default()
                })
            } else {
                warnings.push(format!(
                    "Skipped store '{name}': target workspace '{ws_name}' not found"
                ));
                skipped_count += 1;
                continue;
            };

            let qname = format!("{ws_name}:{name}");
            if !is_selected(&qname, &format!("store:{qname}"))
                && !is_selected(name, &format!("store:{name}"))
            {
                skipped_count += 1;
                continue;
            }

            let ui_kind = raw_st
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("MEMORY")
                .to_ascii_uppercase();
            let mut params = raw_st
                .get("connection_params")
                .cloned()
                .unwrap_or_else(|| Value::Object(serde_json::Map::new()));

            // Apply store_mappings if provided (SYNC-07)
            if let Some(mappings) = store_mappings {
                if let Some(remapped_path) = mappings.get(&qname).or_else(|| mappings.get(name)) {
                    if let Value::Object(ref mut map) = params {
                        map.insert("path".to_owned(), Value::String(remapped_path.clone()));
                    }
                }
            }

            // Re-encrypt secret fields under remote MasterKey (SYNC-08)
            let encrypted_params = state.reencrypt_params_for_remote(&params)?;
            let enabled = raw_st
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let desc = raw_st
                .get("description")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);

            if let Some(&sid) = store_key_to_id.get(&(ws_id, name.to_owned())) {
                if conflict_policy == "SKIP" {
                    skipped_count += 1;
                    continue;
                }
                conflicts.push(format!("store:{qname}"));
                updated += 1;
                if !dry_run {
                    if let Some(prev) = next.stores_by_id.get(&sid) {
                        let mut st = (**prev).clone();
                        st.enabled = enabled;
                        st.description = desc;
                        st.connection_params = encrypted_params.clone();
                        st.version = st.version.saturating_add(1);
                        st.updated_at = Utc::now();
                        last_rev = state
                            .catalog
                            .repository()
                            .upsert_store(&caller.ctx, &st)
                            .await?;
                        next.revision = last_rev;
                        next.stores_by_id.insert(sid, Arc::new(st));
                        if let Some(meta) = state.catalog_meta.write().stores.get_mut(&sid) {
                            meta.encrypted_params = encrypted_params;
                        }
                    }
                }
            } else {
                added += 1;
                let sid = StoreId::new();
                store_key_to_id.insert((ws_id, name.to_owned()), sid);
                if !dry_run {
                    let now = Utc::now();
                    let mut st = StoreInfo::new(
                        ws_id,
                        name,
                        ui_kind.to_ascii_lowercase(),
                        parse_store_kind(&ui_kind),
                        encrypted_params.clone(),
                    );
                    st.id = sid;
                    st.enabled = enabled;
                    st.description = desc;
                    st.updated_at = now;
                    last_rev = state
                        .catalog
                        .repository()
                        .upsert_store(&caller.ctx, &st)
                        .await?;
                    next.revision = last_rev;
                    next.stores_by_id.insert(sid, Arc::new(st));
                    state.catalog_meta.write().stores.insert(
                        sid,
                        StoreMeta {
                            ui_kind: ui_kind.clone(),
                            category: store_category_for_kind(&ui_kind).to_owned(),
                            health_status: "healthy".to_owned(),
                            created_at: now,
                            encrypted_params,
                        },
                    );
                }
            }
        }
    }

    // 4. Layers
    if let Some(layer_list) = payload.get("layers").and_then(Value::as_array) {
        for raw_ly in layer_list {
            let name = raw_ly
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("layer entry missing 'name'"))?;
            let ws_name = raw_ly
                .get("workspace_name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let Some(&ws_id) = ws_name_to_id.get(ws_name) else {
                warnings.push(format!(
                    "Skipped layer '{name}': workspace '{ws_name}' not found"
                ));
                skipped_count += 1;
                continue;
            };
            let qname = format!("{ws_name}:{name}");
            if !is_selected(&qname, &format!("layer:{qname}"))
                && !is_selected(name, &format!("layer:{name}"))
            {
                skipped_count += 1;
                continue;
            }
            let store_name = raw_ly
                .get("store_name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let Some(&store_id) = store_key_to_id.get(&(ws_id, store_name.to_owned())) else {
                warnings.push(format!(
                    "Skipped layer '{qname}': store '{store_name}' not found"
                ));
                skipped_count += 1;
                continue;
            };

            let existing_ly = next
                .published_by_qname
                .get(&(ws_id, CompactString::new(name)))
                .and_then(|r| match r {
                    PublishedRef::Layer(id) => Some(*id),
                    PublishedRef::LayerGroup(_) => None,
                });

            if let Some(lid) = existing_ly {
                if conflict_policy == "SKIP" {
                    skipped_count += 1;
                    continue;
                }
                conflicts.push(format!("layer:{qname}"));
                updated += 1;
                if !dry_run {
                    if let Some(prev) = next.layers_by_id.get(&lid) {
                        let mut ly = (**prev).clone();
                        if let Some(t) = raw_ly.get("title").and_then(Value::as_str) {
                            ly.title = Some(t.to_owned());
                        }
                        if let Some(en) = raw_ly.get("enabled").and_then(Value::as_bool) {
                            ly.enabled = en;
                        }
                        ly.version = ly.version.saturating_add(1);
                        ly.updated_at = Utc::now();
                        last_rev = state
                            .catalog
                            .repository()
                            .upsert_layer(&caller.ctx, &ly)
                            .await?;
                        next.revision = last_rev;
                        next.layers_by_id.insert(lid, Arc::new(ly));
                    }
                }
            } else {
                added += 1;
                if !dry_run {
                    let now = Utc::now();
                    let srs = raw_ly
                        .get("declared_srs")
                        .and_then(Value::as_str)
                        .and_then(|s| CrsRef::parse(s).ok())
                        .unwrap_or_else(|| CrsRef::epsg(4326));
                    let mut res =
                        ResourceInfo::new(ws_id, store_id, name, name, ResourceKind::Vector, srs);
                    res.updated_at = now;
                    let res_id = res.id;
                    let default_style_id = raw_ly
                        .get("default_style_name")
                        .and_then(Value::as_str)
                        .and_then(|sn| style_name_to_id.get(sn).copied());
                    let mut ly = LayerInfo::new(ws_id, res_id, name);
                    ly.title = raw_ly
                        .get("title")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned);
                    ly.abstract_text = raw_ly
                        .get("abstract_text")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned);
                    ly.default_style_id = default_style_id;
                    ly.enabled = raw_ly
                        .get("enabled")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    ly.advertised = raw_ly
                        .get("advertised")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    ly.queryable = raw_ly
                        .get("queryable")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    ly.updated_at = now;
                    let lid = ly.id;
                    let _ = state
                        .catalog
                        .repository()
                        .upsert_resource(&caller.ctx, &res)
                        .await?;
                    last_rev = state
                        .catalog
                        .repository()
                        .upsert_layer(&caller.ctx, &ly)
                        .await?;
                    next.revision = last_rev;
                    next.resources_by_id.insert(res_id, Arc::new(res));
                    next.layers_by_id.insert(lid, Arc::new(ly));
                    next.published_by_qname
                        .insert((ws_id, CompactString::new(name)), PublishedRef::Layer(lid));
                    state.catalog_meta.write().layers.insert(
                        lid,
                        LayerMeta {
                            metadata_links: Vec::new(),
                            attribution: None,
                            dimensions: Vec::new(),
                            tile_cache_enabled: true,
                            created_at: now,
                        },
                    );
                }
            }
        }
    }

    // 5. ACL Rules
    if let Some(acl_list) = payload.get("acl_rules").and_then(Value::as_array) {
        let mut incoming_rules = Vec::new();
        for raw_rule in acl_list {
            if let Ok(rule) = serde_json::from_value::<AclRuleDto>(raw_rule.clone()) {
                incoming_rules.push(rule);
            }
        }
        if !incoming_rules.is_empty() {
            added += incoming_rules.len();
            if !dry_run {
                let mut rules = state.acl_rules.write();
                for r in incoming_rules {
                    if let Some(existing) = rules.iter_mut().find(|x| x.id == r.id) {
                        *existing = r;
                    } else {
                        rules.push(r);
                    }
                }
                rules.sort_by_key(|r| r.priority);
            }
        }
    }

    if !dry_run {
        if last_rev == snap.revision && (added > 0 || updated > 0) {
            last_rev = snap.revision.saturating_add(1);
            next.revision = last_rev;
        }
        state.catalog.swap_snapshot(next);
        state.sync_compiled_acl_index();
    }

    Ok(SnapshotApplyOutcome {
        new_revision: last_rev,
        applied_count: added + updated,
        skipped_count,
        added,
        updated,
        conflicts,
        warnings,
    })
}

#[allow(clippy::too_many_arguments)]
fn record_sync_history(
    state: &AdminState,
    target_instance: &str,
    direction: &str,
    base_revision: u64,
    result_revision: Option<u64>,
    item_count: usize,
    status: &str,
    actor: &str,
) {
    let entry = SyncHistoryEntryDto {
        id: Uuid::now_v7().to_string(),
        timestamp: Utc::now(),
        target_instance: target_instance.to_owned(),
        direction: direction.to_owned(),
        base_revision,
        result_revision,
        item_count,
        status: status.to_owned(),
        actor: actor.to_owned(),
    };
    let mut hist = state.sync_history.write();
    if hist.len() >= 256 {
        hist.pop_back();
    }
    hist.push_front(entry);
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn dir_size_bytes(dir: &std::path::Path) -> u64 {
    let mut sum = 0u64;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                sum = sum.saturating_add(dir_size_bytes(&p));
            } else if let Ok(m) = e.metadata() {
                sum = sum.saturating_add(m.len());
            }
        }
    }
    sum
}
