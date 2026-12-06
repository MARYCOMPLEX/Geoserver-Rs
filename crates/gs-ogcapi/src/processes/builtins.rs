//! 12 clean-room built-in spatial processes implementing [`OgcProcess`] (`OAP-04`, `OAP-08`):
//!
//! 1. `buffer` — Geometry/feature buffering (`geo::Buffer`)
//! 2. `clip` — Vector clipping against a clip polygon or bbox (`geo::BooleanOps`)
//! 3. `overlay` — Polygon boolean overlay (`intersection`, `union`, `difference`, `sym_difference`)
//! 4. `simplify` — Geometry simplification (`geo::Simplify` / `geo::SimplifyVwPreserve`)
//! 5. `reproject` — Coordinate reference system reprojection
//! 6. `feature-stats` — Feature count, bbox, area/length, and numeric field statistics
//! 7. `raster-clip` — Raster clipping by bbox and/or polygon mask
//! 8. `raster-reclassify` — Interval-based raster pixel reclassification
//! 9. `zonal-stats` — Per-polygon raster summary statistics (min/max/mean/stddev/median)
//! 10. `contours` — Marching Squares iso-contour LineString extraction
//! 11. `slope-aspect` — Horn 3×3 terrain slope & aspect computation
//! 12. `export-bundle` — Multi-format ZIP bundle exporter (GeoJSON + CSV + manifest)

use crate::common::crs::{parse_crs_param, transform_geometry};
use crate::features::encoding::{encode_features_csv, features_to_geojson_collection};
use crate::processes::input_resolver::{ProcessRasterGrid, ProcessRuntimeEnv};
use crate::{OgcProcess, ProcessDescriptor};
use async_trait::async_trait;
use base64::Engine as _;
use geo::algorithm::buffer::BufferStyle;
use geo::{
    Area, BooleanOps, Buffer, Contains, Euclidean, Intersects, Length, Simplify, SimplifyVwPreserve,
};
use geo_types::{Coord, Geometry, LineString, MultiPolygon, Point, Rect};
use gs_geo::{geometry_bbox, GeometryType};
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{Feature, PropertyValue};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::sync::Arc;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

/// Build all 12 built-in spatial processes bound to `env`.
#[must_use]
pub fn build_builtin_processes(env: ProcessRuntimeEnv) -> Vec<Arc<dyn OgcProcess>> {
    vec![
        Arc::new(BufferProcess { env: env.clone() }),
        Arc::new(ClipProcess { env: env.clone() }),
        Arc::new(OverlayProcess { env: env.clone() }),
        Arc::new(SimplifyProcess { env: env.clone() }),
        Arc::new(ReprojectProcess { env: env.clone() }),
        Arc::new(FeatureStatsProcess { env: env.clone() }),
        Arc::new(RasterClipProcess { env: env.clone() }),
        Arc::new(RasterReclassifyProcess { env: env.clone() }),
        Arc::new(ZonalStatsProcess { env: env.clone() }),
        Arc::new(ContoursProcess { env: env.clone() }),
        Arc::new(SlopeAspectProcess { env: env.clone() }),
        Arc::new(ExportBundleProcess { env }),
    ]
}

fn unwrap_input<'a>(inputs: &'a Value, key: &str) -> GsResult<&'a Value> {
    inputs.get(key).ok_or_else(|| {
        GsError::missing_param(key, format!("required process input '{key}' is missing"))
    })
}

fn unwrap_input_any<'a>(inputs: &'a Value, keys: &[&str]) -> GsResult<&'a Value> {
    for &k in keys {
        if let Some(v) = inputs.get(k) {
            return Ok(v);
        }
    }
    let primary = keys.first().copied().unwrap_or("input");
    Err(GsError::missing_param(
        primary,
        format!("required process input '{primary}' is missing"),
    ))
}

fn input_f64_any(inputs: &Value, keys: &[&str]) -> GsResult<f64> {
    let raw = unwrap_input_any(inputs, keys)?;
    let val = raw.get("value").unwrap_or(raw);
    let primary = keys.first().copied().unwrap_or("value");
    val.as_f64().ok_or_else(|| {
        GsError::invalid_param(
            primary,
            format!("input '{primary}' must be a finite number"),
        )
    })
}

fn input_f64(inputs: &Value, key: &str) -> GsResult<f64> {
    let raw = unwrap_input(inputs, key)?;
    let val = raw.get("value").unwrap_or(raw);
    val.as_f64().ok_or_else(|| {
        GsError::invalid_param(key, format!("input '{key}' must be a finite number"))
    })
}

fn input_str_opt(inputs: &Value, key: &str) -> Option<String> {
    let raw = inputs.get(key)?;
    let val = raw.get("value").unwrap_or(raw);
    val.as_str().map(ToOwned::to_owned)
}

fn input_bool_opt(inputs: &Value, key: &str) -> Option<bool> {
    let raw = inputs.get(key)?;
    let val = raw.get("value").unwrap_or(raw);
    val.as_bool()
}

fn geom_to_multipolygon(geom: &Geometry<f64>) -> Option<MultiPolygon<f64>> {
    match geom {
        Geometry::Polygon(p) => Some(MultiPolygon(vec![p.clone()])),
        Geometry::MultiPolygon(mp) => Some(mp.clone()),
        Geometry::Rect(r) => Some(MultiPolygon(vec![r.to_polygon()])),
        Geometry::Triangle(t) => Some(MultiPolygon(vec![t.to_polygon()])),
        _ => None,
    }
}

// ===========================================================================
// 1. buffer
// ===========================================================================

#[derive(Debug)]
pub struct BufferProcess {
    env: ProcessRuntimeEnv,
}

#[async_trait]
impl OgcProcess for BufferProcess {
    fn descriptor(&self) -> ProcessDescriptor {
        ProcessDescriptor {
            id: "buffer".to_owned(),
            version: "1.0.0".to_owned(),
            title: "Geometry Buffer".to_owned(),
            description: Some(
                "Create a buffer polygon around input vector features or geometries.".to_owned(),
            ),
            inputs_schema: json!({
                "features": { "title": "Input Features", "schema": { "type": "object" } },
                "distance": { "title": "Buffer Distance", "schema": { "type": "number" } }
            }),
            outputs_schema: json!({
                "result": { "title": "Buffered FeatureCollection", "schema": { "type": "object" } }
            }),
            supports_async: true,
        }
    }

