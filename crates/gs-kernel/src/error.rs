//! Unified error model with HTTP status, OGC ServiceException / OWS ExceptionReport,
//! and RFC 7807 `application/problem+json` mappings (`KRN-06`).
//!
//! Standards referenced:
//! - RFC 7807 / RFC 9457 Problem Details for HTTP APIs
//! - OGC Web Services Common 1.1.0 / 2.0.0 (`ows:ExceptionReport`)
//! - OGC WMS 1.1.1 / 1.3.0 (`ServiceExceptionReport`)

use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use thiserror::Error;
use uuid::Uuid;

/// Standard result alias using [`GsError`].
pub type GsResult<T> = Result<T, GsError>;

/// Machine-readable canonical error code across all subsystems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    InvalidParameter,
    MissingParameter,
    ValidationFailed,
    NotFound,
    Conflict,
    PreconditionFailed,
    Unauthorized,
    Forbidden,
    UnsupportedFormat,
    UnsupportedOperation,
    UnsupportedCrs,
    StoreError,
    QueryError,
    RenderError,
    StyleError,
    CrsError,
    FilterError,
    SecurityError,
    RateLimited,
    Timeout,
    Cancelled,
    MemoryBudgetExceeded,
    PayloadTooLarge,
    CryptoError,
    ConfigError,
    ExternalServiceError,
    Internal,
}

impl ErrorCode {
    /// Default HTTP status code corresponding to this error code.
    #[must_use]
    pub const fn http_status(self) -> StatusCode {
        match self {
            Self::InvalidParameter
            | Self::MissingParameter
            | Self::ValidationFailed
            | Self::UnsupportedFormat
            | Self::UnsupportedCrs
            | Self::StyleError
            | Self::CrsError
            | Self::FilterError => StatusCode::BAD_REQUEST,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Conflict => StatusCode::CONFLICT,
            Self::PreconditionFailed => StatusCode::PRECONDITION_FAILED,
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::Forbidden | Self::SecurityError => StatusCode::FORBIDDEN,
            Self::UnsupportedOperation => StatusCode::NOT_IMPLEMENTED,
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Self::Timeout => StatusCode::GATEWAY_TIMEOUT,
            Self::Cancelled => StatusCode::REQUEST_TIMEOUT,
            Self::MemoryBudgetExceeded => StatusCode::SERVICE_UNAVAILABLE,
            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::ExternalServiceError => StatusCode::BAD_GATEWAY,
            Self::StoreError
            | Self::QueryError
            | Self::RenderError
            | Self::CryptoError
            | Self::ConfigError
            | Self::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// Standard OGC OWS / WMS exception code string.
    #[must_use]
    pub const fn ogc_code(self) -> OgcExceptionCode {
        match self {
            Self::MissingParameter => OgcExceptionCode::MissingParameterValue,
            Self::InvalidParameter
            | Self::ValidationFailed
            | Self::StyleError
            | Self::FilterError => OgcExceptionCode::InvalidParameterValue,
            Self::UnsupportedFormat => OgcExceptionCode::InvalidFormat,
            Self::UnsupportedCrs | Self::CrsError => OgcExceptionCode::InvalidCrs,
            Self::UnsupportedOperation => OgcExceptionCode::OperationNotSupported,
            Self::NotFound => OgcExceptionCode::LayerNotDefined,
            Self::Timeout | Self::Cancelled | Self::MemoryBudgetExceeded | Self::RateLimited => {
                OgcExceptionCode::OperationProcessingFailed
            }
            _ => OgcExceptionCode::NoApplicableCode,
        }
    }

    /// RFC 7807 problem type URI suffix.
    #[must_use]
    pub const fn problem_type_uri(self) -> &'static str {
        match self {
            Self::InvalidParameter => "urn:geoserver-rs:problem:invalid-parameter",
            Self::MissingParameter => "urn:geoserver-rs:problem:missing-parameter",
            Self::ValidationFailed => "urn:geoserver-rs:problem:validation-failed",
            Self::NotFound => "urn:geoserver-rs:problem:not-found",
            Self::Conflict => "urn:geoserver-rs:problem:conflict",
            Self::PreconditionFailed => "urn:geoserver-rs:problem:precondition-failed",
            Self::Unauthorized => "urn:geoserver-rs:problem:unauthorized",
            Self::Forbidden => "urn:geoserver-rs:problem:forbidden",
            Self::UnsupportedFormat => "urn:geoserver-rs:problem:unsupported-format",
            Self::UnsupportedOperation => "urn:geoserver-rs:problem:unsupported-operation",
            Self::UnsupportedCrs => "urn:geoserver-rs:problem:unsupported-crs",
            Self::StoreError => "urn:geoserver-rs:problem:store-error",
            Self::QueryError => "urn:geoserver-rs:problem:query-error",
            Self::RenderError => "urn:geoserver-rs:problem:render-error",
            Self::StyleError => "urn:geoserver-rs:problem:style-error",
            Self::CrsError => "urn:geoserver-rs:problem:crs-error",
            Self::FilterError => "urn:geoserver-rs:problem:filter-error",
            Self::SecurityError => "urn:geoserver-rs:problem:security-error",
            Self::RateLimited => "urn:geoserver-rs:problem:rate-limited",
            Self::Timeout => "urn:geoserver-rs:problem:timeout",
            Self::Cancelled => "urn:geoserver-rs:problem:cancelled",
            Self::MemoryBudgetExceeded => "urn:geoserver-rs:problem:memory-budget-exceeded",
            Self::PayloadTooLarge => "urn:geoserver-rs:problem:payload-too-large",
            Self::CryptoError => "urn:geoserver-rs:problem:crypto-error",
            Self::ConfigError => "urn:geoserver-rs:problem:config-error",
            Self::ExternalServiceError => "urn:geoserver-rs:problem:external-service-error",
            Self::Internal => "urn:geoserver-rs:problem:internal-error",
        }
    }
}

/// Standard OGC OWS / WMS exception code identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OgcExceptionCode {
    OperationNotSupported,
    MissingParameterValue,
    InvalidParameterValue,
    VersionNegotiationFailed,
    InvalidUpdateSequence,
    OptionNotSupported,
    NoApplicableCode,
    InvalidFormat,
    InvalidCrs,
    LayerNotDefined,
    StyleNotDefined,
    LayerNotQueryable,
    InvalidPoint,
    CurrentUpdateSequence,
    MissingDimensionValue,
    InvalidDimensionValue,
    OperationProcessingFailed,
}

