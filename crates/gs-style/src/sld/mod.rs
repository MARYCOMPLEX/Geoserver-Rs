//! Clean-room OGC SLD 1.0 & Symbology Encoding 1.1 compiler and ZIP bundler (`SLD-01`..`SLD-12`).

pub mod dom;
pub mod filter;
pub mod package;
pub mod parser;
pub mod writer;

pub use dom::SldSecurityLimits;
pub use package::{pack_sld_zip, unpack_sld_zip, SldPackage, SldZipLimits};
pub use parser::parse_sld_with_limits;
pub use writer::emit_sld;

use crate::{ConversionReport, StyleFormat, StyleIR};
use gs_kernel::GsResult;

/// Parse an OGC SLD 1.0 or SE 1.1 XML document using default [`SldSecurityLimits`].
pub fn parse_sld(xml: &str) -> GsResult<(StyleIR, ConversionReport)> {
    parse_sld_with_limits(xml, None, &SldSecurityLimits::default())
}

/// Parse an OGC SLD 1.0 or SE 1.1 XML document with a format hint (`Sld10` or `Sld11`).
pub fn parse_sld_as(xml: &str, format: StyleFormat) -> GsResult<(StyleIR, ConversionReport)> {
    parse_sld_with_limits(xml, Some(format), &SldSecurityLimits::default())
}