    async fn execute(&self, ctx: &RequestContext, inputs: Value) -> GsResult<Value> {
        let feat_input = unwrap_input_any(&inputs, &["features", "geometry", "input"])?;
        let distance = input_f64_any(&inputs, &["distance", "radius"])?;
        if !distance.is_finite() {
            return Err(GsError::invalid_param(
                "distance",
                "distance must be finite",
            ));
        }
        let (features, _crs) = self
            .env
            .resolve_features(ctx, feat_input, "features")
            .await?;
        let style = BufferStyle::new(distance);

        let mut out = Vec::with_capacity(features.len());
        for mut f in features {
            ctx.check_cancelled()?;
            if let Some(ref g) = f.geometry {
                let buffered = buffer_geometry(g, &style);
                f.geometry = Some(Geometry::MultiPolygon(buffered));
            }
            out.push(f);
        }
        Ok(features_to_geojson_collection(
            &out,
            Some(out.len() as u64),
            &[],
        ))
    }
}

fn buffer_geometry(geom: &Geometry<f64>, style: &BufferStyle<f64>) -> MultiPolygon<f64> {
    match geom {
        Geometry::Point(p) => p.buffer_with_style(style.clone()),
        Geometry::MultiPoint(mp) => mp.buffer_with_style(style.clone()),
        Geometry::Line(l) => l.buffer_with_style(style.clone()),
        Geometry::LineString(ls) => ls.buffer_with_style(style.clone()),
        Geometry::MultiLineString(mls) => mls.buffer_with_style(style.clone()),
        Geometry::Polygon(p) => p.buffer_with_style(style.clone()),
        Geometry::MultiPolygon(mp) => mp.buffer_with_style(style.clone()),
        Geometry::Rect(r) => r.to_polygon().buffer_with_style(style.clone()),
        Geometry::Triangle(t) => t.to_polygon().buffer_with_style(style.clone()),
        Geometry::GeometryCollection(gc) => {
            let mut acc = MultiPolygon(Vec::new());
            for sub in &gc.0 {
                let sub_buf = buffer_geometry(sub, style);
                acc = acc.union(&sub_buf);
            }
            acc
        }
    }
}

// ===========================================================================
// 2. clip
// ===========================================================================

#[derive(Debug)]
pub struct ClipProcess {
    env: ProcessRuntimeEnv,
}

#[async_trait]
impl OgcProcess for ClipProcess {
    fn descriptor(&self) -> ProcessDescriptor {
        ProcessDescriptor {
            id: "clip".to_owned(),
            version: "1.0.0".to_owned(),
            title: "Vector Clip".to_owned(),
            description: Some(
                "Clip input features to a clipping polygon or bounding box.".to_owned(),
            ),
            inputs_schema: json!({
                "features": { "title": "Input Features", "schema": { "type": "object" } },
                "clip": { "title": "Clip Polygon or BBOX", "schema": { "type": "object" } }
            }),
            outputs_schema: json!({
                "result": { "title": "Clipped FeatureCollection", "schema": { "type": "object" } }
            }),
            supports_async: true,
        }
    }

    async fn execute(&self, ctx: &RequestContext, inputs: Value) -> GsResult<Value> {
        let feat_input = unwrap_input_any(&inputs, &["features", "geometry", "input"])?;
        let clip_input = unwrap_input_any(&inputs, &["clip", "clip_geometry", "mask", "bbox"])?;
        let (features, _) = self
            .env
            .resolve_features(ctx, feat_input, "features")
            .await?;
        let clip_mp = resolve_clip_multipolygon(ctx, &self.env, clip_input).await?;
        let clip_geom = Geometry::MultiPolygon(clip_mp.clone());

        let mut out = Vec::new();
        for mut f in features {
            ctx.check_cancelled()?;
            let Some(ref g) = f.geometry else {
                continue;
            };
            if let Some(mp) = geom_to_multipolygon(g) {
                let clipped = mp.intersection(&clip_mp);
                if !clipped.0.is_empty() {
                    f.geometry = Some(Geometry::MultiPolygon(clipped));
                    out.push(f);
                }
            } else if g.intersects(&clip_geom) {
                out.push(f);
            }
        }
        Ok(features_to_geojson_collection(
            &out,
            Some(out.len() as u64),
            &[],
        ))
    }
}

async fn resolve_clip_multipolygon(
    ctx: &RequestContext,
    env: &ProcessRuntimeEnv,
    raw: &Value,
) -> GsResult<MultiPolygon<f64>> {
    let val = raw.get("value").unwrap_or(raw);
    if let Some(arr) = val.as_array() {
        let nums: Vec<f64> = arr.iter().filter_map(Value::as_f64).collect();
        if nums.len() == 4 {
            let b = BBox2D::new(nums[0], nums[1], nums[2], nums[3])
                .ok_or_else(|| GsError::invalid_param("clip", "invalid clip bbox"))?;
            let rect = Rect::new(
                Coord {
                    x: b.min_x,
                    y: b.min_y,
                },
                Coord {
                    x: b.max_x,
                    y: b.max_y,
                },
            );
            return Ok(MultiPolygon(vec![rect.to_polygon()]));
        }
    }
    let (feats, _) = env.resolve_features(ctx, val, "clip").await?;
    let mut polys = Vec::new();
    for f in feats {
        if let Some(ref g) = f.geometry {
            if let Some(mp) = geom_to_multipolygon(g) {
                polys.extend(mp.0);
            }
        }
    }
    if polys.is_empty() {
        return Err(GsError::invalid_param(
            "clip",
            "clip geometry must contain at least one Polygon/MultiPolygon or [minx,miny,maxx,maxy]",
        ));
    }
    Ok(MultiPolygon(polys))
}

// ===========================================================================
// 3. overlay (intersection / union / difference / sym_difference)
// ===========================================================================

#[derive(Debug)]
pub struct OverlayProcess {
    env: ProcessRuntimeEnv,
}

#[async_trait]
impl OgcProcess for OverlayProcess {
    fn descriptor(&self) -> ProcessDescriptor {
        ProcessDescriptor {
            id: "overlay".to_owned(),
            version: "1.0.0".to_owned(),
            title: "Polygon Boolean Overlay".to_owned(),
            description: Some(
                "Compute polygon intersection, union, difference, or symmetric difference between two inputs."
                    .to_owned(),
            ),
            inputs_schema: json!({
                "a": { "title": "First Geometry/FeatureCollection", "schema": { "type": "object" } },
                "b": { "title": "Second Geometry/FeatureCollection", "schema": { "type": "object" } },
                "operation": {
                    "title": "Boolean Operation",
                    "schema": { "type": "string", "enum": ["intersection", "union", "difference", "sym_difference"] }
                }
            }),
            outputs_schema: json!({
                "result": { "title": "Overlay FeatureCollection", "schema": { "type": "object" } }
            }),
            supports_async: true,
        }
    }

