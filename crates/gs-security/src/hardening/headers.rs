//! HTTP security response headers Tower middleware (`SEC-04`).
//!
//! Injects strict offline-ready Content-Security-Policy (with `frame-ancestors 'none'`),
//! `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`,
//! `Permissions-Policy`, and optional `Strict-Transport-Security` (HSTS).

use axum::body::Body;
use axum::response::Response;
use futures::future::BoxFuture;
use http::header::{
    HeaderName, HeaderValue, CONTENT_SECURITY_POLICY, REFERRER_POLICY, STRICT_TRANSPORT_SECURITY,
    X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};
use http::Request;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};

/// Optional HTTP Strict Transport Security (HSTS) configuration (`SEC-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HstsConfig {
    pub max_age_secs: u64,
    pub include_subdomains: bool,
    pub preload: bool,
}

impl Default for HstsConfig {
    fn default() -> Self {
        Self {
            max_age_secs: 31_536_000,
            include_subdomains: true,
            preload: false,
        }
    }
}

impl HstsConfig {
    #[must_use]
    pub fn header_value_string(&self) -> String {
        let mut s = format!("max-age={}", self.max_age_secs);
        if self.include_subdomains {
            s.push_str("; includeSubDomains");
        }
        if self.preload {
            s.push_str("; preload");
        }
        s
    }
}

/// Configuration for [`SecurityHeadersLayer`] (`SEC-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityHeadersConfig {
    pub content_security_policy: String,
    pub x_content_type_options: String,
    pub referrer_policy: String,
    pub x_frame_options: String,
    pub permissions_policy: Option<String>,
    pub hsts: Option<HstsConfig>,
}

impl Default for SecurityHeadersConfig {
    fn default() -> Self {
        Self {
            content_security_policy: "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; object-src 'none'".to_owned(),
            x_content_type_options: "nosniff".to_owned(),
            referrer_policy: "no-referrer".to_owned(),
            x_frame_options: "DENY".to_owned(),
            permissions_policy: Some("camera=(), microphone=(), geolocation=()".to_owned()),
            hsts: None,
        }
    }
}

impl SecurityHeadersConfig {
    /// Enable HSTS with standard 1-year `max-age=31536000; includeSubDomains`.
    #[must_use]
    pub fn with_hsts(mut self, hsts: HstsConfig) -> Self {
        self.hsts = Some(hsts);
        self
    }
}

/// Tower [`Layer`] applying hardened security response headers (`SEC-04`).
#[derive(Debug, Clone)]
pub struct SecurityHeadersLayer {
    config: Arc<SecurityHeadersConfig>,
}

impl SecurityHeadersLayer {
    #[must_use]
    pub fn new(config: SecurityHeadersConfig) -> Self {
        Self {
            config: Arc::new(config),
        }
    }
}

impl Default for SecurityHeadersLayer {
    fn default() -> Self {
        Self::new(SecurityHeadersConfig::default())
    }
}

impl<S> Layer<S> for SecurityHeadersLayer {
    type Service = SecurityHeadersService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        SecurityHeadersService {
            inner,
            config: Arc::clone(&self.config),
        }
    }
}

/// Tower [`Service`] attaching configured security response headers to every HTTP response.
#[derive(Debug, Clone)]
pub struct SecurityHeadersService<S> {
    inner: S,
    config: Arc<SecurityHeadersConfig>,
}

impl<S> Service<Request<Body>> for SecurityHeadersService<S>
where
    S: Service<Request<Body>, Response = Response> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future = BoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        let config = Arc::clone(&self.config);
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);

        Box::pin(async move {
            let mut resp = inner.call(req).await?;
            apply_security_headers(resp.headers_mut(), &config);
            Ok(resp)
        })
    }
}

fn insert_if_absent(headers: &mut http::HeaderMap, name: HeaderName, raw_val: &str) {
    if headers.contains_key(&name) {
        return;
    }
    if let Ok(v) = HeaderValue::from_str(raw_val) {
        headers.insert(name, v);
    }
}

/// Apply configured security response headers onto an [`http::HeaderMap`].
pub fn apply_security_headers(headers: &mut http::HeaderMap, config: &SecurityHeadersConfig) {
    insert_if_absent(
        headers,
        CONTENT_SECURITY_POLICY,
        &config.content_security_policy,
    );
    insert_if_absent(
        headers,
        X_CONTENT_TYPE_OPTIONS,
        &config.x_content_type_options,
    );
    insert_if_absent(headers, REFERRER_POLICY, &config.referrer_policy);
    insert_if_absent(headers, X_FRAME_OPTIONS, &config.x_frame_options);
    if let Some(ref perm) = config.permissions_policy {
        insert_if_absent(headers, HeaderName::from_static("permissions-policy"), perm);
    }
    if let Some(ref hsts) = config.hsts {
        insert_if_absent(
            headers,
            STRICT_TRANSPORT_SECURITY,
            &hsts.header_value_string(),
        );
    }
}