impl OgcExceptionCode {
    /// Exact OGC wire identifier for `exceptionCode` / `code` attributes.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OperationNotSupported => "OperationNotSupported",
            Self::MissingParameterValue => "MissingParameterValue",
            Self::InvalidParameterValue => "InvalidParameterValue",
            Self::VersionNegotiationFailed => "VersionNegotiationFailed",
            Self::InvalidUpdateSequence => "InvalidUpdateSequence",
            Self::OptionNotSupported => "OptionNotSupported",
            Self::NoApplicableCode => "NoApplicableCode",
            Self::InvalidFormat => "InvalidFormat",
            Self::InvalidCrs => "InvalidCRS",
            Self::LayerNotDefined => "LayerNotDefined",
            Self::StyleNotDefined => "StyleNotDefined",
            Self::LayerNotQueryable => "LayerNotQueryable",
            Self::InvalidPoint => "InvalidPoint",
            Self::CurrentUpdateSequence => "CurrentUpdateSequence",
            Self::MissingDimensionValue => "MissingDimensionValue",
            Self::InvalidDimensionValue => "InvalidDimensionValue",
            Self::OperationProcessingFailed => "OperationProcessingFailed",
        }
    }
}

/// RFC 7807 / RFC 9457 `application/problem+json` response representation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProblemDetails {
    #[serde(rename = "type")]
    pub problem_type: String,
    pub title: String,
    pub status: u16,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    pub code: ErrorCode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<Uuid>,
    #[serde(flatten, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Value>,
}

/// Unified domain & runtime error enum for GeoServer-RS.
#[derive(Debug, Error)]
pub enum GsError {
    #[error("missing required parameter '{locator}': {message}")]
    MissingParameter { locator: String, message: String },

    #[error("invalid parameter '{locator}': {message}")]
    InvalidParameter { locator: String, message: String },

    #[error("validation failed: {message}")]
    Validation {
        message: String,
        locator: Option<String>,
    },

    #[error("{entity} '{identifier}' not found")]
    NotFound { entity: String, identifier: String },

    #[error("conflict: {message}")]
    Conflict { message: String },

    #[error("precondition failed: {message}")]
    PreconditionFailed { message: String },

    #[error("authentication required: {message}")]
    Unauthorized { message: String },

    #[error("access denied: {message}")]
    Forbidden { message: String },

    #[error("unsupported format '{format}': {message}")]
    UnsupportedFormat { format: String, message: String },

    #[error("unsupported operation '{operation}': {message}")]
    UnsupportedOperation { operation: String, message: String },

    #[error("CRS error: {message}")]
    Crs {
        message: String,
        code: Option<String>,
    },

    #[error("filter/expression error: {message}")]
    Filter { message: String },

    #[error("style error: {message}")]
    Style { message: String },

    #[error("store error: {message}")]
    Store { message: String },