    async fn execute(&self, ctx: &RequestContext, inputs: Value) -> GsResult<Value> {
        let a_in = unwrap_input(&inputs, "a")?;
        let b_in = unwrap_input(&inputs, "b")?;
        let op = input_str_opt(&inputs, "operation")
            .unwrap_or_else(|| "intersection".to_owned())
            .to_ascii_lowercase();

        let (feats_a, _) = self.env.resolve_features(ctx, a_in, "a").await?;
        let (feats_b, _) = self.env.resolve_features(ctx, b_in, "b").await?;

        let mp_a = collect_union_multipolygon(&feats_a)?;
        let mp_b = collect_union_multipolygon(&feats_b)?;
        ctx.check_cancelled()?;

        let result_mp = match op.as_str() {
            "intersection" | "intersect" => mp_a.intersection(&mp_b),
            "union" => mp_a.union(&mp_b),
            "difference" | "diff" => mp_a.difference(&mp_b),
            "sym_difference" | "xor" => mp_a.xor(&mp_b),
            other => {
                return Err(GsError::invalid_param(
                    "operation",
                    format!(
                        "unsupported overlay operation '{other}'; expected intersection, union, difference, or sym_difference"
                    ),
                ));
            }
        };

        let mut features = Vec::new();
        if !result_mp.0.is_empty() {
            let area = result_mp.unsigned_area();
            features.push(
                Feature::new("overlay_1", Some(Geometry::MultiPolygon(result_mp)))
                    .with_property("operation", op)
                    .with_property("area", area),
            );
        }
        Ok(features_to_geojson_collection(
            &features,
            Some(features.len() as u64),
            &[],
        ))
    }
}

fn collect_union_multipolygon(features: &[Feature]) -> GsResult<MultiPolygon<f64>> {
    let mut acc: Option<MultiPolygon<f64>> = None;
    for f in features {
        if let Some(ref g) = f.geometry {
            if let Some(mp) = geom_to_multipolygon(g) {
                acc = Some(match acc {
                    Some(prev) => prev.union(&mp),
                    None => mp,
                });
            }
        }
    }
    acc.ok_or_else(|| {
        GsError::invalid_param(
            "overlay",
            "overlay inputs must contain polygonal geometries",
        )
    })
}

// ===========================================================================
// 4. simplify
// ===========================================================================

#[derive(Debug)]
pub struct SimplifyProcess {
    env: ProcessRuntimeEnv,
}

#[async_trait]
impl OgcProcess for SimplifyProcess {
    fn descriptor(&self) -> ProcessDescriptor {
        ProcessDescriptor {
            id: "simplify".to_owned(),
            version: "1.0.0".to_owned(),
            title: "Geometry Simplify".to_owned(),
            description: Some(
                "Simplify vector geometries using Ramer-Douglas-Peucker or topology-preserving Visvalingam-Whyatt."
                    .to_owned(),
            ),
            inputs_schema: json!({
                "features": { "title": "Input Features", "schema": { "type": "object" } },
                "tolerance": { "title": "Simplification Tolerance", "schema": { "type": "number", "minimum": 0 } },
                "preserve_topology": { "title": "Preserve Topology", "schema": { "type": "boolean", "default": true } }
            }),
            outputs_schema: json!({
                "result": { "title": "Simplified FeatureCollection", "schema": { "type": "object" } }
            }),
            supports_async: true,
        }
    }

    async fn execute(&self, ctx: &RequestContext, inputs: Value) -> GsResult<Value> {
        let feat_input = unwrap_input(&inputs, "features")?;
        let tol = input_f64(&inputs, "tolerance")?;
        if !tol.is_finite() || tol < 0.0 {
            return Err(GsError::invalid_param(
                "tolerance",
                "tolerance must be >= 0",
            ));
        }
        let preserve = input_bool_opt(&inputs, "preserve_topology").unwrap_or(true);
        let (features, _) = self
            .env
            .resolve_features(ctx, feat_input, "features")
            .await?;

        let mut out = Vec::with_capacity(features.len());
        for mut f in features {
            ctx.check_cancelled()?;
            if let Some(ref g) = f.geometry {
                f.geometry = Some(simplify_geometry(g, tol, preserve));
            }
            out.push(f);
        }
        Ok(features_to_geojson_collection(
            &out,
            Some(out.len() as u64),
            &[],
        ))
    }
}

fn simplify_geometry(geom: &Geometry<f64>, tol: f64, preserve_topology: bool) -> Geometry<f64> {
    match geom {
        Geometry::LineString(ls) => {
            if preserve_topology {
                Geometry::LineString(ls.simplify_vw_preserve(tol))
            } else {
                Geometry::LineString(ls.simplify(tol))
            }
        }
        Geometry::MultiLineString(mls) => {
            if preserve_topology {
                Geometry::MultiLineString(mls.simplify_vw_preserve(tol))
            } else {
                Geometry::MultiLineString(mls.simplify(tol))
            }
        }
        Geometry::Polygon(p) => {
            if preserve_topology {
                Geometry::Polygon(p.simplify_vw_preserve(tol))
            } else {
                Geometry::Polygon(p.simplify(tol))
            }
        }
        Geometry::MultiPolygon(mp) => {
            if preserve_topology {
                Geometry::MultiPolygon(mp.simplify_vw_preserve(tol))
            } else {
                Geometry::MultiPolygon(mp.simplify(tol))
            }
        }
        other => other.clone(),
    }
}

// ===========================================================================
// 5. reproject
// ===========================================================================

#[derive(Debug)]
pub struct ReprojectProcess {
    env: ProcessRuntimeEnv,
}

#[async_trait]
impl OgcProcess for ReprojectProcess {
    fn descriptor(&self) -> ProcessDescriptor {
        ProcessDescriptor {
            id: "reproject".to_owned(),
            version: "1.0.0".to_owned(),
            title: "Vector Reproject".to_owned(),
            description: Some(
                "Reproject feature geometries from source CRS to target CRS.".to_owned(),
            ),
            inputs_schema: json!({
                "features": { "title": "Input Features", "schema": { "type": "object" } },
                "source_crs": { "title": "Source CRS (optional)", "schema": { "type": "string" } },
                "target_crs": { "title": "Target CRS", "schema": { "type": "string" } }
            }),
            outputs_schema: json!({
                "result": { "title": "Reprojected FeatureCollection", "schema": { "type": "object" } }
            }),
            supports_async: true,
        }
    }

