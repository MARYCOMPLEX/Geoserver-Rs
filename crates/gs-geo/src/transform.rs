//! Batch coordinate transformation, axis-order swapping, rounding, and affine helpers (`GEO-13`).
//!
//! Designed to integrate cleanly with `gs-crs` (`proj4rs`) batch coordinate reprojection
//! without introducing a circular dependency between `gs-geo` and `gs-crs`.

use crate::model::{is_empty_point, GsGeometry};
use geo::{AffineOps, AffineTransform, MapCoordsInPlace};
use geo_types::{
    Coord, Geometry as GeoTypesGeometry, GeometryCollection, Line, LineString, MultiLineString,
    MultiPoint, MultiPolygon, Point, Polygon,
};
use gs_kernel::{GsError, GsResult};

/// Apply a fallible coordinate transform function `f` to every vertex in `geom` (`GEO-13`).
///
/// `Rect` and `Triangle` are promoted to `Polygon` before transforming so nonlinear
/// map projections (e.g., Mercator / Albers / Gauss-Kruger) remain geometrically accurate.
pub fn transform_geometry<F>(
    geom: &GeoTypesGeometry<f64>,
    mut f: F,
) -> GsResult<GeoTypesGeometry<f64>>
where
    F: FnMut(Coord<f64>) -> GsResult<Coord<f64>>,
{
    transform_geometry_ref(geom, &mut f)
}

fn transform_geometry_ref<F>(
    geom: &GeoTypesGeometry<f64>,
    f: &mut F,
) -> GsResult<GeoTypesGeometry<f64>>
where
    F: FnMut(Coord<f64>) -> GsResult<Coord<f64>>,
{
    match geom {
        GeoTypesGeometry::Point(p) => {
            if is_empty_point(p) {
                Ok(GeoTypesGeometry::Point(*p))
            } else {
                Ok(GeoTypesGeometry::Point(Point(f(p.0)?)))
            }
        }
        GeoTypesGeometry::Line(l) => Ok(GeoTypesGeometry::Line(Line::new(
            f(l.start)?,
            f(l.end)?,
        ))),
        GeoTypesGeometry::LineString(ls) => {
            let mut coords = Vec::with_capacity(ls.0.len());
            for &c in &ls.0 {
                coords.push(f(c)?);
            }
            Ok(GeoTypesGeometry::LineString(LineString::new(coords)))
        }
        GeoTypesGeometry::Polygon(poly) => Ok(GeoTypesGeometry::Polygon(transform_polygon(poly, f)?)),
        GeoTypesGeometry::MultiPoint(mp) => {
            let mut pts = Vec::with_capacity(mp.0.len());
            for &p in &mp.0 {
                if is_empty_point(&p) {
                    pts.push(p);
                } else {
                    pts.push(Point(f(p.0)?));
                }
            }
            Ok(GeoTypesGeometry::MultiPoint(MultiPoint(pts)))
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            let mut lines = Vec::with_capacity(mls.0.len());
            for ls in &mls.0 {
                let mut coords = Vec::with_capacity(ls.0.len());
                for &c in &ls.0 {
                    coords.push(f(c)?);
                }
                lines.push(LineString::new(coords));
            }
            Ok(GeoTypesGeometry::MultiLineString(MultiLineString(lines)))
        }
        GeoTypesGeometry::MultiPolygon(mp) => {
            let mut polys = Vec::with_capacity(mp.0.len());
            for poly in &mp.0 {
                polys.push(transform_polygon(poly, f)?);
            }
            Ok(GeoTypesGeometry::MultiPolygon(MultiPolygon(polys)))
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            let mut items = Vec::with_capacity(gc.0.len());
            for item in &gc.0 {
                items.push(transform_geometry_ref(item, f)?);
            }
            Ok(GeoTypesGeometry::GeometryCollection(GeometryCollection(
                items,
            )))
        }
        GeoTypesGeometry::Rect(r) => {
            let poly = r.to_polygon();
            Ok(GeoTypesGeometry::Polygon(transform_polygon(&poly, f)?))
        }
        GeoTypesGeometry::Triangle(t) => {
            let poly = t.to_polygon();
            Ok(GeoTypesGeometry::Polygon(transform_polygon(&poly, f)?))
        }
    }
}

