//! Canonical CRS identifier representation and OGC URI/URN parser (`CRS-03`).
//!
//! Clean-room implementation conforming to:
//! - OGC Name Type Specification (OGC 09-048r5)
//! - OGC WMS 1.3.0 §6.7.3 (`EPSG:4326`, `CRS:84`)
//! - OGC WFS 1.1.0 / 2.0.0 (`urn:ogc:def:crs:EPSG::4326`, `urn:x-ogc:def:crs:...`)
//! - OGC API Features Part 2 (`http://www.opengis.net/def/crs/OGC/1.3/CRS84`,
//!   `http://www.opengis.net/def/crs/EPSG/0/4326`)

use crate::vertical::{vertical_error, VerticalRejectionKind};
use gs_kernel::{GsError, GsResult};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Canonical CRS identifier reference (`CRS-03`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CrsRef {
    /// Authority code such as `"EPSG"` or `"OGC"`.
    pub authority: String,
    /// Code value such as `"4326"`, `"3857"`, `"4490"`, `"CRS84"`.
    pub code: String,
}

/// Syntactic format of a parsed CRS identifier, needed for protocol-aware axis-order resolution (`CRS-04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrsIdentifierFormat {
    /// Shorthand `AUTHORITY:CODE` such as `EPSG:4326`, `CRS:84`, or `OGC:CRS84`.
    AuthorityCode,
    /// OGC URN such as `urn:ogc:def:crs:EPSG::4326` or `urn:x-ogc:def:crs:EPSG:6.11.2:4326`.
    Urn,
    /// OGC HTTP(S) URI such as `http://www.opengis.net/def/crs/EPSG/0/4326`.
    HttpUri,
    /// Legacy OGC GML SRS URI such as `http://www.opengis.net/gml/srs/epsg.xml#4326`.
    GmlLegacyUri,
}

impl CrsIdentifierFormat {
    /// Returns `true` for modern OGC URN or HTTP URI identifiers that explicitly mandate
    /// EPSG/authority axis order in WFS 1.1/2.0 and OGC APIs.
    #[must_use]
    pub const fn mandates_authority_axis_order(self) -> bool {
        matches!(self, Self::Urn | Self::HttpUri)
    }
}

/// Detailed parse result retaining the canonical [`CrsRef`], original identifier syntax,
/// and optional authority version string.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ParsedCrsId {
    /// Normalized `AUTHORITY:CODE` reference.
    pub crs: CrsRef,
    /// Original syntactic form (`EPSG:4326` vs URN vs HTTP URI).
    pub format: CrsIdentifierFormat,
    /// Optional authority version extracted from URN/URI (e.g. `"1.3"`, `"0"`, `"9.9.1"`).
    pub version: Option<String>,
}

impl CrsRef {
    pub const EPSG_4326: &'static str = "EPSG:4326";
    pub const EPSG_3857: &'static str = "EPSG:3857";
    pub const EPSG_4490: &'static str = "EPSG:4490";
    pub const OGC_CRS84: &'static str = "OGC:CRS84";

