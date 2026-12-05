//! Streaming OGC GML 2.1.2 / 3.1.1 / 3.2.1 geometry codec via `quick-xml` (`GEO-05`).
//!
//! Standards referenced:
//! - OGC Geography Markup Language (GML) 2.1.2 (`http://www.opengis.net/gml`)
//! - OGC GML 3.1.1 (`http://www.opengis.net/gml`)
//! - OGC GML 3.2.1 / ISO 19136 (`http://www.opengis.net/gml/3.2`)
//!
//! Security hardening:
//! - Pure pull-parser via `quick-xml::Reader` with zero external entity expansion
//! - Explicitly rejects XML `<!DOCTYPE ...>` / DTD declarations to prevent XXE / billion-laughs
//! - Enforces [`GeometryLimits`] on payload bytes, nesting depth, vertices, and rings

use crate::guard::{check_encoded_size, check_geometry_limits, GeometryLimits};
use crate::model::{
    bbox_to_polygon, empty_point, is_empty_point, CoordDimension, GsGeometry,
};
use geo_types::{
    Coord, Geometry as GeoTypesGeometry, GeometryCollection, LineString, MultiLineString,
    MultiPoint, MultiPolygon, Point, Polygon,
};
use gs_kernel::{BBox2D, GsError, GsResult};
use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::io::Cursor;

/// GML namespace URI for GML 2.1.2 and GML 3.1.1.
pub const GML_2_31_NS: &str = "http://www.opengis.net/gml";
/// GML namespace URI for GML 3.2.1 (ISO 19136).
pub const GML_32_NS: &str = "http://www.opengis.net/gml/3.2";

/// Supported OGC GML schema versions (`GEO-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum GmlVersion {
    /// GML 2.1.2 (`gml:coordinates`, `gml:outerBoundaryIs` / `gml:innerBoundaryIs`).
    Gml2,
    /// GML 3.1.1 (`gml:pos` / `gml:posList`, `gml:exterior` / `gml:interior`).
    Gml31,
    /// GML 3.2.1 / ISO 19136 (`gml:id` required, `http://www.opengis.net/gml/3.2`).
    #[default]
    Gml32,
}

impl GmlVersion {
    /// XML namespace URI for this GML version.
    #[must_use]
    pub const fn namespace_uri(self) -> &'static str {
        match self {
            Self::Gml2 | Self::Gml31 => GML_2_31_NS,
            Self::Gml32 => GML_32_NS,
        }
    }
}

/// Options controlling GML XML serialization (`GEO-05`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GmlWriteOptions {
    pub version: GmlVersion,
    /// Optional `srsName` attribute (e.g. `"EPSG:4326"` or `"urn:ogc:def:crs:EPSG::4326"`).
    /// When `None` and `GsGeometry::srid` is `Some(srid)`, a version-appropriate `srsName` is emitted.
    pub srs_name: Option<String>,
    /// Emit coordinates in North-East (`Y X`) order instead of East-North (`X Y`).
    pub axis_order_ne: bool,
    /// Prefix used to generate `gml:id` attributes (mandatory on GML 3.2 geometries).
    pub gml_id_prefix: String,
    /// Optional decimal precision for formatting floating-point coordinates.
    pub precision: Option<usize>,
    /// Emit `xmlns:gml="..."` on the root geometry element.
    pub declare_namespace: bool,
}

impl Default for GmlWriteOptions {
    fn default() -> Self {
        Self {
            version: GmlVersion::Gml32,
            srs_name: None,
            axis_order_ne: false,
            gml_id_prefix: "geom".to_owned(),
            precision: None,
            declare_namespace: true,
        }
    }
}

/// Options controlling GML XML parsing (`GEO-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct GmlReadOptions {
    /// Interpret incoming coordinate pairs as North-East (`Y X`) and swap back to internal `(X, Y)`.
    pub axis_order_ne: bool,
    /// Resource limits enforced while streaming XML events.
    pub limits: GeometryLimits,
}

// ============================================================================
// Public GML API
// ============================================================================

/// Parse GML 2 / 3.1 / 3.2 geometry XML into a 2D [`geo_types::Geometry<f64>`].
pub fn from_gml(xml: &str) -> GsResult<GeoTypesGeometry<f64>> {
    from_gml_gs(xml).map(|g| g.geom)
}

/// Parse GML 2 / 3.1 / 3.2 geometry XML into a [`GsGeometry`] retaining SRID and Z/M ordinates.
pub fn from_gml_gs(xml: &str) -> GsResult<GsGeometry> {
    from_gml_with_options(xml, &GmlReadOptions::default())
}

/// Parse GML 2 / 3.1 / 3.2 geometry XML with explicit [`GmlReadOptions`].
pub fn from_gml_with_options(xml: &str, options: &GmlReadOptions) -> GsResult<GsGeometry> {
    check_encoded_size(xml.len(), &options.limits)?;
    let mut parser = GmlParser::new(xml, *options);
    parser.parse_root()
}

/// Serialize a 2D [`geo_types::Geometry<f64>`] into GML 2 / 3.1 / 3.2 XML.
pub fn to_gml(geom: &GeoTypesGeometry<f64>, options: &GmlWriteOptions) -> GsResult<String> {
    to_gml_gs(&GsGeometry::from_2d(geom.clone()), options)
}

