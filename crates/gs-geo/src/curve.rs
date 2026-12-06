//! OGC Simple Features / ISO 13249-3 curved geometry model and linearization (`GEO-15`).
//!
//! Clean-room implementation based on OGC Simple Feature Access 1.2.1 (ISO 19125-1)
//! and ISO/IEC 13249-3 (SQL/MM Part 3: Spatial) definitions for `CircularString`,
//! `CompoundCurve`, `CurvePolygon`, `MultiCurve`, and `MultiSurface`.

use geo_types::{
    Coord, Geometry as GeoTypesGeometry, LineString, MultiLineString, MultiPolygon, Polygon,
};
use gs_kernel::{GsError, GsResult};
use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_PI_2, TAU};

/// Controls how circular arcs are approximated as piecewise-linear segments (`GEO-15`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LinearizationOptions {
    /// Minimum number of segments per 90-degree quadrant (default: `16`).
    pub segments_per_quadrant: usize,
    /// Optional maximum chord-to-arc sagitta error in coordinate units.
    /// When set, the arc is subdivided finely enough that max deviation <= `max_chord_error`.
    pub max_chord_error: Option<f64>,
    /// Hard safety upper bound on segments emitted for any single 3-point arc (default: `4096`).
    pub max_segments_per_arc: usize,
}

impl Default for LinearizationOptions {
    fn default() -> Self {
        Self {
            segments_per_quadrant: 16,
            max_chord_error: None,
            max_segments_per_arc: 4096,
        }
    }
}

impl LinearizationOptions {
    /// Create options targeting a specific quadrant segment count.
    #[must_use]
    pub const fn with_quadrant_segments(segments_per_quadrant: usize) -> Self {
        Self {
            segments_per_quadrant,
            max_chord_error: None,
            max_segments_per_arc: 4096,
        }
    }

    /// Create adaptive options bounded by maximum sagitta error.
    #[must_use]
    pub const fn with_max_chord_error(max_chord_error: f64) -> Self {
        Self {
            segments_per_quadrant: 8,
            max_chord_error: Some(max_chord_error),
            max_segments_per_arc: 4096,
        }
    }
}

/// Sequence of one or more connected 3-point circular arcs (`CIRCULARSTRING`).
///
/// Per OGC SFA 1.2.1 §6.1.6.1, a non-empty `CircularString` must have an odd number
/// of control points `>= 3`: `(p0, p1, p2)`, `(p2, p3, p4)`, ...
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CircularString {
    pub coords: Vec<Coord<f64>>,
}

impl CircularString {
    /// Construct a validated `CircularString`.
    pub fn new(coords: Vec<Coord<f64>>) -> GsResult<Self> {
        if !coords.is_empty() && (coords.len() < 3 || coords.len() % 2 == 0) {
            return Err(GsError::Validation {
                message: format!(
                    "CircularString must be empty or have an odd vertex count >= 3 (got {})",
                    coords.len()
                ),
                locator: Some("circular_string".to_owned()),
            });
        }
        Ok(Self { coords })
    }

    /// Linearize this circular string into a [`LineString<f64>`].
    pub fn linearize(&self, options: LinearizationOptions) -> GsResult<LineString<f64>> {
        linearize_circular_string(self, options)
    }
}

/// A single component inside a [`CompoundCurve`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CurveComponent {
    Linear(LineString<f64>),
    Circular(CircularString),
}

/// Continuous curve composed of connected linear and circular-arc segments (`COMPOUNDCURVE`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompoundCurve {
    pub components: Vec<CurveComponent>,
}

impl CompoundCurve {
    /// Linearize all components into a single continuous [`LineString<f64>`].
    pub fn linearize(&self, options: LinearizationOptions) -> GsResult<LineString<f64>> {
        linearize_compound_curve(self, options)
    }
}

/// Planar surface bounded by an exterior [`CompoundCurve`] and zero or more interior holes (`CURVEPOLYGON`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurvePolygon {
    pub exterior: CompoundCurve,
    pub interiors: Vec<CompoundCurve>,
}

impl CurvePolygon {
    /// Linearize exterior and interior curve rings into a closed [`Polygon<f64>`].
    pub fn linearize(&self, options: LinearizationOptions) -> GsResult<Polygon<f64>> {
        linearize_curve_polygon(self, options)
    }
}

/// Collection of [`CompoundCurve`] elements (`MULTICURVE`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiCurve {
    pub curves: Vec<CompoundCurve>,
}

