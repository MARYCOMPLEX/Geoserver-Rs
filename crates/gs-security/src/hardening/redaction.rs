//! Log and response secret redaction scrubber (`SEC-11`, `SEC-12`, `R14`).
//!
//! Ensures passwords, `Authorization` Bearer/Basic tokens, API keys, desktop session tokens,
//! and legacy URL `?authkey=` parameters are always masked as `[REDACTED]` before hitting
//! access logs, error logs, SSE streams, audit diffs, or API responses.

use gs_kernel::REDACTED_MARKER;
use http::HeaderMap;
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::OnceLock;
use url::Url;

/// Lowercase HTTP header names whose values are unconditionally redacted.
const SENSITIVE_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "x-api-key",
    "x-gs-session-token",
    "cookie",
    "set-cookie",
    "x-csrf-token",
];

/// Lowercase URL query parameter names whose values are unconditionally redacted (`R14`).
const SENSITIVE_QUERY_KEYS: &[&str] = &[
    "authkey",
    "api_key",
    "apikey",
    "access_token",
    "refresh_token",
    "token",
    "session_token",
    "jwt",
    "password",
    "passwd",
    "pwd",
    "secret",
    "client_secret",
];

/// Substrings indicating a JSON object field holds a secret (`SEC-12`).
const SENSITIVE_JSON_KEY_FRAGMENTS: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "authkey",
    "private_key",
    "authorization",
    "conn_encrypted",
    "credential",
];

struct CompiledPatterns {
    bearer: Regex,
    basic: Regex,
    prefixed_keys: Regex,
    kv_params: Regex,
    url_userinfo: Regex,
    json_secret_field: Regex,
}

fn patterns() -> &'static CompiledPatterns {
    static PATTERNS: OnceLock<CompiledPatterns> = OnceLock::new();
    PATTERNS.get_or_init(|| CompiledPatterns {
        bearer: Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9\-._~+/]+=*").expect("valid regex"),
        basic: Regex::new(r"(?i)\bBasic\s+[A-Za-z0-9+/]+=*").expect("valid regex"),
        prefixed_keys: Regex::new(r"\b(?:gs_ak|gs_dt)_[A-Za-z0-9_\-]+").expect("valid regex"),
        kv_params: Regex::new(
            r#"(?i)(\b(?:authkey|api_key|apikey|access_token|refresh_token|session_token|token|password|passwd|pwd|secret|client_secret)\s*=\s*)([^&\s;,'")]+)"#,
        )
        .expect("valid regex"),
        url_userinfo: Regex::new(r"([a-zA-Z][a-zA-Z0-9+.\-]*://[^:@/\s]+:)([^@/\s]+)(@)")
            .expect("valid regex"),
        json_secret_field: Regex::new(
            r#"(?i)("(?:[^"]*(?:password|passwd|secret|token|api_key|apikey|authkey|private_key)[^"]*)"\s*:\s*")([^"]*)(")"#,
        )
        .expect("valid regex"),
    })
}

/// Stateless, thread-safe log and structured-payload secret scrubber (`SEC-11`, `SEC-12`, `R14`).
#[derive(Debug, Clone, Copy, Default)]
pub struct LogRedactor;

impl LogRedactor {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Redact sensitive query parameters (`authkey=`, `token=`, `password=`, etc.) in a query string.
    #[must_use]
    pub fn redact_query_string(&self, query: &str) -> String {
        let mut out_pairs = Vec::new();
        for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
            let k_lower = k.to_ascii_lowercase();
            if SENSITIVE_QUERY_KEYS.contains(&k_lower.as_str()) {
                out_pairs.push(format!("{k}={REDACTED_MARKER}"));
            } else {
                out_pairs.push(format!("{k}={v}"));
            }
        }
        out_pairs.join("&")
    }

    /// Redact embedded credentials and sensitive query parameters in a full URL or request URI.
    #[must_use]
    pub fn redact_url(&self, raw_url: &str) -> String {
        if let Ok(mut parsed) = Url::parse(raw_url) {
            if parsed.password().is_some() {
                let _ = parsed.set_password(Some(REDACTED_MARKER));
            }
            if let Some(q) = parsed.query().map(ToOwned::to_owned) {
                let redacted_q = self.redact_query_string(&q);
                // Reconstruct preserving readable `[REDACTED]` marker without percent-encoding brackets.
                let mut base = parsed
                    .as_str()
                    .split('?')
                    .next()
                    .unwrap_or(raw_url)
                    .to_owned();
                base.push('?');
                base.push_str(&redacted_q);
                if let Some(frag) = parsed.fragment() {
                    base.push('#');
                    base.push_str(frag);
                }
                return base;
            }
            return parsed.to_string();
        }
        // Handle relative URI like `/geoserver/wms?authkey=secret&service=WMS`.
        if let Some((path, query)) = raw_url.split_once('?') {
            return format!("{path}?{}", self.redact_query_string(query));
        }
        self.redact_text(raw_url)
    }

    /// Produce a sanitized map of HTTP headers safe for logging.
    #[must_use]
    pub fn redact_headers(&self, headers: &HeaderMap) -> BTreeMap<String, String> {
        let mut sanitized = BTreeMap::new();
        for (name, value) in headers {
            let key = name.as_str().to_ascii_lowercase();
            if SENSITIVE_HEADERS.contains(&key.as_str()) {
                sanitized.insert(key, REDACTED_MARKER.to_owned());
            } else {
                let val_str = value
                    .to_str()
                    .map(|s| self.redact_text(s))
                    .unwrap_or_else(|_| "<binary>".to_owned());
                sanitized.insert(key, val_str);
            }
        }
        sanitized
    }

    /// Scrub arbitrary log messages, error strings, SQL diagnostic lines, or stack messages (`SEC-11`, `R14`).
    #[must_use]
    pub fn redact_text(&self, input: &str) -> String {
        let p = patterns();
        let s = p
            .bearer
            .replace_all(input, format!("Bearer {REDACTED_MARKER}"));
        let s = p.basic.replace_all(&s, format!("Basic {REDACTED_MARKER}"));
        let s = p.prefixed_keys.replace_all(&s, REDACTED_MARKER);
        let s = p
            .url_userinfo
            .replace_all(&s, format!("$1{REDACTED_MARKER}$3"));
        let s = p.kv_params.replace_all(&s, format!("$1{REDACTED_MARKER}"));
        let s = p
            .json_secret_field
            .replace_all(&s, format!("$1{REDACTED_MARKER}$3"));
        s.into_owned()
    }

    /// Recursively redact sensitive fields from a [`serde_json::Value`] (`SEC-12`, audit diffs).
    #[must_use]
    pub fn redact_json(&self, value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut clean = serde_json::Map::with_capacity(map.len());
                for (k, v) in map {
                    if is_sensitive_json_key(k) {
                        clean.insert(k.clone(), Value::String(REDACTED_MARKER.to_owned()));
                    } else {
                        clean.insert(k.clone(), self.redact_json(v));
                    }
                }
                Value::Object(clean)
            }
            Value::Array(items) => {
                Value::Array(items.iter().map(|v| self.redact_json(v)).collect())
            }
            Value::String(s) => Value::String(self.redact_text(s)),
            other => other.clone(),
        }
    }
}

fn is_sensitive_json_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SENSITIVE_JSON_KEY_FRAGMENTS
        .iter()
        .any(|frag| lower.contains(frag))
}