    async fn execute(&self, ctx: &RequestContext, inputs: Value) -> GsResult<Value> {
        let feat_input = unwrap_input(&inputs, "features")?;
        let target_raw = input_str_opt(&inputs, "target_crs").ok_or_else(|| {
            GsError::missing_param("target_crs", "target_crs is required for reproject")
        })?;
        let target_crs = parse_crs_param(&target_raw)?;
        let (features, detected_src) = self
            .env
            .resolve_features(ctx, feat_input, "features")
            .await?;
        let source_crs = match input_str_opt(&inputs, "source_crs") {
            Some(s) => parse_crs_param(&s)?,
            None => detected_src,
        };

        let mut out = Vec::with_capacity(features.len());
        for mut f in features {
            ctx.check_cancelled()?;
            if let Some(ref g) = f.geometry {
                f.geometry = Some(transform_geometry(
                    g,
                    &source_crs,
                    &target_crs,
                    self.env.crs_registry.as_ref(),
                )?);
            }
            out.push(f);
        }

        let mut col = features_to_geojson_collection(&out, Some(out.len() as u64), &[]);
        col["crs"] = json!(target_crs.as_auth_code());
        Ok(col)
    }
}

// ===========================================================================
// 6. feature-stats
// ===========================================================================

#[derive(Debug)]
pub struct FeatureStatsProcess {
    env: ProcessRuntimeEnv,
}

#[async_trait]
impl OgcProcess for FeatureStatsProcess {
    fn descriptor(&self) -> ProcessDescriptor {
        ProcessDescriptor {
            id: "feature-stats".to_owned(),
            version: "1.0.0".to_owned(),
            title: "Feature Statistics".to_owned(),
            description: Some(
                "Compute feature counts, geometry breakdown, union bounding box, total area/length, and numeric field summary statistics."
                    .to_owned(),
            ),
            inputs_schema: json!({
                "features": { "title": "Input Features", "schema": { "type": "object" } },
                "fields": { "title": "Numeric fields to aggregate (optional)", "schema": { "type": "array", "items": { "type": "string" } } }
            }),
            outputs_schema: json!({
                "result": { "title": "Feature Statistics JSON", "schema": { "type": "object" } }
            }),
            supports_async: true,
        }
    }

    async fn execute(&self, ctx: &RequestContext, inputs: Value) -> GsResult<Value> {
        let feat_input = unwrap_input(&inputs, "features")?;
        let (features, crs) = self
            .env
            .resolve_features(ctx, feat_input, "features")
            .await?;

        let requested_fields: Option<Vec<String>> = inputs
            .get("fields")
            .and_then(|v| v.get("value").unwrap_or(v).as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            });

        let mut bbox: Option<BBox2D> = None;
        let mut geom_types: BTreeMap<String, u64> = BTreeMap::new();
        let mut total_area = 0.0_f64;
        let mut total_length = 0.0_f64;
        let mut field_values: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        let mut field_nulls: BTreeMap<String, u64> = BTreeMap::new();

        for f in &features {
            ctx.check_cancelled()?;
            if let Some(ref g) = f.geometry {
                let gt = format!("{:?}", GeometryType::of_geometry(g));
                *geom_types.entry(gt).or_insert(0) += 1;
                if let Some(b) = geometry_bbox(g) {
                    bbox = Some(match bbox {
                        Some(acc) => acc.union(&b),
                        None => b,
                    });
                }
                match g {
                    Geometry::Polygon(p) => total_area += p.unsigned_area(),
                    Geometry::MultiPolygon(mp) => total_area += mp.unsigned_area(),
                    Geometry::LineString(ls) => total_length += Euclidean.length(ls),
                    Geometry::MultiLineString(mls) => {
                        for ls in &mls.0 {
                            total_length += Euclidean.length(ls);
                        }
                    }
                    _ => {}
                }
            }
            for (k, v) in &f.properties {
                if let Some(ref allow) = requested_fields {
                    if !allow.contains(k) {
                        continue;
                    }
                }
                if let Some(num) = v.as_f64() {
                    if num.is_finite() {
                        field_values.entry(k.clone()).or_default().push(num);
                    }
                } else if matches!(v, PropertyValue::Null) {
                    *field_nulls.entry(k.clone()).or_insert(0) += 1;
                }
            }
        }

        let mut field_stats = Map::new();
        for (name, vals) in field_values {
            let nulls = field_nulls.get(&name).copied().unwrap_or(0);
            field_stats.insert(name, compute_numeric_summary(&vals, nulls));
        }

        Ok(json!({
            "featureCount": features.len(),
            "crs": crs.as_auth_code(),
            "bbox": bbox.map(|b| b.to_array()),
            "geometryTypes": geom_types,
            "totalArea": total_area,
            "totalLength": total_length,
            "fields": field_stats,
        }))
    }
}

fn compute_numeric_summary(vals: &[f64], null_count: u64) -> Value {
    if vals.is_empty() {
        return json!({ "count": 0, "nullCount": null_count });
    }
    let mut sorted = vals.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len() as f64;
    let sum: f64 = sorted.iter().sum();
    let mean = sum / n;
    let variance = sorted.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n;
    let median = if sorted.len() % 2 == 1 {
        sorted[sorted.len() / 2]
    } else {
        (sorted[sorted.len() / 2 - 1] + sorted[sorted.len() / 2]) * 0.5
    };
    json!({
        "count": sorted.len(),
        "nullCount": null_count,
        "min": sorted[0],
        "max": sorted[sorted.len() - 1],
        "sum": sum,
        "mean": mean,
        "stddev": variance.sqrt(),
        "median": median,
    })
}

// ===========================================================================
// 7. raster-clip
// ===========================================================================

#[derive(Debug)]
pub struct RasterClipProcess {
    env: ProcessRuntimeEnv,
}