/// Collection of [`CurvePolygon`] elements (`MULTISURFACE`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiSurface {
    pub surfaces: Vec<CurvePolygon>,
}

/// Unified curved geometry enum (`GEO-15`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CurvedGeometry {
    CircularString(CircularString),
    CompoundCurve(CompoundCurve),
    CurvePolygon(CurvePolygon),
    MultiCurve(MultiCurve),
    MultiSurface(MultiSurface),
}

impl CurvedGeometry {
    /// Linearize into a standard 2D [`geo_types::Geometry<f64>`].
    pub fn linearize(&self, options: LinearizationOptions) -> GsResult<GeoTypesGeometry<f64>> {
        linearize_curved_geometry(self, options)
    }
}

/// Linearize a 3-point circular arc `(p0, p1, p2)` and append vertices after `p0` to `out`.
///
/// Handles:
/// - Exact origin-shifted circumcenter computation for numerical stability on projected CRS
/// - Closed full-circle encoding (`p0 == p2`, with `p1` as the diametrically opposite point)
/// - Collinear / degenerate fallback to straight segments `p0 -> p1 -> p2`
pub fn linearize_arc(
    p0: Coord<f64>,
    p1: Coord<f64>,
    p2: Coord<f64>,
    options: LinearizationOptions,
    out: &mut Vec<Coord<f64>>,
) -> GsResult<()> {
    for c in [p0, p1, p2] {
        if !c.x.is_finite() || !c.y.is_finite() {
            return Err(GsError::Validation {
                message: format!("non-finite coordinate in circular arc ({}, {})", c.x, c.y),
                locator: Some("curve".to_owned()),
            });
        }
    }

    let quad_segs = options.segments_per_quadrant.max(1);
    let max_segs = options.max_segments_per_arc.max(4);
    let max_angle_step = FRAC_PI_2 / quad_segs as f64;

    // Shift origin to p0 for stability with large projected coordinates (e.g. Web Mercator / UTM).
    let ax = p1.x - p0.x;
    let ay = p1.y - p0.y;
    let bx = p2.x - p0.x;
    let by = p2.y - p0.y;

    let dist_02 = bx.hypot(by);
    let dist_01 = ax.hypot(ay);

    // Case 1: Closed full circle (p0 == p2, p1 is the opposite point on the diameter).
    if dist_02 <= 1e-12 * dist_01.max(1.0) {
        if dist_01 <= 1e-12 {
            // Completely degenerate point arc.
            push_dedup(out, p2);
            return Ok(());
        }
        let cx = 0.5 * (p0.x + p1.x);
        let cy = 0.5 * (p0.y + p1.y);
        let radius = 0.5 * dist_01;
        let a0 = (p0.y - cy).atan2(p0.x - cx);
        let steps = compute_step_count(
            TAU,
            radius,
            max_angle_step,
            options.max_chord_error,
            max_segs,
        )
        .max(4);
        for k in 1..steps {
            let theta = a0 + TAU * (k as f64 / steps as f64);
            push_dedup(
                out,
                Coord {
                    x: cx + radius * theta.cos(),
                    y: cy + radius * theta.sin(),
                },
            );
        }
        push_dedup(out, p2);
        return Ok(());
    }

    // Case 2: Determinant for circumcenter of (0,0), (ax,ay), (bx,by).
    let cross = ax * by - ay * bx;
    let scale = (ax * ax + ay * ay).max(bx * bx + by * by).max(1.0);
    if cross.abs() <= 1e-12 * scale {
        // Collinear points -> emit straight line through intermediate point.
        push_dedup(out, p1);
        push_dedup(out, p2);
        return Ok(());
    }

    let d = 2.0 * cross;
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let ux = (by * a2 - ay * b2) / d;
    let uy = (ax * b2 - bx * a2) / d;
    let cx = p0.x + ux;
    let cy = p0.y + uy;
    let radius = ux.hypot(uy);

    if !radius.is_finite() || radius <= 1e-12 {
        push_dedup(out, p1);
        push_dedup(out, p2);
        return Ok(());
    }

    let a0 = (p0.y - cy).atan2(p0.x - cx);
    let a1 = (p1.y - cy).atan2(p1.x - cx);
    let a2_ang = (p2.y - cy).atan2(p2.x - cx);

    // Determine sweep direction such that the arc passes from a0 through a1 to a2_ang.
    let ccw_01 = (a1 - a0).rem_euclid(TAU);
    let ccw_02 = (a2_ang - a0).rem_euclid(TAU);
    let sweep = if ccw_01 < ccw_02 {
        ccw_02
    } else {
        // Go clockwise from a0 to a2_ang.
        let cw_02 = (a0 - a2_ang).rem_euclid(TAU);
        -cw_02
    };

    let steps = compute_step_count(
        sweep.abs(),
        radius,
        max_angle_step,
        options.max_chord_error,
        max_segs,
    );

    for k in 1..steps {
        let theta = a0 + sweep * (k as f64 / steps as f64);
        push_dedup(
            out,
            Coord {
                x: cx + radius * theta.cos(),
                y: cy + radius * theta.sin(),
            },
        );
    }
    push_dedup(out, p2);
    Ok(())
}

