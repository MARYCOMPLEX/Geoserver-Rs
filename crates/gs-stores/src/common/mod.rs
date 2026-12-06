//! Shared store utilities: SQL identifier safety, CRS/PRJ sniffing, GeoJSON/JSON value
//! conversions, field statistics, R-tree spatial index items, and SSRF URL validation.

pub mod query_eval;
pub mod wkb;

use chrono::DateTime;
use geo_types::{
    Coord, Geometry, GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon,
    Point, Polygon,
};
use gs_crs::CrsRef;
use gs_geo::GeometryType;
use gs_kernel::{BBox2D, GsError, GsResult};
use gs_security::OutboundUrlGuard;
use gs_store_api::{Feature, FieldDef, FieldStats, FieldType, PropertyValue};
use rstar::{RTreeObject, AABB};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use url::Url;

/// R-tree entry pairing a feature index with its 2D axis-aligned bounding box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IndexedFeatureBBox {
    pub index: usize,
    pub bbox: BBox2D,
}

impl RTreeObject for IndexedFeatureBBox {
    type Envelope = AABB<[f64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(
            [self.bbox.min_x, self.bbox.min_y],
            [self.bbox.max_x, self.bbox.max_y],
        )
    }
}

/// Convert a [`BBox2D`] into an [`rstar::AABB`] envelope for R-tree queries.
#[must_use]
pub fn bbox_to_aabb(bbox: BBox2D) -> AABB<[f64; 2]> {
    AABB::from_corners([bbox.min_x, bbox.min_y], [bbox.max_x, bbox.max_y])
}

/// Strictly validate a SQL table/schema/column identifier to prevent SQL injection.
pub fn validate_sql_ident(ident: &str) -> GsResult<()> {
    if ident.is_empty() || ident.len() > 128 {
        return Err(GsError::invalid_param(
            "identifier",
            format!("SQL identifier '{ident}' has invalid length"),
        ));
    }
    let mut chars = ident.chars();
    let first = chars
        .next()
        .ok_or_else(|| GsError::invalid_param("identifier", "SQL identifier cannot be empty"))?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return Err(GsError::invalid_param(
            "identifier",
            format!("SQL identifier '{ident}' must start with ASCII letter or '_'"),
        ));
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(GsError::invalid_param(
            "identifier",
            format!("SQL identifier '{ident}' contains disallowed characters"),
        ));
    }
    Ok(())
}

/// Double-quote a validated SQL identifier (PostGIS / SQLite standard quoting).
#[must_use]
pub fn quote_sql_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

/// Strip `file:///` / `file://` / `file:` URI prefixes from a store path parameter,
/// decoding `%XX` URI escapes when a `file:` scheme was present.
#[must_use]
pub fn strip_file_uri_prefix(raw: &str) -> String {
    let trimmed = raw.trim();
    let (had_scheme, body) = if let Some(rest) = trimmed.strip_prefix("file:///") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            (true, rest)
        } else {
            (true, &trimmed["file://".len()..])
        }
    } else if let Some(rest) = trimmed.strip_prefix("file://localhost/") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            (true, rest)
        } else {
            (true, &trimmed["file://localhost".len()..])
        }
    } else if let Some(rest) = trimmed.strip_prefix("file://") {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix("file:") {
        (true, rest)
    } else {
        (false, trimmed)
    };
    if !had_scheme {
        return body.to_owned();
    }
    let bytes = body.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| body.to_owned())
}

/// Extract a filesystem path from store `params`, checking canonical and legacy fallback keys
/// in priority order (e.g. `&["path", "url", "database"]`) and stripping `file:` URI prefixes.
#[must_use]
pub fn extract_path_param(params: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(raw) = params.get(*key).and_then(Value::as_str) {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                continue;
            }
            let cleaned = strip_file_uri_prefix(trimmed);
            if !cleaned.trim().is_empty() {
                return Some(cleaned);
            }
        }
    }
    None
}

