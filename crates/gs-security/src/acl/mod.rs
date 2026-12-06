//! GeoFence-grade stream-level spatial/data ACL engine (`ACL-01`..`ACL-15`, `API-12`, `TILE-18`).

pub mod area;
pub mod cql_parser;
pub mod engine;
pub mod roles;

pub use area::{
    apply_allowed_area_mask, clip_geometry_to_allowed_area, geometry_within_allowed_area,
    intersect_allowed_areas, parse_allowed_area, rasterize_allowed_area_mask,
    reproject_area_if_needed, to_multipolygon,
};
pub use cql_parser::{
    evaluate_boolean_expr, parse_cql2_filter, MAX_ACL_CQL_DEPTH, MAX_ACL_CQL_NODES,
};
pub use engine::{
    compute_acl_cache_key, decision_to_access_error, visible_in_capabilities, AclRuleTrace,
    AclTestReport, AdminPathAcl, AdminPathDecision, AdminPathRule, AnonymousPolicy,
    DefaultAclEngine, QueryRewriter,
};
pub use roles::{builtin_roles, GroupDefinition, RoleDefinition, RoleHierarchy};