/// Serialize a [`GsGeometry`] into GML 2 / 3.1 / 3.2 XML preserving SRID and Z/M.
pub fn to_gml_gs(gs: &GsGeometry, options: &GmlWriteOptions) -> GsResult<String> {
    let norm = gs.normalize_ogc();
    let mut writer = Writer::new(Cursor::new(Vec::<u8>::with_capacity(256)));
    let mut state = GmlWriteState {
        options,
        dim: norm.dimension,
        z_vals: &norm.z_values,
        m_vals: &norm.m_values,
        zm_cursor: 0,
        id_counter: 0,
        root_srs: options.srs_name.clone().or_else(|| {
            norm.srid.map(|id| match options.version {
                GmlVersion::Gml2 => format!("http://www.opengis.net/gml/srs/epsg.xml#{id}"),
                GmlVersion::Gml31 | GmlVersion::Gml32 => {
                    format!("urn:ogc:def:crs:EPSG::{id}")
                }
            })
        }),
    };
    state.write_geometry(&mut writer, &norm.geom, true)?;
    let bytes = writer.into_inner().into_inner();
    String::from_utf8(bytes).map_err(|e| GsError::internal(format!("GML UTF-8 error: {e}")))
}

// ============================================================================
// GML Writer
// ============================================================================

struct GmlWriteState<'a> {
    options: &'a GmlWriteOptions,
    dim: CoordDimension,
    z_vals: &'a [f64],
    m_vals: &'a [f64],
    zm_cursor: usize,
    id_counter: usize,
    root_srs: Option<String>,
}

impl<'a> GmlWriteState<'a> {
    fn next_id(&mut self) -> String {
        self.id_counter += 1;
        format!("{}.{}", self.options.gml_id_prefix, self.id_counter)
    }

    fn format_num(&self, v: f64) -> String {
        match self.options.precision {
            Some(p) => format!("{v:.p$}"),
            None => v.to_string(),
        }
    }

    fn push_coord_tokens(&mut self, c: Coord<f64>, sep: char, out: &mut String) {
        let (first, second) = if self.options.axis_order_ne {
            (c.y, c.x)
        } else {
            (c.x, c.y)
        };
        let _ = write!(
            out,
            "{}{sep}{}",
            self.format_num(first),
            self.format_num(second)
        );
        if self.dim.has_z() {
            let zv = self.z_vals.get(self.zm_cursor).copied().unwrap_or(0.0);
            let _ = write!(out, "{sep}{}", self.format_num(zv));
        }
        if self.dim.has_m() {
            let mv = self.m_vals.get(self.zm_cursor).copied().unwrap_or(0.0);
            let _ = write!(out, "{sep}{}", self.format_num(mv));
        }
        self.zm_cursor += 1;
    }

