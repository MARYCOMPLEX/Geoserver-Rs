//! Feature format encoders & decoders for OGC API - Features (`OAF-03`, `OAF-05`):
//! GeoJSON, JSON-FG, CSV, FlatGeobuf, and offline SVG preview paths.

use crate::common::crs::{crs_to_ogc_uri, is_wgs84_geographic, transform_geometry};
use crate::OgcLink;
use chrono::Utc;
use flatgeobuf::geozero::{ColumnValue, FeatureProcessor, GeomProcessor, PropertyProcessor};
use flatgeobuf::{ColumnType, FgbCrs, FgbWriter, FgbWriterOptions, GeometryType as FgbGeomType};
use geo_types::{Coord, Geometry, LineString, Polygon};
use gs_crs::{CrsRef, CrsRegistry};
use gs_geo::{geometry_bbox, to_wkt};
use gs_kernel::{BBox2D, GsError, GsResult};
use gs_store_api::{Feature, FeatureSchema, FieldType, PropertyValue};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Convert a [`geo_types::Geometry<f64>`] into a GeoJSON [`serde_json::Value`].
#[must_use]
pub fn geometry_to_geojson_value(geom: &Geometry<f64>) -> Value {
    let gj = geojson::Geometry::from(geom);
    serde_json::to_value(gj).unwrap_or(Value::Null)
}

/// Parse a GeoJSON geometry [`serde_json::Value`] into [`geo_types::Geometry<f64>`].
pub fn geojson_value_to_geometry(val: &Value) -> GsResult<Geometry<f64>> {
    let gj: geojson::Geometry = serde_json::from_value(val.clone()).map_err(|e| {
        GsError::invalid_param("geometry", format!("invalid GeoJSON geometry: {e}"))
    })?;
    Geometry::<f64>::try_from(gj).map_err(|e| {
        GsError::invalid_param("geometry", format!("unsupported GeoJSON geometry: {e}"))
    })
}

/// Convert a [`Feature`] into a GeoJSON Feature object.
#[must_use]
pub fn feature_to_geojson(
    feature: &Feature,
    links: Option<&[OgcLink]>,
) -> Value {
    let mut props = Map::new();
    for (k, v) in &feature.properties {
        props.insert(k.clone(), v.to_json_value());
    }
    let geom = feature
        .geometry
        .as_ref()
        .map_or(Value::Null, geometry_to_geojson_value);
    let mut obj = json!({
        "type": "Feature",
        "id": feature.id,
        "geometry": geom,
        "properties": Value::Object(props),
    });
    if let Some(b) = feature.bbox() {
        obj["bbox"] = json!(b.to_array());
    }
    if let Some(lnks) = links {
        obj["links"] = json!(lnks);
    }
    obj
}

/// Convert a slice of features into an OGC API GeoJSON `FeatureCollection`.
#[must_use]
pub fn features_to_geojson_collection(
    features: &[Feature],
    number_matched: Option<u64>,
    links: &[OgcLink],
) -> Value {
    let items: Vec<Value> = features
        .iter()
        .map(|f| feature_to_geojson(f, None))
        .collect();
    let mut doc = json!({
        "type": "FeatureCollection",
        "features": items,
        "numberReturned": features.len(),
        "timeStamp": Utc::now().to_rfc3339(),
        "links": links,
    });
    if let Some(matched) = number_matched {
        doc["numberMatched"] = json!(matched);
    }
    doc
}