#[async_trait]
impl OgcProcess for RasterClipProcess {
    fn descriptor(&self) -> ProcessDescriptor {
        ProcessDescriptor {
            id: "raster-clip".to_owned(),
            version: "1.0.0".to_owned(),
            title: "Raster Clip".to_owned(),
            description: Some(
                "Clip a raster grid or coverage collection to a bounding box and/or polygon mask."
                    .to_owned(),
            ),
            inputs_schema: json!({
                "raster": { "title": "Input Raster Grid or Coverage Reference", "schema": { "type": "object" } },
                "bbox": { "title": "Optional Clip BBOX [minx,miny,maxx,maxy]", "schema": { "type": "array" } },
                "mask": { "title": "Optional Clip Polygon GeoJSON", "schema": { "type": "object" } }
            }),
            outputs_schema: json!({
                "result": { "title": "Clipped Raster Grid", "schema": { "type": "object" } }
            }),
            supports_async: true,
        }
    }

    async fn execute(&self, ctx: &RequestContext, inputs: Value) -> GsResult<Value> {
        let raster_in = unwrap_input(&inputs, "raster")?;
        let grid = self.env.resolve_raster(ctx, raster_in, "raster", 0).await?;

        let mask_poly: Option<MultiPolygon<f64>> = match inputs.get("mask") {
            Some(m) => Some(resolve_clip_multipolygon(ctx, &self.env, m).await?),
            None => None,
        };

        let clip_bbox = if let Some(b_raw) = inputs.get("bbox") {
            let b_val = b_raw.get("value").unwrap_or(b_raw);
            let arr = b_val.as_array().ok_or_else(|| {
                GsError::invalid_param("bbox", "bbox must be [minx,miny,maxx,maxy]")
            })?;
            let nums: Vec<f64> = arr.iter().filter_map(Value::as_f64).collect();
            if nums.len() != 4 {
                return Err(GsError::invalid_param("bbox", "bbox requires 4 numbers"));
            }
            BBox2D::new(nums[0], nums[1], nums[2], nums[3])
                .ok_or_else(|| GsError::invalid_param("bbox", "invalid bbox bounds"))?
        } else if let Some(ref mp) = mask_poly {
            geometry_bbox(&Geometry::MultiPolygon(mp.clone()))
                .ok_or_else(|| GsError::invalid_param("mask", "empty mask geometry"))?
        } else {
            return Err(GsError::missing_param(
                "bbox",
                "either 'bbox' or 'mask' must be provided to raster-clip",
            ));
        };

        let dx = grid.cell_size_x();
        let dy = grid.cell_size_y();
        let col_start = ((clip_bbox.min_x - grid.bounds.min_x) / dx)
            .floor()
            .max(0.0) as u32;
        let col_end = ((clip_bbox.max_x - grid.bounds.min_x) / dx)
            .ceil()
            .min(f64::from(grid.width)) as u32;
        let row_start = ((grid.bounds.max_y - clip_bbox.max_y) / dy)
            .floor()
            .max(0.0) as u32;
        let row_end = ((grid.bounds.max_y - clip_bbox.min_y) / dy)
            .ceil()
            .min(f64::from(grid.height)) as u32;

        if col_end <= col_start || row_end <= row_start {
            return Err(GsError::invalid_param(
                "bbox",
                "clip extent does not intersect raster bounds",
            ));
        }

        let out_w = col_end - col_start;
        let out_h = row_end - row_start;
        let mut out_vals = Vec::with_capacity((out_w as usize) * (out_h as usize));

        for row in row_start..row_end {
            ctx.check_cancelled()?;
            for col in col_start..col_end {
                let val = grid.get(col, row);
                let kept = match (&mask_poly, val) {
                    (Some(mp), Some(v)) => {
                        let (cx, cy) = grid.pixel_center(col, row);
                        if mp.contains(&Point::new(cx, cy)) {
                            Some(v)
                        } else {
                            None
                        }
                    }
                    (None, v) => v,
                    (Some(_), None) => None,
                };
                out_vals.push(kept);
            }
        }

        let new_bounds = BBox2D::new(
            grid.bounds.min_x + f64::from(col_start) * dx,
            grid.bounds.max_y - f64::from(row_end) * dy,
            grid.bounds.min_x + f64::from(col_end) * dx,
            grid.bounds.max_y - f64::from(row_start) * dy,
        )
        .ok_or_else(|| GsError::internal("computed invalid clipped raster bounds"))?;

        let clipped = ProcessRasterGrid {
            width: out_w,
            height: out_h,
            bounds: new_bounds,
            crs: grid.crs,
            nodata: grid.nodata,
            values: out_vals,
        };
        Ok(clipped.to_json_value())
    }
}

// ===========================================================================
// 8. raster-reclassify
// ===========================================================================

#[derive(Debug)]
pub struct RasterReclassifyProcess {
    env: ProcessRuntimeEnv,
}

#[async_trait]
impl OgcProcess for RasterReclassifyProcess {
    fn descriptor(&self) -> ProcessDescriptor {
        ProcessDescriptor {
            id: "raster-reclassify".to_owned(),
            version: "1.0.0".to_owned(),
            title: "Raster Reclassify".to_owned(),
            description: Some(
                "Reclassify raster cell values using ordered [min, max] -> target value rules."
                    .to_owned(),
            ),
            inputs_schema: json!({
                "raster": { "title": "Input Raster", "schema": { "type": "object" } },
                "rules": {
                    "title": "Classification Rules",
                    "schema": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "min": { "type": "number" },
                                "max": { "type": "number" },
                                "value": { "type": "number" }
                            }
                        }
                    }
                },
                "default_value": { "title": "Default Value (optional)", "schema": { "type": "number" } }
            }),
            outputs_schema: json!({
                "result": { "title": "Reclassified Raster Grid", "schema": { "type": "object" } }
            }),
            supports_async: true,
        }
    }

    async fn execute(&self, ctx: &RequestContext, inputs: Value) -> GsResult<Value> {
        let raster_in = unwrap_input(&inputs, "raster")?;
        let rules_raw = unwrap_input(&inputs, "rules")?;
        let rules_arr = rules_raw
            .get("value")
            .unwrap_or(rules_raw)
            .as_array()
            .ok_or_else(|| GsError::invalid_param("rules", "rules must be an array"))?;

        struct ReclassRule {
            min: f64,
            max: f64,
            out: f64,
        }
        let mut rules = Vec::with_capacity(rules_arr.len());
        for r in rules_arr {
            let min = r
                .get("min")
                .and_then(Value::as_f64)
                .unwrap_or(f64::NEG_INFINITY);
            let max = r
                .get("max")
                .and_then(Value::as_f64)
                .unwrap_or(f64::INFINITY);
            let out = r.get("value").and_then(Value::as_f64).ok_or_else(|| {
                GsError::invalid_param("rules", "each rule requires a numeric 'value'")
            })?;
            rules.push(ReclassRule { min, max, out });
        }

        let default_val = inputs
            .get("default_value")
            .and_then(|v| v.get("value").unwrap_or(v).as_f64());

        let grid = self.env.resolve_raster(ctx, raster_in, "raster", 0).await?;
        let mut out_vals = Vec::with_capacity(grid.values.len());

        for cell in &grid.values {
            let Some(v) = *cell else {
                out_vals.push(None);
                continue;
            };
            let mut matched = None;
            for rule in &rules {
                if v >= rule.min && v <= rule.max {
                    matched = Some(rule.out);
                    break;
                }
            }
            out_vals.push(matched.or(default_val).or(Some(v)));
        }

        let out = ProcessRasterGrid {
            width: grid.width,
            height: grid.height,
            bounds: grid.bounds,
            crs: grid.crs,
            nodata: grid.nodata,
            values: out_vals,
        };
        Ok(out.to_json_value())
    }
}