    fn start_geom_elem(&mut self, tag: &str, is_root: bool) -> BytesStart<'static> {
        let mut elem = BytesStart::new(tag.to_owned());
        if is_root && self.options.declare_namespace {
            elem.push_attribute(("xmlns:gml", self.options.version.namespace_uri()));
        }
        if self.options.version == GmlVersion::Gml32 {
            let id = self.next_id();
            elem.push_attribute(("gml:id", id.as_str()));
        }
        if is_root {
            if let Some(ref srs) = self.root_srs {
                elem.push_attribute(("srsName", srs.as_str()));
            }
        }
        if self.options.version != GmlVersion::Gml2 && self.dim != CoordDimension::Xy {
            let dim_str = self.dim.coord_len().to_string();
            elem.push_attribute(("srsDimension", dim_str.as_str()));
        }
        elem
    }

    fn write_xml_err(err: std::io::Error) -> GsError {
        GsError::internal(format!("failed to write GML XML: {err}"))
    }

    fn write_coords_list<W: std::io::Write>(
        &mut self,
        writer: &mut Writer<W>,
        coords: &[Coord<f64>],
    ) -> GsResult<()> {
        match self.options.version {
            GmlVersion::Gml2 => {
                let mut start = BytesStart::new("gml:coordinates");
                start.push_attribute(("decimal", "."));
                start.push_attribute(("cs", ","));
                start.push_attribute(("ts", " "));
                writer
                    .write_event(Event::Start(start))
                    .map_err(Self::write_xml_err)?;
                let mut text = String::with_capacity(coords.len() * 24);
                for (i, &c) in coords.iter().enumerate() {
                    if i > 0 {
                        text.push(' ');
                    }
                    self.push_coord_tokens(c, ',', &mut text);
                }
                writer
                    .write_event(Event::Text(BytesText::new(&text)))
                    .map_err(Self::write_xml_err)?;
                writer
                    .write_event(Event::End(BytesEnd::new("gml:coordinates")))
                    .map_err(Self::write_xml_err)?;
            }
            GmlVersion::Gml31 | GmlVersion::Gml32 => {
                let mut start = BytesStart::new("gml:posList");
                let dim_str = self.dim.coord_len().to_string();
                start.push_attribute(("srsDimension", dim_str.as_str()));
                writer
                    .write_event(Event::Start(start))
                    .map_err(Self::write_xml_err)?;
                let mut text = String::with_capacity(coords.len() * 24);
                for (i, &c) in coords.iter().enumerate() {
                    if i > 0 {
                        text.push(' ');
                    }
                    self.push_coord_tokens(c, ' ', &mut text);
                }
                writer
                    .write_event(Event::Text(BytesText::new(&text)))
                    .map_err(Self::write_xml_err)?;
                writer
                    .write_event(Event::End(BytesEnd::new("gml:posList")))
                    .map_err(Self::write_xml_err)?;
            }
        }
        Ok(())
    }

    fn write_ring<W: std::io::Write>(
        &mut self,
        writer: &mut Writer<W>,
        coords: &[Coord<f64>],
        is_exterior: bool,
    ) -> GsResult<()> {
        let wrapper = match (self.options.version, is_exterior) {
            (GmlVersion::Gml2, true) => "gml:outerBoundaryIs",
            (GmlVersion::Gml2, false) => "gml:innerBoundaryIs",
            (_, true) => "gml:exterior",
            (_, false) => "gml:interior",
        };
        writer
            .write_event(Event::Start(BytesStart::new(wrapper)))
            .map_err(Self::write_xml_err)?;
        writer
            .write_event(Event::Start(BytesStart::new("gml:LinearRing")))
            .map_err(Self::write_xml_err)?;
        self.write_coords_list(writer, coords)?;
        writer
            .write_event(Event::End(BytesEnd::new("gml:LinearRing")))
            .map_err(Self::write_xml_err)?;
        writer
            .write_event(Event::End(BytesEnd::new(wrapper)))
            .map_err(Self::write_xml_err)?;
        Ok(())
    }

    fn write_geometry<W: std::io::Write>(
        &mut self,
        writer: &mut Writer<W>,
        geom: &GeoTypesGeometry<f64>,
        is_root: bool,
    ) -> GsResult<()> {
        match geom {
            GeoTypesGeometry::Point(p) => {
                let start = self.start_geom_elem("gml:Point", is_root);
                writer
                    .write_event(Event::Start(start))
                    .map_err(Self::write_xml_err)?;
                if !is_empty_point(p) {
                    match self.options.version {
                        GmlVersion::Gml2 => {
                            self.write_coords_list(writer, &[p.0])?;
                        }
                        GmlVersion::Gml31 | GmlVersion::Gml32 => {
                            let mut pos = BytesStart::new("gml:pos");
                            if self.dim != CoordDimension::Xy {
                                let d = self.dim.coord_len().to_string();
                                pos.push_attribute(("srsDimension", d.as_str()));
                            }
                            writer
                                .write_event(Event::Start(pos))
                                .map_err(Self::write_xml_err)?;
                            let mut text = String::new();
                            self.push_coord_tokens(p.0, ' ', &mut text);
                            writer
                                .write_event(Event::Text(BytesText::new(&text)))
                                .map_err(Self::write_xml_err)?;
                            writer
                                .write_event(Event::End(BytesEnd::new("gml:pos")))
                                .map_err(Self::write_xml_err)?;
                        }
                    }
                }
                writer
                    .write_event(Event::End(BytesEnd::new("gml:Point")))
                    .map_err(Self::write_xml_err)?;
            }
            GeoTypesGeometry::LineString(ls) => {
                let start = self.start_geom_elem("gml:LineString", is_root);
                writer
                    .write_event(Event::Start(start))
                    .map_err(Self::write_xml_err)?;
                if !ls.0.is_empty() {
                    self.write_coords_list(writer, &ls.0)?;
                }
                writer
                    .write_event(Event::End(BytesEnd::new("gml:LineString")))
                    .map_err(Self::write_xml_err)?;
            }
            GeoTypesGeometry::Polygon(poly) => {
                let start = self.start_geom_elem("gml:Polygon", is_root);
                writer
                    .write_event(Event::Start(start))
                    .map_err(Self::write_xml_err)?;
                if !poly.exterior().0.is_empty() {
                    self.write_ring(writer, &poly.exterior().0, true)?;
                    for ring in poly.interiors() {
                        self.write_ring(writer, &ring.0, false)?;
                    }
                }
                writer
                    .write_event(Event::End(BytesEnd::new("gml:Polygon")))
                    .map_err(Self::write_xml_err)?;
            }
            GeoTypesGeometry::MultiPoint(mp) => {
                let start = self.start_geom_elem("gml:MultiPoint", is_root);
                writer
                    .write_event(Event::Start(start))
                    .map_err(Self::write_xml_err)?;
                for p in &mp.0 {
                    writer
                        .write_event(Event::Start(BytesStart::new("gml:pointMember")))
                        .map_err(Self::write_xml_err)?;
                    self.write_geometry(writer, &GeoTypesGeometry::Point(*p), false)?;
                    writer
                        .write_event(Event::End(BytesEnd::new("gml:pointMember")))
                        .map_err(Self::write_xml_err)?;
                }
                writer
                    .write_event(Event::End(BytesEnd::new("gml:MultiPoint")))
                    .map_err(Self::write_xml_err)?;
            }
            GeoTypesGeometry::MultiLineString(mls) => {
                let (container_tag, member_tag) = match self.options.version {
                    GmlVersion::Gml2 | GmlVersion::Gml31 => {
                        ("gml:MultiLineString", "gml:lineStringMember")
                    }
                    GmlVersion::Gml32 => ("gml:MultiCurve", "gml:curveMember"),
                };
                let start = self.start_geom_elem(container_tag, is_root);
                writer
                    .write_event(Event::Start(start))
                    .map_err(Self::write_xml_err)?;
                for ls in &mls.0 {
                    writer
                        .write_event(Event::Start(BytesStart::new(member_tag)))
                        .map_err(Self::write_xml_err)?;
                    self.write_geometry(
                        writer,
                        &GeoTypesGeometry::LineString(ls.clone()),
                        false,
                    )?;
                    writer
                        .write_event(Event::End(BytesEnd::new(member_tag)))
                        .map_err(Self::write_xml_err)?;
                }
                writer
                    .write_event(Event::End(BytesEnd::new(container_tag)))
                    .map_err(Self::write_xml_err)?;
            }
            GeoTypesGeometry::MultiPolygon(mp) => {
                let (container_tag, member_tag) = match self.options.version {
                    GmlVersion::Gml2 | GmlVersion::Gml31 => {
                        ("gml:MultiPolygon", "gml:polygonMember")
                    }
                    GmlVersion::Gml32 => ("gml:MultiSurface", "gml:surfaceMember"),
                };
                let start = self.start_geom_elem(container_tag, is_root);
                writer
                    .write_event(Event::Start(start))
                    .map_err(Self::write_xml_err)?;
                for poly in &mp.0 {
                    writer
                        .write_event(Event::Start(BytesStart::new(member_tag)))
                        .map_err(Self::write_xml_err)?;
                    self.write_geometry(writer, &GeoTypesGeometry::Polygon(poly.clone()), false)?;
                    writer
                        .write_event(Event::End(BytesEnd::new(member_tag)))
                        .map_err(Self::write_xml_err)?;
                }
                writer
                    .write_event(Event::End(BytesEnd::new(container_tag)))
                    .map_err(Self::write_xml_err)?;
            }
            GeoTypesGeometry::GeometryCollection(gc) => {
                let start = self.start_geom_elem("gml:MultiGeometry", is_root);
                writer
                    .write_event(Event::Start(start))
                    .map_err(Self::write_xml_err)?;
                for item in &gc.0 {
                    writer
                        .write_event(Event::Start(BytesStart::new("gml:geometryMember")))
                        .map_err(Self::write_xml_err)?;
                    self.write_geometry(writer, item, false)?;
                    writer
                        .write_event(Event::End(BytesEnd::new("gml:geometryMember")))
                        .map_err(Self::write_xml_err)?;
                }
                writer
                    .write_event(Event::End(BytesEnd::new("gml:MultiGeometry")))
                    .map_err(Self::write_xml_err)?;
            }
            GeoTypesGeometry::Line(_)
            | GeoTypesGeometry::Rect(_)
            | GeoTypesGeometry::Triangle(_) => {
                unreachable!("normalized before GML writing")
            }
        }
        Ok(())
    }
}