/// Convert a single [`Feature`] into an OGC JSON-FG Feature (`application/vnd.ogc.fg+json`).
///
/// Per OGC JSON-FG 0.2:
/// - `coordRefSys` declares the CRS URI of `place` (and `geometry` when WGS84).
/// - When `target_crs` is WGS84 (`CRS84` / `EPSG:4326`), `geometry` holds the geometry and `place` is `null`.
/// - When `target_crs` is non-WGS84 (e.g. `EPSG:3857`), `place` holds the target-CRS geometry and `geometry` holds the WGS84 fallback (when convertible) or `null`.
#[must_use]
pub fn feature_to_jsonfg(
    feature: &Feature,
    feature_type: &str,
    target_crs: &CrsRef,
    crs_registry: Option<&Arc<dyn CrsRegistry>>,
    links: Option<&[OgcLink]>,
) -> Value {
    let mut props = Map::new();
    let mut time_val = Value::Null;
    for (k, v) in &feature.properties {
        if time_val.is_null() && matches!(v, PropertyValue::Date(_) | PropertyValue::DateTime(_)) {
            let s = v.to_json_value();
            if matches!(v, PropertyValue::Date(_)) {
                time_val = json!({ "date": s });
            } else {
                time_val = json!({ "timestamp": s });
            }
        }
        props.insert(k.clone(), v.to_json_value());
    }

    let (geom_val, place_val) = match &feature.geometry {
        None => (Value::Null, Value::Null),
        Some(g) => {
            if is_wgs84_geographic(target_crs) {
                (geometry_to_geojson_value(g), Value::Null)
            } else {
                let wgs84_fallback = transform_geometry(g, target_crs, &CrsRef::crs84(), crs_registry)
                    .ok()
                    .map_or(Value::Null, |wg| geometry_to_geojson_value(&wg));
                (wgs84_fallback, geometry_to_geojson_value(g))
            }
        }
    };

    let mut obj = json!({
        "type": "Feature",
        "id": feature.id,
        "featureType": feature_type,
        "coordRefSys": crs_to_ogc_uri(target_crs),
        "time": time_val,
        "geometry": geom_val,
        "place": place_val,
        "properties": Value::Object(props),
    });
    if let Some(lnks) = links {
        obj["conformsTo"] = json!(["http://www.opengis.net/spec/json-fg-1/0.2/conf/core"]);
        obj["links"] = json!(lnks);
    }
    obj
}

/// Convert a slice of features into an OGC JSON-FG `FeatureCollection`.
#[must_use]
pub fn features_to_jsonfg_collection(
    features: &[Feature],
    feature_type: &str,
    target_crs: &CrsRef,
    crs_registry: Option<&Arc<dyn CrsRegistry>>,
    number_matched: Option<u64>,
    links: &[OgcLink],
) -> Value {
    let items: Vec<Value> = features
        .iter()
        .map(|f| feature_to_jsonfg(f, feature_type, target_crs, crs_registry, None))
        .collect();
    let mut doc = json!({
        "type": "FeatureCollection",
        "conformsTo": [
            "http://www.opengis.net/spec/json-fg-1/0.2/conf/core"
        ],
        "featureType": feature_type,
        "coordRefSys": crs_to_ogc_uri(target_crs),
        "features": items,
        "numberReturned": features.len(),
        "timeStamp": Utc::now().to_rfc3339(),
        "links": links,
    });
    if let Some(matched) = number_matched {
        doc["numberMatched"] = json!(matched);
    }
    doc
}

/// Encode features into RFC 4180 CSV with `id`, `geometry` (WKT), and attribute columns (`OAF-03`).
pub fn encode_features_csv(
    features: &[Feature],
    schema: Option<&FeatureSchema>,
) -> GsResult<Vec<u8>> {
    let columns = collect_column_names(features, schema);
    let mut wtr = csv::Writer::from_writer(Vec::new());

    let mut header = Vec::with_capacity(columns.len() + 2);
    header.push("id".to_owned());
    header.push("geometry".to_owned());
    header.extend(columns.iter().cloned());
    wtr.write_record(&header)
        .map_err(|e| GsError::internal(format!("CSV header write failed: {e}")))?;

    for f in features {
        let mut row = Vec::with_capacity(columns.len() + 2);
        row.push(f.id.clone());
        row.push(
            f.geometry
                .as_ref()
                .map(to_wkt)
                .unwrap_or_default(),
        );
        for col in &columns {
            let cell = f
                .properties
                .get(col)
                .map(property_to_csv_string)
                .unwrap_or_default();
            row.push(cell);
        }
        wtr.write_record(&row)
            .map_err(|e| GsError::internal(format!("CSV row write failed: {e}")))?;
    }

    wtr.into_inner()
        .map_err(|e| GsError::internal(format!("CSV flush failed: {e}")))
}