// ===========================================================================
// 9. zonal-stats
// ===========================================================================

#[derive(Debug)]
pub struct ZonalStatsProcess {
    env: ProcessRuntimeEnv,
}

#[async_trait]
impl OgcProcess for ZonalStatsProcess {
    fn descriptor(&self) -> ProcessDescriptor {
        ProcessDescriptor {
            id: "zonal-stats".to_owned(),
            version: "1.0.0".to_owned(),
            title: "Zonal Statistics".to_owned(),
            description: Some(
                "Compute per-polygon raster statistics (count, min, max, sum, mean, stddev, median)."
                    .to_owned(),
            ),
            inputs_schema: json!({
                "raster": { "title": "Input Raster", "schema": { "type": "object" } },
                "zones": { "title": "Zone Polygons", "schema": { "type": "object" } }
            }),
            outputs_schema: json!({
                "result": { "title": "Zonal Statistics JSON", "schema": { "type": "object" } }
            }),
            supports_async: true,
        }
    }

    async fn execute(&self, ctx: &RequestContext, inputs: Value) -> GsResult<Value> {
        let raster_in = unwrap_input(&inputs, "raster")?;
        let zones_in = unwrap_input(&inputs, "zones")?;
        let grid = self.env.resolve_raster(ctx, raster_in, "raster", 0).await?;
        let (zones, _) = self.env.resolve_features(ctx, zones_in, "zones").await?;

        let mut results = Vec::with_capacity(zones.len());
        for zone in &zones {
            ctx.check_cancelled()?;
            let Some(ref g) = zone.geometry else {
                continue;
            };
            let Some(mp) = geom_to_multipolygon(g) else {
                continue;
            };
            let mut samples = Vec::new();
            let mut nodata_hits = 0u64;
            for row in 0..grid.height {
                for col in 0..grid.width {
                    let (cx, cy) = grid.pixel_center(col, row);
                    if mp.contains(&Point::new(cx, cy)) {
                        match grid.get(col, row) {
                            Some(v) => samples.push(v),
                            None => nodata_hits += 1,
                        }
                    }
                }
            }
            let summary = compute_numeric_summary(&samples, nodata_hits);
            results.push(json!({
                "zoneId": zone.id,
                "stats": summary,
            }));
        }

        Ok(json!({
            "zoneCount": results.len(),
            "zones": results
        }))
    }
}

// ===========================================================================
// 10. contours (Clean-Room Marching Squares isoline extraction)
// ===========================================================================

#[derive(Debug)]
pub struct ContoursProcess {
    env: ProcessRuntimeEnv,
}

#[async_trait]
impl OgcProcess for ContoursProcess {
    fn descriptor(&self) -> ProcessDescriptor {
        ProcessDescriptor {
            id: "contours".to_owned(),
            version: "1.0.0".to_owned(),
            title: "Raster Contours".to_owned(),
            description: Some(
                "Extract iso-contour LineStrings from a 2D elevation raster via Marching Squares."
                    .to_owned(),
            ),
            inputs_schema: json!({
                "raster": { "title": "Elevation Raster", "schema": { "type": "object" } },
                "interval": { "title": "Contour Interval", "schema": { "type": "number", "exclusiveMinimum": 0 } },
                "levels": { "title": "Explicit Contour Levels (optional)", "schema": { "type": "array", "items": { "type": "number" } } }
            }),
            outputs_schema: json!({
                "result": { "title": "Contour LineStrings GeoJSON", "schema": { "type": "object" } }
            }),
            supports_async: true,
        }
    }

    async fn execute(&self, ctx: &RequestContext, inputs: Value) -> GsResult<Value> {
        let raster_in = unwrap_input(&inputs, "raster")?;
        let grid = self.env.resolve_raster(ctx, raster_in, "raster", 0).await?;
        if grid.width < 2 || grid.height < 2 {
            return Err(GsError::invalid_param(
                "raster",
                "contours requires a raster of at least 2x2 pixels",
            ));
        }

        let levels: Vec<f64> = if let Some(lvl_raw) = inputs.get("levels") {
            let arr = lvl_raw
                .get("value")
                .unwrap_or(lvl_raw)
                .as_array()
                .ok_or_else(|| {
                    GsError::invalid_param("levels", "levels must be a numeric array")
                })?;
            arr.iter().filter_map(Value::as_f64).collect()
        } else {
            let interval = input_f64(&inputs, "interval")?;
            if !interval.is_finite() || interval <= 0.0 {
                return Err(GsError::invalid_param(
                    "interval",
                    "contour interval must be positive",
                ));
            }
            let (mut min_v, mut max_v) = (f64::INFINITY, f64::NEG_INFINITY);
            for v in grid.values.iter().flatten() {
                min_v = min_v.min(*v);
                max_v = max_v.max(*v);
            }
            if !min_v.is_finite() || !max_v.is_finite() || max_v <= min_v {
                Vec::new()
            } else {
                let first = (min_v / interval).ceil() * interval;
                let mut lvls = Vec::new();
                let mut cur = first;
                while cur <= max_v && lvls.len() < 1000 {
                    lvls.push(cur);
                    cur += interval;
                }
                lvls
            }
        };

        let mut features = Vec::new();
        let mut fid = 1usize;

        for level in levels {
            ctx.check_cancelled()?;
            let segments = marching_squares_level(&grid, level);
            for (p0, p1) in segments {
                let ls =
                    LineString::new(vec![Coord { x: p0.0, y: p0.1 }, Coord { x: p1.0, y: p1.1 }]);
                features.push(
                    Feature::new(format!("contour_{fid}"), Some(Geometry::LineString(ls)))
                        .with_property("level", level),
                );
                fid += 1;
            }
        }

        Ok(features_to_geojson_collection(
            &features,
            Some(features.len() as u64),
            &[],
        ))
    }
}