fn transform_polygon<F>(poly: &Polygon<f64>, f: &mut F) -> GsResult<Polygon<f64>>
where
    F: FnMut(Coord<f64>) -> GsResult<Coord<f64>>,
{
    let mut ext = Vec::with_capacity(poly.exterior().0.len());
    for &c in &poly.exterior().0 {
        ext.push(f(c)?);
    }
    let mut interiors = Vec::with_capacity(poly.interiors().len());
    for ring in poly.interiors() {
        let mut r = Vec::with_capacity(ring.0.len());
        for &c in &ring.0 {
            r.push(f(c)?);
        }
        interiors.push(LineString::new(r));
    }
    Ok(Polygon::new(LineString::new(ext), interiors))
}

/// Transform a slice of geometries in a single contiguous coordinate buffer (`GEO-13`).
///
/// Packs all vertices from every geometry into one flat `Vec<Coord<f64>>`, invokes
/// `batch_fn(&mut coords)` once (ideal for vectorized `proj4rs` batch reprojection),
/// and scatters the transformed coordinates back into output geometries.
pub fn transform_geometry_batch<F>(
    geoms: &[GeoTypesGeometry<f64>],
    mut batch_fn: F,
) -> GsResult<Vec<GeoTypesGeometry<f64>>>
where
    F: FnMut(&mut [Coord<f64>]) -> GsResult<()>,
{
    let total: usize = geoms.iter().map(crate::model::geometry_vertex_count).sum();
    let mut flat = Vec::with_capacity(total);
    let mut normalized: Vec<GeoTypesGeometry<f64>> = Vec::with_capacity(geoms.len());

    for g in geoms {
        let norm = match g {
            GeoTypesGeometry::Rect(r) => GeoTypesGeometry::Polygon(r.to_polygon()),
            GeoTypesGeometry::Triangle(t) => GeoTypesGeometry::Polygon(t.to_polygon()),
            other => other.clone(),
        };
        crate::model::collect_coords_2d(&norm, &mut flat);
        normalized.push(norm);
    }

    if !flat.is_empty() {
        batch_fn(&mut flat)?;
    }

    let mut cursor = 0usize;
    for g in &mut normalized {
        scatter_coords_2d(g, &flat, &mut cursor)?;
    }
    Ok(normalized)
}

fn scatter_coords_2d(
    geom: &mut GeoTypesGeometry<f64>,
    flat: &[Coord<f64>],
    cursor: &mut usize,
) -> GsResult<()> {
    let mut next = || -> GsResult<Coord<f64>> {
        let c = *flat.get(*cursor).ok_or_else(|| {
            GsError::internal("coordinate buffer exhausted during batch transform scatter")
        })?;
        *cursor += 1;
        Ok(c)
    };

    match geom {
        GeoTypesGeometry::Point(p) => {
            if !is_empty_point(p) {
                p.0 = next()?;
            }
        }
        GeoTypesGeometry::Line(l) => {
            l.start = next()?;
            l.end = next()?;
        }
        GeoTypesGeometry::LineString(ls) => {
            for c in &mut ls.0 {
                *c = next()?;
            }
        }
        GeoTypesGeometry::Polygon(poly) => {
            let mut ext = Vec::with_capacity(poly.exterior().0.len());
            for _ in 0..poly.exterior().0.len() {
                ext.push(next()?);
            }
            let mut interiors = Vec::with_capacity(poly.interiors().len());
            for ring in poly.interiors() {
                let mut r = Vec::with_capacity(ring.0.len());
                for _ in 0..ring.0.len() {
                    r.push(next()?);
                }
                interiors.push(LineString::new(r));
            }
            *poly = Polygon::new(LineString::new(ext), interiors);
        }
        GeoTypesGeometry::MultiPoint(mp) => {
            for p in &mut mp.0 {
                if !is_empty_point(p) {
                    p.0 = next()?;
                }
            }
        }
        GeoTypesGeometry::MultiLineString(mls) => {
            for ls in &mut mls.0 {
                for c in &mut ls.0 {
                    *c = next()?;
                }
            }
        }
        GeoTypesGeometry::MultiPolygon(mp) => {
            for poly in &mut mp.0 {
                let mut g = GeoTypesGeometry::Polygon(std::mem::replace(
                    poly,
                    Polygon::new(LineString::new(Vec::new()), Vec::new()),
                ));
                scatter_coords_2d(&mut g, flat, cursor)?;
                if let GeoTypesGeometry::Polygon(updated) = g {
                    *poly = updated;
                }
            }
        }
        GeoTypesGeometry::GeometryCollection(gc) => {
            for item in &mut gc.0 {
                scatter_coords_2d(item, flat, cursor)?;
            }
        }
        GeoTypesGeometry::Rect(_) | GeoTypesGeometry::Triangle(_) => {
            unreachable!("Rect/Triangle promoted to Polygon before scatter")
        }
    }
    Ok(())
}