fn property_to_csv_string(val: &PropertyValue) -> String {
    match val {
        PropertyValue::Null => String::new(),
        PropertyValue::Bool(b) => b.to_string(),
        PropertyValue::Int(i) => i.to_string(),
        PropertyValue::Float(f) => f.to_string(),
        PropertyValue::String(s) => s.clone(),
        PropertyValue::Date(d) => d.format("%Y-%m-%d").to_string(),
        PropertyValue::DateTime(dt) => dt.to_rfc3339(),
        PropertyValue::Uuid(u) => u.to_string(),
        other => other.to_json_value().to_string(),
    }
}

/// Encode features into FlatGeobuf binary format (`application/flatgeobuf`) (`OAF-03`).
pub fn encode_features_flatgeobuf(
    layer_name: &str,
    features: &[Feature],
    schema: Option<&FeatureSchema>,
    crs: &CrsRef,
) -> GsResult<Vec<u8>> {
    let columns = collect_column_names(features, schema);
    let fgb_geom_type = schema
        .and_then(|s| s.geometry_type)
        .map(map_geom_type_to_fgb)
        .unwrap_or(FgbGeomType::Unknown);

    let epsg = crs.epsg_code().unwrap_or(4326) as i32;
    let org = crs.authority.as_str();
    let code_str = crs.as_auth_code();

    let options = FgbWriterOptions {
        write_index: !features.is_empty(),
        detect_type: true,
        promote_to_multi: false,
        crs: FgbCrs {
            org: Some(org),
            code: epsg,
            code_string: Some(&code_str),
            ..Default::default()
        },
        ..Default::default()
    };

    let mut writer = FgbWriter::create_with_options(layer_name, fgb_geom_type, options)
        .map_err(|e| GsError::internal(format!("FlatGeobuf writer init failed: {e}")))?;

    // Register columns (including `fid` as column 0)
    writer.add_column("fid", ColumnType::String, |_, col| {
        col.nullable = false;
    });
    for col_name in &columns {
        let col_type = schema
            .and_then(|s| s.field(col_name))
            .map(|f| map_field_type_to_fgb(&f.field_type))
            .unwrap_or(ColumnType::String);
        writer.add_column(col_name, col_type, |_, col| {
            col.nullable = true;
        });
    }

    for (idx, feat) in features.iter().enumerate() {
        writer
            .feature_begin(idx as u64)
            .map_err(|e| GsError::internal(format!("FGB feature_begin failed: {e}")))?;
        writer
            .properties_begin()
            .map_err(|e| GsError::internal(format!("FGB properties_begin failed: {e}")))?;
        writer
            .property(0, "fid", &ColumnValue::String(&feat.id))
            .map_err(|e| GsError::internal(format!("FGB fid write failed: {e}")))?;

        for (cidx, col_name) in columns.iter().enumerate() {
            if let Some(val) = feat.properties.get(col_name) {
                write_fgb_property(&mut writer, cidx + 1, col_name, val)?;
            }
        }

        writer
            .properties_end()
            .map_err(|e| GsError::internal(format!("FGB properties_end failed: {e}")))?;
        writer
            .geometry_begin()
            .map_err(|e| GsError::internal(format!("FGB geometry_begin failed: {e}")))?;
        if let Some(ref geom) = feat.geometry {
            emit_geometry_to_geozero(&mut writer, geom, 0)?;
        }
        writer
            .geometry_end()
            .map_err(|e| GsError::internal(format!("FGB geometry_end failed: {e}")))?;
        writer
            .feature_end(idx as u64)
            .map_err(|e| GsError::internal(format!("FGB feature_end failed: {e}")))?;
    }

    let mut out = Vec::new();
    writer
        .write(&mut out)
        .map_err(|e| GsError::internal(format!("FlatGeobuf write failed: {e}")))?;
    Ok(out)
}

