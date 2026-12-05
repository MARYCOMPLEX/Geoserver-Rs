//! Multi-dialect filter parsers (`EXP-02`..`EXP-07`, `EXP-20`).

pub mod json;
pub mod text;
pub mod xml;

use crate::ast::{Expr, FilterDialect, ParserLimits};
use gs_kernel::GsResult;

/// Parse a filter expression in the specified [`FilterDialect`] using custom [`ParserLimits`].
pub fn parse_with_limits(
    dialect: FilterDialect,
    input: &str,
    limits: &ParserLimits,
) -> GsResult<Expr> {
    match dialect {
        FilterDialect::Cql | FilterDialect::Ecql | FilterDialect::Cql2Text => {
            text::parse_text(input, dialect, limits)
        }
        FilterDialect::Cql2Json => json::parse_cql2_json(input, limits),
        FilterDialect::Fes10Xml | FilterDialect::Fes11Xml | FilterDialect::Fes20Xml => {
            xml::parse_fes_xml(input, dialect, limits)
        }
    }
}
