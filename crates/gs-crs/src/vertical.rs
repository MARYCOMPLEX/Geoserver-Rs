//! Explicit 3D and vertical datum detection & rejection (`CRS-18`, Risk R1).
//!
//! `proj4rs` performs strictly 2D horizontal transformations and does not support
//! geoid models, orthometric height conversions, or 3D/compound CRS pipelines.
//! Per architecture decision R1 (`CRS-18`), any vertical datum, geocentric 3D,
//! geographic 3D, or compound horizontal+vertical CRS request MUST fail with an
//! explicit [`GsError::Crs`] error rather than silently ignoring the Z axis.

use crate::id::CrsRef;
use gs_kernel::{GsError, GsResult};
use serde::{Deserialize, Serialize};

/// Categorized reason why a CRS or transformation request was rejected as 3D/vertical.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerticalRejectionKind {
    /// Known vertical datum CRS (e.g. EGM96 `EPSG:5773`, NAVD88 `EPSG:5703`, Yellow Sea `EPSG:5737`).
    VerticalDatum,
    /// Known 3D geographic CRS with ellipsoidal height (e.g. `EPSG:4979`, `EPSG:4480`, `OGC:CRS84h`).
    Geographic3D,
    /// Known 3D geocentric Cartesian CRS (e.g. `EPSG:4978`, `EPSG:4479`).
    Geocentric3D,
    /// Compound CRS combining horizontal + vertical/parametric/temporal axes (e.g. `EPSG:7405`, `EPSG:9518`).
    CompoundCrs,
    /// PROJ string containing vertical/geocentric directives (`+geoidgrids`, `+vunits`, `+vto_meter`, `+proj=geocent`, `+proj=vgridshift`).
    VerticalProjDirective,
    /// WKT1 or WKT2 representation containing `VERT_CS`, `COMPD_CS`, `GEOCCS`, `VERTCRS`, `COMPOUNDCRS`, or 3-axis `CS[...,3]`.
    VerticalWktDefinition,
    /// Explicit 3D coordinate transformation request.
    Explicit3DTransform,
}

/// Known EPSG codes representing 3D geographic CRSs (lat, lon, ellipsoidal height).
const GEOGRAPHIC_3D_EPSG_CODES: &[u32] = &[
    4480, // CGCS2000 3D
    4937, // ETRS89 3D
    4957, // NAD83 3D
    4979, // WGS 84 3D
    4985, // WGS 72 3D
    6319, // NAD83(2011) 3D
    7789, // ITRF2014 geocentric (also listed below)
    7912, // ITRF2014 3D
    9989, // ITRF2020 3D
];

/// Known EPSG codes representing 3D geocentric (ECEF Cartesian) CRSs.
const GEOCENTRIC_3D_EPSG_CODES: &[u32] = &[
    4479, // CGCS2000 geocentric
    4936, // ETRS89 geocentric
    4956, // NAD83 geocentric
    4978, // WGS 84 geocentric
    4984, // WGS 72 geocentric
    6317, // NAD83(2011) geocentric
    7789, // ITRF2014 geocentric
    9988, // ITRF2020 geocentric
];

/// Known EPSG codes representing 1D vertical datum CRSs.
const VERTICAL_DATUM_EPSG_CODES: &[u32] = &[
    3855, // EGM2008 height
    5621, // EVRF2007 height
    5701, // ODN height (UK)
    5702, // NGVD29 height
    5703, // NAVD88 height
    5709, // NAP height (Netherlands)
    5711, // AHD height (Australia)
    5714, // MSL height
    5715, // MSL depth
    5720, // IGN69 height (France)
    5736, // Yellow Sea 1956 height (China)
    5737, // Yellow Sea 1985 height (China)
    5773, // EGM96 height
    5778, // EVRF2000 height
    5783, // DHHN92 height (Germany)
    6695, // JGD2011 (vertical) height
    7837, // DHHN2016 height
    8228, // NAVD88 height (ftUS)
    9389, // EVRF2019 height
];

/// Known EPSG codes representing compound (horizontal + vertical) CRSs.
const COMPOUND_EPSG_CODES: &[u32] = &[
    5498, // NAD83 + NAVD88 height
    6349, // NAD83(2011) + NAVD88 height
    7405, // OSGB36 / British National Grid + ODN height
    7415, // Amersfoort / RD New + NAP height
    7423, // ETRS89 + EVRF2000 height
    9518, // WGS 84 + EGM2008 height
    9707, // WGS 84 + EGM96 height
];

