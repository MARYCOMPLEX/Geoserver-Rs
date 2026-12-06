//! OWS Common Layer (`OWS-01`..`OWS-14`):
//! KVP & XML POST parsing, version negotiation, exception reports,
//! virtual service router, proxy URL builder, and shared Capabilities metadata.

pub mod capabilities;
pub mod exception;
pub mod kvp;
pub mod router;
pub mod url_builder;
pub mod version;
pub mod xml;

pub use capabilities::{
    capabilities_xml_response, check_update_sequence, enforce_layer_acl, layer_in_scope,
    layer_visible_in_capabilities, resolve_preferred_language, scoped_layer_name, select_localized,
};
pub use exception::{format_exception_response, ExceptionFormat};
pub use kvp::{
    parse_dimensions, parse_env_param, parse_filter_expr, parse_semicolon_kv, ParsedKvp,
};
pub use router::{build_ows_router, InjectedPrincipal};
pub use url_builder::PublicUrlBuilder;
pub use version::{default_version, negotiate_version, supported_versions};
pub use xml::{parse_service_name, parse_xml_post_envelope, ParsedXmlEnvelope};