    #[must_use]
    pub fn new(authority: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            authority: authority.into().to_ascii_uppercase(),
            code: code.into().to_ascii_uppercase(),
        }
    }

    #[must_use]
    pub fn epsg(code: u32) -> Self {
        Self {
            authority: "EPSG".to_owned(),
            code: code.to_string(),
        }
    }

    #[must_use]
    pub fn crs84() -> Self {
        Self::new("OGC", "CRS84")
    }

    /// Parse `EPSG:4326`, `CRS:84`, `OGC:CRS84`, `urn:ogc:def:crs:EPSG::4326`,
    /// `urn:x-ogc:def:crs:EPSG::4326`, `http://www.opengis.net/def/crs/EPSG/0/4326`,
    /// `https://www.opengis.net/def/crs/OGC/1.3/CRS84`, or
    /// `http://www.opengis.net/gml/srs/epsg.xml#4326`.
    pub fn parse(raw: &str) -> GsResult<Self> {
        Self::parse_detailed(raw).map(|parsed| parsed.crs)
    }

    /// Parse a CRS identifier and preserve its wire format and optional version for
    /// protocol-aware axis-order determination (`CRS-03`, `CRS-04`).
    pub fn parse_detailed(raw: &str) -> GsResult<ParsedCrsId> {
        let s = raw.trim();
        if s.is_empty() {
            return Err(GsError::Crs {
                message: "CRS identifier cannot be empty".to_owned(),
                code: None,
            });
        }

        // Explicitly reject OGC compound CRS URIs / URNs (e.g. horizontal + vertical) per CRS-18.
        let lower = s.to_ascii_lowercase();
        if lower.contains("/def/crs-compound")
            || lower.starts_with("urn:ogc:def:crs,")
            || lower.starts_with("urn:x-ogc:def:crs,")
        {
            return Err(vertical_error(
                VerticalRejectionKind::CompoundCrs,
                s,
                format!("compound CRS identifier '{s}' combines multiple coordinate systems"),
            ));
        }

        // 1. OGC HTTP / HTTPS URI: http(s)://.../def/crs/{authority}/{version}/{code}
        if let Some(pos) = lower.find("/def/crs/") {
            let rest = &s[pos + "/def/crs/".len()..];
            let rest = rest.trim_end_matches('/');
            let parts: Vec<&str> = rest.split('/').collect();
            if parts.len() == 3 && !parts[0].is_empty() && !parts[2].is_empty() {
                let version = (!parts[1].is_empty()).then(|| parts[1].to_owned());
                let crs = normalize_authority_code(parts[0], parts[2], raw)?;
                return Ok(ParsedCrsId {
                    crs,
                    format: CrsIdentifierFormat::HttpUri,
                    version,
                });
            }
            return Err(unrecognized_crs_err(raw));
        }

        // 2. Legacy GML SRS HTTP URI: http(s)://www.opengis.net/gml/srs/epsg.xml#4326
        if let Some(pos) = lower.find("/gml/srs/") {
            let rest = &s[pos + "/gml/srs/".len()..];
            if let Some((file_part, code)) = rest.split_once('#') {
                let auth = file_part
                    .strip_suffix(".xml")
                    .or_else(|| file_part.strip_suffix(".XML"))
                    .unwrap_or(file_part);
                if !auth.is_empty() && !code.is_empty() {
                    let crs = normalize_authority_code(auth, code, raw)?;
                    return Ok(ParsedCrsId {
                        crs,
                        format: CrsIdentifierFormat::GmlLegacyUri,
                        version: None,
                    });
                }
            }
            return Err(unrecognized_crs_err(raw));
        }

        // 3. OGC URN: urn:ogc:def:crs:{authority}:{version}:{code} or urn:x-ogc:def:crs:...
        if let Some(rest) = strip_prefix_ignore_ascii_case(s, "urn:ogc:def:crs:")
            .or_else(|| strip_prefix_ignore_ascii_case(s, "urn:x-ogc:def:crs:"))
        {
            let parts: Vec<&str> = rest.split(':').collect();
            // Standard OGC URN has 3 segments: authority:version:code (version may be empty `::`)
            // Some legacy URNs omit version segment: authority:code
            match parts.as_slice() {
                [auth, ver, code] if !auth.is_empty() && !code.is_empty() => {
                    let version = (!ver.is_empty()).then(|| (*ver).to_owned());
                    let crs = normalize_authority_code(auth, code, raw)?;
                    return Ok(ParsedCrsId {
                        crs,
                        format: CrsIdentifierFormat::Urn,
                        version,
                    });
                }
                [auth, code] if !auth.is_empty() && !code.is_empty() => {
                    let crs = normalize_authority_code(auth, code, raw)?;
                    return Ok(ParsedCrsId {
                        crs,
                        format: CrsIdentifierFormat::Urn,
                        version: None,
                    });
                }
                _ => return Err(unrecognized_crs_err(raw)),
            }
        }

        // Reject arbitrary HTTP/HTTPS/other scheme URLs that did not match OGC CRS patterns.
        if s.contains("://") {
            return Err(unrecognized_crs_err(raw));
        }

        // 4. Bare CRS84 / CRS84h aliases
        if s.eq_ignore_ascii_case("CRS84") {
            return Ok(ParsedCrsId {
                crs: Self::crs84(),
                format: CrsIdentifierFormat::AuthorityCode,
                version: None,
            });
        }
        if s.eq_ignore_ascii_case("CRS84h") {
            return Ok(ParsedCrsId {
                crs: Self::new("OGC", "CRS84h"),
                format: CrsIdentifierFormat::AuthorityCode,
                version: None,
            });
        }

        // 5. Shorthand AUTHORITY:CODE (e.g. EPSG:4326, CRS:84, OGC:CRS84, USER:100001)
        if let Some((auth, code)) = s.split_once(':') {
            if !auth.is_empty() && !code.is_empty() && !code.contains(':') {
                let crs = normalize_authority_code(auth, code, raw)?;
                return Ok(ParsedCrsId {
                    crs,
                    format: CrsIdentifierFormat::AuthorityCode,
                    version: None,
                });
            }
        }

        Err(unrecognized_crs_err(raw))
    }

    /// Canonical `AUTHORITY:CODE` string.
    #[must_use]
    pub fn as_auth_code(&self) -> String {
        format!("{}:{}", self.authority, self.code)
    }

    /// Numeric EPSG code if this is an EPSG identifier.
    #[must_use]
    pub fn epsg_code(&self) -> Option<u32> {
        if self.authority == "EPSG" {
            self.code.parse().ok()
        } else {
            None
        }
    }

    /// Returns `true` if this reference identifies WGS 84 lon-lat (`OGC:CRS84` or `CRS:84`).
    #[must_use]
    pub fn is_crs84(&self) -> bool {
        (self.authority == "OGC" && self.code == "CRS84")
            || (self.authority == "CRS" && self.code == "84")
    }

    /// Format as an OGC URN (e.g. `urn:ogc:def:crs:EPSG::4326` or `urn:ogc:def:crs:OGC:1.3:CRS84`).
    #[must_use]
    pub fn to_urn(&self) -> String {
        if self.is_crs84() {
            "urn:ogc:def:crs:OGC:1.3:CRS84".to_owned()
        } else {
            format!("urn:ogc:def:crs:{}::{}", self.authority, self.code)
        }
    }

    /// Format as an OGC HTTP URI (e.g. `http://www.opengis.net/def/crs/EPSG/0/4326` or
    /// `http://www.opengis.net/def/crs/OGC/1.3/CRS84`).
    #[must_use]
    pub fn to_http_uri(&self) -> String {
        if self.is_crs84() {
            "http://www.opengis.net/def/crs/OGC/1.3/CRS84".to_owned()
        } else {
            format!(
                "http://www.opengis.net/def/crs/{}/0/{}",
                self.authority, self.code
            )
        }
    }

    /// Format as a legacy GML SRS name URI (e.g. `http://www.opengis.net/gml/srs/epsg.xml#4326`).
    #[must_use]
    pub fn to_gml_srs_name(&self) -> String {
        if self.is_crs84() {
            self.to_http_uri()
        } else {
            format!(
                "http://www.opengis.net/gml/srs/{}.xml#{}",
                self.authority.to_ascii_lowercase(),
                self.code
            )
        }
    }
}

