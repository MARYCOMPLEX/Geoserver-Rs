//! RFC 7807 / RFC 9457 `application/problem+json` error responses (`OAC-06`).
//!
//! Maps [`gs_kernel::GsError`] into standards-compliant `application/problem+json`
//! responses carrying `API-Version` and `X-Request-Id` headers.

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use gs_kernel::GsError;
use uuid::Uuid;

/// Standard `API-Version` header name (`OAC-13`).
pub const API_VERSION_HEADER: &str = "API-Version";

/// Default OGC API suite version header value (`OAC-13`).
pub const DEFAULT_API_VERSION: &str = "1.0.0";

/// Standard `Content-Crs` header name (`OAC-07`, OGC API Features Part 2 §6.2.2).
pub const CONTENT_CRS_HEADER: &str = "Content-Crs";

/// RFC 7807 `application/problem+json` media type.
pub const PROBLEM_JSON_MIME: &str = "application/problem+json";

#[derive(Debug)]
struct OgcApiErrorInner {
    error: GsError,
    status_override: Option<StatusCode>,
    request_id: Option<Uuid>,
    instance: Option<String>,
    api_version: String,
}

/// HTTP error wrapper producing RFC 7807 `application/problem+json` responses.
///
/// Boxed internally so `OgcApiResult<T>` stays pointer-sized on the stack.
#[derive(Debug)]
pub struct OgcApiError(Box<OgcApiErrorInner>);

impl OgcApiError {
    /// Wrap a [`GsError`] using its canonical HTTP status mapping.
    #[must_use]
    pub fn new(error: GsError) -> Self {
        Self(Box::new(OgcApiErrorInner {
            error,
            status_override: None,
            request_id: None,
            instance: None,
            api_version: DEFAULT_API_VERSION.to_owned(),
        }))
    }

    /// Construct a `406 Not Acceptable` error for failed content negotiation (`OAC-03`).
    #[must_use]
    pub fn not_acceptable(format: impl Into<String>, message: impl Into<String>) -> Self {
        Self(Box::new(OgcApiErrorInner {
            error: GsError::UnsupportedFormat {
                format: format.into(),
                message: message.into(),
            },
            status_override: Some(StatusCode::NOT_ACCEPTABLE),
            request_id: None,
            instance: None,
            api_version: DEFAULT_API_VERSION.to_owned(),
        }))
    }

    /// Construct a `415 Unsupported Media Type` error.
    #[must_use]
    pub fn unsupported_media_type(format: impl Into<String>, message: impl Into<String>) -> Self {
        Self(Box::new(OgcApiErrorInner {
            error: GsError::UnsupportedFormat {
                format: format.into(),
                message: message.into(),
            },
            status_override: Some(StatusCode::UNSUPPORTED_MEDIA_TYPE),
            request_id: None,
            instance: None,
            api_version: DEFAULT_API_VERSION.to_owned(),
        }))
    }

    /// Borrow the wrapped [`GsError`].
    #[must_use]
    pub fn error(&self) -> &GsError {
        &self.0.error
    }

    /// Return the explicit HTTP status override, if any.
    #[must_use]
    pub fn status_override(&self) -> Option<StatusCode> {
        self.0.status_override
    }

    /// Attach request correlation ID and instance path.
    #[must_use]
    pub fn with_context(mut self, request_id: Uuid, instance: impl Into<String>) -> Self {
        self.0.request_id = Some(request_id);
        self.0.instance = Some(instance.into());
        self
    }

    /// Override the HTTP status code.
    #[must_use]
    pub fn with_status(mut self, status: StatusCode) -> Self {
        self.0.status_override = Some(status);
        self
    }

    /// Override the `API-Version` header value.
    #[must_use]
    pub fn with_api_version(mut self, version: impl Into<String>) -> Self {
        self.0.api_version = version.into();
        self
    }
}

impl From<GsError> for OgcApiError {
    fn from(error: GsError) -> Self {
        Self::new(error)
    }
}

impl IntoResponse for OgcApiError {
    fn into_response(self) -> Response {
        let inner = *self.0;
        let status = inner
            .status_override
            .unwrap_or_else(|| inner.error.http_status());
        let mut problem = inner
            .error
            .to_problem_details(inner.request_id, inner.instance);
        problem.status = status.as_u16();
        if let Some(reason) = status.canonical_reason() {
            problem.title = reason.to_owned();
        }
        // Include OGC API exception `description` extension alongside RFC 7807 `detail`.
        problem.extensions.insert(
            "description".to_owned(),
            serde_json::Value::String(problem.detail.clone()),
        );

        let body = serde_json::to_vec(&problem).unwrap_or_else(|_| {
            br#"{"type":"about:blank","title":"Internal Server Error","status":500,"detail":"serialization failure"}"#.to_vec()
        });

        let mut resp = (status, body).into_response();
        resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(PROBLEM_JSON_MIME),
        );
        if let Ok(ver) = HeaderValue::from_str(&inner.api_version) {
            resp.headers_mut()
                .insert(header::HeaderName::from_static("api-version"), ver);
        }
        if let Some(req_id) = inner.request_id {
            if let Ok(val) = HeaderValue::from_str(&req_id.to_string()) {
                resp.headers_mut()
                    .insert(header::HeaderName::from_static("x-request-id"), val);
            }
        }
        resp
    }
}

/// Standard result alias for OGC API HTTP handlers.
pub type OgcApiResult<T> = Result<T, OgcApiError>;