/// Detect an EPSG/OGC [`CrsRef`] from an ESRI `.prj` or OGC WKT1/WKT2 CRS string.
#[must_use]
pub fn detect_crs_from_prj(prj_wkt: &str) -> Option<CrsRef> {
    let trimmed = prj_wkt.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Check explicit AUTHORITY["EPSG","<code>"] or ID["EPSG",<code>]
    let upper = trimmed.to_ascii_uppercase();
    if let Some(pos) = upper.rfind("AUTHORITY[\"EPSG\",\"") {
        let rest = &trimmed[pos + "AUTHORITY[\"EPSG\",\"".len()..];
        if let Some(end) = rest.find('"') {
            if let Ok(code) = rest[..end].parse::<u32>() {
                return Some(CrsRef::epsg(code));
            }
        }
    }
    if let Some(pos) = upper.rfind("ID[\"EPSG\",") {
        let rest = &trimmed[pos + "ID[\"EPSG\",".len()..];
        let digits: String = rest
            .chars()
            .skip_while(|c| c.is_whitespace())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(code) = digits.parse::<u32>() {
            return Some(CrsRef::epsg(code));
        }
    }

    // Well-known projected & geographic CRS names used in ESRI .prj files
    if upper.contains("WEB_MERCATOR")
        || upper.contains("PSEUDO-MERCATOR")
        || upper.contains("POPULAR_VISUALISATION_CRS")
    {
        return Some(CrsRef::epsg(3857));
    }
    if (upper.contains("CGCS2000")
        || upper.contains("CHINA_2000")
        || upper.contains("CHINA GEODETIC"))
        && (upper.starts_with("GEOGCS") || upper.starts_with("GEOGCRS"))
    {
        return Some(CrsRef::epsg(4490));
    }
    if upper.contains("WGS_1984_UTM_ZONE_") {
        if let Some(idx) = upper.find("WGS_1984_UTM_ZONE_") {
            let rest = &upper[idx + "WGS_1984_UTM_ZONE_".len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            let hemi = rest[digits.len()..].chars().next();
            if let Ok(zone) = digits.parse::<u32>() {
                if (1..=60).contains(&zone) {
                    return match hemi {
                        Some('N') => Some(CrsRef::epsg(32600 + zone)),
                        Some('S') => Some(CrsRef::epsg(32700 + zone)),
                        _ => None,
                    };
                }
            }
        }
    }
    if upper.contains("NAD_1927_UTM_ZONE_") || upper.contains("NAD27 / UTM ZONE ") {
        let rest_opt = upper
            .find("NAD_1927_UTM_ZONE_")
            .map(|idx| &upper[idx + "NAD_1927_UTM_ZONE_".len()..])
            .or_else(|| {
                upper
                    .find("NAD27 / UTM ZONE ")
                    .map(|idx| &upper[idx + "NAD27 / UTM ZONE ".len()..])
            });
        if let Some(rest) = rest_opt {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            let hemi = rest[digits.len()..].chars().next();
            if let Ok(zone) = digits.parse::<u32>() {
                if (1..=22).contains(&zone) && matches!(hemi, Some('N') | None) {
                    return Some(CrsRef::epsg(26700 + zone));
                }
            }
        }
    }
    if (upper.starts_with("GEOGCS") || upper.starts_with("GEOGCRS"))
        && (upper.contains("WGS_1984") || upper.contains("WGS 84") || upper.contains("WGS84"))
    {
        return Some(CrsRef::epsg(4326));
    }
    if (upper.starts_with("GEOGCS") || upper.starts_with("GEOGCRS"))
        && (upper.contains("NAD83") || upper.contains("NORTH_AMERICAN_1983"))
    {
        return Some(CrsRef::epsg(4269));
    }
    if (upper.starts_with("GEOGCS") || upper.starts_with("GEOGCRS"))
        && (upper.contains("NAD27")
            || upper.contains("NAD_1927")
            || upper.contains("NORTH_AMERICAN_1927")
            || upper.contains("NORTH_AMERICAN_DATUM_1927"))
    {
        return Some(CrsRef::epsg(4267));
    }
    None
}

/// Convert a `serde_json::Value` into a strongly-typed [`PropertyValue`].
#[must_use]
pub fn json_to_property_value(value: &Value) -> PropertyValue {
    match value {
        Value::Null => PropertyValue::Null,
        Value::Bool(b) => PropertyValue::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                PropertyValue::Int(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_or_else(|_| PropertyValue::Float(u as f64), PropertyValue::Int)
            } else if let Some(f) = n.as_f64() {
                PropertyValue::Float(f)
            } else {
                PropertyValue::Null
            }
        }
        Value::String(s) => {
            if s.len() >= 19 && s.contains('T') {
                if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
                    return PropertyValue::DateTime(dt.with_timezone(&chrono::Utc));
                }
            }
            PropertyValue::String(s.clone())
        }
        Value::Array(arr) => PropertyValue::Array(arr.iter().map(json_to_property_value).collect()),
        Value::Object(_) => PropertyValue::Json(value.clone()),
    }
}