// ============================================================================
// GML Streaming Pull Parser
// ============================================================================

struct GmlParser<'a> {
    reader: Reader<&'a [u8]>,
    options: GmlReadOptions,
    srid: Option<i32>,
    srs_dim: Option<usize>,
    observed_max_dim: usize,
    z_values: Vec<f64>,
    m_values: Vec<f64>,
    has_any_z: bool,
    has_any_m: bool,
    vertex_count: usize,
}

impl<'a> GmlParser<'a> {
    fn new(xml: &'a str, options: GmlReadOptions) -> Self {
        let mut reader = Reader::from_str(xml);
        reader.config_mut().trim_text(true);
        Self {
            reader,
            options,
            srid: None,
            srs_dim: None,
            observed_max_dim: 2,
            z_values: Vec::new(),
            m_values: Vec::new(),
            has_any_z: false,
            has_any_m: false,
            vertex_count: 0,
        }
    }

    fn local_name(s: &str) -> String {
        match s.rsplit_once(':') {
            Some((_, local)) => local.to_owned(),
            None => s.to_owned(),
        }
    }

    fn extract_attrs(elem: &BytesStart<'_>) -> (Option<i32>, Option<usize>, char, char, char) {
        let mut srid = None;
        let mut srs_dim = None;
        let mut cs = ',';
        let mut ts = ' ';
        let mut decimal = '.';

        for attr in elem.attributes().flatten() {
            let key = Self::local_name(attr.key.as_ref());
            let val: &str = attr.value.as_ref();
            match key.as_str() {
                "srsName" => {
                    if let Some(code) = parse_srid_from_srs_name(val) {
                        srid = Some(code);
                    }
                }
                "srsDimension" | "dimension" => {
                    if let Ok(d) = val.trim().parse::<usize>() {
                        if (2..=4).contains(&d) {
                            srs_dim = Some(d);
                        }
                    }
                }
                "cs" => {
                    if let Some(ch) = val.chars().next() {
                        cs = ch;
                    }
                }
                "ts" => {
                    if let Some(ch) = val.chars().next() {
                        ts = ch;
                    }
                }
                "decimal" => {
                    if let Some(ch) = val.chars().next() {
                        decimal = ch;
                    }
                }
                _ => {}
            }
        }
        (srid, srs_dim, cs, ts, decimal)
    }