    #[error("query error: {message}")]
    Query { message: String },

    #[error("render error: {message}")]
    Render { message: String },

    #[error("security error: {message}")]
    Security { message: String },

    #[error("rate limit exceeded: {message}")]
    RateLimited { message: String },

    #[error("operation timed out: {message}")]
    Timeout { message: String },

    #[error("operation cancelled")]
    Cancelled,

    #[error("memory budget exceeded: requested {requested_bytes} bytes, available {available_bytes} bytes")]
    MemoryBudgetExceeded {
        requested_bytes: usize,
        available_bytes: usize,
    },

    #[error("payload too large: limit is {limit_bytes} bytes")]
    PayloadTooLarge { limit_bytes: u64 },

    #[error("cryptography error: {message}")]
    Crypto { message: String },

    #[error("configuration error: {message}")]
    Config { message: String },

    #[error("external service error: {message}")]
    ExternalService { message: String },

    #[error("internal error: {message}")]
    Internal { message: String },
}

impl GsError {
    /// Construct an `InvalidParameter` error.
    pub fn invalid_param(locator: impl Into<String>, message: impl Into<String>) -> Self {
        Self::InvalidParameter {
            locator: locator.into(),
            message: message.into(),
        }
    }

    /// Construct a `MissingParameter` error.
    pub fn missing_param(locator: impl Into<String>, message: impl Into<String>) -> Self {
        Self::MissingParameter {
            locator: locator.into(),
            message: message.into(),
        }
    }

    /// Construct a `NotFound` error.
    pub fn not_found(entity: impl Into<String>, identifier: impl Into<String>) -> Self {
        Self::NotFound {
            entity: entity.into(),
            identifier: identifier.into(),
        }
    }

    /// Construct an `Internal` error.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::Internal {
            message: message.into(),
        }
    }

    /// Return the canonical [`ErrorCode`] for this error.
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        match self {
            Self::MissingParameter { .. } => ErrorCode::MissingParameter,
            Self::InvalidParameter { .. } => ErrorCode::InvalidParameter,
            Self::Validation { .. } => ErrorCode::ValidationFailed,
            Self::NotFound { .. } => ErrorCode::NotFound,
            Self::Conflict { .. } => ErrorCode::Conflict,
            Self::PreconditionFailed { .. } => ErrorCode::PreconditionFailed,
            Self::Unauthorized { .. } => ErrorCode::Unauthorized,
            Self::Forbidden { .. } => ErrorCode::Forbidden,
            Self::UnsupportedFormat { .. } => ErrorCode::UnsupportedFormat,
            Self::UnsupportedOperation { .. } => ErrorCode::UnsupportedOperation,
            Self::Crs { .. } => ErrorCode::CrsError,
            Self::Filter { .. } => ErrorCode::FilterError,
            Self::Style { .. } => ErrorCode::StyleError,
            Self::Store { .. } => ErrorCode::StoreError,
            Self::Query { .. } => ErrorCode::QueryError,
            Self::Render { .. } => ErrorCode::RenderError,
            Self::Security { .. } => ErrorCode::SecurityError,
            Self::RateLimited { .. } => ErrorCode::RateLimited,
            Self::Timeout { .. } => ErrorCode::Timeout,
            Self::Cancelled => ErrorCode::Cancelled,
            Self::MemoryBudgetExceeded { .. } => ErrorCode::MemoryBudgetExceeded,
            Self::PayloadTooLarge { .. } => ErrorCode::PayloadTooLarge,
            Self::Crypto { .. } => ErrorCode::CryptoError,
            Self::Config { .. } => ErrorCode::ConfigError,
            Self::ExternalService { .. } => ErrorCode::ExternalServiceError,
            Self::Internal { .. } => ErrorCode::Internal,
        }
    }

    /// Return the optional parameter/field locator if applicable.
    #[must_use]
    pub fn locator(&self) -> Option<&str> {
        match self {
            Self::MissingParameter { locator, .. } | Self::InvalidParameter { locator, .. } => {
                Some(locator.as_str())
            }
            Self::Validation { locator, .. } => locator.as_deref(),
            Self::UnsupportedFormat { format, .. } => Some(format.as_str()),
            Self::UnsupportedOperation { operation, .. } => Some(operation.as_str()),
            Self::Crs { code, .. } => code.as_deref(),
            _ => None,
        }
    }

    /// Return the corresponding HTTP [`StatusCode`].
    #[must_use]
    pub const fn http_status(&self) -> StatusCode {
        self.code().http_status()
    }

    /// Return the corresponding [`OgcExceptionCode`].
    #[must_use]
    pub const fn ogc_code(&self) -> OgcExceptionCode {
        self.code().ogc_code()
    }

    /// Convert to an RFC 7807 [`ProblemDetails`] payload.
    #[must_use]
    pub fn to_problem_details(
        &self,
        request_id: Option<Uuid>,
        instance: Option<String>,
    ) -> ProblemDetails {
        let code = self.code();
        let status = self.http_status();
        ProblemDetails {
            problem_type: code.problem_type_uri().to_owned(),
            title: status
                .canonical_reason()
                .unwrap_or("Error")
                .to_owned(),
            status: status.as_u16(),
            detail: self.to_string(),
            instance,
            code,
            locator: self.locator().map(ToOwned::to_owned),
            request_id,
            extensions: BTreeMap::new(),
        }
    }

    /// Render an OGC OWS 1.1.0 / 2.0.0 `ExceptionReport` XML document.
    #[must_use]
    pub fn to_ows_exception_xml(&self, ows_version: &str) -> String {
        let ns = if ows_version.starts_with("2.") {
            "http://www.opengis.net/ows/2.0"
        } else {
            "http://www.opengis.net/ows/1.1"
        };
        let ver = if ows_version.starts_with("2.") {
            "2.0.0"
        } else {
            "1.1.0"
        };
        let locator_attr = match self.locator() {
            Some(loc) => format!(" locator=\"{}\"", xml_escape(loc)),
            None => String::new(),
        };
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <ows:ExceptionReport xmlns:ows=\"{ns}\" version=\"{ver}\">\n  \
               <ows:Exception exceptionCode=\"{code}\"{locator_attr}>\n    \
                 <ows:ExceptionText>{msg}</ows:ExceptionText>\n  \
               </ows:Exception>\n\
             </ows:ExceptionReport>",
            code = self.ogc_code().as_str(),
            msg = xml_escape(&self.to_string()),
        )
    }

    /// Render an OGC WMS 1.1.1 / 1.3.0 `ServiceExceptionReport` XML document.
    #[must_use]
    pub fn to_wms_exception_xml(&self, wms_version: &str) -> String {
        let is_130 = wms_version.starts_with("1.3");
        let locator_attr = match self.locator() {
            Some(loc) => format!(" locator=\"{}\"", xml_escape(loc)),
            None => String::new(),
        };
        if is_130 {
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                 <ServiceExceptionReport version=\"1.3.0\" xmlns=\"http://www.opengis.net/ogc\">\n  \
                   <ServiceException code=\"{code}\"{locator_attr}>{msg}</ServiceException>\n\
                 </ServiceExceptionReport>",
                code = self.ogc_code().as_str(),
                msg = xml_escape(&self.to_string()),
            )
        } else {
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                 <ServiceExceptionReport version=\"1.1.1\">\n  \
                   <ServiceException code=\"{code}\"{locator_attr}>{msg}</ServiceException>\n\
                 </ServiceExceptionReport>",
                code = self.ogc_code().as_str(),
                msg = xml_escape(&self.to_string()),
            )
        }
    }
}