impl fmt::Display for CrsRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.authority, self.code)
    }
}

impl FromStr for CrsRef {
    type Err = GsError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

fn normalize_authority_code(auth: &str, code: &str, raw: &str) -> GsResult<CrsRef> {
    let auth_trim = auth.trim();
    let code_trim = code.trim();

    if !is_valid_authority(auth_trim) || !is_valid_code(code_trim) {
        return Err(unrecognized_crs_err(raw));
    }

    // Normalize CRS:84 and OGC:CRS84 to canonical OGC:CRS84.
    if (auth_trim.eq_ignore_ascii_case("CRS") && code_trim == "84")
        || (auth_trim.eq_ignore_ascii_case("OGC") && code_trim.eq_ignore_ascii_case("CRS84"))
    {
        return Ok(CrsRef::crs84());
    }

    // Normalize CRS:84h / OGC:CRS84h to canonical OGC:CRS84H (detected as 3D by vertical guard).
    if (auth_trim.eq_ignore_ascii_case("CRS") && code_trim.eq_ignore_ascii_case("84h"))
        || (auth_trim.eq_ignore_ascii_case("OGC") && code_trim.eq_ignore_ascii_case("CRS84h"))
    {
        return Ok(CrsRef::new("OGC", "CRS84H"));
    }

    Ok(CrsRef::new(auth_trim, code_trim))
}

fn is_valid_authority(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_valid_code(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let prefix_len = prefix.len();
    if s.len() >= prefix_len && s[..prefix_len].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix_len..])
    } else {
        None
    }
}

fn unrecognized_crs_err(raw: &str) -> GsError {
    GsError::Crs {
        message: format!("unrecognized CRS identifier '{raw}'"),
        code: Some(raw.to_owned()),
    }
}