fn compute_step_count(
    sweep_abs: f64,
    radius: f64,
    max_angle_step: f64,
    max_chord_error: Option<f64>,
    max_segs: usize,
) -> usize {
    let mut steps = (sweep_abs / max_angle_step).ceil() as usize;
    if let Some(err) = max_chord_error {
        if err > 0.0 && err < radius {
            // Sagitta error: e = r * (1 - cos(dtheta / 2))  =>  dtheta = 2 * acos(1 - e / r)
            let cos_half = (1.0 - err / radius).clamp(-1.0, 1.0);
            let step_angle = 2.0 * cos_half.acos();
            if step_angle > 1e-12 {
                let err_steps = (sweep_abs / step_angle).ceil() as usize;
                steps = steps.max(err_steps);
            }
        }
    }
    steps.clamp(2, max_segs)
}

fn push_dedup(out: &mut Vec<Coord<f64>>, c: Coord<f64>) {
    if let Some(last) = out.last() {
        if (last.x - c.x).abs() <= 1e-12 && (last.y - c.y).abs() <= 1e-12 {
            return;
        }
    }
    out.push(c);
}

/// Linearize a [`CircularString`] into a [`LineString<f64>`].
pub fn linearize_circular_string(
    cs: &CircularString,
    options: LinearizationOptions,
) -> GsResult<LineString<f64>> {
    if cs.coords.is_empty() {
        return Ok(LineString::new(Vec::new()));
    }
    if cs.coords.len() < 3 || cs.coords.len() % 2 == 0 {
        return Err(GsError::Validation {
            message: format!(
                "CircularString must have an odd number of points >= 3 (got {})",
                cs.coords.len()
            ),
            locator: Some("circular_string".to_owned()),
        });
    }

    let mut out = Vec::with_capacity(cs.coords.len() * options.segments_per_quadrant.max(2));
    out.push(cs.coords[0]);
    let mut i = 0;
    while i + 2 < cs.coords.len() {
        linearize_arc(
            cs.coords[i],
            cs.coords[i + 1],
            cs.coords[i + 2],
            options,
            &mut out,
        )?;
        i += 2;
    }
    Ok(LineString::new(out))
}

/// Linearize a [`CompoundCurve`] into a single [`LineString<f64>`].
pub fn linearize_compound_curve(
    cc: &CompoundCurve,
    options: LinearizationOptions,
) -> GsResult<LineString<f64>> {
    let mut out = Vec::new();
    for comp in &cc.components {
        match comp {
            CurveComponent::Linear(ls) => {
                for &c in &ls.0 {
                    push_dedup(&mut out, c);
                }
            }
            CurveComponent::Circular(cs) => {
                let lin = linearize_circular_string(cs, options)?;
                for c in lin.0 {
                    push_dedup(&mut out, c);
                }
            }
        }
    }
    Ok(LineString::new(out))
}

/// Linearize a [`CurvePolygon`] into a closed [`Polygon<f64>`].
pub fn linearize_curve_polygon(
    cp: &CurvePolygon,
    options: LinearizationOptions,
) -> GsResult<Polygon<f64>> {
    let mut ext = linearize_compound_curve(&cp.exterior, options)?;
    close_ring(&mut ext.0);
    let mut interiors = Vec::with_capacity(cp.interiors.len());
    for hole in &cp.interiors {
        let mut ring = linearize_compound_curve(hole, options)?;
        close_ring(&mut ring.0);
        if ring.0.len() >= 4 {
            interiors.push(ring);
        }
    }
    Ok(Polygon::new(ext, interiors))
}