fn map_geom_type_to_fgb(gt: gs_geo::GeometryType) -> FgbGeomType {
    match gt {
        gs_geo::GeometryType::Point => FgbGeomType::Point,
        gs_geo::GeometryType::LineString => FgbGeomType::LineString,
        gs_geo::GeometryType::Polygon => FgbGeomType::Polygon,
        gs_geo::GeometryType::MultiPoint => FgbGeomType::MultiPoint,
        gs_geo::GeometryType::MultiLineString => FgbGeomType::MultiLineString,
        gs_geo::GeometryType::MultiPolygon => FgbGeomType::MultiPolygon,
        gs_geo::GeometryType::GeometryCollection => FgbGeomType::GeometryCollection,
        gs_geo::GeometryType::Geometry => FgbGeomType::Unknown,
    }
}

fn map_field_type_to_fgb(ft: &FieldType) -> ColumnType {
    match ft {
        FieldType::Boolean => ColumnType::Bool,
        FieldType::Int32 => ColumnType::Int,
        FieldType::Int64 => ColumnType::Long,
        FieldType::Float32 => ColumnType::Float,
        FieldType::Float64 | FieldType::Decimal => ColumnType::Double,
        FieldType::Binary => ColumnType::Binary,
        FieldType::Date | FieldType::DateTime => ColumnType::DateTime,
        FieldType::Json => ColumnType::Json,
        _ => ColumnType::String,
    }
}

fn write_fgb_property(
    writer: &mut FgbWriter<'_>,
    idx: usize,
    name: &str,
    val: &PropertyValue,
) -> GsResult<()> {
    let res = match val {
        PropertyValue::Null => Ok(false),
        PropertyValue::Bool(b) => writer.property(idx, name, &ColumnValue::Bool(*b)),
        PropertyValue::Int(i) => writer.property(idx, name, &ColumnValue::Long(*i)),
        PropertyValue::Float(f) => writer.property(idx, name, &ColumnValue::Double(*f)),
        PropertyValue::String(s) => writer.property(idx, name, &ColumnValue::String(s)),
        PropertyValue::Bytes(b) => writer.property(idx, name, &ColumnValue::Binary(b)),
        PropertyValue::Date(d) => {
            let s = d.format("%Y-%m-%d").to_string();
            writer.property(idx, name, &ColumnValue::DateTime(&s))
        }
        PropertyValue::DateTime(dt) => {
            let s = dt.to_rfc3339();
            writer.property(idx, name, &ColumnValue::DateTime(&s))
        }
        PropertyValue::Uuid(u) => {
            let s = u.to_string();
            writer.property(idx, name, &ColumnValue::String(&s))
        }
        PropertyValue::Json(v) => {
            let s = v.to_string();
            writer.property(idx, name, &ColumnValue::Json(&s))
        }
        PropertyValue::Array(_) => {
            let s = val.to_json_value().to_string();
            writer.property(idx, name, &ColumnValue::String(&s))
        }
    };
    res.map(|_| ())
        .map_err(|e| GsError::internal(format!("FGB property '{name}' write failed: {e}")))
}

