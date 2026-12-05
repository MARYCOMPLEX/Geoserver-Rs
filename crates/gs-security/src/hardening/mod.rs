//! Web security hardening guards (`SEC-04`..`SEC-12`, `R14`, `R16`).

pub mod headers;
pub mod limits;
pub mod path_guard;
pub mod redaction;
pub mod sql_view;
pub mod ssrf;

pub use headers::{
    apply_security_headers, HstsConfig, SecurityHeadersConfig, SecurityHeadersLayer,
    SecurityHeadersService,
};
pub use limits::{
    validate_json_depth, validate_upload_metadata, validate_xml_payload_safe, ParserLimitsConfig,
};
pub use path_guard::{LocalPathGuard, LocalPathGuardConfig};
pub use redaction::LogRedactor;
pub use sql_view::{
    SqlViewParamSpec, SqlViewParamValidator, ValidatedSqlViewParams, DEFAULT_MAX_VIEWPARAM_LEN,
};
pub use ssrf::{is_forbidden_ip, DefaultOutboundUrlGuard, SsrfConfig};