/// Infer the widest compatible [`FieldType`] from a [`PropertyValue`].
#[must_use]
pub fn infer_field_type(val: &PropertyValue) -> Option<FieldType> {
    match val {
        PropertyValue::Null => None,
        PropertyValue::Bool(_) => Some(FieldType::Boolean),
        PropertyValue::Int(_) => Some(FieldType::Int64),
        PropertyValue::Float(_) => Some(FieldType::Float64),
        PropertyValue::String(_) => Some(FieldType::String),
        PropertyValue::Bytes(_) => Some(FieldType::Binary),
        PropertyValue::Date(_) => Some(FieldType::Date),
        PropertyValue::DateTime(_) => Some(FieldType::DateTime),
        PropertyValue::Uuid(_) => Some(FieldType::Uuid),
        PropertyValue::Json(_) => Some(FieldType::Json),
        PropertyValue::Array(items) => {
            let elem = items
                .iter()
                .find_map(infer_field_type)
                .unwrap_or(FieldType::String);
            Some(FieldType::Array {
                element_type: Box::new(elem),
            })
        }
    }
}

/// Merge two inferred [`FieldType`]s (widening e.g. `Int64` + `Float64` -> `Float64`, mismatch -> `String`).
#[must_use]
pub fn widen_field_type(a: FieldType, b: FieldType) -> FieldType {
    if a == b {
        return a;
    }
    match (a, b) {
        (FieldType::Int32, FieldType::Int64) | (FieldType::Int64, FieldType::Int32) => {
            FieldType::Int64
        }
        (FieldType::Int32 | FieldType::Int64, FieldType::Float32 | FieldType::Float64)
        | (FieldType::Float32 | FieldType::Float64, FieldType::Int32 | FieldType::Int64)
        | (FieldType::Float32, FieldType::Float64)
        | (FieldType::Float64, FieldType::Float32) => FieldType::Float64,
        _ => FieldType::String,
    }
}

/// Infer attribute [`FieldDef`]s + geometry column from a list of features.
#[must_use]
pub fn infer_schema_fields(
    features: &[Feature],
    geom_col_name: &str,
    srid: Option<i32>,
) -> Vec<FieldDef> {
    let mut col_types: BTreeMap<String, Option<FieldType>> = BTreeMap::new();
    let mut col_nullable: BTreeMap<String, bool> = BTreeMap::new();
    let mut detected_geom: Option<GeometryType> = None;

    for f in features {
        if let Some(g) = &f.geometry {
            let gt = GeometryType::of_geometry(g);
            detected_geom = Some(match detected_geom {
                None => gt,
                Some(prev) if prev == gt => prev,
                Some(_) => GeometryType::Geometry,
            });
        }
        for (k, v) in &f.properties {
            let entry = col_types.entry(k.clone()).or_insert(None);
            if let Some(inferred) = infer_field_type(v) {
                *entry = Some(match entry.take() {
                    None => inferred,
                    Some(prev) => widen_field_type(prev, inferred),
                });
            } else {
                col_nullable.insert(k.clone(), true);
            }
        }
    }

    let mut fields: Vec<FieldDef> = col_types
        .into_iter()
        .map(|(name, ft)| {
            let mut fd = FieldDef::new(name.clone(), ft.unwrap_or(FieldType::String));
            fd.nullable = col_nullable.get(&name).copied().unwrap_or(true);
            fd
        })
        .collect();

    fields.push(FieldDef::geometry(
        geom_col_name,
        detected_geom.unwrap_or(GeometryType::Geometry),
        srid,
    ));
    fields
}

/// Convert a [`geojson::Geometry`] into a [`geo_types::Geometry<f64>`].
pub fn geojson_geometry_to_geo(geom: &geojson::Geometry) -> GsResult<Geometry<f64>> {
    geojson_value_to_geo(&geom.value)
}

fn pos_to_coord(pos: &geojson::Position) -> GsResult<Coord<f64>> {
    let pos = pos.as_slice();
    if pos.len() < 2 {
        return Err(GsError::Store {
            message: format!(
                "GeoJSON position requires at least 2 coordinates, got {}",
                pos.len()
            ),
        });
    }
    Ok(Coord {
        x: pos[0],
        y: pos[1],
    })
}