fn emit_geometry_to_geozero(
    proc: &mut impl GeomProcessor,
    geom: &Geometry<f64>,
    idx: usize,
) -> GsResult<()> {
    let map_err = |e: flatgeobuf::geozero::error::GeozeroError| {
        GsError::internal(format!("FGB geometry encode error: {e}"))
    };
    match geom {
        Geometry::Point(p) => {
            proc.point_begin(idx).map_err(map_err)?;
            proc.xy(p.x(), p.y(), 0).map_err(map_err)?;
            proc.point_end(idx).map_err(map_err)?;
        }
        Geometry::MultiPoint(mp) => {
            proc.multipoint_begin(mp.0.len(), idx).map_err(map_err)?;
            for (i, p) in mp.0.iter().enumerate() {
                proc.xy(p.x(), p.y(), i).map_err(map_err)?;
            }
            proc.multipoint_end(idx).map_err(map_err)?;
        }
        Geometry::Line(l) => {
            proc.linestring_begin(true, 2, idx).map_err(map_err)?;
            proc.xy(l.start.x, l.start.y, 0).map_err(map_err)?;
            proc.xy(l.end.x, l.end.y, 1).map_err(map_err)?;
            proc.linestring_end(true, idx).map_err(map_err)?;
        }
        Geometry::LineString(ls) => {
            emit_linestring(proc, ls, true, idx)?;
        }
        Geometry::MultiLineString(mls) => {
            proc.multilinestring_begin(mls.0.len(), idx)
                .map_err(map_err)?;
            for (i, ls) in mls.0.iter().enumerate() {
                emit_linestring(proc, ls, false, i)?;
            }
            proc.multilinestring_end(idx).map_err(map_err)?;
        }
        Geometry::Polygon(poly) => {
            emit_polygon(proc, poly, true, idx)?;
        }
        Geometry::MultiPolygon(mp) => {
            proc.multipolygon_begin(mp.0.len(), idx).map_err(map_err)?;
            for (i, poly) in mp.0.iter().enumerate() {
                emit_polygon(proc, poly, false, i)?;
            }
            proc.multipolygon_end(idx).map_err(map_err)?;
        }
        Geometry::Rect(r) => {
            let poly = r.to_polygon();
            emit_polygon(proc, &poly, true, idx)?;
        }
        Geometry::Triangle(t) => {
            let poly = t.to_polygon();
            emit_polygon(proc, &poly, true, idx)?;
        }
        Geometry::GeometryCollection(gc) => {
            proc.geometrycollection_begin(gc.0.len(), idx)
                .map_err(map_err)?;
            for (i, sub) in gc.0.iter().enumerate() {
                emit_geometry_to_geozero(proc, sub, i)?;
            }
            proc.geometrycollection_end(idx).map_err(map_err)?;
        }
    }
    Ok(())
}

fn emit_linestring(
    proc: &mut impl GeomProcessor,
    ls: &LineString<f64>,
    tagged: bool,
    idx: usize,
) -> GsResult<()> {
    let map_err = |e: flatgeobuf::geozero::error::GeozeroError| {
        GsError::internal(format!("FGB linestring encode error: {e}"))
    };
    proc.linestring_begin(tagged, ls.0.len(), idx)
        .map_err(map_err)?;
    for (i, c) in ls.0.iter().enumerate() {
        proc.xy(c.x, c.y, i).map_err(map_err)?;
    }
    proc.linestring_end(tagged, idx).map_err(map_err)?;
    Ok(())
}

fn emit_polygon(
    proc: &mut impl GeomProcessor,
    poly: &Polygon<f64>,
    tagged: bool,
    idx: usize,
) -> GsResult<()> {
    let map_err = |e: flatgeobuf::geozero::error::GeozeroError| {
        GsError::internal(format!("FGB polygon encode error: {e}"))
    };
    let ring_count = 1 + poly.interiors().len();
    proc.polygon_begin(tagged, ring_count, idx)
        .map_err(map_err)?;
    emit_linestring(proc, poly.exterior(), false, 0)?;
    for (i, hole) in poly.interiors().iter().enumerate() {
        emit_linestring(proc, hole, false, i + 1)?;
    }
    proc.polygon_end(tagged, idx).map_err(map_err)?;
    Ok(())
}

