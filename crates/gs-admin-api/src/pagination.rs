//! Unified pagination, sorting, filtering, field selection, ETag / `If-Match`,
//! and `Idempotency-Key` helpers (`API-20`, `API-21`, `API-24`).

use crate::dto::PaginatedResponse;
use crate::error::{ApiError, ApiResult};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Maximum page size permitted by list endpoints (`API-20`).
pub const MAX_PAGE_SIZE: u64 = 500;
/// Default page size when omitted.
pub const DEFAULT_PAGE_SIZE: u64 = 50;

/// Unified list query parameters supporting both page-based (`page`/`page_size`)
/// and offset-based (`offset`/`limit`) pagination, sorting, search, and field selection.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub page: Option<u64>,
    #[serde(default)]
    pub page_size: Option<u64>,
    #[serde(default)]
    pub offset: Option<u64>,
    #[serde(default)]
    pub limit: Option<u64>,
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub order: Option<String>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub store_id: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub fields: Option<String>,
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
}

/// Resolved pagination window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedPage {
    pub page: u64,
    pub page_size: u64,
    pub offset: u64,
    pub limit: u64,
}

impl ListQuery {
    /// Normalize page/offset query parameters with strict bounds clamping.
    #[must_use]
    pub fn resolve_page(&self) -> ResolvedPage {
        let limit = self
            .page_size
            .or(self.limit)
            .unwrap_or(DEFAULT_PAGE_SIZE)
            .clamp(1, MAX_PAGE_SIZE);
        let (page, offset) = if let Some(p) = self.page {
            let p = p.max(1);
            (p, (p - 1).saturating_mul(limit))
        } else if let Some(off) = self.offset {
            (off / limit + 1, off)
        } else {
            (1, 0)
        };
        ResolvedPage {
            page,
            page_size: limit,
            offset,
            limit,
        }
    }

    /// Returns `true` when descending sort order is requested.
    #[must_use]
    pub fn is_desc(&self) -> bool {
        self.order
            .as_deref()
            .is_some_and(|o| o.eq_ignore_ascii_case("desc"))
    }

    /// Lowercased non-empty full-text search query.
    #[must_use]
    pub fn search_term(&self) -> Option<String> {
        self.q
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
    }

    /// Optional comma-separated list of fields to project (`API-20`).
    #[must_use]
    pub fn selected_fields(&self) -> Option<Vec<String>> {
        let raw = self.fields.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        let cols: Vec<String> = raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        if cols.is_empty() {
            None
        } else {
            Some(cols)
        }
    }
}

/// Paginate an already filtered/sorted vector into [`PaginatedResponse`].
#[must_use]
pub fn paginate_vec<T>(
    items: Vec<T>,
    query: &ListQuery,
    revision: Option<u64>,
) -> PaginatedResponse<T> {
    let total = items.len() as u64;
    let rp = query.resolve_page();
    let start = usize::try_from(rp.offset).unwrap_or(usize::MAX);
    let count = usize::try_from(rp.limit).unwrap_or(usize::MAX);
    let page_items = if start >= items.len() {
        Vec::new()
    } else {
        items.into_iter().skip(start).take(count).collect()
    };
    PaginatedResponse {
        items: page_items,
        total,
        page: rp.page,
        page_size: rp.page_size,
        offset: rp.offset,
        limit: rp.limit,
        revision,
    }
}

/// Apply optional `?fields=a,b,c` projection to a [`PaginatedResponse<T>`], returning JSON [`Response`].
pub fn paginated_json_response<T: Serialize>(
    resp: PaginatedResponse<T>,
    query: &ListQuery,
) -> ApiResult<Response> {
    let Some(fields) = query.selected_fields() else {
        return Ok(axum::Json(resp).into_response());
    };
    let mut projected = Vec::with_capacity(resp.items.len());
    for item in resp.items {
        let val = serde_json::to_value(item)
            .map_err(|e| ApiError::new(gs_kernel::GsError::internal(e.to_string())))?;
        if let Value::Object(map) = val {
            let mut out = serde_json::Map::new();
            for f in &fields {
                if let Some(v) = map.get(f) {
                    out.insert(f.clone(), v.clone());
                }
            }
            projected.push(Value::Object(out));
        } else {
            projected.push(val);
        }
    }
    let envelope = PaginatedResponse {
        items: projected,
        total: resp.total,
        page: resp.page,
        page_size: resp.page_size,
        offset: resp.offset,
        limit: resp.limit,
        revision: resp.revision,
    };
    Ok(axum::Json(envelope).into_response())
}

/// Build a strong deterministic HTTP ETag for a catalog entity (`API-21`).
#[must_use]
pub fn format_etag(entity_kind: &str, id: &str, version: u64) -> String {
    let mut hasher = Sha256::new();
    hasher.update(entity_kind.as_bytes());
    hasher.update(b":");
    hasher.update(id.as_bytes());
    hasher.update(b":");
    hasher.update(version.to_le_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("\"v{version}-{}\"", &digest[..12])
}

/// Normalize an ETag header value (stripping optional `W/` prefix and surrounding quotes) for comparison.
#[must_use]
fn normalize_etag(raw: &str) -> &str {
    let s = raw.trim();
    let s = s
        .strip_prefix("W/")
        .or_else(|| s.strip_prefix("w/"))
        .unwrap_or(s);
    s.trim().trim_matches('"')
}

/// Enforce `If-Match` optimistic concurrency header when present (`API-21`).
///
/// Returns `412 Precondition Failed` if `If-Match` does not match `current_etag`.
pub fn check_if_match(headers: &HeaderMap, current_etag: &str) -> ApiResult<()> {
    let Some(raw) = headers.get(header::IF_MATCH) else {
        return Ok(());
    };
    let header_str = raw
        .to_str()
        .map_err(|_| ApiError::precondition_failed("invalid If-Match header encoding"))?;
    let trimmed = header_str.trim();
    if trimmed == "*" {
        return Ok(());
    }
    let expected = normalize_etag(current_etag);
    let matched = trimmed
        .split(',')
        .any(|candidate| normalize_etag(candidate) == expected);
    if !matched {
        return Err(ApiError::precondition_failed(format!(
            "ETag mismatch: expected {current_etag}, got {trimmed}"
        ))
        .with_ext("expected_etag", Value::String(current_etag.to_owned())));
    }
    Ok(())
}

/// Build a JSON response with an explicit HTTP status and `ETag` header.
pub fn json_with_etag<T: Serialize>(status: StatusCode, body: &T, etag: &str) -> Response {
    let mut resp = (status, axum::Json(body)).into_response();
    if let Ok(hv) = HeaderValue::from_str(etag) {
        resp.headers_mut().insert(header::ETAG, hv);
    }
    resp
}

/// Compute SHA-256 hex digest of arbitrary bytes (used for idempotency & entity fingerprints).
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Extract optional `Idempotency-Key` header (`API-24`).
#[must_use]
pub fn extract_idempotency_key(headers: &HeaderMap) -> Option<String> {
    headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}