/// Minimal XML text/attribute escaper preventing XML injection in exception reports.
#[must_use]
pub fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_errors_to_http_problem_and_ogc_xml() {
        let err = GsError::missing_param("LAYERS", "LAYERS parameter is required for GetMap");
        assert_eq!(err.http_status(), StatusCode::BAD_REQUEST);
        assert_eq!(err.ogc_code(), OgcExceptionCode::MissingParameterValue);

        let req_id = Uuid::now_v7();
        let prob = err.to_problem_details(Some(req_id), Some("/geoserver/wms".into()));
        assert_eq!(prob.status, 400);
        assert_eq!(prob.code, ErrorCode::MissingParameter);
        assert_eq!(prob.locator.as_deref(), Some("LAYERS"));
        assert_eq!(prob.request_id, Some(req_id));

        let ows_xml = err.to_ows_exception_xml("2.0.0");
        assert!(ows_xml.contains("http://www.opengis.net/ows/2.0"));
        assert!(ows_xml.contains("exceptionCode=\"MissingParameterValue\""));
        assert!(ows_xml.contains("locator=\"LAYERS\""));

        let wms_xml = err.to_wms_exception_xml("1.3.0");
        assert!(wms_xml.contains("ServiceExceptionReport version=\"1.3.0\""));
        assert!(wms_xml.contains("code=\"MissingParameterValue\""));
    }

    #[test]
    fn xml_escape_prevents_injection() {
        let err = GsError::invalid_param("BBOX", "bad <tag> & \"quote\"");
        let xml = err.to_ows_exception_xml("1.1.0");
        assert!(!xml.contains("<tag>"));
        assert!(xml.contains("&lt;tag&gt; &amp; &quot;quote&quot;"));
    }
}