/// Collect ordered non-geometry attribute column names from schema or feature union.
#[must_use]
pub fn collect_column_names(
    features: &[Feature],
    schema: Option<&FeatureSchema>,
) -> Vec<String> {
    if let Some(s) = schema {
        let cols: Vec<String> = s
            .fields
            .iter()
            .filter(|f| !f.field_type.is_geometry())
            .map(|f| f.name.clone())
            .collect();
        if !cols.is_empty() {
            return cols;
        }
    }
    let mut keys = BTreeSet::new();
    for f in features {
        for k in f.properties.keys() {
            keys.insert(k.clone());
        }
    }
    keys.into_iter().collect()
}

/// Parse an incoming GeoJSON / JSON-FG Feature payload for Part 4 POST/PUT/PATCH (`OAF-05`).
pub fn parse_incoming_feature(
    payload: &Value,
    forced_id: Option<&str>,
) -> GsResult<Feature> {
    let obj = payload.as_object().ok_or_else(|| {
        GsError::invalid_param("body", "feature payload must be a JSON object")
    })?;

    if let Some(ty) = obj.get("type").and_then(Value::as_str) {
        if ty != "Feature" {
            return Err(GsError::invalid_param(
                "type",
                format!("expected GeoJSON type 'Feature', found '{ty}'"),
            ));
        }
    }

    let id = if let Some(fid) = forced_id {
        fid.to_owned()
    } else if let Some(v) = obj.get("id") {
        match v {
            Value::String(s) if !s.is_empty() => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => uuid::Uuid::now_v7().to_string(),
        }
    } else {
        uuid::Uuid::now_v7().to_string()
    };

    let geom_val = obj
        .get("place")
        .filter(|v| !v.is_null())
        .or_else(|| obj.get("geometry").filter(|v| !v.is_null()));

    let geometry = match geom_val {
        Some(gv) => Some(geojson_value_to_geometry(gv)?),
        None => None,
    };

    let mut properties = BTreeMap::new();
    if let Some(Value::Object(props)) = obj.get("properties") {
        for (k, v) in props {
            properties.insert(k.clone(), json_value_to_property(v));
        }
    }

    Ok(Feature {
        id,
        geometry,
        properties,
    })
}

/// Convert a JSON [`Value`] into a [`PropertyValue`].
#[must_use]
pub fn json_value_to_property(val: &Value) -> PropertyValue {
    match val {
        Value::Null => PropertyValue::Null,
        Value::Bool(b) => PropertyValue::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                PropertyValue::Int(i)
            } else if let Some(f) = n.as_f64() {
                PropertyValue::Float(f)
            } else {
                PropertyValue::Null
            }
        }
        Value::String(s) => PropertyValue::String(s.clone()),
        Value::Array(arr) => {
            PropertyValue::Array(arr.iter().map(json_value_to_property).collect())
        }
        Value::Object(_) => PropertyValue::Json(val.clone()),
    }
}

/// Offline inline SVG geometry primitive for HTML feature table previews (`OAC-04`).
#[derive(Debug, Clone, Serialize)]
pub struct SvgPreviewShape {
    pub kind: &'static str,
    pub cx: f64,
    pub cy: f64,
    pub d: String,
}

