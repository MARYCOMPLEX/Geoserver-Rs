//! WKT1 (OGC 01-009 & ESRI `.prj` dialect) and WKT2 (ISO 19162:2015/2019) parser,
//! PROJ.4 converter, and WKT1/WKT2 emitter (`CRS-05`, `CRS-06`, `CRS-07`, `CRS-08`).
//!
//! Clean-room implementation built strictly from:
//! - OGC Coordinate Transformation Services (OGC 01-009, WKT1)
//! - ISO 19162:2015 / ISO 19162:2019 (OGC 18-010r7, WKT2)
//! - PROJ.4 cartographic projection parameter specification

use crate::axis::AxisOrder;
use crate::id::CrsRef;
use crate::scale::{METERS_PER_FOOT, METERS_PER_US_SURVEY_FOOT};
use crate::types::{CrsDefinition, CrsUnit};
use crate::vertical::validate_2d_wkt;
use gs_kernel::{BBox2D, GsError, GsResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Maximum nesting depth allowed when parsing WKT trees (prevents DoS stack overflow).
const MAX_WKT_DEPTH: usize = 64;

/// Detected WKT grammar version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WktVersion {
    /// OGC 01-009 / ESRI `.prj` WKT1 (`GEOGCS` / `PROJCS`).
    Wkt1,
    /// ISO 19162 WKT2 (`GEOGCRS` / `GEODCRS` / `PROJCRS` / `PROJECTEDCRS`).
    Wkt2,
}

/// Structured output of parsing a WKT1 or WKT2 CRS definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedWktCrs {
    pub version: WktVersion,
    pub name: String,
    pub crs: Option<CrsRef>,
    pub proj4: String,
    pub axis_order: AxisOrder,
    pub unit: CrsUnit,
    pub area_bbox: Option<BBox2D>,
    pub is_geographic: bool,
}

impl ParsedWktCrs {
    /// Convert into a [`CrsDefinition`], falling back to `fallback_crs` if the WKT
    /// did not embed an `AUTHORITY[...]` / `ID[...]` node.
    pub fn into_definition(self, fallback_crs: Option<CrsRef>) -> GsResult<CrsDefinition> {
        let crs = self.crs.or(fallback_crs).ok_or_else(|| GsError::Crs {
            message: format!(
                "WKT '{}' contains no AUTHORITY/ID and no fallback CrsRef was supplied",
                self.name
            ),
            code: None,
        })?;
        Ok(CrsDefinition {
            crs,
            name: self.name,
            proj4: self.proj4,
            axis_order: self.axis_order,
            unit: self.unit,
            area_bbox: self.area_bbox,
            is_geographic: self.is_geographic,
        })
    }
}

// ============================================================================
// Recursive-descent WKT tokenizer & AST
// ============================================================================

#[derive(Debug, Clone)]
struct WktNode {
    keyword: String,
    args: Vec<WktArg>,
}

#[derive(Debug, Clone)]
enum WktArg {
    Str(String),
    Num(f64),
    Ident(String),
    Node(WktNode),
}

