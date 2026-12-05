//! GeoServer-RS Coordinate Reference Systems (`gs-crs`).
//!
//! Clean-room implementation based on OGC Topic 2 / ISO 19111, OGC WMS 1.3.0 §6.7.3,
//! WFS 2.0, WCS 2.0, and OGC API CRS specifications.

use geo_types::{Coord, Geometry};
use gs_kernel::{BBox2D, GsResult};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Canonical CRS identifier reference (`CRS-03`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CrsRef {
    /// Authority code such as `"EPSG"` or `"OGC"`.
    pub authority: String,
    /// Code value such as `"4326"`, `"3857"`, `"4490"`, `"CRS84"`.
    pub code: String,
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

    /// Parse `EPSG:4326`, `CRS:84`, `urn:ogc:def:crs:EPSG::4326`, or `http://www.opengis.net/def/crs/EPSG/0/4326`.
    pub fn parse(raw: &str) -> GsResult<Self> {
        let s = raw.trim();
        if s.eq_ignore_ascii_case("CRS:84")
            || s.eq_ignore_ascii_case("OGC:CRS84")
            || s.ends_with("/CRS84")
            || s.ends_with(":CRS84")
        {
            return Ok(Self::crs84());
        }
        if let Some(rest) = s.strip_prefix("urn:ogc:def:crs:") {
            let parts: Vec<&str> = rest.split(':').collect();
            if parts.len() >= 3 {
                return Ok(Self::new(parts[0], parts[parts.len() - 1]));
            }
        }
        if let Some(pos) = s.find("/def/crs/") {
            let rest = &s[pos + "/def/crs/".len()..];
            let parts: Vec<&str> = rest.split('/').collect();
            if parts.len() >= 3 {
                return Ok(Self::new(parts[0], parts[parts.len() - 1]));
            }
        }
        if let Some((auth, code)) = s.split_once(':') {
            if !auth.is_empty() && !code.is_empty() {
                return Ok(Self::new(auth, code));
            }
        }
        Err(gs_kernel::GsError::Crs {
            message: format!("unrecognized CRS identifier '{raw}'"),
            code: Some(raw.to_owned()),
        })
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
}

impl fmt::Display for CrsRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.authority, self.code)
    }
}

/// Axis order semantics (`CRS-04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum AxisOrder {
    /// Easting/Northing or Longitude/Latitude (`X, Y`).
    En,
    /// Northing/Easting or Latitude/Longitude (`Y, X`, e.g. EPSG:4326 in WMS 1.3.0).
    Ne,
}

/// Linear or angular coordinate unit (`CRS-16`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrsUnit {
    Degree,
    Metre,
    Foot,
    UsSurveyFoot,
}

/// Full CRS entry stored in the embedded EPSG + user projection registry (`CRS-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CrsDefinition {
    pub crs: CrsRef,
    pub name: String,
    pub proj4: String,
    pub axis_order: AxisOrder,
    pub unit: CrsUnit,
    pub area_bbox: Option<BBox2D>,
    pub is_geographic: bool,
}

/// Coordinate transformation contract (`CRS-09`, `CRS-10`).
pub trait CoordTransform: Send + Sync {
    fn source_crs(&self) -> &CrsRef;
    fn target_crs(&self) -> &CrsRef;
    fn transform_coord(&self, coord: Coord<f64>) -> GsResult<Coord<f64>>;
    fn transform_bbox(&self, bbox: BBox2D) -> GsResult<BBox2D>;
    fn transform_geometry(&self, geom: &Geometry<f64>) -> GsResult<Geometry<f64>>;
}

/// Registry contract for resolving CRS definitions and building cached transforms (`CRS-01`..`CRS-19`).
pub trait CrsRegistry: Send + Sync {
    fn lookup(&self, crs: &CrsRef) -> GsResult<CrsDefinition>;
    fn search(&self, query: &str, limit: usize) -> Vec<CrsDefinition>;
    fn transform(&self, source: &CrsRef, target: &CrsRef) -> GsResult<std::sync::Arc<dyn CoordTransform>>;
}