/// Project feature geometries into a 600×260 offline SVG viewport.
#[must_use]
pub fn build_svg_preview(features: &[Feature]) -> Vec<SvgPreviewShape> {
    let mut union_bbox: Option<BBox2D> = None;
    for f in features {
        if let Some(ref g) = f.geometry {
            if let Some(b) = geometry_bbox(g) {
                union_bbox = Some(match union_bbox {
                    Some(acc) => acc.union(&b),
                    None => b,
                });
            }
        }
    }
    let Some(mut bbox) = union_bbox else {
        return Vec::new();
    };
    if bbox.width() <= 1e-9 || bbox.height() <= 1e-9 {
        bbox = bbox.expand_by(1.0);
    } else {
        let pad = bbox.width().max(bbox.height()) * 0.08;
        bbox = bbox.expand_by(pad);
    }

    let w = 600.0;
    let h = 260.0;
    let scale = (w / bbox.width()).min(h / bbox.height());
    let off_x = (w - bbox.width() * scale) * 0.5;
    let off_y = (h - bbox.height() * scale) * 0.5;
    let project = |c: Coord<f64>| -> (f64, f64) {
        let x = off_x + (c.x - bbox.min_x) * scale;
        let y = h - (off_y + (c.y - bbox.min_y) * scale);
        ((x * 10.0).round() / 10.0, (y * 10.0).round() / 10.0)
    };

    let mut out = Vec::new();
    for f in features.iter().take(200) {
        if let Some(ref g) = f.geometry {
            collect_svg_shapes(g, &project, &mut out);
        }
    }
    out
}

fn collect_svg_shapes(
    geom: &Geometry<f64>,
    project: &impl Fn(Coord<f64>) -> (f64, f64),
    out: &mut Vec<SvgPreviewShape>,
) {
    match geom {
        Geometry::Point(p) => {
            let (cx, cy) = project(p.0);
            out.push(SvgPreviewShape {
                kind: "circle",
                cx,
                cy,
                d: String::new(),
            });
        }
        Geometry::MultiPoint(mp) => {
            for p in &mp.0 {
                let (cx, cy) = project(p.0);
                out.push(SvgPreviewShape {
                    kind: "circle",
                    cx,
                    cy,
                    d: String::new(),
                });
            }
        }
        Geometry::LineString(ls) => {
            let d = coords_to_svg_path(&ls.0, false, project);
            if !d.is_empty() {
                out.push(SvgPreviewShape {
                    kind: "line",
                    cx: 0.0,
                    cy: 0.0,
                    d,
                });
            }
        }
        Geometry::MultiLineString(mls) => {
            for ls in &mls.0 {
                let d = coords_to_svg_path(&ls.0, false, project);
                if !d.is_empty() {
                    out.push(SvgPreviewShape {
                        kind: "line",
                        cx: 0.0,
                        cy: 0.0,
                        d,
                    });
                }
            }
        }
        Geometry::Polygon(poly) => {
            let d = coords_to_svg_path(&poly.exterior().0, true, project);
            if !d.is_empty() {
                out.push(SvgPreviewShape {
                    kind: "polygon",
                    cx: 0.0,
                    cy: 0.0,
                    d,
                });
            }
        }
        Geometry::MultiPolygon(mp) => {
            for poly in &mp.0 {
                let d = coords_to_svg_path(&poly.exterior().0, true, project);
                if !d.is_empty() {
                    out.push(SvgPreviewShape {
                        kind: "polygon",
                        cx: 0.0,
                        cy: 0.0,
                        d,
                    });
                }
            }
        }
        Geometry::Rect(r) => {
            let poly = r.to_polygon();
            let d = coords_to_svg_path(&poly.exterior().0, true, project);
            if !d.is_empty() {
                out.push(SvgPreviewShape {
                    kind: "polygon",
                    cx: 0.0,
                    cy: 0.0,
                    d,
                });
            }
        }
        Geometry::GeometryCollection(gc) => {
            for sub in &gc.0 {
                collect_svg_shapes(sub, project, out);
            }
        }
        _ => {}
    }
}

fn coords_to_svg_path(
    coords: &[Coord<f64>],
    close: bool,
    project: &impl Fn(Coord<f64>) -> (f64, f64),
) -> String {
    let mut d = String::new();
    for (i, c) in coords.iter().enumerate() {
        let (x, y) = project(*c);
        if i == 0 {
            d.push_str(&format!("M{x},{y}"));
        } else {
            d.push_str(&format!(" L{x},{y}"));
        }
    }
    if close && !d.is_empty() {
        d.push('Z');
    }
    d
}
