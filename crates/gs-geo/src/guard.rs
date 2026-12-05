//! Oversized geometry guardrails and memory-safe chunked subdivision (`GEO-16`).
//!
//! Protects decoding, overlay, clipping, and rendering paths from crafted or
//! pathologically large geometries causing unbounded heap allocation or stack overflow.

use crate::model::{geometry_bbox, geometry_depth, geometry_vertex_count, is_geometry_empty};
use crate::overlay::clip_to_bbox;
use geo_types::Geometry as GeoTypesGeometry;
use gs_kernel::{BBox2D, CancellationToken, GsError, GsResult};
use serde::{Deserialize, Serialize};

/// Configurable resource guardrails for geometry decoding and spatial processing (`GEO-16`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeometryLimits {
    /// Maximum total vertices permitted in a single geometry.
    pub max_vertices: usize,
    /// Maximum total polygon rings (exterior + interior) permitted in a single geometry.
    pub max_rings: usize,
    /// Maximum nesting depth of `GeometryCollection` recursion.
    pub max_collection_depth: usize,
    /// Maximum direct/total parts in multi-geometries and collections.
    pub max_parts: usize,
    /// Maximum input payload size in bytes for WKB/WKT/GeoJSON/GML decoding.
    pub max_encoded_bytes: usize,
    /// Target maximum vertices per subdivided tile chunk when splitting oversized geometries.
    pub max_vertices_per_chunk: usize,
    /// Maximum quadtree split depth during [`subdivide_geometry`].
    pub max_subdivision_depth: usize,
}

impl Default for GeometryLimits {
    fn default() -> Self {
        Self {
            max_vertices: 500_000,
            max_rings: 50_000,
            max_collection_depth: 16,
            max_parts: 100_000,
            max_encoded_bytes: 64 * 1024 * 1024, // 64 MiB
            max_vertices_per_chunk: 4_096,
            max_subdivision_depth: 12,
        }
    }
}

impl GeometryLimits {
    /// Strict guardrail profile suitable for untrusted public WFS-T / OGC API inputs.
    #[must_use]
    pub const fn strict() -> Self {
        Self {
            max_vertices: 100_000,
            max_rings: 10_000,
            max_collection_depth: 8,
            max_parts: 20_000,
            max_encoded_bytes: 16 * 1024 * 1024, // 16 MiB
            max_vertices_per_chunk: 2_048,
            max_subdivision_depth: 10,
        }
    }
}

/// Measured complexity metrics for a geometry (`GEO-16`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeometryStats {
    pub vertex_count: usize,
    pub ring_count: usize,
    pub part_count: usize,
    pub max_depth: usize,
    pub estimated_heap_bytes: usize,
}

/// Measure complexity metrics for a [`geo_types::Geometry<f64>`].
#[must_use]
pub fn measure_geometry_stats(geom: &GeoTypesGeometry<f64>) -> GeometryStats {
    let mut ring_count = 0usize;
    let mut part_count = 0usize;
    count_structure(geom, &mut ring_count, &mut part_count);
    let vertex_count = geometry_vertex_count(geom);
    let max_depth = geometry_depth(geom);
    // 16 bytes per 2D f64 coordinate + ~32 bytes overhead per ring/part Vec header.
    let estimated_heap_bytes = vertex_count
        .saturating_mul(16)
        .saturating_add(ring_count.saturating_mul(32))
        .saturating_add(part_count.saturating_mul(32));
    GeometryStats {
        vertex_count,
        ring_count,
        part_count,
        max_depth,
        estimated_heap_bytes,
    }
}