fn geojson_value_to_geo(val: &geojson::GeometryValue) -> GsResult<Geometry<f64>> {
    match val {
        geojson::GeometryValue::Point { coordinates } => {
            Ok(Geometry::Point(Point(pos_to_coord(coordinates)?)))
        }
        geojson::GeometryValue::MultiPoint { coordinates } => {
            let mut pts = Vec::with_capacity(coordinates.len());
            for pos in coordinates {
                pts.push(Point(pos_to_coord(pos)?));
            }
            Ok(Geometry::MultiPoint(MultiPoint::new(pts)))
        }
        geojson::GeometryValue::LineString { coordinates } => {
            let mut coords = Vec::with_capacity(coordinates.len());
            for pos in coordinates {
                coords.push(pos_to_coord(pos)?);
            }
            Ok(Geometry::LineString(LineString::new(coords)))
        }
        geojson::GeometryValue::MultiLineString { coordinates } => {
            let mut lines = Vec::with_capacity(coordinates.len());
            for line in coordinates {
                let mut coords = Vec::with_capacity(line.len());
                for pos in line {
                    coords.push(pos_to_coord(pos)?);
                }
                lines.push(LineString::new(coords));
            }
            Ok(Geometry::MultiLineString(MultiLineString::new(lines)))
        }
        geojson::GeometryValue::Polygon { coordinates } => {
            Ok(Geometry::Polygon(rings_to_polygon(coordinates)?))
        }
        geojson::GeometryValue::MultiPolygon { coordinates } => {
            let mut polys = Vec::with_capacity(coordinates.len());
            for poly in coordinates {
                polys.push(rings_to_polygon(poly)?);
            }
            Ok(Geometry::MultiPolygon(MultiPolygon::new(polys)))
        }
        geojson::GeometryValue::GeometryCollection { geometries } => {
            let mut items = Vec::with_capacity(geometries.len());
            for g in geometries {
                items.push(geojson_value_to_geo(&g.value)?);
            }
            Ok(Geometry::GeometryCollection(GeometryCollection::new_from(
                items,
            )))
        }
    }
}

fn rings_to_polygon(rings: &[Vec<geojson::Position>]) -> GsResult<Polygon<f64>> {
    if rings.is_empty() {
        return Ok(Polygon::new(LineString::new(Vec::new()), Vec::new()));
    }
    let mut converted = Vec::with_capacity(rings.len());
    for ring in rings {
        let mut coords = Vec::with_capacity(ring.len());
        for pos in ring {
            coords.push(pos_to_coord(pos)?);
        }
        converted.push(LineString::new(coords));
    }
    let exterior = converted.remove(0);
    Ok(Polygon::new(exterior, converted))
}

/// Convert a [`geojson::Feature`] into a [`gs_store_api::Feature`].
pub fn geojson_feature_to_gs(gf: &geojson::Feature, fallback_id: usize) -> GsResult<Feature> {
    let id = match &gf.id {
        Some(geojson::feature::Id::String(s)) => s.clone(),
        Some(geojson::feature::Id::Number(n)) => n.to_string(),
        None => fallback_id.to_string(),
    };
    let geometry = match &gf.geometry {
        Some(g) => Some(geojson_geometry_to_geo(g)?),
        None => None,
    };
    let mut properties = BTreeMap::new();
    if let Some(map) = &gf.properties {
        for (k, v) in map {
            properties.insert(k.clone(), json_to_property_value(v));
        }
    }
    Ok(Feature {
        id,
        geometry,
        properties,
    })
}

/// Total ordering comparison for [`PropertyValue`] used by query sorting.
#[must_use]
pub fn compare_property_values(a: &PropertyValue, b: &PropertyValue) -> Ordering {
    match (a, b) {
        (PropertyValue::Null, PropertyValue::Null) => Ordering::Equal,
        (PropertyValue::Null, _) => Ordering::Greater,
        (_, PropertyValue::Null) => Ordering::Less,
        (PropertyValue::Bool(x), PropertyValue::Bool(y)) => x.cmp(y),
        (PropertyValue::Int(x), PropertyValue::Int(y)) => x.cmp(y),
        (PropertyValue::Float(x), PropertyValue::Float(y)) => {
            x.partial_cmp(y).unwrap_or(Ordering::Equal)
        }
        (PropertyValue::Int(x), PropertyValue::Float(y)) => {
            (*x as f64).partial_cmp(y).unwrap_or(Ordering::Equal)
        }
        (PropertyValue::Float(x), PropertyValue::Int(y)) => {
            x.partial_cmp(&(*y as f64)).unwrap_or(Ordering::Equal)
        }
        (PropertyValue::String(x), PropertyValue::String(y)) => x.cmp(y),
        (PropertyValue::Date(x), PropertyValue::Date(y)) => x.cmp(y),
        (PropertyValue::DateTime(x), PropertyValue::DateTime(y)) => x.cmp(y),
        (PropertyValue::Uuid(x), PropertyValue::Uuid(y)) => x.cmp(y),
        _ => a
            .to_json_value()
            .to_string()
            .cmp(&b.to_json_value().to_string()),
    }
}