/// Classify an EPSG code if it is a known vertical, 3D geographic, 3D geocentric, or compound CRS.
#[must_use]
pub fn classify_vertical_or_3d_epsg(code: u32) -> Option<VerticalRejectionKind> {
    if VERTICAL_DATUM_EPSG_CODES.contains(&code) {
        Some(VerticalRejectionKind::VerticalDatum)
    } else if COMPOUND_EPSG_CODES.contains(&code) {
        Some(VerticalRejectionKind::CompoundCrs)
    } else if GEOCENTRIC_3D_EPSG_CODES.contains(&code) {
        Some(VerticalRejectionKind::Geocentric3D)
    } else if GEOGRAPHIC_3D_EPSG_CODES.contains(&code) {
        Some(VerticalRejectionKind::Geographic3D)
    } else {
        None
    }
}

/// Returns `true` if the numeric EPSG code is a known vertical, 3D, or compound CRS.
#[must_use]
pub fn is_vertical_or_3d_epsg(code: u32) -> bool {
    classify_vertical_or_3d_epsg(code).is_some()
}

/// Validate that a [`CrsRef`] does not refer to a 3D, vertical, or compound CRS (`CRS-18`).
pub fn validate_2d_crs_ref(crs: &CrsRef) -> GsResult<()> {
    // OGC CRS84h (WGS 84 lon-lat + ellipsoidal height)
    if (crs.authority == "OGC" || crs.authority == "CRS")
        && (crs.code.eq_ignore_ascii_case("CRS84H") || crs.code.eq_ignore_ascii_case("84H"))
    {
        return Err(vertical_error(
            VerticalRejectionKind::Geographic3D,
            &crs.as_auth_code(),
            "OGC CRS84h includes a 3D ellipsoidal height axis",
        ));
    }

    if let Some(code) = crs.epsg_code() {
        if let Some(kind) = classify_vertical_or_3d_epsg(code) {
            return Err(vertical_error(
                kind,
                &crs.as_auth_code(),
                match kind {
                    VerticalRejectionKind::VerticalDatum => {
                        "vertical datum CRS requires geoid/orthometric height shifts"
                    }
                    VerticalRejectionKind::Geographic3D => {
                        "3D geographic CRS includes an ellipsoidal height axis"
                    }
                    VerticalRejectionKind::Geocentric3D => {
                        "3D geocentric Cartesian CRS (X, Y, Z) is outside 2D pipeline scope"
                    }
                    VerticalRejectionKind::CompoundCrs => {
                        "compound horizontal+vertical CRS requires vertical datum support"
                    }
                    _ => "3D/vertical CRS is unsupported",
                },
            ));
        }
    }

    Ok(())
}

/// Validate that a PROJ.4 definition string does not request vertical datum shifts or 3D geocentric mode (`CRS-18`).
pub fn validate_2d_proj4(proj4: &str) -> GsResult<()> {
    for token in proj4.split_whitespace() {
        let stripped = token.strip_prefix('+').unwrap_or(token);
        let (key, val) = stripped
            .split_once('=')
            .map_or((stripped, ""), |(k, v)| (k, v));

        let key_lower = key.to_ascii_lowercase();
        let val_lower = val.to_ascii_lowercase();

        if matches!(
            key_lower.as_str(),
            "geoidgrids" | "vunits" | "vto_meter" | "vdatum" | "vgridshift"
        ) {
            return Err(vertical_error(
                VerticalRejectionKind::VerticalProjDirective,
                token,
                format!("PROJ directive '{token}' requests vertical datum/height processing"),
            ));
        }

        if key_lower == "proj"
            && matches!(
                val_lower.as_str(),
                "geocent" | "cart" | "vgridshift" | "vertoffset_shift" | "deformation"
            )
        {
            return Err(vertical_error(
                VerticalRejectionKind::VerticalProjDirective,
                token,
                format!("PROJ projection '{token}' is a 3D/vertical operation"),
            ));
        }
    }

    Ok(())
}