/// Transform a [`GsGeometry`] in batch while preserving Z/M ordinates and updating SRID (`GEO-13`).
pub fn transform_gs_geometry<F>(
    gs: &GsGeometry,
    target_srid: Option<i32>,
    f: F,
) -> GsResult<GsGeometry>
where
    F: FnMut(Coord<f64>) -> GsResult<Coord<f64>>,
{
    let geom = transform_geometry(&gs.geom, f)?;
    GsGeometry::with_zm(
        geom,
        target_srid.or(gs.srid),
        gs.dimension,
        gs.z_values.clone(),
        gs.m_values.clone(),
    )
}

/// Batch-transform a slice of [`GsGeometry`] values while preserving Z/M ordinates (`GEO-13`).
pub fn transform_gs_geometry_batch<F>(
    geoms: &[GsGeometry],
    target_srid: Option<i32>,
    batch_fn: F,
) -> GsResult<Vec<GsGeometry>>
where
    F: FnMut(&mut [Coord<f64>]) -> GsResult<()>,
{
    let raw: Vec<GeoTypesGeometry<f64>> = geoms.iter().map(|g| g.geom.clone()).collect();
    let transformed = transform_geometry_batch(&raw, batch_fn)?;
    geoms
        .iter()
        .zip(transformed)
        .map(|(orig, geom)| {
            GsGeometry::with_zm(
                geom,
                target_srid.or(orig.srid),
                orig.dimension,
                orig.z_values.clone(),
                orig.m_values.clone(),
            )
        })
        .collect()
}

/// Swap X and Y coordinates in-place (for EPSG East-North <-> North-East axis order flips).
pub fn swap_xy_in_place(geom: &mut GeoTypesGeometry<f64>) {
    geom.map_coords_in_place(|c| Coord { x: c.y, y: c.x });
}

/// Return a copy of `geom` with X and Y coordinates swapped.
#[must_use]
pub fn swap_xy(geom: &GeoTypesGeometry<f64>) -> GeoTypesGeometry<f64> {
    let mut cloned = geom.clone();
    swap_xy_in_place(&mut cloned);
    cloned
}

/// Round all coordinates of `geom` to `decimals` decimal places (`CRS-17` / `GEO-13`).
#[must_use]
pub fn round_coordinates(geom: &GeoTypesGeometry<f64>, decimals: u8) -> GeoTypesGeometry<f64> {
    let factor = 10f64.powi(i32::from(decimals.min(15)));
    let mut out = geom.clone();
    out.map_coords_in_place(|c| Coord {
        x: if c.x.is_finite() {
            (c.x * factor).round() / factor
        } else {
            c.x
        },
        y: if c.y.is_finite() {
            (c.y * factor).round() / factor
        } else {
            c.y
        },
    });
    out
}

/// Apply an affine translation `(dx, dy)` to `geom`.
#[must_use]
pub fn translate_geometry(geom: &GeoTypesGeometry<f64>, dx: f64, dy: f64) -> GeoTypesGeometry<f64> {
    geom.affine_transform(&AffineTransform::translate(dx, dy))
}

/// Apply an affine scale `(sx, sy)` around the origin to `geom`.
#[must_use]
pub fn scale_geometry(geom: &GeoTypesGeometry<f64>, sx: f64, sy: f64) -> GeoTypesGeometry<f64> {
    geom.affine_transform(&AffineTransform::scale(sx, sy, (0.0, 0.0)))
}

/// Rotate `geom` counter-clockwise by `angle_deg` degrees around `origin`.
#[must_use]
pub fn rotate_geometry_degrees(
    geom: &GeoTypesGeometry<f64>,
    angle_deg: f64,
    origin: Coord<f64>,
) -> GeoTypesGeometry<f64> {
    geom.affine_transform(&AffineTransform::rotate(angle_deg, origin))
}