/// Standard Marching Squares 16-case isoline extraction on a regular 2D grid.
fn marching_squares_level(grid: &ProcessRasterGrid, level: f64) -> Vec<((f64, f64), (f64, f64))> {
    let mut segs = Vec::new();
    for row in 0..(grid.height - 1) {
        for col in 0..(grid.width - 1) {
            let (Some(tl), Some(tr), Some(br), Some(bl)) = (
                grid.get(col, row),
                grid.get(col + 1, row),
                grid.get(col + 1, row + 1),
                grid.get(col, row + 1),
            ) else {
                continue;
            };

            let p_tl = grid.pixel_center(col, row);
            let p_tr = grid.pixel_center(col + 1, row);
            let p_br = grid.pixel_center(col + 1, row + 1);
            let p_bl = grid.pixel_center(col, row + 1);

            let mut mask = 0u8;
            if tl >= level {
                mask |= 8;
            }
            if tr >= level {
                mask |= 4;
            }
            if br >= level {
                mask |= 2;
            }
            if bl >= level {
                mask |= 1;
            }
            if mask == 0 || mask == 15 {
                continue;
            }

            let interp = |a: (f64, f64), va: f64, b: (f64, f64), vb: f64| -> (f64, f64) {
                let denom = vb - va;
                let t = if denom.abs() <= 1e-12 {
                    0.5
                } else {
                    ((level - va) / denom).clamp(0.0, 1.0)
                };
                (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))
            };

            let top = || interp(p_tl, tl, p_tr, tr);
            let right = || interp(p_tr, tr, p_br, br);
            let bottom = || interp(p_bl, bl, p_br, br);
            let left = || interp(p_tl, tl, p_bl, bl);

            match mask {
                1 | 14 => segs.push((left(), bottom())),
                2 | 13 => segs.push((bottom(), right())),
                3 | 12 => segs.push((left(), right())),
                4 | 11 => segs.push((top(), right())),
                5 => {
                    let avg = 0.25 * (tl + tr + br + bl);
                    if avg >= level {
                        segs.push((left(), top()));
                        segs.push((bottom(), right()));
                    } else {
                        segs.push((left(), bottom()));
                        segs.push((top(), right()));
                    }
                }
                6 | 9 => segs.push((top(), bottom())),
                7 | 8 => segs.push((left(), top())),
                10 => {
                    let avg = 0.25 * (tl + tr + br + bl);
                    if avg >= level {
                        segs.push((left(), bottom()));
                        segs.push((top(), right()));
                    } else {
                        segs.push((left(), top()));
                        segs.push((bottom(), right()));
                    }
                }
                _ => {}
            }
        }
    }
    segs
}

// ===========================================================================
// 11. slope-aspect (Horn 1981 3x3 finite-difference terrain derivatives)
// ===========================================================================

#[derive(Debug)]
pub struct SlopeAspectProcess {
    env: ProcessRuntimeEnv,
}

#[async_trait]
impl OgcProcess for SlopeAspectProcess {
    fn descriptor(&self) -> ProcessDescriptor {
        ProcessDescriptor {
            id: "slope-aspect".to_owned(),
            version: "1.0.0".to_owned(),
            title: "Terrain Slope and Aspect".to_owned(),
            description: Some(
                "Compute terrain slope (degrees or percent) and aspect (azimuth 0..360 deg, -1 flat) from a DEM raster using Horn's 3x3 kernel."
                    .to_owned(),
            ),
            inputs_schema: json!({
                "dem": { "title": "DEM Elevation Raster", "schema": { "type": "object" } },
                "z_factor": { "title": "Vertical Z Scale Factor (default 1.0)", "schema": { "type": "number", "default": 1.0 } },
                "slope_units": { "title": "Slope Units", "schema": { "type": "string", "enum": ["degrees", "percent"], "default": "degrees" } }
            }),
            outputs_schema: json!({
                "slope": { "title": "Slope Raster Grid", "schema": { "type": "object" } },
                "aspect": { "title": "Aspect Raster Grid", "schema": { "type": "object" } }
            }),
            supports_async: true,
        }
    }