fn count_structure(geom: &GeoTypesGeometry<f64>, rings: &mut usize, parts: &mut usize) {
    match geom {
        GeoTypesGeometry::Point(_)
        | GeoTypesGeometry::Line(_)
        | GeoTypesGeometry::LineString(_) => {
            *parts += 1;
        }
        GeoTypesGeometry::Polygon(p) => {
            *parts += 1;
            if !p.exterior().0.is_empty() {
                *rings += 1 + p.interiors().len();
            }
        }
        GeoTypesGeometry::Rect(_) | GeoTypesGeometry::Triangle(_) => {
            *parts += 1;
            *rings += 1;
        }
        GeoTypesGeometry::MultiPoint(mp) => {
            *parts += mp.0.len().max(1);
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            *parts += mls.0.len().max(1);
        }
        GeoTypesGeometry::MultiPolygon(mp) => {
            *parts += mp.0.len().max(1);
            for p in &mp.0 {
                if !p.exterior().0.is_empty() {
                    *rings += 1 + p.interiors().len();
                }
            }
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            *parts += 1;
            for item in &gc.0 {
                count_structure(item, rings, parts);
            }
        }
    }
}

/// Validate that an encoded payload length does not exceed `limits.max_encoded_bytes`.
pub fn check_encoded_size(byte_len: usize, limits: &GeometryLimits) -> GsResult<()> {
    if byte_len > limits.max_encoded_bytes {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: limits.max_encoded_bytes as u64,
        });
    }
    Ok(())
}

/// Validate a decoded geometry against [`GeometryLimits`], returning its measured [`GeometryStats`].
pub fn check_geometry_limits(
    geom: &GeoTypesGeometry<f64>,
    limits: &GeometryLimits,
) -> GsResult<GeometryStats> {
    let stats = measure_geometry_stats(geom);
    if stats.max_depth > limits.max_collection_depth {
        return Err(GsError::Validation {
            message: format!(
                "geometry nesting depth {} exceeds limit {}",
                stats.max_depth, limits.max_collection_depth
            ),
            locator: Some("geometry".to_owned()),
        });
    }
    if stats.vertex_count > limits.max_vertices {
        return Err(GsError::Validation {
            message: format!(
                "geometry vertex count {} exceeds limit {}",
                stats.vertex_count, limits.max_vertices
            ),
            locator: Some("geometry".to_owned()),
        });
    }
    if stats.ring_count > limits.max_rings {
        return Err(GsError::Validation {
            message: format!(
                "geometry ring count {} exceeds limit {}",
                stats.ring_count, limits.max_rings
            ),
            locator: Some("geometry".to_owned()),
        });
    }
    if stats.part_count > limits.max_parts {
        return Err(GsError::Validation {
            message: format!(
                "geometry part count {} exceeds limit {}",
                stats.part_count, limits.max_parts
            ),
            locator: Some("geometry".to_owned()),
        });
    }
    Ok(stats)
}

/// Explode multi-geometries and collections into atomic primitive geometries.
#[must_use]
pub fn explode_geometry(geom: &GeoTypesGeometry<f64>) -> Vec<GeoTypesGeometry<f64>> {
    let mut out = Vec::new();
    explode_into(geom, &mut out);
    out
}

fn explode_into(geom: &GeoTypesGeometry<f64>, out: &mut Vec<GeoTypesGeometry<f64>>) {
    match geom {
        GeoTypesGeometry::Point(p) => out.push(GeoTypesGeometry::Point(*p)),
        GeoTypesGeometry::Line(l) => out.push(GeoTypesGeometry::Line(*l)),
        GeoTypesGeometry::LineString(ls) => out.push(GeoTypesGeometry::LineString(ls.clone())),
        GeoTypesGeometry::Polygon(p) => out.push(GeoTypesGeometry::Polygon(p.clone())),
        GeoTypesGeometry::Rect(r) => out.push(GeoTypesGeometry::Polygon(r.to_polygon())),
        GeoTypesGeometry::Triangle(t) => out.push(GeoTypesGeometry::Polygon(t.to_polygon())),
        GeoTypesGeometry::MultiPoint(mp) => {
            for &p in &mp.0 {
                out.push(GeoTypesGeometry::Point(p));
            }
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            for ls in &mls.0 {
                out.push(GeoTypesGeometry::LineString(ls.clone()));
            }
        }
        GeoTypesGeometry::MultiPolygon(mp) => {
            for p in &mp.0 {
                out.push(GeoTypesGeometry::Polygon(p.clone()));
            }
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            for g in &gc.0 {
                explode_into(g, out);
            }
        }
    }
}

