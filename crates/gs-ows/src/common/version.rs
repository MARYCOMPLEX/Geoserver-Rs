//! OGC Service Version Negotiation (`OWS-04`, `OWS-12`, Decision D-14).
//!
//! Implements OGC Web Services Common 1.1.0 / 2.0.0 §7.3.2 version negotiation
//! (`AcceptVersions`, `VERSION`, default latest) and explicitly rejects WCS 1.0/1.1 per D-14.

use crate::OwsServiceType;
use gs_kernel::{GsError, GsResult};

/// Supported versions per service in descending preference order (latest first).
#[must_use]
pub const fn supported_versions(service: OwsServiceType) -> &'static [&'static str] {
    match service {
        OwsServiceType::Wms => &["1.3.0", "1.1.1"],
        OwsServiceType::Wfs => &["2.0.0", "1.1.0"],
        OwsServiceType::Wmts => &["1.0.0"],
        OwsServiceType::Wcs => &["2.0.1", "2.0.0"],
    }
}

/// Default version used when neither `VERSION` nor `ACCEPTVERSIONS` is supplied.
#[must_use]
pub const fn default_version(service: OwsServiceType) -> &'static str {
    supported_versions(service)[0]
}

/// Negotiate the effective protocol version for an OWS request.
///
/// - For `GetCapabilities`: honors `ACCEPTVERSIONS` (comma-separated, highest matching wins),
///   falling back to `VERSION` or the service's latest supported version.
/// - For WCS 1.0.x / 1.1.x: explicitly returns an error per Decision D-14.
/// - When `cite_strict` is true: non-`GetCapabilities` operations require an explicit `VERSION`.
pub fn negotiate_version(
    service: OwsServiceType,
    operation: &str,
    requested_version: Option<&str>,
    accept_versions: Option<&str>,
    cite_strict: bool,
) -> GsResult<String> {
    let supported = supported_versions(service);
    let is_capabilities = operation.eq_ignore_ascii_case("GetCapabilities");

    // 1. Handle AcceptVersions on GetCapabilities (OGC OWS Common §7.3.2)
    if is_capabilities {
        if let Some(raw_accept) = accept_versions.filter(|s| !s.trim().is_empty()) {
            let candidates: Vec<&str> = raw_accept
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            for cand in &candidates {
                if service == OwsServiceType::Wcs && is_excluded_wcs_1x(cand) {
                    continue;
                }
                if let Some(matched) = supported.iter().find(|&&v| v == *cand) {
                    return Ok((*matched).to_owned());
                }
            }
            return Err(GsError::InvalidParameter {
                locator: "AcceptVersions".to_owned(),
                message: format!(
                    "VersionNegotiationFailed: none of [{}] are supported by {:?} (supported: {})",
                    candidates.join(", "),
                    service,
                    supported.join(", ")
                ),
            });
        }
    }

    // 2. Explicit VERSION parameter
    if let Some(ver_raw) = requested_version.filter(|s| !s.trim().is_empty()) {
        let ver = ver_raw.trim();
        if service == OwsServiceType::Wcs && is_excluded_wcs_1x(ver) {
            return Err(GsError::InvalidParameter {
                locator: "VERSION".to_owned(),
                message: format!(
                    "WCS {ver} is excluded by architecture policy (D-14); only WCS 2.0.1 is supported"
                ),
            });
        }
        if let Some(matched) = supported.iter().find(|&&v| v == ver) {
            return Ok((*matched).to_owned());
        }
        if is_capabilities && !cite_strict {
            // Standard OGC GetCapabilities negotiation fallback: pick highest supported version
            // <= requested version, or lowest supported version if requested < lowest.
            if let Some(best) = best_supported_for_requested(supported, ver) {
                return Ok(best.to_owned());
            }
        }
        return Err(GsError::InvalidParameter {
            locator: "VERSION".to_owned(),
            message: format!(
                "unsupported {:?} version '{ver}'; supported versions: {}",
                service,
                supported.join(", ")
            ),
        });
    }

    // 3. Missing VERSION: CITE strict mode mandates explicit VERSION for non-GetCapabilities
    if cite_strict && !is_capabilities {
        return Err(GsError::MissingParameter {
            locator: "VERSION".to_owned(),
            message: format!(
                "VERSION parameter is required for {:?} {operation} in CITE strict mode",
                service
            ),
        });
    }

    Ok(default_version(service).to_owned())
}

#[must_use]
fn is_excluded_wcs_1x(ver: &str) -> bool {
    ver.starts_with("1.0") || ver.starts_with("1.1")
}

fn parse_semver_tuple(v: &str) -> Option<(u32, u32, u32)> {
    let mut parts = v.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

fn best_supported_for_requested<'a>(
    supported_desc: &[&'a str],
    requested: &str,
) -> Option<&'a str> {
    let req = parse_semver_tuple(requested)?;
    for &cand in supported_desc {
        if let Some(ct) = parse_semver_tuple(cand) {
            if ct <= req {
                return Some(cand);
            }
        }
    }
    supported_desc.last().copied()
}
