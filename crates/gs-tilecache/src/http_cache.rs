//! HTTP tile caching headers (`ETag`, `Last-Modified`, `Cache-Control`) and
//! RFC 9110 conditional `304 Not Modified` evaluation (`TILE-13`).

use crate::TileCacheTier;
use chrono::{DateTime, NaiveDateTime, Utc};
use http::header::{CACHE_CONTROL, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED};
use http::{HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Visibility policy for generated `Cache-Control` response headers (`TILE-13`, `TILE-18`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheControlPolicy {
    /// Publicly cacheable by shared CDNs/proxies and browsers (`public, max-age=...`).
    Public { max_age_secs: u64 },
    /// Role-partitioned ACL tile: only cacheable in private client caches (`private, max-age=...`).
    Private { max_age_secs: u64 },
    /// ACL-bypassed or dynamic tile: never store in intermediate caches (`no-store`).
    NoStore,
}

impl CacheControlPolicy {
    /// Render the RFC 9111 `Cache-Control` header value.
    #[must_use]
    pub fn header_value(self) -> String {
        match self {
            Self::Public { max_age_secs } => {
                format!("public, max-age={max_age_secs}")
            }
            Self::Private { max_age_secs } => {
                format!("private, max-age={max_age_secs}")
            }
            Self::NoStore => "no-store".to_owned(),
        }
    }
}

/// Complete HTTP caching header bundle for a served tile (`TILE-13`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileHttpHeaders {
    /// Strong quoted ETag (`"<32-hex-sha256>"`).
    pub etag: String,
    /// UTC modification timestamp of the tile.
    pub last_modified: DateTime<Utc>,
    /// RFC 9110 IMF-fixdate formatted `Last-Modified` string.
    pub last_modified_http: String,
    /// Rendered `Cache-Control` directive string.
    pub cache_control: String,
    /// Diagnostic cache tier label (`HIT-L1`, `HIT-L2`, `MISS`, `PASSTHROUGH`, `BYPASS`).
    pub x_cache: String,
}

impl TileHttpHeaders {
    /// Build standard HTTP caching headers for a tile response.
    #[must_use]
    pub fn build(
        etag: impl Into<String>,
        last_modified: DateTime<Utc>,
        policy: CacheControlPolicy,
        tier: TileCacheTier,
        bypassed: bool,
    ) -> Self {
        let x_cache = if bypassed {
            "BYPASS"
        } else {
            match tier {
                TileCacheTier::L1Memory => "HIT-L1",
                TileCacheTier::L2Storage => "HIT-L2",
                TileCacheTier::RenderedMiss => "MISS",
                TileCacheTier::PreTiledSource => "PASSTHROUGH",
            }
        };
        Self {
            etag: etag.into(),
            last_modified,
            last_modified_http: format_http_date(last_modified),
            cache_control: policy.header_value(),
            x_cache: x_cache.to_owned(),
        }
    }

    /// Convert into an `http::HeaderMap` ready to attach to an HTTP response.
    #[must_use]
    pub fn to_header_map(&self) -> HeaderMap {
        let mut map = HeaderMap::new();
        if let Ok(v) = HeaderValue::from_str(&self.etag) {
            map.insert(ETAG, v);
        }
        if let Ok(v) = HeaderValue::from_str(&self.last_modified_http) {
            map.insert(LAST_MODIFIED, v);
        }
        if let Ok(v) = HeaderValue::from_str(&self.cache_control) {
            map.insert(CACHE_CONTROL, v);
        }
        if let Ok(v) = HeaderValue::from_str(&self.x_cache) {
            map.insert(HeaderName::from_static("x-tile-cache"), v);
        }
        map
    }
}

/// Incoming client conditional validation headers (`If-None-Match` / `If-Modified-Since`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConditionalHeaders {
    pub if_none_match: Option<String>,
    pub if_modified_since: Option<DateTime<Utc>>,
}

impl ConditionalHeaders {
    /// Extract `If-None-Match` and `If-Modified-Since` from an HTTP request [`HeaderMap`].
    #[must_use]
    pub fn from_header_map(headers: &HeaderMap) -> Self {
        let if_none_match = headers
            .get(IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        let if_modified_since = headers
            .get(IF_MODIFIED_SINCE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_http_date);
        Self {
            if_none_match,
            if_modified_since,
        }
    }
}

/// Outcome of RFC 9110 conditional GET validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConditionalOutcome {
    /// Client cached copy is fresh; respond with HTTP `304 Not Modified` and empty body.
    NotModified304,
    /// Client needs full tile bytes with HTTP `200 OK`.
    SendFull200,
}

/// Compute a strong quoted RFC 9110 ETag from raw tile bytes using SHA-256.
#[must_use]
pub fn compute_etag(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hex::encode(hasher.finalize());
    format!("\"{}\"", &digest[..32])
}

/// Format a UTC timestamp as an RFC 9110 §5.6.7 IMF-fixdate (`Sun, 06 Nov 1994 08:49:37 GMT`).
#[must_use]
pub fn format_http_date(dt: DateTime<Utc>) -> String {
    dt.format("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

/// Parse an RFC 9110 IMF-fixdate or RFC 2822 HTTP-date header value into `DateTime<Utc>`.
#[must_use]
pub fn parse_http_date(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, "%a, %d %b %Y %H:%M:%S GMT") {
        return Some(naive.and_utc());
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    None
}

/// Evaluate RFC 9110 §13.1.2 (`If-None-Match`) and §13.1.3 (`If-Modified-Since`) preconditions.
///
/// Per RFC 9110 §13.1.3, `If-Modified-Since` is ignored if `If-None-Match` is present.
#[must_use]
pub fn evaluate_conditional(
    cond: &ConditionalHeaders,
    current_etag: &str,
    last_modified: DateTime<Utc>,
) -> ConditionalOutcome {
    if let Some(inm) = &cond.if_none_match {
        let trimmed = inm.trim();
        if trimmed == "*" {
            return ConditionalOutcome::NotModified304;
        }
        let target = strip_weak_prefix(current_etag);
        for candidate in trimmed.split(',') {
            let cand = strip_weak_prefix(candidate.trim());
            if !cand.is_empty() && cand == target {
                return ConditionalOutcome::NotModified304;
            }
        }
        // RFC 9110: when If-None-Match is present and does not match, ignore If-Modified-Since.
        return ConditionalOutcome::SendFull200;
    }

    if let Some(ims) = cond.if_modified_since {
        // HTTP-date has 1-second resolution; truncate subsecond nanoseconds before comparing.
        if last_modified.timestamp() <= ims.timestamp() {
            return ConditionalOutcome::NotModified304;
        }
    }

    ConditionalOutcome::SendFull200
}

fn strip_weak_prefix(tag: &str) -> &str {
    tag.strip_prefix("W/")
        .or_else(|| tag.strip_prefix("w/"))
        .unwrap_or(tag)
}