/// Recursively subdivide an oversized geometry into bounded-vertex spatial chunks (`GEO-16`).
///
/// Inspired by spatial bisection (`ST_Subdivide`): splits along the longer axis of each
/// part's bounding box and clips using robust `i_overlay` / exact BBOX clipping until every
/// chunk has `<= max_vertices_per_chunk` vertices or reaches `max_depth`.
pub fn subdivide_geometry(
    geom: &GeoTypesGeometry<f64>,
    max_vertices_per_chunk: usize,
    max_depth: usize,
) -> GsResult<Vec<GeoTypesGeometry<f64>>> {
    let threshold = max_vertices_per_chunk.max(8);
    let mut results = Vec::new();
    let mut stack: Vec<(GeoTypesGeometry<f64>, usize)> = explode_geometry(geom)
        .into_iter()
        .rev()
        .map(|g| (g, 0))
        .collect();

    while let Some((current, depth)) = stack.pop() {
        if is_geometry_empty(&current) {
            continue;
        }
        let vcount = geometry_vertex_count(&current);
        if vcount <= threshold || depth >= max_depth {
            results.push(current);
            continue;
        }

        let Some(bbox) = geometry_bbox(&current) else {
            results.push(current);
            continue;
        };

        let w = bbox.width();
        let h = bbox.height();
        if w <= 1e-12 && h <= 1e-12 {
            results.push(current);
            continue;
        }

        let (half_a, half_b) = if w >= h {
            let mid_x = 0.5 * (bbox.min_x + bbox.max_x);
            (
                BBox2D::new(bbox.min_x, bbox.min_y, mid_x, bbox.max_y),
                BBox2D::new(mid_x, bbox.min_y, bbox.max_x, bbox.max_y),
            )
        } else {
            let mid_y = 0.5 * (bbox.min_y + bbox.max_y);
            (
                BBox2D::new(bbox.min_x, bbox.min_y, bbox.max_x, mid_y),
                BBox2D::new(bbox.min_x, mid_y, bbox.max_x, bbox.max_y),
            )
        };

        let mut produced_any = false;
        for half in [half_b, half_a].into_iter().flatten() {
            if let Some(clipped) = clip_to_bbox(&current, half)? {
                for piece in explode_geometry(&clipped) {
                    if !is_geometry_empty(&piece) {
                        produced_any = true;
                        stack.push((piece, depth + 1));
                    }
                }
            }
        }
        if !produced_any {
            results.push(current);
        }
    }

    Ok(results)
}

/// Process a potentially oversized geometry chunk-by-chunk with cancellation checks (`GEO-16`).
///
/// Explodes collections and subdivides parts exceeding `limits.max_vertices_per_chunk`,
/// invoking `processor` on each bounded chunk while checking `cancel_token` between chunks.
pub fn process_in_chunks<T, F>(
    geom: &GeoTypesGeometry<f64>,
    limits: &GeometryLimits,
    cancel_token: Option<&CancellationToken>,
    mut processor: F,
) -> GsResult<Vec<T>>
where
    F: FnMut(&GeoTypesGeometry<f64>) -> GsResult<T>,
{
    let chunks = subdivide_geometry(
        geom,
        limits.max_vertices_per_chunk,
        limits.max_subdivision_depth,
    )?;
    let mut outputs = Vec::with_capacity(chunks.len());
    for chunk in &chunks {
        if let Some(tok) = cancel_token {
            if tok.is_cancelled() {
                return Err(GsError::Cancelled);
            }
        }
        outputs.push(processor(chunk)?);
    }
    Ok(outputs)
}