/// Compute [`FieldStats`] over a slice of features (`SAPI-14`).
#[must_use]
pub fn compute_field_stats(features: &[Feature], field: &str) -> FieldStats {
    let mut count = 0u64;
    let mut null_count = 0u64;
    let mut numeric_vals = Vec::new();
    let mut distinct_keys: BTreeSet<String> = BTreeSet::new();
    let mut distinct_values = Vec::new();

    for f in features {
        count += 1;
        match f.properties.get(field) {
            None | Some(PropertyValue::Null) => {
                null_count += 1;
            }
            Some(val) => {
                if let Some(num) = val.as_f64() {
                    if num.is_finite() {
                        numeric_vals.push(num);
                    }
                }
                if distinct_values.len() < 256 {
                    let jv = val.to_json_value();
                    let key = jv.to_string();
                    if distinct_keys.insert(key) {
                        distinct_values.push(jv);
                    }
                }
            }
        }
    }

    let (min, max, mean, stddev) = if numeric_vals.is_empty() {
        (None, None, None, None)
    } else {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        let mut sum = 0.0f64;
        for &v in &numeric_vals {
            if v < lo {
                lo = v;
            }
            if v > hi {
                hi = v;
            }
            sum += v;
        }
        let n = numeric_vals.len() as f64;
        let avg = sum / n;
        let var = numeric_vals
            .iter()
            .map(|&v| {
                let d = v - avg;
                d * d
            })
            .sum::<f64>()
            / n;
        (Some(lo), Some(hi), Some(avg), Some(var.sqrt()))
    };

    FieldStats {
        field_name: field.to_owned(),
        count,
        null_count,
        min,
        max,
        mean,
        stddev,
        distinct_values,
    }
}

/// Clean-room default SSRF guard enforcing `SEC-05` / `CAS-06` on outbound store requests.
///
/// Blocks non-HTTP(S) schemes, loopback, RFC1918 private networks, link-local / cloud metadata
/// (`169.254.169.254`, `fe80::/10`), ULA (`fc00::/7`), CGNAT (`100.64.0.0/10`), and `localhost`.
#[derive(Debug, Clone, Default)]
pub struct DefaultOutboundUrlGuard {
    /// Optional explicitly allowed hosts (e.g. trusted internal OGC servers or test mocks).
    pub allowlist_hosts: Vec<String>,
}

impl DefaultOutboundUrlGuard {
    #[must_use]
    pub fn strict() -> Self {
        Self {
            allowlist_hosts: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_allowlist(allowlist_hosts: Vec<String>) -> Self {
        Self { allowlist_hosts }
    }
}

impl OutboundUrlGuard for DefaultOutboundUrlGuard {
    fn validate_url(&self, url: &Url) -> GsResult<()> {
        let scheme = url.scheme();
        if scheme != "http" && scheme != "https" {
            return Err(GsError::Security {
                message: format!(
                    "SSRF guard blocked unsupported outbound URL scheme '{scheme}' (only http/https allowed)"
                ),
            });
        }
        let Some(host) = url.host_str() else {
            return Err(GsError::Security {
                message: "SSRF guard blocked URL without host".to_owned(),
            });
        };

        if self
            .allowlist_hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(host))
        {
            return Ok(());
        }

        let lower = host.to_ascii_lowercase();
        if lower == "localhost"
            || lower.ends_with(".localhost")
            || lower == "metadata.google.internal"
            || lower == "metadata"
        {
            return Err(GsError::Security {
                message: format!("SSRF guard blocked restricted host '{host}'"),
            });
        }

        let stripped = host.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = stripped.parse::<IpAddr>() {
            if is_forbidden_ip(ip) {
                return Err(GsError::Security {
                    message: format!("SSRF guard blocked private/loopback/metadata IP '{ip}'"),
                });
            }
        }
        Ok(())
    }
}

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_v4(v4),
        IpAddr::V6(v6) => is_forbidden_v6(v6),
    }
}

fn is_forbidden_v4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_unspecified()
        || v4.is_multicast()
        // CGNAT 100.64.0.0/10
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64)
        // 0.0.0.0/8
        || o[0] == 0
}

fn is_forbidden_v6(v6: Ipv6Addr) -> bool {
    if let Some(mapped) = v6.to_ipv4_mapped() {
        return is_forbidden_v4(mapped);
    }
    let seg0 = v6.segments()[0];
    v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_multicast()
        // Unique Local Address fc00::/7
        || (seg0 & 0xfe00) == 0xfc00
        // Link-local fe80::/10
        || (seg0 & 0xffc0) == 0xfe80
}