fn close_ring(coords: &mut Vec<Coord<f64>>) {
    if let (Some(&first), Some(&last)) = (coords.first(), coords.last()) {
        if (first.x - last.x).abs() > 1e-12 || (first.y - last.y).abs() > 1e-12 {
            coords.push(first);
        } else if coords.len() >= 2 {
            // Snap exact closing coordinate so first == last bitwise.
            if let Some(end) = coords.last_mut() {
                *end = first;
            }
        }
    }
}

/// Linearize any [`CurvedGeometry`] into a 2D [`geo_types::Geometry<f64>`].
pub fn linearize_curved_geometry(
    curved: &CurvedGeometry,
    options: LinearizationOptions,
) -> GsResult<GeoTypesGeometry<f64>> {
    match curved {
        CurvedGeometry::CircularString(cs) => Ok(GeoTypesGeometry::LineString(
            linearize_circular_string(cs, options)?,
        )),
        CurvedGeometry::CompoundCurve(cc) => Ok(GeoTypesGeometry::LineString(
            linearize_compound_curve(cc, options)?,
        )),
        CurvedGeometry::CurvePolygon(cp) => Ok(GeoTypesGeometry::Polygon(linearize_curve_polygon(
            cp, options,
        )?)),
        CurvedGeometry::MultiCurve(mc) => {
            let mut lines = Vec::with_capacity(mc.curves.len());
            for c in &mc.curves {
                lines.push(linearize_compound_curve(c, options)?);
            }
            Ok(GeoTypesGeometry::MultiLineString(MultiLineString(lines)))
        }
        CurvedGeometry::MultiSurface(ms) => {
            let mut polys = Vec::with_capacity(ms.surfaces.len());
            for s in &ms.surfaces {
                polys.push(linearize_curve_polygon(s, options)?);
            }
            Ok(GeoTypesGeometry::MultiPolygon(MultiPolygon(polys)))
        }
    }
}

/// Parse an OGC curved WKT string (`CIRCULARSTRING`, `COMPOUNDCURVE`, `CURVEPOLYGON`,
/// `MULTICURVE`, `MULTISURFACE`) and linearize it into a [`GeoTypesGeometry<f64>`].
pub fn parse_and_linearize_curved_wkt(
    input: &str,
    options: LinearizationOptions,
) -> GsResult<GeoTypesGeometry<f64>> {
    let curved = parse_curved_wkt(input)?;
    linearize_curved_geometry(&curved, options)
}

/// Parse an OGC curved WKT string into a [`CurvedGeometry`] AST.
pub fn parse_curved_wkt(input: &str) -> GsResult<CurvedGeometry> {
    let mut parser = CurveWktParser::new(input);
    let geom = parser.parse_geometry()?;
    parser.skip_ws();
    if !parser.is_eof() {
        return Err(GsError::invalid_param(
            "wkt",
            format!(
                "unexpected trailing tokens in curved WKT at pos {}",
                parser.pos
            ),
        ));
    }
    Ok(geom)
}