    fn next_event(&mut self) -> GsResult<Event<'static>> {
        match self.reader.read_event() {
            Ok(Event::DocType(_)) => Err(GsError::Security {
                message: "XML DOCTYPE / DTD declarations are forbidden in GML input".to_owned(),
            }),
            Ok(ev) => Ok(ev.into_owned()),
            Err(e) => Err(GsError::invalid_param(
                "gml",
                format!("malformed GML XML: {e}"),
            )),
        }
    }

    fn read_text_until_end(&mut self, expected_local: &str) -> GsResult<String> {
        let mut out = String::new();
        loop {
            match self.next_event()? {
                Event::Text(t) => {
                    let s = t.xml10_content();
                    if !out.is_empty() && !s.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(&s);
                }
                Event::CData(c) => {
                    let s = c.xml10_content();
                    out.push_str(&s);
                }
                Event::End(e) if Self::local_name(e.name().as_ref()) == expected_local => break,
                Event::Eof => {
                    return Err(GsError::invalid_param(
                        "gml",
                        format!("unexpected EOF before </{expected_local}>"),
                    ));
                }
                _ => {}
            }
        }
        Ok(out)
    }

    fn push_vertex(&mut self, vals: &[f64]) -> GsResult<Coord<f64>> {
        if vals.len() < 2 {
            return Err(GsError::invalid_param(
                "gml",
                format!("GML coordinate has fewer than 2 numbers: {vals:?}"),
            ));
        }
        for &v in vals {
            if !v.is_finite() {
                return Err(GsError::Validation {
                    message: format!("non-finite GML coordinate ordinate {v}"),
                    locator: Some("gml".to_owned()),
                });
            }
        }
        self.vertex_count += 1;
        if self.vertex_count > self.options.limits.max_vertices {
            return Err(GsError::Validation {
                message: format!(
                    "GML vertex count {} exceeds limit {}",
                    self.vertex_count, self.options.limits.max_vertices
                ),
                locator: Some("gml".to_owned()),
            });
        }
        let (x, y) = if self.options.axis_order_ne {
            (vals[1], vals[0])
        } else {
            (vals[0], vals[1])
        };
        let dim = vals.len().min(4);
        if dim > self.observed_max_dim {
            self.observed_max_dim = dim;
        }
        if dim >= 3 {
            self.has_any_z = true;
            self.z_values.push(vals[2]);
        } else {
            self.z_values.push(0.0);
        }
        if dim >= 4 {
            self.has_any_m = true;
            self.m_values.push(vals[3]);
        } else {
            self.m_values.push(0.0);
        }
        Ok(Coord { x, y })
    }

    fn parse_gml2_coordinates(
        &mut self,
        text: &str,
        cs: char,
        ts: char,
        decimal: char,
    ) -> GsResult<Vec<Coord<f64>>> {
        let mut coords = Vec::new();
        for tuple in text.split(ts).map(str::trim).filter(|s| !s.is_empty()) {
            let mut nums = Vec::with_capacity(4);
            for part in tuple.split(cs).map(str::trim).filter(|s| !s.is_empty()) {
                let normalized = if decimal != '.' {
                    part.replace(decimal, ".")
                } else {
                    part.to_owned()
                };
                let n = normalized.parse::<f64>().map_err(|_| {
                    GsError::invalid_param("gml", format!("invalid GML coordinate '{part}'"))
                })?;
                nums.push(n);
            }
            coords.push(self.push_vertex(&nums)?);
        }
        Ok(coords)
    }

    fn parse_pos_list(&mut self, text: &str, dim_hint: Option<usize>) -> GsResult<Vec<Coord<f64>>> {
        let nums: Vec<f64> = text
            .split_whitespace()
            .map(|tok| {
                tok.parse::<f64>().map_err(|_| {
                    GsError::invalid_param("gml", format!("invalid GML posList number '{tok}'"))
                })
            })
            .collect::<GsResult<Vec<_>>>()?;

        if nums.is_empty() {
            return Ok(Vec::new());
        }
        let dim = dim_hint.or(self.srs_dim).unwrap_or(2);
        if nums.len() % dim != 0 {
            return Err(GsError::invalid_param(
                "gml",
                format!(
                    "GML posList has {} numbers, not divisible by srsDimension {dim}",
                    nums.len()
                ),
            ));
        }
        let mut coords = Vec::with_capacity(nums.len() / dim);
        for chunk in nums.chunks_exact(dim) {
            coords.push(self.push_vertex(chunk)?);
        }
        Ok(coords)
    }

    fn parse_pos(&mut self, text: &str) -> GsResult<Coord<f64>> {
        let nums: Vec<f64> = text
            .split_whitespace()
            .map(|tok| {
                tok.parse::<f64>().map_err(|_| {
                    GsError::invalid_param("gml", format!("invalid GML pos number '{tok}'"))
                })
            })
            .collect::<GsResult<Vec<_>>>()?;
        self.push_vertex(&nums)
    }

    fn parse_coord_element(&mut self, end_tag: &str) -> GsResult<Coord<f64>> {
        let mut x = None;
        let mut y = None;
        let mut z = None;
        loop {
            match self.next_event()? {
                Event::Start(e) => {
                    let local = Self::local_name(e.name().as_ref());
                    let txt = self.read_text_until_end(&local)?;
                    let val = txt.trim().parse::<f64>().map_err(|_| {
                        GsError::invalid_param("gml", format!("invalid GML <{local}> value '{txt}'"))
                    })?;
                    match local.as_str() {
                        "X" => x = Some(val),
                        "Y" => y = Some(val),
                        "Z" => z = Some(val),
                        _ => {}
                    }
                }
                Event::End(e) if Self::local_name(e.name().as_ref()) == end_tag => break,
                Event::Eof => {
                    return Err(GsError::invalid_param("gml", "unexpected EOF inside <coord>"));
                }
                _ => {}
            }
        }
        let mut nums = vec![
            x.ok_or_else(|| GsError::invalid_param("gml", "missing <X> in <coord>"))?,
            y.ok_or_else(|| GsError::invalid_param("gml", "missing <Y> in <coord>"))?,
        ];
        if let Some(zv) = z {
            nums.push(zv);
        }
        self.push_vertex(&nums)
    }

    fn parse_root(&mut self) -> GsResult<GsGeometry> {
        loop {
            match self.next_event()? {
                Event::Start(e) => {
                    let geom = self.parse_geometry_element(&e, 1)?;
                    check_geometry_limits(&geom, &self.options.limits)?;
                    let dim = CoordDimension::from_zm(self.has_any_z, self.has_any_m);
                    let z_vals = if dim.has_z() {
                        std::mem::take(&mut self.z_values)
                    } else {
                        Vec::new()
                    };
                    let m_vals = if dim.has_m() {
                        std::mem::take(&mut self.m_values)
                    } else {
                        Vec::new()
                    };
                    return GsGeometry::with_zm(geom, self.srid, dim, z_vals, m_vals);
                }
                Event::Empty(e) => {
                    let local = Self::local_name(e.name().as_ref());
                    let (srid, _, _, _, _) = Self::extract_attrs(&e);
                    if self.srid.is_none() {
                        self.srid = srid;
                    }
                    let geom = match local.as_str() {
                        "Point" => GeoTypesGeometry::Point(empty_point()),
                        "LineString" | "Curve" => {
                            GeoTypesGeometry::LineString(LineString::new(Vec::new()))
                        }
                        "Polygon" | "Surface" => GeoTypesGeometry::Polygon(Polygon::new(
                            LineString::new(Vec::new()),
                            Vec::new(),
                        )),
                        "MultiPoint" => GeoTypesGeometry::MultiPoint(MultiPoint(Vec::new())),
                        "MultiLineString" | "MultiCurve" => {
                            GeoTypesGeometry::MultiLineString(MultiLineString(Vec::new()))
                        }
                        "MultiPolygon" | "MultiSurface" => {
                            GeoTypesGeometry::MultiPolygon(MultiPolygon(Vec::new()))
                        }
                        "MultiGeometry" | "GeometryCollection" => {
                            GeoTypesGeometry::GeometryCollection(GeometryCollection(Vec::new()))
                        }
                        other => {
                            return Err(GsError::invalid_param(
                                "gml",
                                format!("unsupported empty GML element <{other}/>"),
                            ));
                        }
                    };
                    return Ok(GsGeometry::new(geom, self.srid));
                }
                Event::Eof => {
                    return Err(GsError::invalid_param("gml", "empty GML document"));
                }
                _ => {}
            }
        }
    }

    fn parse_geometry_element(
        &mut self,
        start: &BytesStart<'_>,
        depth: usize,
    ) -> GsResult<GeoTypesGeometry<f64>> {
        if depth > self.options.limits.max_collection_depth {
            return Err(GsError::Validation {
                message: format!(
                    "GML nesting depth {depth} exceeds limit {}",
                    self.options.limits.max_collection_depth
                ),
                locator: Some("gml".to_owned()),
            });
        }
        let local = Self::local_name(start.name().as_ref());
        let (srid, srs_dim, _, _, _) = Self::extract_attrs(start);
        if self.srid.is_none() && srid.is_some() {
            self.srid = srid;
        }
        let prev_dim = self.srs_dim;
        if srs_dim.is_some() {
            self.srs_dim = srs_dim;
        }

        let result = match local.as_str() {
            "Point" => self.parse_point(&local),
            "LineString" | "LinearRing" => self.parse_linestring(&local),
            "Curve" => self.parse_curve(&local),
            "Polygon" | "PolygonPatch" => self.parse_polygon(&local),
            "Surface" => self.parse_surface(&local),
            "MultiPoint" => self.parse_multipoint(&local, depth),
            "MultiLineString" | "MultiCurve" => self.parse_multilinestring(&local, depth),
            "MultiPolygon" | "MultiSurface" => self.parse_multipolygon(&local, depth),
            "MultiGeometry" | "GeometryCollection" => self.parse_collection(&local, depth),
            "Envelope" | "Box" => self.parse_envelope(&local),
            other => Err(GsError::invalid_param(
                "gml",
                format!("unsupported GML geometry element <{other}>"),
            )),
        };

        self.srs_dim = prev_dim;
        result
    }

    fn parse_point(&mut self, end_tag: &str) -> GsResult<GeoTypesGeometry<f64>> {
        let mut pt: Option<Coord<f64>> = None;
        loop {
            match self.next_event()? {
                Event::Start(e) => {
                    let local = Self::local_name(e.name().as_ref());
                    let (_, _, cs, ts, decimal) = Self::extract_attrs(&e);
                    match local.as_str() {
                        "pos" => {
                            let txt = self.read_text_until_end(&local)?;
                            if !txt.trim().is_empty() {
                                pt = Some(self.parse_pos(&txt)?);
                            }
                        }
                        "coordinates" => {
                            let txt = self.read_text_until_end(&local)?;
                            let coords = self.parse_gml2_coordinates(&txt, cs, ts, decimal)?;
                            if let Some(c) = coords.into_iter().next() {
                                pt = Some(c);
                            }
                        }
                        "coord" => {
                            pt = Some(self.parse_coord_element(&local)?);
                        }
                        _ => {}
                    }
                }
                Event::End(e) if Self::local_name(e.name().as_ref()) == end_tag => break,
                Event::Eof => {
                    return Err(GsError::invalid_param("gml", "unexpected EOF in <Point>"));
                }
                _ => {}
            }
        }
        Ok(GeoTypesGeometry::Point(
            pt.map(Point).unwrap_or_else(empty_point),
        ))
    }

    fn parse_coord_container(&mut self, end_tag: &str) -> GsResult<Vec<Coord<f64>>> {
        let mut coords = Vec::new();
        loop {
            match self.next_event()? {
                Event::Start(e) => {
                    let local = Self::local_name(e.name().as_ref());
                    let (_, srs_dim, cs, ts, decimal) = Self::extract_attrs(&e);
                    match local.as_str() {
                        "posList" => {
                            let txt = self.read_text_until_end(&local)?;
                            coords.extend(self.parse_pos_list(&txt, srs_dim)?);
                        }
                        "pos" => {
                            let txt = self.read_text_until_end(&local)?;
                            if !txt.trim().is_empty() {
                                coords.push(self.parse_pos(&txt)?);
                            }
                        }
                        "coordinates" => {
                            let txt = self.read_text_until_end(&local)?;
                            coords.extend(self.parse_gml2_coordinates(&txt, cs, ts, decimal)?);
                        }
                        "coord" => {
                            coords.push(self.parse_coord_element(&local)?);
                        }
                        _ => {}
                    }
                }
                Event::End(e) if Self::local_name(e.name().as_ref()) == end_tag => break,
                Event::Eof => {
                    return Err(GsError::invalid_param(
                        "gml",
                        format!("unexpected EOF before </{end_tag}>"),
                    ));
                }
                _ => {}
            }
        }
        Ok(coords)
    }

    fn parse_linestring(&mut self, end_tag: &str) -> GsResult<GeoTypesGeometry<f64>> {
        let coords = self.parse_coord_container(end_tag)?;
        Ok(GeoTypesGeometry::LineString(LineString::new(coords)))
    }

    fn parse_curve(&mut self, end_tag: &str) -> GsResult<GeoTypesGeometry<f64>> {
        let mut coords = Vec::new();
        loop {
            match self.next_event()? {
                Event::Start(e) => {
                    let local = Self::local_name(e.name().as_ref());
                    if matches!(local.as_str(), "LineStringSegment" | "LineString") {
                        let seg = self.parse_coord_container(&local)?;
                        for c in seg {
                            if coords.last() != Some(&c) {
                                coords.push(c);
                            }
                        }
                    }
                }
                Event::End(e) if Self::local_name(e.name().as_ref()) == end_tag => break,
                Event::Eof => {
                    return Err(GsError::invalid_param("gml", "unexpected EOF in <Curve>"));
                }
                _ => {}
            }
        }
        Ok(GeoTypesGeometry::LineString(LineString::new(coords)))
    }

    fn parse_ring_wrapper(&mut self, wrapper_tag: &str) -> GsResult<LineString<f64>> {
        let mut ring = Vec::new();
        loop {
            match self.next_event()? {
                Event::Start(e) => {
                    let local = Self::local_name(e.name().as_ref());
                    if matches!(local.as_str(), "LinearRing" | "Ring") {
                        ring = self.parse_coord_container(&local)?;
                    }
                }
                Event::End(e) if Self::local_name(e.name().as_ref()) == wrapper_tag => break,
                Event::Eof => {
                    return Err(GsError::invalid_param(
                        "gml",
                        format!("unexpected EOF inside <{wrapper_tag}>"),
                    ));
                }
                _ => {}
            }
        }
        Ok(LineString::new(ring))
    }

    fn parse_polygon(&mut self, end_tag: &str) -> GsResult<GeoTypesGeometry<f64>> {
        let mut exterior: Option<LineString<f64>> = None;
        let mut interiors: Vec<LineString<f64>> = Vec::new();
        loop {
            match self.next_event()? {
                Event::Start(e) => {
                    let local = Self::local_name(e.name().as_ref());
                    match local.as_str() {
                        "exterior" | "outerBoundaryIs" => {
                            exterior = Some(self.parse_ring_wrapper(&local)?);
                        }
                        "interior" | "innerBoundaryIs" => {
                            interiors.push(self.parse_ring_wrapper(&local)?);
                        }
                        _ => {}
                    }
                }
                Event::End(e) if Self::local_name(e.name().as_ref()) == end_tag => break,
                Event::Eof => {
                    return Err(GsError::invalid_param("gml", "unexpected EOF in <Polygon>"));
                }
                _ => {}
            }
        }
        Ok(GeoTypesGeometry::Polygon(Polygon::new(
            exterior.unwrap_or_else(|| LineString::new(Vec::new())),
            interiors,
        )))
    }

    fn parse_surface(&mut self, end_tag: &str) -> GsResult<GeoTypesGeometry<f64>> {
        let mut polys = Vec::new();
        loop {
            match self.next_event()? {
                Event::Start(e) => {
                    let local = Self::local_name(e.name().as_ref());
                    if matches!(local.as_str(), "PolygonPatch" | "Polygon") {
                        if let GeoTypesGeometry::Polygon(p) = self.parse_polygon(&local)? {
                            polys.push(p);
                        }
                    }
                }
                Event::End(e) if Self::local_name(e.name().as_ref()) == end_tag => break,
                Event::Eof => {
                    return Err(GsError::invalid_param("gml", "unexpected EOF in <Surface>"));
                }
                _ => {}
            }
        }
        if polys.len() == 1 {
            Ok(GeoTypesGeometry::Polygon(polys.remove(0)))
        } else {
            Ok(GeoTypesGeometry::MultiPolygon(MultiPolygon(polys)))
        }
    }

    fn parse_multipoint(
        &mut self,
        end_tag: &str,
        depth: usize,
    ) -> GsResult<GeoTypesGeometry<f64>> {
        let mut pts = Vec::new();
        loop {
            match self.next_event()? {
                Event::Start(e) => {
                    let local = Self::local_name(e.name().as_ref());
                    if local == "Point" {
                        if let GeoTypesGeometry::Point(p) =
                            self.parse_geometry_element(&e, depth + 1)?
                        {
                            pts.push(p);
                        }
                    }
                }
                Event::End(e) if Self::local_name(e.name().as_ref()) == end_tag => break,
                Event::Eof => {
                    return Err(GsError::invalid_param(
                        "gml",
                        "unexpected EOF in <MultiPoint>",
                    ));
                }
                _ => {}
            }
        }
        Ok(GeoTypesGeometry::MultiPoint(MultiPoint(pts)))
    }

    fn parse_multilinestring(
        &mut self,
        end_tag: &str,
        depth: usize,
    ) -> GsResult<GeoTypesGeometry<f64>> {
        let mut lines = Vec::new();
        loop {
            match self.next_event()? {
                Event::Start(e) => {
                    let local = Self::local_name(e.name().as_ref());
                    if matches!(local.as_str(), "LineString" | "Curve") {
                        if let GeoTypesGeometry::LineString(ls) =
                            self.parse_geometry_element(&e, depth + 1)?
                        {
                            lines.push(ls);
                        }
                    }
                }
                Event::End(e) if Self::local_name(e.name().as_ref()) == end_tag => break,
                Event::Eof => {
                    return Err(GsError::invalid_param(
                        "gml",
                        format!("unexpected EOF in <{end_tag}>"),
                    ));
                }
                _ => {}
            }
        }
        Ok(GeoTypesGeometry::MultiLineString(MultiLineString(lines)))
    }

    fn parse_multipolygon(
        &mut self,
        end_tag: &str,
        depth: usize,
    ) -> GsResult<GeoTypesGeometry<f64>> {
        let mut polys = Vec::new();
        loop {
            match self.next_event()? {
                Event::Start(e) => {
                    let local = Self::local_name(e.name().as_ref());
                    if matches!(local.as_str(), "Polygon" | "Surface") {
                        match self.parse_geometry_element(&e, depth + 1)? {
                            GeoTypesGeometry::Polygon(p) => polys.push(p),
                            GeoTypesGeometry::MultiPolygon(mp) => polys.extend(mp.0),
                            _ => {}
                        }
                    }
                }
                Event::End(e) if Self::local_name(e.name().as_ref()) == end_tag => break,
                Event::Eof => {
                    return Err(GsError::invalid_param(
                        "gml",
                        format!("unexpected EOF in <{end_tag}>"),
                    ));
                }
                _ => {}
            }
        }
        Ok(GeoTypesGeometry::MultiPolygon(MultiPolygon(polys)))
    }

    fn parse_collection(
        &mut self,
        end_tag: &str,
        depth: usize,
    ) -> GsResult<GeoTypesGeometry<f64>> {
        let mut items = Vec::new();
        loop {
            match self.next_event()? {
                Event::Start(e) => {
                    let local = Self::local_name(e.name().as_ref());
                    if is_gml_geometry_element(&local) {
                        items.push(self.parse_geometry_element(&e, depth + 1)?);
                    }
                }
                Event::End(e) if Self::local_name(e.name().as_ref()) == end_tag => break,
                Event::Eof => {
                    return Err(GsError::invalid_param(
                        "gml",
                        format!("unexpected EOF in <{end_tag}>"),
                    ));
                }
                _ => {}
            }
        }
        Ok(GeoTypesGeometry::GeometryCollection(GeometryCollection(
            items,
        )))
    }

    fn parse_envelope(&mut self, end_tag: &str) -> GsResult<GeoTypesGeometry<f64>> {
        let mut lower: Option<Coord<f64>> = None;
        let mut upper: Option<Coord<f64>> = None;
        let mut box_coords = Vec::new();
        loop {
            match self.next_event()? {
                Event::Start(e) => {
                    let local = Self::local_name(e.name().as_ref());
                    let (_, _, cs, ts, decimal) = Self::extract_attrs(&e);
                    match local.as_str() {
                        "lowerCorner" => {
                            let txt = self.read_text_until_end(&local)?;
                            lower = Some(self.parse_pos(&txt)?);
                        }
                        "upperCorner" => {
                            let txt = self.read_text_until_end(&local)?;
                            upper = Some(self.parse_pos(&txt)?);
                        }
                        "coordinates" => {
                            let txt = self.read_text_until_end(&local)?;
                            box_coords = self.parse_gml2_coordinates(&txt, cs, ts, decimal)?;
                        }
                        _ => {}
                    }
                }
                Event::End(e) if Self::local_name(e.name().as_ref()) == end_tag => break,
                Event::Eof => {
                    return Err(GsError::invalid_param(
                        "gml",
                        format!("unexpected EOF in <{end_tag}>"),
                    ));
                }
                _ => {}
            }
        }
        let (c0, c1) = if let (Some(l), Some(u)) = (lower, upper) {
            (l, u)
        } else if box_coords.len() >= 2 {
            (box_coords[0], box_coords[1])
        } else {
            return Err(GsError::invalid_param(
                "gml",
                "GML Envelope/Box missing corner coordinates",
            ));
        };
        let min_x = c0.x.min(c1.x);
        let max_x = c0.x.max(c1.x);
        let min_y = c0.y.min(c1.y);
        let max_y = c0.y.max(c1.y);
        let bbox = BBox2D::new(min_x, min_y, max_x, max_y).ok_or_else(|| {
            GsError::invalid_param("gml", "invalid non-finite GML Envelope bounds")
        })?;
        // Reset Z/M since Envelope produces a 5-vertex 2D polygon.
        self.has_any_z = false;
        self.has_any_m = false;
        self.z_values.clear();
        self.m_values.clear();
        Ok(GeoTypesGeometry::Polygon(bbox_to_polygon(bbox)))
    }
}

