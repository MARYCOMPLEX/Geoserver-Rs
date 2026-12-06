//! Unified RFC 7807 `application/problem+json` API error response handling (`API-22`, `KRN-06`).

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use gs_kernel::{ErrorCode, GsError, ProblemDetails};
use serde_json::Value;
use std::collections::BTreeMap;
use uuid::Uuid;

/// API handler result alias.
pub type ApiResult<T> = Result<T, ApiError>;

/// Boxed payload of [`ApiError`] keeping `Result<T, ApiError>` stack size at 8 bytes.
#[derive(Debug)]
struct ApiErrorInner {
    inner: GsError,
    request_id: Option<Uuid>,
    instance: Option<String>,
    extensions: BTreeMap<String, Value>,
}

/// HTTP error wrapper producing RFC 7807 `application/problem+json` responses.
#[derive(Debug)]
pub struct ApiError(Box<ApiErrorInner>);

impl ApiError {
    /// Wrap a [`GsError`] as an [`ApiError`].
    #[must_use]
    pub fn new(inner: GsError) -> Self {
        Self(Box::new(ApiErrorInner {
            inner,
            request_id: None,
            instance: None,
            extensions: BTreeMap::new(),
        }))
    }

    /// Borrow the underlying [`GsError`].
    #[must_use]
    pub fn inner(&self) -> &GsError {
        &self.0.inner
    }

    /// Attach request correlation ID.
    #[must_use]
    pub fn with_request_id(mut self, request_id: Uuid) -> Self {
        self.0.request_id = Some(request_id);
        self
    }

    /// Attach RFC 7807 `instance` URI.
    #[must_use]
    pub fn with_instance(mut self, instance: impl Into<String>) -> Self {
        self.0.instance = Some(instance.into());
        self
    }

    /// Attach a custom problem extension property.
    #[must_use]
    pub fn with_ext(mut self, key: impl Into<String>, value: Value) -> Self {
        self.0.extensions.insert(key.into(), value);
        self
    }

    /// Convenience constructor for 400 Bad Request validation errors.
    #[must_use]
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(GsError::Validation {
            message: message.into(),
            locator: None,
        })
    }

    /// Convenience constructor for 404 Not Found.
    #[must_use]
    pub fn not_found(entity: impl Into<String>, identifier: impl Into<String>) -> Self {
        Self::new(GsError::not_found(entity, identifier))
    }

    /// Convenience constructor for 409 Conflict.
    #[must_use]
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(GsError::Conflict {
            message: message.into(),
        })
    }

    /// Convenience constructor for 412 Precondition Failed (`If-Match` mismatch).
    #[must_use]
    pub fn precondition_failed(message: impl Into<String>) -> Self {
        Self::new(GsError::PreconditionFailed {
            message: message.into(),
        })
    }

    /// Convenience constructor for 401 Unauthorized.
    #[must_use]
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(GsError::Unauthorized {
            message: message.into(),
        })
    }

    /// Convenience constructor for 403 Forbidden.
    #[must_use]
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(GsError::Forbidden {
            message: message.into(),
        })
    }

    /// Return the HTTP status code for this error.
    #[must_use]
    pub fn status(&self) -> StatusCode {
        self.0.inner.http_status()
    }

    /// Return the canonical [`ErrorCode`].
    #[must_use]
    pub fn code(&self) -> ErrorCode {
        self.0.inner.code()
    }

    /// Convert to [`ProblemDetails`].
    #[must_use]
    pub fn to_problem_details(&self) -> ProblemDetails {
        let mut prob = self
            .0
            .inner
            .to_problem_details(self.0.request_id, self.0.instance.clone());
        for (k, v) in &self.0.extensions {
            prob.extensions.insert(k.clone(), v.clone());
        }
        prob
    }
}

impl From<GsError> for ApiError {
    fn from(inner: GsError) -> Self {
        Self::new(inner)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = self.status();
        let req_id = self.0.request_id;
        let prob = self.to_problem_details();
        let body = serde_json::to_vec(&prob).unwrap_or_else(|_| {
            br#"{"title":"Internal Server Error","status":500,"detail":"serialization failure"}"#
                .to_vec()
        });
        let mut resp = Response::new(axum::body::Body::from(body));
        *resp.status_mut() = status;
        resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/problem+json"),
        );
        if let Some(id) = req_id {
            if let Ok(hv) = HeaderValue::from_str(&id.to_string()) {
                resp.headers_mut().insert("x-request-id", hv);
            }
        }
        resp
    }
}