/// Validate that a WKT1 or WKT2 string does not define a vertical, geocentric, compound, or 3D CRS (`CRS-18`).
pub fn validate_2d_wkt(wkt: &str) -> GsResult<()> {
    let upper = wkt.to_ascii_uppercase();
    let trimmed = upper.trim_start();

    // Check top-level or embedded vertical/compound/geocentric WKT keywords.
    const FORBIDDEN_KEYWORDS: &[(&str, VerticalRejectionKind, &str)] = &[
        (
            "COMPD_CS",
            VerticalRejectionKind::CompoundCrs,
            "WKT1 COMPD_CS compound horizontal+vertical CRS",
        ),
        (
            "VERT_CS",
            VerticalRejectionKind::VerticalDatum,
            "WKT1 VERT_CS vertical CRS",
        ),
        (
            "VERT_DATUM",
            VerticalRejectionKind::VerticalDatum,
            "WKT1 VERT_DATUM vertical datum",
        ),
        (
            "GEOCCS",
            VerticalRejectionKind::Geocentric3D,
            "WKT1 GEOCCS 3D geocentric CRS",
        ),
        (
            "COMPOUNDCRS",
            VerticalRejectionKind::CompoundCrs,
            "WKT2 COMPOUNDCRS compound horizontal+vertical CRS",
        ),
        (
            "VERTCRS",
            VerticalRejectionKind::VerticalDatum,
            "WKT2 VERTCRS vertical CRS",
        ),
        (
            "VERTICALCRS",
            VerticalRejectionKind::VerticalDatum,
            "WKT2 VERTICALCRS vertical CRS",
        ),
        (
            "VDATUM",
            VerticalRejectionKind::VerticalDatum,
            "WKT2 VDATUM vertical datum",
        ),
        (
            "VERTICALDATUM",
            VerticalRejectionKind::VerticalDatum,
            "WKT2 VERTICALDATUM vertical datum",
        ),
        (
            "GEOGRAPHIC3DCRS",
            VerticalRejectionKind::Geographic3D,
            "WKT2 GEOGRAPHIC3DCRS 3D geographic CRS",
        ),
        (
            "GEOCENTRICCRS",
            VerticalRejectionKind::Geocentric3D,
            "WKT2 GEOCENTRICCRS 3D geocentric CRS",
        ),
    ];

    for (kw, kind, desc) in FORBIDDEN_KEYWORDS {
        if has_wkt_keyword(trimmed, kw) {
            return Err(vertical_error(*kind, kw, *desc));
        }
    }

    // Detect WKT2 3-axis coordinate systems: CS[ellipsoidal,3] or CS[Cartesian,3] or CS[vertical,1]
    if has_3d_or_vertical_wkt2_cs(trimmed) {
        return Err(vertical_error(
            VerticalRejectionKind::VerticalWktDefinition,
            "CS",
            "WKT2 coordinate system declares 3D or vertical axes",
        ));
    }

    Ok(())
}

/// Check if an uppercase WKT string contains a keyword immediately followed by `[` or `(`
/// (and NOT inside a quoted string, and preceded by a non-alphanumeric boundary).
fn has_wkt_keyword(upper_wkt: &str, keyword: &str) -> bool {
    let bytes = upper_wkt.as_bytes();
    let kw_bytes = keyword.as_bytes();
    let mut in_quotes = false;
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'"' {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }
        if !in_quotes && bytes[i..].starts_with(kw_bytes) {
            let boundary_before =
                i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let mut after = i + kw_bytes.len();
            while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                after += 1;
            }
            let bracket_after =
                after < bytes.len() && (bytes[after] == b'[' || bytes[after] == b'(');
            if boundary_before && bracket_after {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Detect WKT2 `CS[ellipsoidal, 3]`, `CS[Cartesian, 3]`, or `CS[vertical, ...]`.
fn has_3d_or_vertical_wkt2_cs(upper_wkt: &str) -> bool {
    let bytes = upper_wkt.as_bytes();
    let mut in_quotes = false;
    let mut i = 0;

    while i + 3 < bytes.len() {
        if bytes[i] == b'"' {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }
        if !in_quotes && bytes[i..].starts_with(b"CS") {
            let boundary_before =
                i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if boundary_before && j < bytes.len() && (bytes[j] == b'[' || bytes[j] == b'(') {
                let close = if bytes[j] == b'[' { b']' } else { b')' };
                if let Some(rel_end) = bytes[j + 1..].iter().position(|&b| b == close) {
                    let inner = &upper_wkt[j + 1..j + 1 + rel_end];
                    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
                    if parts.first().copied() == Some("VERTICAL") {
                        return true;
                    }
                    if parts
                        .get(1)
                        .and_then(|s| s.parse::<u32>().ok())
                        .is_some_and(|dim| dim >= 3)
                    {
                        return true;
                    }
                }
            }
        }
        i += 1;
    }
    false
}

/// Build an explicit `GsError::Crs` rejecting vertical datum or 3D transformation requests.
#[must_use]
pub fn vertical_error(
    kind: VerticalRejectionKind,
    identifier: &str,
    detail: impl AsRef<str>,
) -> GsError {
    GsError::Crs {
        message: format!(
            "unsupported 3D/vertical CRS transformation ({kind:?}): {} — GeoServer-RS uses 2D horizontal projection (proj4rs) and refuses to silently ignore vertical datums or 3D heights",
            detail.as_ref()
        ),
        code: Some(identifier.to_owned()),
    }
}

/// Explicit rejection helper for 3D coordinate transformation calls (`CRS-18`).
pub fn reject_3d_transform(source: &CrsRef, target: &CrsRef) -> GsError {
    vertical_error(
        VerticalRejectionKind::Explicit3DTransform,
        &format!("{}->{}", source.as_auth_code(), target.as_auth_code()),
        format!(
            "3D coordinate transformation from {} to {} is not supported",
            source.as_auth_code(),
            target.as_auth_code()
        ),
    )
}