    async fn execute(&self, ctx: &RequestContext, inputs: Value) -> GsResult<Value> {
        let dem_in = inputs
            .get("dem")
            .or_else(|| inputs.get("raster"))
            .ok_or_else(|| GsError::missing_param("dem", "dem raster input is required"))?;
        let grid = self.env.resolve_raster(ctx, dem_in, "dem", 0).await?;
        let z_factor = inputs
            .get("z_factor")
            .and_then(|v| v.get("value").unwrap_or(v).as_f64())
            .unwrap_or(1.0);
        let percent = input_str_opt(&inputs, "slope_units")
            .is_some_and(|u| u.eq_ignore_ascii_case("percent"));

        let dx = grid.cell_size_x().max(1e-12);
        let dy = grid.cell_size_y().max(1e-12);
        let total = (grid.width as usize) * (grid.height as usize);
        let mut slope_vals = Vec::with_capacity(total);
        let mut aspect_vals = Vec::with_capacity(total);

        let sample_clamped = |c: i64, r: i64, fallback: f64| -> f64 {
            let cc = c.clamp(0, i64::from(grid.width) - 1) as u32;
            let rr = r.clamp(0, i64::from(grid.height) - 1) as u32;
            grid.get(cc, rr).unwrap_or(fallback)
        };

        for row in 0..grid.height {
            ctx.check_cancelled()?;
            for col in 0..grid.width {
                let Some(e) = grid.get(col, row) else {
                    slope_vals.push(None);
                    aspect_vals.push(None);
                    continue;
                };
                let c = i64::from(col);
                let r = i64::from(row);
                // 3x3 neighborhood:
                // a b c
                // d e f
                // g h i
                let a = sample_clamped(c - 1, r - 1, e);
                let b = sample_clamped(c, r - 1, e);
                let c_v = sample_clamped(c + 1, r - 1, e);
                let d = sample_clamped(c - 1, r, e);
                let f_v = sample_clamped(c + 1, r, e);
                let g = sample_clamped(c - 1, r + 1, e);
                let h = sample_clamped(c, r + 1, e);
                let i_v = sample_clamped(c + 1, r + 1, e);

                // Horn (1981) weighted finite differences
                let dz_dx = ((c_v + 2.0 * f_v + i_v) - (a + 2.0 * d + g)) / (8.0 * dx) * z_factor;
                let dz_dy = ((g + 2.0 * h + i_v) - (a + 2.0 * b + c_v)) / (8.0 * dy) * z_factor;

                let rise_run = (dz_dx * dz_dx + dz_dy * dz_dy).sqrt();
                let slope = if percent {
                    rise_run * 100.0
                } else {
                    rise_run.atan().to_degrees()
                };

                let aspect = if rise_run <= 1e-12 {
                    -1.0
                } else {
                    // Azimuth clockwise from North (0 = North, 90 = East, 180 = South, 270 = West)
                    let mut az = (-dz_dx).atan2(-dz_dy).to_degrees();
                    if az < 0.0 {
                        az += 360.0;
                    }
                    az
                };

                slope_vals.push(Some(slope));
                aspect_vals.push(Some(aspect));
            }
        }

        let slope_grid = ProcessRasterGrid {
            width: grid.width,
            height: grid.height,
            bounds: grid.bounds,
            crs: grid.crs.clone(),
            nodata: grid.nodata,
            values: slope_vals,
        };
        let aspect_grid = ProcessRasterGrid {
            width: grid.width,
            height: grid.height,
            bounds: grid.bounds,
            crs: grid.crs,
            nodata: grid.nodata,
            values: aspect_vals,
        };

        Ok(json!({
            "slopeUnits": if percent { "percent" } else { "degrees" },
            "slope": slope_grid.to_json_value(),
            "aspect": aspect_grid.to_json_value(),
        }))
    }
}

// ===========================================================================
// 12. export-bundle (ZIP archive with GeoJSON + CSV + manifest)
// ===========================================================================

#[derive(Debug)]
pub struct ExportBundleProcess {
    env: ProcessRuntimeEnv,
}

#[async_trait]
impl OgcProcess for ExportBundleProcess {
    fn descriptor(&self) -> ProcessDescriptor {
        ProcessDescriptor {
            id: "export-bundle".to_owned(),
            version: "1.0.0".to_owned(),
            title: "Export Feature Bundle (ZIP)".to_owned(),
            description: Some(
                "Package one or more feature collections into a downloadable ZIP bundle containing GeoJSON, CSV, and a manifest."
                    .to_owned(),
            ),
            inputs_schema: json!({
                "features": { "title": "Input Features or Collection Reference", "schema": { "type": "object" } },
                "name": { "title": "Bundle Base Name", "schema": { "type": "string", "default": "export" } },
                "formats": {
                    "title": "Included Formats",
                    "schema": { "type": "array", "items": { "type": "string", "enum": ["geojson", "csv"] } }
                }
            }),
            outputs_schema: json!({
                "bundle": { "title": "Base64-encoded ZIP Archive & Manifest", "schema": { "type": "object" } }
            }),
            supports_async: true,
        }
    }

    async fn execute(&self, ctx: &RequestContext, inputs: Value) -> GsResult<Value> {
        let feat_input = unwrap_input(&inputs, "features")?;
        let (features, crs) = self
            .env
            .resolve_features(ctx, feat_input, "features")
            .await?;
        let base_name = input_str_opt(&inputs, "name").unwrap_or_else(|| "export".to_owned());
        let safe_name: String = base_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();

        let requested_formats: Vec<String> = inputs
            .get("formats")
            .and_then(|v| v.get("value").unwrap_or(v).as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_ascii_lowercase)
                    .collect()
            })
            .filter(|v: &Vec<String>| !v.is_empty())
            .unwrap_or_else(|| vec!["geojson".to_owned(), "csv".to_owned()]);

        let mut cursor = Cursor::new(Vec::new());
        let mut files_included = Vec::new();
        {
            let mut zip = ZipWriter::new(&mut cursor);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

            if requested_formats.iter().any(|f| f == "geojson") {
                let gj =
                    features_to_geojson_collection(&features, Some(features.len() as u64), &[]);
                let bytes = serde_json::to_vec_pretty(&gj)
                    .map_err(|e| GsError::internal(format!("GeoJSON serialize error: {e}")))?;
                let fname = format!("{safe_name}.geojson");
                zip.start_file(&fname, opts)
                    .map_err(|e| GsError::internal(format!("ZIP start_file error: {e}")))?;
                zip.write_all(&bytes)
                    .map_err(|e| GsError::internal(format!("ZIP write error: {e}")))?;
                files_included.push(fname);
            }

            if requested_formats.iter().any(|f| f == "csv") {
                let csv_bytes = encode_features_csv(&features, None)?;
                let fname = format!("{safe_name}.csv");
                zip.start_file(&fname, opts)
                    .map_err(|e| GsError::internal(format!("ZIP start_file error: {e}")))?;
                zip.write_all(&csv_bytes)
                    .map_err(|e| GsError::internal(format!("ZIP write error: {e}")))?;
                files_included.push(fname);
            }

            let manifest = json!({
                "bundleName": safe_name,
                "featureCount": features.len(),
                "crs": crs.as_auth_code(),
                "files": files_included,
                "createdAt": chrono::Utc::now().to_rfc3339(),
            });
            let m_bytes = serde_json::to_vec_pretty(&manifest)
                .map_err(|e| GsError::internal(e.to_string()))?;
            zip.start_file("manifest.json", opts)
                .map_err(|e| GsError::internal(format!("ZIP manifest start error: {e}")))?;
            zip.write_all(&m_bytes)
                .map_err(|e| GsError::internal(format!("ZIP manifest write error: {e}")))?;
            files_included.push("manifest.json".to_owned());

            zip.finish()
                .map_err(|e| GsError::internal(format!("ZIP finish error: {e}")))?;
        }

        let zip_bytes = cursor.into_inner();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&zip_bytes);

        Ok(json!({
            "mediaType": "application/zip",
            "filename": format!("{safe_name}.zip"),
            "sizeBytes": zip_bytes.len(),
            "featureCount": features.len(),
            "files": files_included,
            "dataBase64": b64,
        }))
    }
}