fn is_gml_geometry_element(local: &str) -> bool {
    matches!(
        local,
        "Point"
            | "LineString"
            | "LinearRing"
            | "Curve"
            | "Polygon"
            | "Surface"
            | "MultiPoint"
            | "MultiLineString"
            | "MultiCurve"
            | "MultiPolygon"
            | "MultiSurface"
            | "MultiGeometry"
            | "GeometryCollection"
            | "Envelope"
            | "Box"
    )
}

/// Extract numeric EPSG SRID from common OGC `srsName` forms:
/// - `EPSG:4326`
/// - `urn:ogc:def:crs:EPSG::4326`
/// - `http://www.opengis.net/def/crs/EPSG/0/4326`
/// - `http://www.opengis.net/gml/srs/epsg.xml#4326`
///
/// Non-EPSG identifiers such as `CRS:84` or `OGC:CRS84` return `None` rather than
/// misinterpreting the trailing number as an EPSG code.
#[must_use]
pub fn parse_srid_from_srs_name(srs: &str) -> Option<i32> {
    let s = srs.trim();
    let upper = s.to_ascii_uppercase();
    if !upper.contains("EPSG") {
        return None;
    }
    if let Some((_, tail)) = s.rsplit_once('#') {
        if let Ok(code) = tail.parse::<i32>() {
            return Some(code);
        }
    }
    if let Some((_, tail)) = s.rsplit_once(':') {
        if let Ok(code) = tail.parse::<i32>() {
            return Some(code);
        }
    }
    if let Some((_, tail)) = s.rsplit_once('/') {
        if let Ok(code) = tail.parse::<i32>() {
            return Some(code);
        }
    }
    None
}
