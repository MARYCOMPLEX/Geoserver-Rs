//! Core CRS data types shared across `gs-crs` modules.

use crate::axis::AxisOrder;
use crate::id::CrsRef;
use gs_kernel::{BBox2D, GsError, GsResult};
use serde::{Deserialize, Serialize};

/// Linear or angular coordinate unit (`CRS-16`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrsUnit {
    Degree,
    Metre,
    Foot,
    UsSurveyFoot,
}

impl CrsUnit {
    /// Returns `true` if this is an angular unit (`Degree`).
    #[must_use]
    pub const fn is_angular(self) -> bool {
        matches!(self, Self::Degree)
    }

    /// Returns `true` if this is a linear unit (`Metre`, `Foot`, `UsSurveyFoot`).
    #[must_use]
    pub const fn is_linear(self) -> bool {
        !self.is_angular()
    }

    /// Parse a unit name from EPSG registry JSON, PROJ, or WKT strings.
    pub fn parse(raw: &str) -> GsResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "degree" | "degrees" | "deg" => Ok(Self::Degree),
            "metre" | "meter" | "metres" | "meters" | "m" => Ok(Self::Metre),
            "foot" | "feet" | "ft" | "international_foot" | "international foot" => Ok(Self::Foot),
            "us_survey_foot"
            | "us survey foot"
            | "foot_us"
            | "us-ft"
            | "ftus"
            | "survey_foot" => Ok(Self::UsSurveyFoot),
            other => Err(GsError::Crs {
                message: format!("unsupported CRS unit '{other}'"),
                code: None,
            }),
        }
    }

    /// Canonical PROJ `+units=` value for linear units (`None` for angular degrees).
    #[must_use]
    pub const fn proj4_unit(self) -> Option<&'static str> {
        match self {
            Self::Degree => None,
            Self::Metre => Some("m"),
            Self::Foot => Some("ft"),
            Self::UsSurveyFoot => Some("us-ft"),
        }
    }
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