struct CurveWktParser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> CurveWktParser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_ascii_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn peek_char(&mut self) -> Option<char> {
        self.skip_ws();
        self.rest().chars().next()
    }

    fn expect_char(&mut self, expected: char) -> GsResult<()> {
        self.skip_ws();
        match self.rest().chars().next() {
            Some(c) if c == expected => {
                self.pos += c.len_utf8();
                Ok(())
            }
            other => Err(GsError::invalid_param(
                "wkt",
                format!(
                    "expected '{expected}' at byte {}, found {other:?}",
                    self.pos
                ),
            )),
        }
    }

    fn read_word(&mut self) -> String {
        self.skip_ws();
        let start = self.pos;
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_ascii_alphabetic() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        self.src[start..self.pos].to_ascii_uppercase()
    }

    fn peek_word(&mut self) -> String {
        let saved = self.pos;
        let w = self.read_word();
        self.pos = saved;
        w
    }

    fn consume_optional_dim_modifier(&mut self) {
        let saved = self.pos;
        let w = self.read_word();
        if !matches!(w.as_str(), "Z" | "M" | "ZM") {
            self.pos = saved;
        }
    }

    fn consume_empty(&mut self) -> bool {
        let saved = self.pos;
        if self.read_word() == "EMPTY" {
            true
        } else {
            self.pos = saved;
            false
        }
    }

    fn read_number(&mut self) -> GsResult<f64> {
        self.skip_ws();
        let start = self.pos;
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_ascii_digit() || matches!(ch, '+' | '-' | '.' | 'e' | 'E') {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        let slice = &self.src[start..self.pos];
        slice.parse::<f64>().map_err(|_| {
            GsError::invalid_param(
                "wkt",
                format!("expected floating-point coordinate at byte {start}, got '{slice}'"),
            )
        })
    }

    fn read_coord_seq(&mut self) -> GsResult<Vec<Coord<f64>>> {
        self.expect_char('(')?;
        let mut coords = Vec::new();
        loop {
            let x = self.read_number()?;
            let y = self.read_number()?;
            // Skip optional Z / M numbers if present before ',' or ')'.
            loop {
                match self.peek_char() {
                    Some(',') | Some(')') | None => break,
                    _ => {
                        let _ = self.read_number()?;
                    }
                }
            }
            coords.push(Coord { x, y });
            match self.peek_char() {
                Some(',') => {
                    self.expect_char(',')?;
                }
                Some(')') => {
                    self.expect_char(')')?;
                    break;
                }
                other => {
                    return Err(GsError::invalid_param(
                        "wkt",
                        format!("expected ',' or ')' in coordinate list, found {other:?}"),
                    ));
                }
            }
        }
        Ok(coords)
    }

    fn parse_circular_string_body(&mut self) -> GsResult<CircularString> {
        self.consume_optional_dim_modifier();
        if self.consume_empty() {
            return Ok(CircularString { coords: Vec::new() });
        }
        let coords = self.read_coord_seq()?;
        CircularString::new(coords)
    }

    fn parse_compound_curve_body(&mut self) -> GsResult<CompoundCurve> {
        self.consume_optional_dim_modifier();
        if self.consume_empty() {
            return Ok(CompoundCurve {
                components: Vec::new(),
            });
        }
        self.expect_char('(')?;
        let mut components = Vec::new();
        loop {
            let comp = self.parse_curve_component()?;
            components.push(comp);
            match self.peek_char() {
                Some(',') => self.expect_char(',')?,
                Some(')') => {
                    self.expect_char(')')?;
                    break;
                }
                other => {
                    return Err(GsError::invalid_param(
                        "wkt",
                        format!("expected ',' or ')' in COMPOUNDCURVE, found {other:?}"),
                    ));
                }
            }
        }
        Ok(CompoundCurve { components })
    }

    fn parse_curve_component(&mut self) -> GsResult<CurveComponent> {
        if self.peek_char() == Some('(') {
            let coords = self.read_coord_seq()?;
            return Ok(CurveComponent::Linear(LineString::new(coords)));
        }
        let kw = self.read_word();
        match kw.as_str() {
            "LINESTRING" | "LINESTRINGZ" | "LINESTRINGM" | "LINESTRINGZM" => {
                self.consume_optional_dim_modifier();
                if self.consume_empty() {
                    Ok(CurveComponent::Linear(LineString::new(Vec::new())))
                } else {
                    Ok(CurveComponent::Linear(LineString::new(
                        self.read_coord_seq()?,
                    )))
                }
            }
            "CIRCULARSTRING" | "CIRCULARSTRINGZ" | "CIRCULARSTRINGM" | "CIRCULARSTRINGZM" => {
                Ok(CurveComponent::Circular(self.parse_circular_string_body()?))
            }
            _ => Err(GsError::invalid_param(
                "wkt",
                format!("unexpected component '{kw}' in COMPOUNDCURVE"),
            )),
        }
    }

    fn parse_curve_ring(&mut self) -> GsResult<CompoundCurve> {
        if self.peek_char() == Some('(') {
            let coords = self.read_coord_seq()?;
            return Ok(CompoundCurve {
                components: vec![CurveComponent::Linear(LineString::new(coords))],
            });
        }
        let kw = self.read_word();
        match kw.as_str() {
            "COMPOUNDCURVE" | "COMPOUNDCURVEZ" | "COMPOUNDCURVEM" | "COMPOUNDCURVEZM" => {
                self.parse_compound_curve_body()
            }
            "CIRCULARSTRING" | "CIRCULARSTRINGZ" | "CIRCULARSTRINGM" | "CIRCULARSTRINGZM" => {
                Ok(CompoundCurve {
                    components: vec![CurveComponent::Circular(self.parse_circular_string_body()?)],
                })
            }
            "LINESTRING" | "LINESTRINGZ" | "LINESTRINGM" | "LINESTRINGZM" => {
                self.consume_optional_dim_modifier();
                let coords = if self.consume_empty() {
                    Vec::new()
                } else {
                    self.read_coord_seq()?
                };
                Ok(CompoundCurve {
                    components: vec![CurveComponent::Linear(LineString::new(coords))],
                })
            }
            _ => Err(GsError::invalid_param(
                "wkt",
                format!("unexpected ring '{kw}' in CURVEPOLYGON"),
            )),
        }
    }

    fn parse_curve_polygon_body(&mut self) -> GsResult<CurvePolygon> {
        self.consume_optional_dim_modifier();
        if self.consume_empty() {
            return Ok(CurvePolygon {
                exterior: CompoundCurve {
                    components: Vec::new(),
                },
                interiors: Vec::new(),
            });
        }
        self.expect_char('(')?;
        let exterior = self.parse_curve_ring()?;
        let mut interiors = Vec::new();
        while self.peek_char() == Some(',') {
            self.expect_char(',')?;
            interiors.push(self.parse_curve_ring()?);
        }
        self.expect_char(')')?;
        Ok(CurvePolygon {
            exterior,
            interiors,
        })
    }

    fn parse_geometry(&mut self) -> GsResult<CurvedGeometry> {
        let kw = self.read_word();
        match kw.as_str() {
            "CIRCULARSTRING" | "CIRCULARSTRINGZ" | "CIRCULARSTRINGM" | "CIRCULARSTRINGZM" => Ok(
                CurvedGeometry::CircularString(self.parse_circular_string_body()?),
            ),
            "COMPOUNDCURVE" | "COMPOUNDCURVEZ" | "COMPOUNDCURVEM" | "COMPOUNDCURVEZM" => Ok(
                CurvedGeometry::CompoundCurve(self.parse_compound_curve_body()?),
            ),
            "CURVEPOLYGON" | "CURVEPOLYGONZ" | "CURVEPOLYGONM" | "CURVEPOLYGONZM" => Ok(
                CurvedGeometry::CurvePolygon(self.parse_curve_polygon_body()?),
            ),
            "MULTICURVE" | "MULTICURVEZ" | "MULTICURVEM" | "MULTICURVEZM" => {
                self.consume_optional_dim_modifier();
                if self.consume_empty() {
                    return Ok(CurvedGeometry::MultiCurve(MultiCurve {
                        curves: Vec::new(),
                    }));
                }
                self.expect_char('(')?;
                let mut curves = Vec::new();
                loop {
                    curves.push(self.parse_curve_ring()?);
                    match self.peek_char() {
                        Some(',') => self.expect_char(',')?,
                        Some(')') => {
                            self.expect_char(')')?;
                            break;
                        }
                        other => {
                            return Err(GsError::invalid_param(
                                "wkt",
                                format!("expected ',' or ')' in MULTICURVE, found {other:?}"),
                            ));
                        }
                    }
                }
                Ok(CurvedGeometry::MultiCurve(MultiCurve { curves }))
            }
            "MULTISURFACE" | "MULTISURFACEZ" | "MULTISURFACEM" | "MULTISURFACEZM" => {
                self.consume_optional_dim_modifier();
                if self.consume_empty() {
                    return Ok(CurvedGeometry::MultiSurface(MultiSurface {
                        surfaces: Vec::new(),
                    }));
                }
                self.expect_char('(')?;
                let mut surfaces = Vec::new();
                loop {
                    let next = self.peek_word();
                    if next.starts_with("CURVEPOLYGON") || next.starts_with("POLYGON") {
                        let _ = self.read_word();
                    }
                    let poly = self.parse_curve_polygon_body()?;
                    surfaces.push(poly);
                    match self.peek_char() {
                        Some(',') => self.expect_char(',')?,
                        Some(')') => {
                            self.expect_char(')')?;
                            break;
                        }
                        other => {
                            return Err(GsError::invalid_param(
                                "wkt",
                                format!("expected ',' or ')' in MULTISURFACE, found {other:?}"),
                            ));
                        }
                    }
                }
                Ok(CurvedGeometry::MultiSurface(MultiSurface { surfaces }))
            }
            _ => Err(GsError::invalid_param(
                "wkt",
                format!("unsupported curved WKT geometry type '{kw}'"),
            )),
        }
    }
}