impl WktNode {
    fn first_str(&self) -> Option<&str> {
        match self.args.first() {
            Some(WktArg::Str(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    fn child_nodes(&self) -> impl Iterator<Item = &WktNode> {
        self.args.iter().filter_map(|a| match a {
            WktArg::Node(n) => Some(n),
            _ => None,
        })
    }

    fn find_child(&self, keyword_upper: &str) -> Option<&WktNode> {
        self.child_nodes().find(|n| n.keyword == keyword_upper)
    }

    fn find_child_any(&self, keywords_upper: &[&str]) -> Option<&WktNode> {
        self.child_nodes()
            .find(|n| keywords_upper.contains(&n.keyword.as_str()))
    }

    fn find_children<'a>(&'a self, keyword_upper: &'a str) -> impl Iterator<Item = &'a WktNode> {
        self.child_nodes()
            .filter(move |n| n.keyword == keyword_upper)
    }

    fn num_at(&self, index: usize) -> Option<f64> {
        match self.args.get(index) {
            Some(WktArg::Num(v)) => Some(*v),
            _ => None,
        }
    }

    fn str_at(&self, index: usize) -> Option<&str> {
        match self.args.get(index) {
            Some(WktArg::Str(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    fn str_or_num_at(&self, index: usize) -> Option<String> {
        match self.args.get(index) {
            Some(WktArg::Str(s)) => Some(s.clone()),
            Some(WktArg::Num(v)) => {
                if (v.fract()).abs() < 1e-12 {
                    Some(format!("{}", *v as i64))
                } else {
                    Some(v.to_string())
                }
            }
            Some(WktArg::Ident(s)) => Some(s.clone()),
            _ => None,
        }
    }

    fn ident_or_str_at(&self, index: usize) -> Option<&str> {
        match self.args.get(index) {
            Some(WktArg::Ident(s)) | Some(WktArg::Str(s)) => Some(s.as_str()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Ident(String),
    Str(String),
    Num(f64),
    LBracket,
    RBracket,
    Comma,
}

fn tokenize_wkt(input: &str) -> GsResult<Vec<Token>> {
    let mut tokens = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        match b {
            b'[' | b'(' => {
                tokens.push(Token::LBracket);
                i += 1;
            }
            b']' | b')' => {
                tokens.push(Token::RBracket);
                i += 1;
            }
            b',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            b'"' => {
                i += 1;
                let mut s = String::new();
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'"' {
                        if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                            s.push('"');
                            i += 2;
                        } else {
                            i += 1;
                            closed = true;
                            break;
                        }
                    } else {
                        // Preserve UTF-8 characters inside quoted WKT names
                        let ch = input[i..].chars().next().ok_or_else(|| GsError::Crs {
                            message: "unexpected end of WKT string".to_owned(),
                            code: None,
                        })?;
                        s.push(ch);
                        i += ch.len_utf8();
                    }
                }
                if !closed {
                    return Err(GsError::Crs {
                        message: "unterminated quoted string in WKT".to_owned(),
                        code: None,
                    });
                }
                tokens.push(Token::Str(s));
            }
            b'+' | b'-' | b'.' | b'0'..=b'9' => {
                let start = i;
                if bytes[i] == b'+' || bytes[i] == b'-' {
                    i += 1;
                }
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b'.' {
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
                    i += 1;
                    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                        i += 1;
                    }
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let slice = &input[start..i];
                let num = slice.parse::<f64>().map_err(|_| GsError::Crs {
                    message: format!("invalid number '{slice}' in WKT"),
                    code: None,
                })?;
                if !num.is_finite() {
                    return Err(GsError::Crs {
                        message: format!("non-finite number '{slice}' in WKT"),
                        code: None,
                    });
                }
                tokens.push(Token::Num(num));
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let start = i;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-')
                {
                    i += 1;
                }
                tokens.push(Token::Ident(input[start..i].to_owned()));
            }
            other => {
                return Err(GsError::Crs {
                    message: format!(
                        "unexpected character '{}' in WKT at byte {i}",
                        other as char
                    ),
                    code: None,
                });
            }
        }
    }

    Ok(tokens)
}

struct WktParser {
    tokens: Vec<Token>,
    pos: usize,
}

impl WktParser {
    fn parse_root(input: &str) -> GsResult<WktNode> {
        let tokens = tokenize_wkt(input)?;
        if tokens.is_empty() {
            return Err(GsError::Crs {
                message: "WKT definition cannot be empty".to_owned(),
                code: None,
            });
        }
        let mut parser = Self { tokens, pos: 0 };
        let node = parser.parse_node(0)?;
        if parser.pos != parser.tokens.len() {
            return Err(GsError::Crs {
                message: "trailing tokens after WKT root node".to_owned(),
                code: None,
            });
        }
        Ok(node)
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        if self.pos < self.tokens.len() {
            let tok = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(tok)
        } else {
            None
        }
    }

    fn parse_node(&mut self, depth: usize) -> GsResult<WktNode> {
        if depth > MAX_WKT_DEPTH {
            return Err(GsError::Crs {
                message: "WKT nesting depth exceeds maximum allowed limit".to_owned(),
                code: None,
            });
        }
        let keyword = match self.next() {
            Some(Token::Ident(kw)) => kw.to_ascii_uppercase(),
            other => {
                return Err(GsError::Crs {
                    message: format!("expected WKT keyword, found {other:?}"),
                    code: None,
                });
            }
        };

        if !matches!(self.next(), Some(Token::LBracket)) {
            return Err(GsError::Crs {
                message: format!("expected '[' after WKT keyword '{keyword}'"),
                code: None,
            });
        }

        let mut args = Vec::new();
        while let Some(tok) = self.peek() {
            if matches!(tok, Token::RBracket) {
                self.next();
                return Ok(WktNode { keyword, args });
            }
            let arg = match tok {
                Token::Str(_) => {
                    if let Some(Token::Str(s)) = self.next() {
                        WktArg::Str(s)
                    } else {
                        unreachable!()
                    }
                }
                Token::Num(_) => {
                    if let Some(Token::Num(n)) = self.next() {
                        WktArg::Num(n)
                    } else {
                        unreachable!()
                    }
                }
                Token::Ident(_) => {
                    if matches!(self.tokens.get(self.pos + 1), Some(Token::LBracket)) {
                        WktArg::Node(self.parse_node(depth + 1)?)
                    } else if let Some(Token::Ident(id)) = self.next() {
                        WktArg::Ident(id)
                    } else {
                        unreachable!()
                    }
                }
                other => {
                    return Err(GsError::Crs {
                        message: format!("unexpected token {other:?} inside '{keyword}'"),
                        code: None,
                    });
                }
            };
            args.push(arg);

            if matches!(self.peek(), Some(Token::Comma)) {
                self.next();
            }
        }

        Err(GsError::Crs {
            message: format!("unclosed '[' for WKT keyword '{keyword}'"),
            code: None,
        })
    }
}

// ============================================================================
// Public WKT1 / WKT2 Parsing & PROJ.4 Conversion APIs (`CRS-05`, `CRS-06`, `CRS-07`)
// ============================================================================

/// Parse either WKT1 (including ESRI `.prj` dialect) or WKT2 into a [`ParsedWktCrs`] with PROJ.4 string.
///
/// Explicitly rejects vertical, 3D geographic, geocentric, or compound WKT definitions (`CRS-18`).
pub fn parse_wkt(wkt: &str) -> GsResult<ParsedWktCrs> {
    validate_2d_wkt(wkt)?;
    let root = WktParser::parse_root(wkt)?;
    match root.keyword.as_str() {
        "GEOGCS" => parse_wkt1_geogcs(&root),
        "PROJCS" => parse_wkt1_projcs(&root),
        "GEOGCRS" | "GEODCRS" | "GEOGRAPHICCRS" | "GEODETICCRS" => parse_wkt2_geogcrs(&root),
        "PROJCRS" | "PROJECTEDCRS" => parse_wkt2_projcrs(&root),
        "BOUNDCRS" => parse_wkt2_boundcrs(&root),
        other => Err(GsError::Crs {
            message: format!("unsupported WKT root keyword '{other}'"),
            code: None,
        }),
    }
}

/// Convert a WKT1 (including ESRI `.prj`) or WKT2 string directly into a PROJ.4 string (`CRS-07`).
pub fn wkt_to_proj4(wkt: &str) -> GsResult<String> {
    parse_wkt(wkt).map(|p| p.proj4)
}

/// Parse WKT1 or WKT2 directly into a [`CrsDefinition`].
pub fn parse_wkt_to_definition(wkt: &str, fallback_crs: Option<CrsRef>) -> GsResult<CrsDefinition> {
    parse_wkt(wkt)?.into_definition(fallback_crs)
}

// ============================================================================
// WKT1 (OGC 01-009 + ESRI .prj) -> PROJ.4
// ============================================================================

struct ParsedDatumEllipsoid {
    datum_name: String,
    a: f64,
    rf: f64,
    towgs84: Option<Vec<f64>>,
    pm_deg: f64,
}

fn parse_wkt1_datum_and_pm(geogcs: &WktNode) -> GsResult<ParsedDatumEllipsoid> {
    let datum = geogcs.find_child("DATUM").ok_or_else(|| GsError::Crs {
        message: "WKT1 GEOGCS is missing DATUM node".to_owned(),
        code: None,
    })?;
    let datum_name = datum.first_str().unwrap_or("").to_owned();
    let spheroid = datum.find_child("SPHEROID").ok_or_else(|| GsError::Crs {
        message: "WKT1 DATUM is missing SPHEROID node".to_owned(),
        code: None,
    })?;
    let a = spheroid.num_at(1).ok_or_else(|| GsError::Crs {
        message: "WKT1 SPHEROID is missing semi-major axis".to_owned(),
        code: None,
    })?;
    let rf = spheroid.num_at(2).ok_or_else(|| GsError::Crs {
        message: "WKT1 SPHEROID is missing inverse flattening".to_owned(),
        code: None,
    })?;

    let towgs84 = datum.find_child("TOWGS84").and_then(|node| {
        let vals: Vec<f64> = node
            .args
            .iter()
            .filter_map(|a| match a {
                WktArg::Num(v) => Some(*v),
                _ => None,
            })
            .collect();
        if vals.len() == 3 || vals.len() == 7 {
            Some(vals)
        } else {
            None
        }
    });

    let ang_to_deg = geogcs
        .find_child("UNIT")
        .and_then(|u| u.num_at(1))
        .map_or(1.0, f64::to_degrees);

    let pm_deg = geogcs
        .find_child("PRIMEM")
        .and_then(|n| n.num_at(1))
        .unwrap_or(0.0)
        * ang_to_deg;

    Ok(ParsedDatumEllipsoid {
        datum_name,
        a,
        rf,
        towgs84,
        pm_deg,
    })
}

fn extract_wkt1_authority(node: &WktNode) -> Option<CrsRef> {
    // Prefer top-level AUTHORITY child (usually last child)
    let auth = node.find_children("AUTHORITY").last()?;
    let authority = auth.str_or_num_at(0)?;
    let code = auth.str_or_num_at(1)?;
    if authority.is_empty() || code.is_empty() {
        return None;
    }
    Some(CrsRef::new(authority, code))
}

fn infer_wkt1_axis_order(node: &WktNode, crs: Option<&CrsRef>, is_geographic: bool) -> AxisOrder {
    let axes: Vec<&WktNode> = node.find_children("AXIS").collect();
    if let Some(first) = axes.first() {
        if let Some(dir) = first.ident_or_str_at(1) {
            let dir_up = dir.to_ascii_uppercase();
            if dir_up == "NORTH" || dir_up == "SOUTH" {
                return AxisOrder::Ne;
            }
            if dir_up == "EAST" || dir_up == "WEST" {
                return AxisOrder::En;
            }
        }
    }
    if is_geographic {
        if let Some(c) = crs {
            if c.is_crs84() {
                return AxisOrder::En;
            }
            if c.authority == "EPSG" {
                return AxisOrder::Ne;
            }
        }
        return AxisOrder::En;
    }
    AxisOrder::En
}

fn parse_wkt1_geogcs(root: &WktNode) -> GsResult<ParsedWktCrs> {
    let name = root
        .first_str()
        .unwrap_or("Unnamed Geographic CRS")
        .to_owned();
    let crs = extract_wkt1_authority(root);
    let de = parse_wkt1_datum_and_pm(root)?;
    let axis_order = infer_wkt1_axis_order(root, crs.as_ref(), true);

    let mut parts = vec!["+proj=longlat".to_owned()];
    append_datum_ellipsoid_proj4(&mut parts, &de);
    append_pm_proj4(&mut parts, de.pm_deg);
    parts.push("+no_defs".to_owned());

    Ok(ParsedWktCrs {
        version: WktVersion::Wkt1,
        name,
        crs,
        proj4: parts.join(" "),
        axis_order,
        unit: CrsUnit::Degree,
        area_bbox: None,
        is_geographic: true,
    })
}

fn parse_wkt1_projcs(root: &WktNode) -> GsResult<ParsedWktCrs> {
    let name = root
        .first_str()
        .unwrap_or("Unnamed Projected CRS")
        .to_owned();
    let crs = extract_wkt1_authority(root);
    let geogcs = root.find_child("GEOGCS").ok_or_else(|| GsError::Crs {
        message: "WKT1 PROJCS is missing GEOGCS node".to_owned(),
        code: None,
    })?;
    let de = parse_wkt1_datum_and_pm(geogcs)?;
    let proj_node = root.find_child("PROJECTION").ok_or_else(|| GsError::Crs {
        message: "WKT1 PROJCS is missing PROJECTION node".to_owned(),
        code: None,
    })?;
    let proj_raw = proj_node.first_str().ok_or_else(|| GsError::Crs {
        message: "WKT1 PROJECTION is missing name".to_owned(),
        code: None,
    })?;

    // Extract linear unit of PROJCS (ignore GEOGCS angular unit by reading direct children of PROJCS)
    let (unit, to_meter) = parse_wkt1_linear_unit(root);

    // Extract angular unit factor from GEOGCS (default degrees)
    let ang_to_deg = geogcs
        .find_child("UNIT")
        .and_then(|u| u.num_at(1))
        .map_or(1.0, f64::to_degrees);

    // Collect PARAMETER[name, value]
    let mut params = BTreeMap::<String, f64>::new();
    for p in root.find_children("PARAMETER") {
        if let (Some(pname), Some(val)) = (p.str_at(0), p.num_at(1)) {
            params.insert(normalize_key(pname), val);
        }
    }

    let axis_order = infer_wkt1_axis_order(root, crs.as_ref(), false);
    let proj4 = build_projected_proj4(
        &name,
        crs.as_ref(),
        proj_raw,
        &params,
        &de,
        unit,
        to_meter,
        ang_to_deg,
        false,
    )?;

    Ok(ParsedWktCrs {
        version: WktVersion::Wkt1,
        name,
        crs,
        proj4,
        axis_order,
        unit,
        area_bbox: None,
        is_geographic: false,
    })
}

fn parse_wkt1_linear_unit(projcs: &WktNode) -> (CrsUnit, f64) {
    if let Some(unit_node) = projcs.find_child("UNIT") {
        let uname = unit_node.first_str().unwrap_or("metre");
        let factor = unit_node.num_at(1).unwrap_or(1.0);
        return classify_linear_unit(uname, factor);
    }
    (CrsUnit::Metre, 1.0)
}

fn classify_linear_unit(name: &str, factor: f64) -> (CrsUnit, f64) {
    if (factor - 1.0).abs() < 1e-9 {
        (CrsUnit::Metre, 1.0)
    } else if (factor - METERS_PER_FOOT).abs() < 1e-7 {
        (CrsUnit::Foot, METERS_PER_FOOT)
    } else if (factor - METERS_PER_US_SURVEY_FOOT).abs() < 1e-7 {
        (CrsUnit::UsSurveyFoot, METERS_PER_US_SURVEY_FOOT)
    } else if let Ok(u) = CrsUnit::parse(name) {
        let m = match u {
            CrsUnit::Foot => METERS_PER_FOOT,
            CrsUnit::UsSurveyFoot => METERS_PER_US_SURVEY_FOOT,
            _ => factor,
        };
        (u, m)
    } else {
        (CrsUnit::Metre, factor)
    }
}

// ============================================================================
// WKT2 (ISO 19162:2015 / 2019) -> PROJ.4
// ============================================================================

fn extract_wkt2_id(node: &WktNode) -> Option<CrsRef> {
    let id = node.find_children("ID").last()?;
    let authority = id.str_or_num_at(0)?;
    let code = id.str_or_num_at(1)?;
    if authority.is_empty() || code.is_empty() {
        return None;
    }
    Some(CrsRef::new(authority, code))
}

fn extract_wkt2_bbox(node: &WktNode) -> Option<BBox2D> {
    // Check direct BBOX or USAGE -> BBOX
    let bbox_node = node.find_child("BBOX").or_else(|| {
        node.find_children("USAGE")
            .find_map(|u| u.find_child("BBOX"))
    })?;
    // ISO 19162 BBOX[south_lat, west_lon, north_lat, east_lon]
    let min_lat = bbox_node.num_at(0)?;
    let min_lon = bbox_node.num_at(1)?;
    let max_lat = bbox_node.num_at(2)?;
    let max_lon = bbox_node.num_at(3)?;
    BBox2D::new(min_lon, min_lat, max_lon, max_lat)
}

fn extract_wkt2_datum_and_pm(geog_node: &WktNode) -> GsResult<ParsedDatumEllipsoid> {
    let datum_container = geog_node
        .find_child_any(&["DATUM", "TRF", "ENSEMBLE", "DYNAMIC"])
        .ok_or_else(|| GsError::Crs {
            message: "WKT2 geographic CRS is missing DATUM/ENSEMBLE node".to_owned(),
            code: None,
        })?;

    // Handle DYNAMIC[FRAMEEPOCH[...], MODEL[...]] wrapping DATUM or top-level ENSEMBLE
    let datum = if datum_container.keyword == "DYNAMIC" {
        geog_node
            .find_child_any(&["DATUM", "TRF", "ENSEMBLE"])
            .unwrap_or(datum_container)
    } else {
        datum_container
    };

    let datum_name = datum.first_str().unwrap_or("").to_owned();
    let ellipsoid = datum
        .find_child_any(&["ELLIPSOID", "SPHEROID"])
        .ok_or_else(|| GsError::Crs {
            message: "WKT2 DATUM/ENSEMBLE is missing ELLIPSOID node".to_owned(),
            code: None,
        })?;

    let mut a = ellipsoid.num_at(1).ok_or_else(|| GsError::Crs {
        message: "WKT2 ELLIPSOID is missing semi-major axis".to_owned(),
        code: None,
    })?;
    if let Some(lu) = ellipsoid.find_child_any(&["LENGTHUNIT", "UNIT"]) {
        if let Some(factor) = lu.num_at(1) {
            a *= factor;
        }
    }
    let rf = ellipsoid.num_at(2).ok_or_else(|| GsError::Crs {
        message: "WKT2 ELLIPSOID is missing inverse flattening".to_owned(),
        code: None,
    })?;

    let pm_deg = geog_node
        .find_child_any(&["PRIMEM", "PRIMEMERIDIAN"])
        .or_else(|| datum.find_child_any(&["PRIMEM", "PRIMEMERIDIAN"]))
        .map_or(0.0, |pm| {
            let raw = pm.num_at(1).unwrap_or(0.0);
            let scale = pm
                .find_child_any(&["ANGLEUNIT", "UNIT"])
                .and_then(|u| u.num_at(1))
                .map_or(1.0, f64::to_degrees);
            raw * scale
        });

    Ok(ParsedDatumEllipsoid {
        datum_name,
        a,
        rf,
        towgs84: None,
        pm_deg,
    })
}

struct ParsedWkt2Axis {
    order: u32,
    dir: String,
    unit: Option<(CrsUnit, f64)>,
}

fn infer_wkt2_axis_order_and_unit(
    node: &WktNode,
    is_geographic: bool,
) -> (AxisOrder, CrsUnit, f64) {
    let mut axes: Vec<ParsedWkt2Axis> = Vec::new();
    for (idx, ax) in node.find_children("AXIS").enumerate() {
        let order = ax
            .find_child("ORDER")
            .and_then(|o| o.num_at(0))
            .map_or((idx + 1) as u32, |n| n as u32);
        let dir = ax.ident_or_str_at(1).unwrap_or("").to_ascii_uppercase();
        let unit = ax
            .find_child_any(&["LENGTHUNIT", "ANGLEUNIT", "UNIT"])
            .map(|u| {
                let uname = u.first_str().unwrap_or("metre");
                let factor = u.num_at(1).unwrap_or(1.0);
                if u.keyword == "ANGLEUNIT" || uname.eq_ignore_ascii_case("degree") {
                    (CrsUnit::Degree, 1.0)
                } else {
                    classify_linear_unit(uname, factor)
                }
            });
        axes.push(ParsedWkt2Axis { order, dir, unit });
    }
    axes.sort_by_key(|a| a.order);

    let axis_order = if let Some(first) = axes.first() {
        if first.dir == "NORTH" || first.dir == "SOUTH" {
            AxisOrder::Ne
        } else if first.dir == "EAST" || first.dir == "WEST" {
            AxisOrder::En
        } else if is_geographic {
            AxisOrder::Ne
        } else {
            AxisOrder::En
        }
    } else if is_geographic {
        AxisOrder::Ne
    } else {
        AxisOrder::En
    };

    if is_geographic {
        return (axis_order, CrsUnit::Degree, 1.0);
    }

    // Check top-level LENGTHUNIT/UNIT first, then axis-level LENGTHUNIT
    if let Some(lu) = node.find_child_any(&["LENGTHUNIT", "UNIT"]) {
        let uname = lu.first_str().unwrap_or("metre");
        let factor = lu.num_at(1).unwrap_or(1.0);
        let (u, m) = classify_linear_unit(uname, factor);
        return (axis_order, u, m);
    }
    if let Some(ParsedWkt2Axis {
        unit: Some((u, m)), ..
    }) = axes.first()
    {
        return (axis_order, *u, *m);
    }

    (axis_order, CrsUnit::Metre, 1.0)
}

fn parse_wkt2_geogcrs(root: &WktNode) -> GsResult<ParsedWktCrs> {
    let name = root
        .first_str()
        .unwrap_or("Unnamed Geographic CRS")
        .to_owned();
    let crs = extract_wkt2_id(root);
    let area_bbox = extract_wkt2_bbox(root);
    let de = extract_wkt2_datum_and_pm(root)?;
    let (axis_order, _, _) = infer_wkt2_axis_order_and_unit(root, true);

    let mut parts = vec!["+proj=longlat".to_owned()];
    append_datum_ellipsoid_proj4(&mut parts, &de);
    append_pm_proj4(&mut parts, de.pm_deg);
    parts.push("+no_defs".to_owned());

    Ok(ParsedWktCrs {
        version: WktVersion::Wkt2,
        name,
        crs,
        proj4: parts.join(" "),
        axis_order,
        unit: CrsUnit::Degree,
        area_bbox,
        is_geographic: true,
    })
}

fn parse_wkt2_projcrs(root: &WktNode) -> GsResult<ParsedWktCrs> {
    let name = root
        .first_str()
        .unwrap_or("Unnamed Projected CRS")
        .to_owned();
    let crs = extract_wkt2_id(root);
    let area_bbox = extract_wkt2_bbox(root);
    let base = root
        .find_child_any(&["BASEGEOGCRS", "BASEGEODCRS", "GEOGCRS", "GEODCRS"])
        .ok_or_else(|| GsError::Crs {
            message: "WKT2 PROJCRS is missing BASEGEOGCRS node".to_owned(),
            code: None,
        })?;
    let de = extract_wkt2_datum_and_pm(base)?;
    let conv = root.find_child("CONVERSION").ok_or_else(|| GsError::Crs {
        message: "WKT2 PROJCRS is missing CONVERSION node".to_owned(),
        code: None,
    })?;
    let method_node = conv
        .find_child_any(&["METHOD", "PROJECTION"])
        .ok_or_else(|| GsError::Crs {
            message: "WKT2 CONVERSION is missing METHOD node".to_owned(),
            code: None,
        })?;
    let method_raw = method_node.first_str().ok_or_else(|| GsError::Crs {
        message: "WKT2 METHOD is missing name".to_owned(),
        code: None,
    })?;

    let (axis_order, unit, to_meter) = infer_wkt2_axis_order_and_unit(root, false);

    // Extract CONVERSION PARAMETER nodes with per-parameter unit normalization
    let mut params = BTreeMap::<String, f64>::new();
    for p in conv.find_children("PARAMETER") {
        if let (Some(pname), Some(raw_val)) = (p.str_at(0), p.num_at(1)) {
            let key = normalize_key(pname);
            let val = if let Some(lu) = p.find_child("LENGTHUNIT") {
                raw_val * lu.num_at(1).unwrap_or(1.0)
            } else if let Some(au) = p.find_child("ANGLEUNIT") {
                raw_val * au.num_at(1).map_or(1.0, f64::to_degrees)
            } else if key.contains("easting") || key.contains("northing") {
                raw_val * to_meter
            } else {
                raw_val
            };
            params.insert(key, val);
        }
    }

    let proj4 = build_projected_proj4(
        &name,
        crs.as_ref(),
        method_raw,
        &params,
        &de,
        unit,
        to_meter,
        1.0,
        true,
    )?;

    Ok(ParsedWktCrs {
        version: WktVersion::Wkt2,
        name,
        crs,
        proj4,
        axis_order,
        unit,
        area_bbox,
        is_geographic: false,
    })
}

fn parse_wkt2_boundcrs(root: &WktNode) -> GsResult<ParsedWktCrs> {
    let source_wrap = root.find_child("SOURCECRS").ok_or_else(|| GsError::Crs {
        message: "WKT2 BOUNDCRS is missing SOURCECRS node".to_owned(),
        code: None,
    })?;
    let source_node = source_wrap
        .find_child_any(&[
            "PROJCRS",
            "PROJECTEDCRS",
            "GEOGCRS",
            "GEODCRS",
            "GEOGRAPHICCRS",
            "GEODETICCRS",
        ])
        .ok_or_else(|| GsError::Crs {
            message: "WKT2 BOUNDCRS SOURCECRS is missing inner CRS node".to_owned(),
            code: None,
        })?;

    let mut parsed = match source_node.keyword.as_str() {
        "PROJCRS" | "PROJECTEDCRS" => parse_wkt2_projcrs(source_node)?,
        _ => parse_wkt2_geogcrs(source_node)?,
    };

    if let Some(abridged) = root.find_child("ABRIDGEDTRANSFORMATION") {
        let mut pmap = BTreeMap::<String, f64>::new();
        for p in abridged.find_children("PARAMETER") {
            if let (Some(pname), Some(val)) = (p.str_at(0), p.num_at(1)) {
                pmap.insert(normalize_key(pname), val);
            }
        }
        let dx = pmap.get("x_axis_translation").copied().unwrap_or(0.0);
        let dy = pmap.get("y_axis_translation").copied().unwrap_or(0.0);
        let dz = pmap.get("z_axis_translation").copied().unwrap_or(0.0);
        let rx = pmap.get("x_axis_rotation").copied();
        let ry = pmap.get("y_axis_rotation").copied();
        let rz = pmap.get("z_axis_rotation").copied();
        let ds = pmap.get("scale_difference").copied();

        let method_norm = abridged
            .find_child("METHOD")
            .and_then(WktNode::first_str)
            .map(normalize_key)
            .unwrap_or_default();
        let sign = if method_norm.contains("coordinate_frame") {
            -1.0
        } else {
            1.0
        };

        let towgs_token = if rx.is_some() || ry.is_some() || rz.is_some() || ds.is_some() {
            format!(
                "+towgs84={},{},{},{},{},{},{}",
                fmt_num(dx),
                fmt_num(dy),
                fmt_num(dz),
                fmt_num(rx.unwrap_or(0.0) * sign),
                fmt_num(ry.unwrap_or(0.0) * sign),
                fmt_num(rz.unwrap_or(0.0) * sign),
                fmt_num(ds.unwrap_or(0.0)),
            )
        } else if pmap.contains_key("x_axis_translation")
            || pmap.contains_key("y_axis_translation")
            || pmap.contains_key("z_axis_translation")
        {
            format!("+towgs84={},{},{}", fmt_num(dx), fmt_num(dy), fmt_num(dz))
        } else {
            String::new()
        };

        if !towgs_token.is_empty() {
            let mut toks: Vec<String> = parsed
                .proj4
                .split_whitespace()
                .filter(|t| !t.eq_ignore_ascii_case("+no_defs"))
                .map(ToOwned::to_owned)
                .collect();
            toks.push(towgs_token);
            toks.push("+no_defs".to_owned());
            parsed.proj4 = toks.join(" ");
        }
    }

    Ok(parsed)
}

// ============================================================================
// Shared PROJ.4 Builder from Parsed WKT Components
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn build_projected_proj4(
    crs_name: &str,
    crs: Option<&CrsRef>,
    method_raw: &str,
    params: &BTreeMap<String, f64>,
    de: &ParsedDatumEllipsoid,
    unit: CrsUnit,
    to_meter: f64,
    ang_to_deg: f64,
    params_already_in_meters: bool,
) -> GsResult<String> {
    let method = normalize_key(method_raw);
    let name_norm = normalize_key(crs_name);

    // Detect Web Mercator / Pseudo-Mercator / ESRI Mercator_Auxiliary_Sphere
    let is_web_mercator = method.contains("pseudo_mercator")
        || method.contains("auxiliary_sphere")
        || method == "web_mercator"
        || name_norm.contains("pseudo_mercator")
        || name_norm.contains("web_mercator")
        || matches!(
            crs.and_then(CrsRef::epsg_code),
            Some(3857 | 3785 | 900913 | 102100)
        )
        || (method.starts_with("mercator") && params.contains_key("auxiliary_sphere_type"));

    if is_web_mercator {
        let lon_0 = get_param(params, &["central_meridian", "longitude_of_natural_origin"])
            .unwrap_or(0.0)
            * ang_to_deg;
        let x_0 = get_param(params, &["false_easting"]).unwrap_or(0.0)
            * if params_already_in_meters {
                1.0
            } else {
                to_meter
            };
        let y_0 = get_param(params, &["false_northing"]).unwrap_or(0.0)
            * if params_already_in_meters {
                1.0
            } else {
                to_meter
            };
        return Ok(format!(
            "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0={} +x_0={} +y_0={} +k=1 +units=m +nadgrids=@null +no_defs",
            fmt_num(lon_0),
            fmt_num(x_0),
            fmt_num(y_0),
        ));
    }

    let proj_code = map_projection_method(&method)?;

    let mut parts = vec![format!("+proj={proj_code}")];

    let lat_0 = get_param(
        params,
        &[
            "latitude_of_origin",
            "latitude_of_natural_origin",
            "latitude_of_false_origin",
            "latitude_of_center",
            "latitude_of_projection_centre",
        ],
    )
    .map(|v| v * ang_to_deg);

    let lon_0 = get_param(
        params,
        &[
            "central_meridian",
            "longitude_of_natural_origin",
            "longitude_of_false_origin",
            "longitude_of_origin",
            "longitude_of_center",
            "longitude_of_projection_centre",
        ],
    )
    .map(|v| v * ang_to_deg);

    let lat_1 = get_param(
        params,
        &[
            "standard_parallel_1",
            "latitude_of_1st_standard_parallel",
            "latitude_of_first_standard_parallel",
        ],
    )
    .map(|v| v * ang_to_deg);

    let lat_2 = get_param(
        params,
        &[
            "standard_parallel_2",
            "latitude_of_2nd_standard_parallel",
            "latitude_of_second_standard_parallel",
        ],
    )
    .map(|v| v * ang_to_deg);

    let lat_ts = get_param(
        params,
        &[
            "latitude_of_standard_parallel",
            "latitude_of_true_scale",
            "standard_parallel",
        ],
    )
    .map(|v| v * ang_to_deg);

    let scale_k = get_param(
        params,
        &[
            "scale_factor",
            "scale_factor_at_natural_origin",
            "scale_factor_on_initial_line",
        ],
    );

    let linear_scale = if params_already_in_meters {
        1.0
    } else {
        to_meter
    };
    let x_0 = get_param(
        params,
        &[
            "false_easting",
            "easting_at_false_origin",
            "easting_at_projection_centre",
        ],
    )
    .unwrap_or(0.0)
        * linear_scale;
    let y_0 = get_param(
        params,
        &[
            "false_northing",
            "northing_at_false_origin",
            "northing_at_projection_centre",
        ],
    )
    .unwrap_or(0.0)
        * linear_scale;

    let alpha =
        get_param(params, &["azimuth", "azimuth_at_projection_centre"]).map(|v| v * ang_to_deg);
    let gamma = get_param(
        params,
        &["rectified_grid_angle", "angle_from_rectified_to_skew_grid"],
    )
    .map(|v| v * ang_to_deg);

    match proj_code {
        "stere" => {
            // Polar stereographic variant A/B & ESRI North/South Pole handling
            let effective_lat_ts = lat_ts.or(lat_1);
            let effective_lat_0 = if let Some(l0) = lat_0 {
                l0
            } else if method.contains("south") {
                -90.0
            } else if method.contains("north") {
                90.0
            } else if let Some(lts) = effective_lat_ts {
                if lts < 0.0 {
                    -90.0
                } else {
                    90.0
                }
            } else {
                90.0
            };
            parts.push(format!("+lat_0={}", fmt_num(effective_lat_0)));
            if let Some(lts) = effective_lat_ts {
                parts.push(format!("+lat_ts={}", fmt_num(lts)));
            }
            if let Some(l0) = lon_0 {
                parts.push(format!("+lon_0={}", fmt_num(l0)));
            }
            if let Some(k) = scale_k {
                parts.push(format!("+k={}", fmt_num(k)));
            }
        }
        "merc" | "eqc" | "cea" => {
            if let Some(lts) = lat_ts.or(lat_1) {
                parts.push(format!("+lat_ts={}", fmt_num(lts)));
            }
            if let Some(l0) = lat_0 {
                parts.push(format!("+lat_0={}", fmt_num(l0)));
            }
            if let Some(l0) = lon_0 {
                parts.push(format!("+lon_0={}", fmt_num(l0)));
            }
            if let Some(k) = scale_k {
                parts.push(format!("+k={}", fmt_num(k)));
            }
        }
        "lcc" => {
            let l0 = lat_0.unwrap_or(0.0);
            parts.push(format!("+lat_0={}", fmt_num(l0)));
            if let Some(lo) = lon_0 {
                parts.push(format!("+lon_0={}", fmt_num(lo)));
            }
            if let Some(p1) = lat_1 {
                parts.push(format!("+lat_1={}", fmt_num(p1)));
                if let Some(p2) = lat_2 {
                    parts.push(format!("+lat_2={}", fmt_num(p2)));
                }
            } else {
                // 1SP Lambert Conformal Conic
                parts.push(format!("+lat_1={}", fmt_num(l0)));
                if let Some(k) = scale_k {
                    parts.push(format!("+k_0={}", fmt_num(k)));
                }
            }
        }
        "aea" | "eqdc" => {
            if let Some(l0) = lat_0 {
                parts.push(format!("+lat_0={}", fmt_num(l0)));
            }
            if let Some(lo) = lon_0 {
                parts.push(format!("+lon_0={}", fmt_num(lo)));
            }
            if let Some(p1) = lat_1 {
                parts.push(format!("+lat_1={}", fmt_num(p1)));
            }
            if let Some(p2) = lat_2 {
                parts.push(format!("+lat_2={}", fmt_num(p2)));
            }
        }
        "omerc" => {
            if let Some(l0) = lat_0 {
                parts.push(format!("+lat_0={}", fmt_num(l0)));
            }
            if let Some(lo) = lon_0 {
                parts.push(format!("+lonc={}", fmt_num(lo)));
            }
            if let Some(a) = alpha {
                parts.push(format!("+alpha={}", fmt_num(a)));
            }
            if let Some(g) = gamma {
                parts.push(format!("+gamma={}", fmt_num(g)));
            }
            if let Some(k) = scale_k {
                parts.push(format!("+k={}", fmt_num(k)));
            }
        }
        _ => {
            if let Some(l0) = lat_0 {
                parts.push(format!("+lat_0={}", fmt_num(l0)));
            }
            if let Some(lo) = lon_0 {
                parts.push(format!("+lon_0={}", fmt_num(lo)));
            }
            if let Some(k) = scale_k {
                parts.push(format!("+k={}", fmt_num(k)));
            }
        }
    }

    parts.push(format!("+x_0={}", fmt_num(x_0)));
    parts.push(format!("+y_0={}", fmt_num(y_0)));

    append_datum_ellipsoid_proj4(&mut parts, de);
    append_pm_proj4(&mut parts, de.pm_deg);

    match unit {
        CrsUnit::Metre if (to_meter - 1.0).abs() < 1e-9 => parts.push("+units=m".to_owned()),
        CrsUnit::Foot => parts.push("+units=ft".to_owned()),
        CrsUnit::UsSurveyFoot => parts.push("+units=us-ft".to_owned()),
        _ => parts.push(format!("+to_meter={}", fmt_num(to_meter))),
    }
    parts.push("+no_defs".to_owned());

    Ok(parts.join(" "))
}

fn map_projection_method(method_norm: &str) -> GsResult<&'static str> {
    match method_norm {
        "transverse_mercator" | "gauss_kruger" | "transverse_mercator_south_orientated" => {
            Ok("tmerc")
        }
        "mercator" | "mercator_1sp" | "mercator_2sp" | "mercator_variant_a"
        | "mercator_variant_b" => Ok("merc"),
        "lambert_conformal_conic"
        | "lambert_conformal_conic_2sp"
        | "lambert_conformal_conic_1sp"
        | "lambert_conic_conformal_2sp"
        | "lambert_conic_conformal_1sp"
        | "lambert_conic_conformal_2sp_michigan" => Ok("lcc"),
        "albers" | "albers_conic_equal_area" | "albers_equal_area" => Ok("aea"),
        "lambert_azimuthal_equal_area" => Ok("laea"),
        "polar_stereographic"
        | "polar_stereographic_variant_a"
        | "polar_stereographic_variant_b"
        | "polar_stereographic_variant_c"
        | "stereographic"
        | "stereographic_north_pole"
        | "stereographic_south_pole" => Ok("stere"),
        "oblique_stereographic" | "double_stereographic" => Ok("sterea"),
        "equirectangular" | "equidistant_cylindrical" | "plate_carree" => Ok("eqc"),
        "azimuthal_equidistant" => Ok("aeqd"),
        "equidistant_conic" => Ok("eqdc"),
        "cassini_soldner" | "cassini" => Ok("cass"),
        "cylindrical_equal_area" => Ok("cea"),
        "polyconic" | "american_polyconic" => Ok("poly"),
        "sinusoidal" => Ok("sinu"),
        "mollweide" => Ok("moll"),
        "robinson" => Ok("robin"),
        "miller_cylindrical" | "miller" => Ok("mill"),
        "orthographic" => Ok("ortho"),
        "gnomonic" => Ok("gnom"),
        "hotine_oblique_mercator"
        | "hotine_oblique_mercator_azimuth_center"
        | "hotine_oblique_mercator_variant_b"
        | "hotine_oblique_mercator_variant_a" => Ok("omerc"),
        "krovak" | "krovak_north_orientated" => Ok("krovak"),
        "swiss_oblique_cylindrical" | "hotine_oblique_mercator_azimuth_natural_origin" => {
            Ok("somerc")
        }
        other => Err(GsError::Crs {
            message: format!("unsupported WKT projection method '{other}'"),
            code: None,
        }),
    }
}

fn append_datum_ellipsoid_proj4(parts: &mut Vec<String>, de: &ParsedDatumEllipsoid) {
    let dnorm = normalize_key(&de.datum_name);
    let is_sphere = de.rf == 0.0 || de.rf.abs() < 1e-12;

    if let Some(ref vals) = de.towgs84 {
        append_ellipsoid_proj4(parts, de.a, de.rf, is_sphere);
        let formatted: Vec<String> = vals.iter().map(|v| fmt_num(*v)).collect();
        parts.push(format!("+towgs84={}", formatted.join(",")));
        return;
    }

    if !is_sphere
        && (dnorm == "wgs_1984"
            || dnorm == "d_wgs_1984"
            || dnorm == "wgs84"
            || dnorm == "wgs_84"
            || dnorm == "world_geodetic_system_1984"
            || dnorm.starts_with("world_geodetic_system_1984_ensemble"))
    {
        parts.push("+datum=WGS84".to_owned());
    } else if !is_sphere
        && (dnorm == "north_american_datum_1983"
            || dnorm == "d_north_american_1983"
            || dnorm == "nad83"
            || dnorm == "nad_1983")
    {
        parts.push("+datum=NAD83".to_owned());
    } else if !is_sphere
        && (dnorm == "north_american_datum_1927"
            || dnorm == "d_north_american_1927"
            || dnorm == "nad27"
            || dnorm == "nad_1927")
    {
        parts.push("+ellps=clrk66".to_owned());
        parts.push("+towgs84=-8,160,176".to_owned());
    } else {
        append_ellipsoid_proj4(parts, de.a, de.rf, is_sphere);
    }
}

fn append_ellipsoid_proj4(parts: &mut Vec<String>, a: f64, rf: f64, is_sphere: bool) {
    if is_sphere {
        parts.push(format!("+a={}", fmt_num(a)));
        parts.push(format!("+b={}", fmt_num(a)));
        return;
    }

    if (a - 6_378_137.0).abs() < 1e-3 && (rf - 298.257_223_563).abs() < 1e-6 {
        parts.push("+ellps=WGS84".to_owned());
    } else if (a - 6_378_137.0).abs() < 1e-3 && (rf - 298.257_222_101).abs() < 1e-6 {
        parts.push("+ellps=GRS80".to_owned());
    } else if (a - 6_378_206.4).abs() < 1e-3 && (rf - 294.978_698_213_898_2).abs() < 1e-4 {
        parts.push("+ellps=clrk66".to_owned());
    } else if (a - 6_378_245.0).abs() < 1e-3 && (rf - 298.3).abs() < 1e-4 {
        parts.push("+ellps=krass".to_owned());
    } else if (a - 6_377_563.396).abs() < 1e-3 && (rf - 299.324_964_6).abs() < 1e-5 {
        parts.push("+ellps=airy".to_owned());
    } else {
        parts.push(format!("+a={}", fmt_num(a)));
        parts.push(format!("+rf={}", fmt_num(rf)));
    }
}

fn append_pm_proj4(parts: &mut Vec<String>, pm_deg: f64) {
    if pm_deg.abs() > 1e-12 {
        parts.push(format!("+pm={}", fmt_num(pm_deg)));
    }
}

fn get_param(params: &BTreeMap<String, f64>, candidates: &[&str]) -> Option<f64> {
    for c in candidates {
        if let Some(v) = params.get(*c) {
            return Some(*v);
        }
    }
    None
}

fn normalize_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_us = false;
    for ch in s.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_us = false;
        } else if !prev_us && !out.is_empty() {
            out.push('_');
            prev_us = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

fn fmt_num(v: f64) -> String {
    if v == 0.0 || v.abs() < 1e-15 {
        return "0".to_owned();
    }
    if (v.fract()).abs() < 1e-12 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        // Trim trailing zeros while preserving precision up to 12 decimal places
        let s = format!("{v:.12}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed == "-0" {
            "0".to_owned()
        } else {
            trimmed.to_owned()
        }
    }
}

// ============================================================================
// CRS -> WKT1 / ESRI WKT1 / WKT2 Emitter (`CRS-08`)
// ============================================================================

struct Proj4Spec {
    proj: String,
    params: BTreeMap<String, String>,
}

impl Proj4Spec {
    fn parse(proj4: &str) -> GsResult<Self> {
        let mut params = BTreeMap::new();
        for token in proj4.split_whitespace() {
            if let Some(rest) = token.strip_prefix('+') {
                if let Some((k, v)) = rest.split_once('=') {
                    params.insert(k.to_ascii_lowercase(), v.to_owned());
                } else {
                    params.insert(rest.to_ascii_lowercase(), String::new());
                }
            }
        }
        let proj = params
            .get("proj")
            .cloned()
            .ok_or_else(|| GsError::Crs {
                message: format!("PROJ string '{proj4}' is missing +proj parameter"),
                code: None,
            })?
            .to_ascii_lowercase();
        Ok(Self { proj, params })
    }

    fn f64(&self, key: &str) -> Option<f64> {
        self.params.get(key).and_then(|s| s.parse::<f64>().ok())
    }

    fn has_flag(&self, key: &str) -> bool {
        self.params.contains_key(key)
    }
}

struct EllipsoidMeta {
    datum_name: String,
    esri_datum_name: String,
    geog_name: String,
    esri_geog_name: String,
    spheroid_name: String,
    a: f64,
    rf: f64,
    towgs84: Option<String>,
}

fn resolve_ellipsoid_meta(def: &CrsDefinition, spec: &Proj4Spec) -> EllipsoidMeta {
    let towgs84 = spec.params.get("towgs84").cloned();
    let name_upper = def.name.to_ascii_uppercase();

    if let Some(datum) = spec.params.get("datum") {
        match datum.to_ascii_uppercase().as_str() {
            "WGS84" => {
                return EllipsoidMeta {
                    datum_name: "WGS_1984".to_owned(),
                    esri_datum_name: "D_WGS_1984".to_owned(),
                    geog_name: "WGS 84".to_owned(),
                    esri_geog_name: "GCS_WGS_1984".to_owned(),
                    spheroid_name: "WGS 84".to_owned(),
                    a: 6_378_137.0,
                    rf: 298.257_223_563,
                    towgs84,
                };
            }
            "NAD83" => {
                return EllipsoidMeta {
                    datum_name: "North_American_Datum_1983".to_owned(),
                    esri_datum_name: "D_North_American_1983".to_owned(),
                    geog_name: "NAD83".to_owned(),
                    esri_geog_name: "GCS_North_American_1983".to_owned(),
                    spheroid_name: "GRS 1980".to_owned(),
                    a: 6_378_137.0,
                    rf: 298.257_222_101,
                    towgs84,
                };
            }
            "NAD27" => {
                return EllipsoidMeta {
                    datum_name: "North_American_Datum_1927".to_owned(),
                    esri_datum_name: "D_North_American_1927".to_owned(),
                    geog_name: "NAD27".to_owned(),
                    esri_geog_name: "GCS_North_American_1927".to_owned(),
                    spheroid_name: "Clarke 1866".to_owned(),
                    a: 6_378_206.4,
                    rf: 294.978_698_213_898_2,
                    towgs84,
                };
            }
            _ => {}
        }
    }

    // Explicit sphere (Web Mercator)
    if let (Some(a), Some(b)) = (spec.f64("a"), spec.f64("b")) {
        if (a - b).abs() < 1e-6 {
            return EllipsoidMeta {
                datum_name: "WGS_1984".to_owned(),
                esri_datum_name: "D_WGS_1984".to_owned(),
                geog_name: "WGS 84".to_owned(),
                esri_geog_name: "GCS_WGS_1984".to_owned(),
                spheroid_name: "WGS 84".to_owned(),
                a: 6_378_137.0,
                rf: 298.257_223_563,
                towgs84,
            };
        }
    }

    if let Some(ellps) = spec.params.get("ellps") {
        match ellps.to_ascii_lowercase().as_str() {
            "grs80" => {
                let (dname, edname, gname, egname) =
                    if name_upper.contains("CGCS2000") || name_upper.contains("CHINA GEODETIC") {
                        (
                            "China_2000",
                            "D_China_2000",
                            "China Geodetic Coordinate System 2000",
                            "GCS_China_Geodetic_Coordinate_System_2000",
                        )
                    } else if name_upper.contains("ETRS89") {
                        (
                            "European_Terrestrial_Reference_System_1989",
                            "D_ETRS_1989",
                            "ETRS89",
                            "GCS_ETRS_1989",
                        )
                    } else if name_upper.contains("RGF93") {
                        (
                            "Reseau_Geodesique_Francais_1993",
                            "D_RGF_1993",
                            "RGF93",
                            "GCS_RGF_1993",
                        )
                    } else {
                        ("GRS_1980", "D_GRS_1980", "GRS 1980", "GCS_GRS_1980")
                    };
                return EllipsoidMeta {
                    datum_name: dname.to_owned(),
                    esri_datum_name: edname.to_owned(),
                    geog_name: gname.to_owned(),
                    esri_geog_name: egname.to_owned(),
                    spheroid_name: "GRS 1980".to_owned(),
                    a: 6_378_137.0,
                    rf: 298.257_222_101,
                    towgs84,
                };
            }
            "clrk66" => {
                return EllipsoidMeta {
                    datum_name: "North_American_Datum_1927".to_owned(),
                    esri_datum_name: "D_North_American_1927".to_owned(),
                    geog_name: "NAD27".to_owned(),
                    esri_geog_name: "GCS_North_American_1927".to_owned(),
                    spheroid_name: "Clarke 1866".to_owned(),
                    a: 6_378_206.4,
                    rf: 294.978_698_213_898_2,
                    towgs84,
                };
            }
            "krass" => {
                return EllipsoidMeta {
                    datum_name: "Beijing_1954".to_owned(),
                    esri_datum_name: "D_Beijing_1954".to_owned(),
                    geog_name: "Beijing 1954".to_owned(),
                    esri_geog_name: "GCS_Beijing_1954".to_owned(),
                    spheroid_name: "Krassowsky 1940".to_owned(),
                    a: 6_378_245.0,
                    rf: 298.3,
                    towgs84,
                };
            }
            "airy" => {
                return EllipsoidMeta {
                    datum_name: "OSGB_1936".to_owned(),
                    esri_datum_name: "D_OSGB_1936".to_owned(),
                    geog_name: "OSGB 1936".to_owned(),
                    esri_geog_name: "GCS_OSGB_1936".to_owned(),
                    spheroid_name: "Airy 1830".to_owned(),
                    a: 6_377_563.396,
                    rf: 299.324_964_6,
                    towgs84,
                };
            }
            _ => {}
        }
    }

    let a = spec.f64("a").unwrap_or(6_378_137.0);
    let rf = spec.f64("rf").unwrap_or_else(|| {
        if let Some(b) = spec.f64("b") {
            if (a - b).abs() < 1e-9 {
                0.0
            } else {
                a / (a - b)
            }
        } else {
            298.257_223_563
        }
    });

    if name_upper.contains("XIAN")
        || ((a - 6_378_140.0).abs() < 1e-3 && (rf - 298.257).abs() < 1e-4)
    {
        return EllipsoidMeta {
            datum_name: "Xian_1980".to_owned(),
            esri_datum_name: "D_Xian_1980".to_owned(),
            geog_name: "Xian 1980".to_owned(),
            esri_geog_name: "GCS_Xian_1980".to_owned(),
            spheroid_name: "IAG 75".to_owned(),
            a,
            rf,
            towgs84,
        };
    }

    EllipsoidMeta {
        datum_name: "WGS_1984".to_owned(),
        esri_datum_name: "D_WGS_1984".to_owned(),
        geog_name: "WGS 84".to_owned(),
        esri_geog_name: "GCS_WGS_1984".to_owned(),
        spheroid_name: "Custom Ellipsoid".to_owned(),
        a,
        rf,
        towgs84,
    }
}

fn wkt_unit_spec(unit: CrsUnit) -> (&'static str, f64) {
    match unit {
        CrsUnit::Degree => ("degree", 0.017_453_292_519_943_3),
        CrsUnit::Metre => ("metre", 1.0),
        CrsUnit::Foot => ("foot", METERS_PER_FOOT),
        CrsUnit::UsSurveyFoot => ("US survey foot", METERS_PER_US_SURVEY_FOOT),
    }
}

fn escape_wkt_str(s: &str) -> String {
    s.replace('"', "\"\"")
}

fn emit_wkt1_inner(def: &CrsDefinition, esri_dialect: bool) -> GsResult<String> {
    let spec = Proj4Spec::parse(&def.proj4)?;
    let meta = resolve_ellipsoid_meta(def, &spec);
    let pm = spec.f64("pm").unwrap_or(0.0);

    let towgs_clause = match (&meta.towgs84, esri_dialect) {
        (Some(t), false) => format!(",TOWGS84[{t}]"),
        _ => String::new(),
    };

    let datum_name = if esri_dialect {
        &meta.esri_datum_name
    } else {
        &meta.datum_name
    };
    let geog_name = if esri_dialect {
        &meta.esri_geog_name
    } else {
        &meta.geog_name
    };

    let geog_inner = format!(
        "GEOGCS[\"{gname}\",DATUM[\"{dname}\",SPHEROID[\"{sname}\",{a},{rf}]{towgs}],PRIMEM[\"Greenwich\",{pm}],UNIT[\"degree\",0.0174532925199433]",
        gname = escape_wkt_str(geog_name),
        dname = escape_wkt_str(datum_name),
        sname = escape_wkt_str(&meta.spheroid_name),
        a = fmt_num(meta.a),
        rf = fmt_num(meta.rf),
        towgs = towgs_clause,
        pm = fmt_num(pm),
    );

    if spec.proj == "longlat" || spec.proj == "latlong" {
        if esri_dialect {
            return Ok(format!("{geog_inner}]"));
        }
        let axes = match def.axis_order {
            AxisOrder::Ne => ",AXIS[\"Latitude\",NORTH],AXIS[\"Longitude\",EAST]",
            AxisOrder::En => ",AXIS[\"Longitude\",EAST],AXIS[\"Latitude\",NORTH]",
        };
        return Ok(format!(
            "{geog_inner}{axes},AUTHORITY[\"{}\",\"{}\"]]",
            escape_wkt_str(&def.crs.authority),
            escape_wkt_str(&def.crs.code),
        ));
    }

    let (unit_name, to_meter) = wkt_unit_spec(def.unit);
    let (wkt_proj, wkt_params) = proj4_to_wkt_projection(&spec, to_meter, esri_dialect)?;

    let mut params_str = String::new();
    for (pname, pval) in &wkt_params {
        params_str.push_str(&format!(",PARAMETER[\"{pname}\",{}]", fmt_num(*pval)));
    }

    if esri_dialect {
        return Ok(format!(
            "PROJCS[\"{name}\",{geog}],PROJECTION[\"{wkt_proj}\"]{params},UNIT[\"{uname}\",{um}]]",
            name = escape_wkt_str(&def.name),
            geog = geog_inner,
            params = params_str,
            uname = unit_name,
            um = fmt_num(to_meter),
        ));
    }

    let axes = match def.axis_order {
        AxisOrder::Ne => ",AXIS[\"Northing\",NORTH],AXIS[\"Easting\",EAST]",
        AxisOrder::En => ",AXIS[\"Easting\",EAST],AXIS[\"Northing\",NORTH]",
    };

    Ok(format!(
        "PROJCS[\"{name}\",{geog}],PROJECTION[\"{wkt_proj}\"]{params},UNIT[\"{uname}\",{um}]{axes},AUTHORITY[\"{auth}\",\"{code}\"]]",
        name = escape_wkt_str(&def.name),
        geog = geog_inner,
        params = params_str,
        uname = unit_name,
        um = fmt_num(to_meter),
        auth = escape_wkt_str(&def.crs.authority),
        code = escape_wkt_str(&def.crs.code),
    ))
}

/// Emit OGC WKT1 representation of a [`CrsDefinition`] (`CRS-08`).
pub fn to_wkt1(def: &CrsDefinition) -> GsResult<String> {
    emit_wkt1_inner(def, false)
}

/// Emit ESRI `.prj` dialect WKT1 representation of a [`CrsDefinition`] (`CRS-08`).
pub fn to_esri_wkt1(def: &CrsDefinition) -> GsResult<String> {
    emit_wkt1_inner(def, true)
}

/// Emit ISO 19162:2019 WKT2 representation of a [`CrsDefinition`] (`CRS-08`).
pub fn to_wkt2(def: &CrsDefinition) -> GsResult<String> {
    let spec = Proj4Spec::parse(&def.proj4)?;
    let meta = resolve_ellipsoid_meta(def, &spec);
    let pm = spec.f64("pm").unwrap_or(0.0);
    let pm_clause = if pm.abs() > 1e-12 {
        format!(
            ",PRIMEM[\"Prime Meridian\",{},ANGLEUNIT[\"degree\",0.0174532925199433]]",
            fmt_num(pm)
        )
    } else {
        String::new()
    };

    let bbox_clause = def.area_bbox.map_or_else(String::new, |b| {
        format!(
            ",USAGE[SCOPE[\"GIS\"],BBOX[{},{},{},{}]]",
            fmt_num(b.min_y),
            fmt_num(b.min_x),
            fmt_num(b.max_y),
            fmt_num(b.max_x),
        )
    });

    let id_clause = if let Some(epsg) = def.crs.epsg_code() {
        format!(",ID[\"EPSG\",{epsg}]")
    } else {
        format!(
            ",ID[\"{}\",\"{}\"]",
            escape_wkt_str(&def.crs.authority),
            escape_wkt_str(&def.crs.code)
        )
    };

    let datum_block = format!(
        "DATUM[\"{dname}\",ELLIPSOID[\"{sname}\",{a},{rf},LENGTHUNIT[\"metre\",1]]]{pm}",
        dname = escape_wkt_str(&meta.datum_name),
        sname = escape_wkt_str(&meta.spheroid_name),
        a = fmt_num(meta.a),
        rf = fmt_num(meta.rf),
        pm = pm_clause,
    );

    if spec.proj == "longlat" || spec.proj == "latlong" {
        let axes = match def.axis_order {
            AxisOrder::Ne => {
                "CS[ellipsoidal,2],AXIS[\"geodetic latitude (Lat)\",north,ORDER[1],ANGLEUNIT[\"degree\",0.0174532925199433]],AXIS[\"geodetic longitude (Lon)\",east,ORDER[2],ANGLEUNIT[\"degree\",0.0174532925199433]]"
            }
            AxisOrder::En => {
                "CS[ellipsoidal,2],AXIS[\"geodetic longitude (Lon)\",east,ORDER[1],ANGLEUNIT[\"degree\",0.0174532925199433]],AXIS[\"geodetic latitude (Lat)\",north,ORDER[2],ANGLEUNIT[\"degree\",0.0174532925199433]]"
            }
        };
        let core = format!(
            "GEOGCRS[\"{name}\",{datum},{axes}{bbox}{id}]",
            name = escape_wkt_str(&def.name),
            datum = datum_block,
            axes = axes,
            bbox = bbox_clause,
            id = id_clause,
        );
        return Ok(wrap_wkt2_boundcrs_if_needed(core, meta.towgs84.as_deref()));
    }

    let (unit_name, to_meter) = wkt_unit_spec(def.unit);
    let (method_name, wkt2_params) = proj4_to_wkt2_conversion(&spec, to_meter)?;

    let mut params_str = String::new();
    for (pname, val, unit_kind) in &wkt2_params {
        let unit_clause = match unit_kind {
            Wkt2ParamUnit::Degree => ",ANGLEUNIT[\"degree\",0.0174532925199433]".to_owned(),
            Wkt2ParamUnit::Scale => ",SCALEUNIT[\"unity\",1]".to_owned(),
            Wkt2ParamUnit::Linear => {
                format!(",LENGTHUNIT[\"{unit_name}\",{}]", fmt_num(to_meter))
            }
        };
        params_str.push_str(&format!(
            ",PARAMETER[\"{pname}\",{val}{unit_clause}]",
            val = fmt_num(*val)
        ));
    }

    let axes = match def.axis_order {
        AxisOrder::Ne => format!(
            "CS[Cartesian,2],AXIS[\"northing (N)\",north,ORDER[1],LENGTHUNIT[\"{unit_name}\",{um}]],AXIS[\"easting (E)\",east,ORDER[2],LENGTHUNIT[\"{unit_name}\",{um}]]",
            um = fmt_num(to_meter)
        ),
        AxisOrder::En => format!(
            "CS[Cartesian,2],AXIS[\"easting (E)\",east,ORDER[1],LENGTHUNIT[\"{unit_name}\",{um}]],AXIS[\"northing (N)\",north,ORDER[2],LENGTHUNIT[\"{unit_name}\",{um}]]",
            um = fmt_num(to_meter)
        ),
    };

    let core = format!(
        "PROJCRS[\"{name}\",BASEGEOGCRS[\"{gname}\",{datum}],CONVERSION[\"{name}\",METHOD[\"{method}\"]{params}],{axes}{bbox}{id}]",
        name = escape_wkt_str(&def.name),
        gname = escape_wkt_str(&meta.geog_name),
        datum = datum_block,
        method = method_name,
        params = params_str,
        axes = axes,
        bbox = bbox_clause,
        id = id_clause,
    );
    Ok(wrap_wkt2_boundcrs_if_needed(core, meta.towgs84.as_deref()))
}

fn wrap_wkt2_boundcrs_if_needed(core_crs: String, towgs84: Option<&str>) -> String {
    let Some(raw) = towgs84 else {
        return core_crs;
    };
    let nums: Vec<f64> = raw
        .split(',')
        .filter_map(|s| s.trim().parse::<f64>().ok())
        .collect();
    let abridged = match nums.as_slice() {
        [dx, dy, dz] => format!(
            "ABRIDGEDTRANSFORMATION[\"Transformation to WGS84\",METHOD[\"Geocentric translations (geog2D domain)\"],PARAMETER[\"X-axis translation\",{},LENGTHUNIT[\"metre\",1]],PARAMETER[\"Y-axis translation\",{},LENGTHUNIT[\"metre\",1]],PARAMETER[\"Z-axis translation\",{},LENGTHUNIT[\"metre\",1]]]",
            fmt_num(*dx),
            fmt_num(*dy),
            fmt_num(*dz),
        ),
        [dx, dy, dz, rx, ry, rz, ds] => format!(
            "ABRIDGEDTRANSFORMATION[\"Transformation to WGS84\",METHOD[\"Position Vector transformation (geog2D domain)\"],PARAMETER[\"X-axis translation\",{},LENGTHUNIT[\"metre\",1]],PARAMETER[\"Y-axis translation\",{},LENGTHUNIT[\"metre\",1]],PARAMETER[\"Z-axis translation\",{},LENGTHUNIT[\"metre\",1]],PARAMETER[\"X-axis rotation\",{},ANGLEUNIT[\"arc-second\",0.00000484813681109536]],PARAMETER[\"Y-axis rotation\",{},ANGLEUNIT[\"arc-second\",0.00000484813681109536]],PARAMETER[\"Z-axis rotation\",{},ANGLEUNIT[\"arc-second\",0.00000484813681109536]],PARAMETER[\"Scale difference\",{},SCALEUNIT[\"parts per million\",0.000001]]]",
            fmt_num(*dx),
            fmt_num(*dy),
            fmt_num(*dz),
            fmt_num(*rx),
            fmt_num(*ry),
            fmt_num(*rz),
            fmt_num(*ds),
        ),
        _ => return core_crs,
    };

    format!(
        "BOUNDCRS[SOURCECRS[{core_crs}],TARGETCRS[GEOGCRS[\"WGS 84\",DATUM[\"World Geodetic System 1984\",ELLIPSOID[\"WGS 84\",6378137,298.257223563,LENGTHUNIT[\"metre\",1]]],CS[ellipsoidal,2],AXIS[\"latitude\",north,ORDER[1],ANGLEUNIT[\"degree\",0.0174532925199433]],AXIS[\"longitude\",east,ORDER[2],ANGLEUNIT[\"degree\",0.0174532925199433]],ID[\"EPSG\",4326]]],{abridged}]"
    )
}

#[derive(Debug, Clone, Copy)]
enum Wkt2ParamUnit {
    Degree,
    Scale,
    Linear,
}

fn is_web_mercator_spec(spec: &Proj4Spec) -> bool {
    spec.proj == "merc"
        && spec
            .f64("a")
            .is_some_and(|a| (a - 6_378_137.0).abs() < 1e-3)
        && spec
            .f64("b")
            .is_some_and(|b| (b - 6_378_137.0).abs() < 1e-3)
}

fn proj4_to_wkt_projection(
    spec: &Proj4Spec,
    to_meter: f64,
    esri_dialect: bool,
) -> GsResult<(&'static str, Vec<(&'static str, f64)>)> {
    let x0 = spec.f64("x_0").unwrap_or(0.0) / to_meter;
    let y0 = spec.f64("y_0").unwrap_or(0.0) / to_meter;

    if is_web_mercator_spec(spec) {
        let lon0 = spec.f64("lon_0").unwrap_or(0.0);
        if esri_dialect {
            return Ok((
                "Mercator_Auxiliary_Sphere",
                vec![
                    ("False_Easting", x0),
                    ("False_Northing", y0),
                    ("Central_Meridian", lon0),
                    ("Standard_Parallel_1", 0.0),
                    ("Auxiliary_Sphere_Type", 0.0),
                ],
            ));
        }
        return Ok((
            "Mercator_1SP",
            vec![
                ("central_meridian", lon0),
                ("scale_factor", 1.0),
                ("false_easting", x0),
                ("false_northing", y0),
            ],
        ));
    }

    let k = spec.f64("k_0").or_else(|| spec.f64("k")).unwrap_or(1.0);
    let lat0 = spec.f64("lat_0").unwrap_or(0.0);
    let lon0 = spec.f64("lon_0").unwrap_or(0.0);

    match spec.proj.as_str() {
        "utm" => {
            let zone = spec.f64("zone").unwrap_or(1.0);
            let cm = (zone - 1.0) * 6.0 - 177.0;
            let fn_m = if spec.has_flag("south") {
                10_000_000.0
            } else {
                0.0
            };
            Ok((
                "Transverse_Mercator",
                vec![
                    ("latitude_of_origin", 0.0),
                    ("central_meridian", cm),
                    ("scale_factor", 0.9996),
                    ("false_easting", 500_000.0 / to_meter),
                    ("false_northing", fn_m / to_meter),
                ],
            ))
        }
        "tmerc" | "etmerc" => Ok((
            if esri_dialect && (k - 1.0).abs() < 1e-9 {
                "Gauss_Kruger"
            } else {
                "Transverse_Mercator"
            },
            vec![
                ("latitude_of_origin", lat0),
                ("central_meridian", lon0),
                ("scale_factor", k),
                ("false_easting", x0),
                ("false_northing", y0),
            ],
        )),
        "merc" => {
            if let Some(lat_ts) = spec.f64("lat_ts") {
                Ok((
                    "Mercator_2SP",
                    vec![
                        ("standard_parallel_1", lat_ts),
                        ("central_meridian", lon0),
                        ("false_easting", x0),
                        ("false_northing", y0),
                    ],
                ))
            } else {
                Ok((
                    "Mercator_1SP",
                    vec![
                        ("central_meridian", lon0),
                        ("scale_factor", k),
                        ("false_easting", x0),
                        ("false_northing", y0),
                    ],
                ))
            }
        }
        "lcc" => {
            let lat1 = spec.f64("lat_1").unwrap_or(lat0);
            if let Some(lat2) = spec.f64("lat_2") {
                Ok((
                    "Lambert_Conformal_Conic_2SP",
                    vec![
                        ("standard_parallel_1", lat1),
                        ("standard_parallel_2", lat2),
                        ("latitude_of_origin", lat0),
                        ("central_meridian", lon0),
                        ("false_easting", x0),
                        ("false_northing", y0),
                    ],
                ))
            } else {
                Ok((
                    "Lambert_Conformal_Conic_1SP",
                    vec![
                        ("latitude_of_origin", lat0),
                        ("central_meridian", lon0),
                        ("scale_factor", k),
                        ("false_easting", x0),
                        ("false_northing", y0),
                    ],
                ))
            }
        }
        "aea" => Ok((
            "Albers_Conic_Equal_Area",
            vec![
                ("standard_parallel_1", spec.f64("lat_1").unwrap_or(0.0)),
                ("standard_parallel_2", spec.f64("lat_2").unwrap_or(0.0)),
                ("latitude_of_center", lat0),
                ("longitude_of_center", lon0),
                ("false_easting", x0),
                ("false_northing", y0),
            ],
        )),
        "laea" => Ok((
            "Lambert_Azimuthal_Equal_Area",
            vec![
                ("latitude_of_center", lat0),
                ("longitude_of_center", lon0),
                ("false_easting", x0),
                ("false_northing", y0),
            ],
        )),
        "stere" => {
            let mut params = vec![("latitude_of_origin", lat0), ("central_meridian", lon0)];
            if let Some(lat_ts) = spec.f64("lat_ts") {
                params.push(("standard_parallel_1", lat_ts));
            } else {
                params.push(("scale_factor", k));
            }
            params.push(("false_easting", x0));
            params.push(("false_northing", y0));
            Ok(("Polar_Stereographic", params))
        }
        "sterea" => Ok((
            "Oblique_Stereographic",
            vec![
                ("latitude_of_origin", lat0),
                ("central_meridian", lon0),
                ("scale_factor", k),
                ("false_easting", x0),
                ("false_northing", y0),
            ],
        )),
        "eqc" => Ok((
            "Equirectangular",
            vec![
                ("latitude_of_origin", lat0),
                ("central_meridian", lon0),
                ("standard_parallel_1", spec.f64("lat_ts").unwrap_or(0.0)),
                ("false_easting", x0),
                ("false_northing", y0),
            ],
        )),
        other => Err(GsError::Crs {
            message: format!("WKT1 emission not implemented for projection '+proj={other}'"),
            code: None,
        }),
    }
}

type Wkt2Param = (&'static str, f64, Wkt2ParamUnit);
type Wkt2ConversionSpec = (&'static str, Vec<Wkt2Param>);

fn proj4_to_wkt2_conversion(spec: &Proj4Spec, to_meter: f64) -> GsResult<Wkt2ConversionSpec> {
    let x0 = spec.f64("x_0").unwrap_or(0.0) / to_meter;
    let y0 = spec.f64("y_0").unwrap_or(0.0) / to_meter;
    let k = spec.f64("k_0").or_else(|| spec.f64("k")).unwrap_or(1.0);
    let lat0 = spec.f64("lat_0").unwrap_or(0.0);
    let lon0 = spec.f64("lon_0").unwrap_or(0.0);

    if is_web_mercator_spec(spec) {
        return Ok((
            "Popular Visualisation Pseudo Mercator",
            vec![
                ("Latitude of natural origin", 0.0, Wkt2ParamUnit::Degree),
                ("Longitude of natural origin", lon0, Wkt2ParamUnit::Degree),
                ("False easting", x0, Wkt2ParamUnit::Linear),
                ("False northing", y0, Wkt2ParamUnit::Linear),
            ],
        ));
    }

    match spec.proj.as_str() {
        "utm" => {
            let zone = spec.f64("zone").unwrap_or(1.0);
            let cm = (zone - 1.0) * 6.0 - 177.0;
            let fn_m = if spec.has_flag("south") {
                10_000_000.0
            } else {
                0.0
            };
            Ok((
                "Transverse Mercator",
                vec![
                    ("Latitude of natural origin", 0.0, Wkt2ParamUnit::Degree),
                    ("Longitude of natural origin", cm, Wkt2ParamUnit::Degree),
                    (
                        "Scale factor at natural origin",
                        0.9996,
                        Wkt2ParamUnit::Scale,
                    ),
                    ("False easting", 500_000.0 / to_meter, Wkt2ParamUnit::Linear),
                    ("False northing", fn_m / to_meter, Wkt2ParamUnit::Linear),
                ],
            ))
        }
        "tmerc" | "etmerc" => Ok((
            "Transverse Mercator",
            vec![
                ("Latitude of natural origin", lat0, Wkt2ParamUnit::Degree),
                ("Longitude of natural origin", lon0, Wkt2ParamUnit::Degree),
                ("Scale factor at natural origin", k, Wkt2ParamUnit::Scale),
                ("False easting", x0, Wkt2ParamUnit::Linear),
                ("False northing", y0, Wkt2ParamUnit::Linear),
            ],
        )),
        "merc" => {
            if let Some(lat_ts) = spec.f64("lat_ts") {
                Ok((
                    "Mercator (variant B)",
                    vec![
                        (
                            "Latitude of 1st standard parallel",
                            lat_ts,
                            Wkt2ParamUnit::Degree,
                        ),
                        ("Longitude of natural origin", lon0, Wkt2ParamUnit::Degree),
                        ("False easting", x0, Wkt2ParamUnit::Linear),
                        ("False northing", y0, Wkt2ParamUnit::Linear),
                    ],
                ))
            } else {
                Ok((
                    "Mercator (variant A)",
                    vec![
                        ("Latitude of natural origin", lat0, Wkt2ParamUnit::Degree),
                        ("Longitude of natural origin", lon0, Wkt2ParamUnit::Degree),
                        ("Scale factor at natural origin", k, Wkt2ParamUnit::Scale),
                        ("False easting", x0, Wkt2ParamUnit::Linear),
                        ("False northing", y0, Wkt2ParamUnit::Linear),
                    ],
                ))
            }
        }
        "lcc" => {
            let lat1 = spec.f64("lat_1").unwrap_or(lat0);
            if let Some(lat2) = spec.f64("lat_2") {
                Ok((
                    "Lambert Conic Conformal (2SP)",
                    vec![
                        ("Latitude of false origin", lat0, Wkt2ParamUnit::Degree),
                        ("Longitude of false origin", lon0, Wkt2ParamUnit::Degree),
                        (
                            "Latitude of 1st standard parallel",
                            lat1,
                            Wkt2ParamUnit::Degree,
                        ),
                        (
                            "Latitude of 2nd standard parallel",
                            lat2,
                            Wkt2ParamUnit::Degree,
                        ),
                        ("Easting at false origin", x0, Wkt2ParamUnit::Linear),
                        ("Northing at false origin", y0, Wkt2ParamUnit::Linear),
                    ],
                ))
            } else {
                Ok((
                    "Lambert Conic Conformal (1SP)",
                    vec![
                        ("Latitude of natural origin", lat0, Wkt2ParamUnit::Degree),
                        ("Longitude of natural origin", lon0, Wkt2ParamUnit::Degree),
                        ("Scale factor at natural origin", k, Wkt2ParamUnit::Scale),
                        ("False easting", x0, Wkt2ParamUnit::Linear),
                        ("False northing", y0, Wkt2ParamUnit::Linear),
                    ],
                ))
            }
        }
        "aea" => Ok((
            "Albers Equal Area",
            vec![
                ("Latitude of false origin", lat0, Wkt2ParamUnit::Degree),
                ("Longitude of false origin", lon0, Wkt2ParamUnit::Degree),
                (
                    "Latitude of 1st standard parallel",
                    spec.f64("lat_1").unwrap_or(0.0),
                    Wkt2ParamUnit::Degree,
                ),
                (
                    "Latitude of 2nd standard parallel",
                    spec.f64("lat_2").unwrap_or(0.0),
                    Wkt2ParamUnit::Degree,
                ),
                ("Easting at false origin", x0, Wkt2ParamUnit::Linear),
                ("Northing at false origin", y0, Wkt2ParamUnit::Linear),
            ],
        )),
        "laea" => Ok((
            "Lambert Azimuthal Equal Area",
            vec![
                ("Latitude of natural origin", lat0, Wkt2ParamUnit::Degree),
                ("Longitude of natural origin", lon0, Wkt2ParamUnit::Degree),
                ("False easting", x0, Wkt2ParamUnit::Linear),
                ("False northing", y0, Wkt2ParamUnit::Linear),
            ],
        )),
        "stere" => {
            if let Some(lat_ts) = spec.f64("lat_ts") {
                Ok((
                    "Polar Stereographic (variant B)",
                    vec![
                        (
                            "Latitude of standard parallel",
                            lat_ts,
                            Wkt2ParamUnit::Degree,
                        ),
                        ("Longitude of origin", lon0, Wkt2ParamUnit::Degree),
                        ("False easting", x0, Wkt2ParamUnit::Linear),
                        ("False northing", y0, Wkt2ParamUnit::Linear),
                    ],
                ))
            } else {
                Ok((
                    "Polar Stereographic (variant A)",
                    vec![
                        ("Latitude of natural origin", lat0, Wkt2ParamUnit::Degree),
                        ("Longitude of natural origin", lon0, Wkt2ParamUnit::Degree),
                        ("Scale factor at natural origin", k, Wkt2ParamUnit::Scale),
                        ("False easting", x0, Wkt2ParamUnit::Linear),
                        ("False northing", y0, Wkt2ParamUnit::Linear),
                    ],
                ))
            }
        }
        "sterea" => Ok((
            "Oblique Stereographic",
            vec![
                ("Latitude of natural origin", lat0, Wkt2ParamUnit::Degree),
                ("Longitude of natural origin", lon0, Wkt2ParamUnit::Degree),
                ("Scale factor at natural origin", k, Wkt2ParamUnit::Scale),
                ("False easting", x0, Wkt2ParamUnit::Linear),
                ("False northing", y0, Wkt2ParamUnit::Linear),
            ],
        )),
        "eqc" => Ok((
            "Equidistant Cylindrical",
            vec![
                (
                    "Latitude of 1st standard parallel",
                    spec.f64("lat_ts").unwrap_or(0.0),
                    Wkt2ParamUnit::Degree,
                ),
                ("Longitude of natural origin", lon0, Wkt2ParamUnit::Degree),
                ("False easting", x0, Wkt2ParamUnit::Linear),
                ("False northing", y0, Wkt2ParamUnit::Linear),
            ],
        )),
        other => Err(GsError::Crs {
            message: format!("WKT2 emission not implemented for projection '+proj={other}'"),
            code: None,
        }),
    }
}
