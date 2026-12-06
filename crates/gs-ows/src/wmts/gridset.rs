//! Built-in OGC TileMatrixSets / GridSets (`TILE-01`, `WMTS-01`, `WMTS-10`).
//!
//! Includes:
//! - `WebMercatorQuad` (`EPSG:3857`)
//! - `WorldCRS84Quad` (`EPSG:4326` / `OGC:CRS84`)
//! - `CGCS2000_Tianditu` (`EPSG:4490`, Chinese national Tianditu tiling scheme)

use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GridSetId, GsError, GsResult};
use gs_store_api::TileCoord;
use gs_style::OGC_STANDARD_PIXEL_METRES;
use gs_tilecache::{GridSet, TileMatrix};
use std::collections::BTreeMap;

/// Half-circumference of Web Mercator sphere in metres (`pi * 6378137.0`).
pub const WEB_MERCATOR_HALF_EXTENT: f64 = 20_037_508.342_789_244;
/// Approximate metres per degree at the equator on WGS84/CGCS2000.
pub const METRES_PER_DEGREE_EQUATOR: f64 = 111_319.490_793_273_58;

/// Construct the standard OGC `WebMercatorQuad` (`EPSG:3857`, zoom 0..=20) GridSet.
#[must_use]
pub fn web_mercator_quad() -> GridSet {
    let extent = BBox2D::new(
        -WEB_MERCATOR_HALF_EXTENT,
        -WEB_MERCATOR_HALF_EXTENT,
        WEB_MERCATOR_HALF_EXTENT,
        WEB_MERCATOR_HALF_EXTENT,
    )
    .expect("valid web mercator extent");
    let full_span = WEB_MERCATOR_HALF_EXTENT * 2.0;
    let tile_size = 256_u32;
    let mut matrices = Vec::with_capacity(21);
    for z in 0..=20_u8 {
        let count = 1_u32 << z;
        let resolution = full_span / (f64::from(tile_size) * f64::from(count));
        matrices.push(TileMatrix {
            identifier: z.to_string(),
            zoom: z,
            scale_denominator: resolution / OGC_STANDARD_PIXEL_METRES,
            resolution,
            top_left_x: extent.min_x,
            top_left_y: extent.max_y,
            tile_width: tile_size,
            tile_height: tile_size,
            matrix_width: count,
            matrix_height: count,
        });
    }
    GridSet {
        id: GridSetId::new(),
        name: "WebMercatorQuad".to_owned(),
        crs: CrsRef::epsg(3857),
        extent,
        tile_width: tile_size,
        tile_height: tile_size,
        matrices,
    }
}

/// Construct the standard OGC `WorldCRS84Quad` (`EPSG:4326`, zoom 0..=18) GridSet.
#[must_use]
pub fn world_crs84_quad() -> GridSet {
    let extent = BBox2D::world_wgs84();
    let tile_size = 256_u32;
    let mut matrices = Vec::with_capacity(19);
    for z in 0..=18_u8 {
        let rows = 1_u32 << z;
        let cols = rows.saturating_mul(2);
        let deg_per_px = 180.0 / (f64::from(tile_size) * f64::from(rows));
        let scale_denominator =
            (deg_per_px * METRES_PER_DEGREE_EQUATOR) / OGC_STANDARD_PIXEL_METRES;
        matrices.push(TileMatrix {
            identifier: z.to_string(),
            zoom: z,
            scale_denominator,
            resolution: deg_per_px,
            top_left_x: -180.0,
            top_left_y: 90.0,
            tile_width: tile_size,
            tile_height: tile_size,
            matrix_width: cols,
            matrix_height: rows,
        });
    }
    GridSet {
        id: GridSetId::new(),
        name: "WorldCRS84Quad".to_owned(),
        crs: CrsRef::epsg(4326),
        extent,
        tile_width: tile_size,
        tile_height: tile_size,
        matrices,
    }
}

/// Construct the Chinese national Tianditu `CGCS2000_Tianditu` (`EPSG:4490`, zoom 1..=18) GridSet (`WMTS-10`).
#[must_use]
pub fn cgcs2000_tianditu() -> GridSet {
    let extent = BBox2D::world_wgs84();
    let tile_size = 256_u32;
    let mut matrices = Vec::with_capacity(18);
    for z in 1..=18_u8 {
        let cols = 1_u32 << z;
        let rows = 1_u32 << (z - 1);
        let deg_per_px = 360.0 / (f64::from(tile_size) * f64::from(cols));
        let scale_denominator =
            (deg_per_px * METRES_PER_DEGREE_EQUATOR) / OGC_STANDARD_PIXEL_METRES;
        matrices.push(TileMatrix {
            identifier: z.to_string(),
            zoom: z,
            scale_denominator,
            resolution: deg_per_px,
            top_left_x: -180.0,
            top_left_y: 90.0,
            tile_width: tile_size,
            tile_height: tile_size,
            matrix_width: cols,
            matrix_height: rows,
        });
    }
    GridSet {
        id: GridSetId::new(),
        name: "CGCS2000_Tianditu".to_owned(),
        crs: CrsRef::epsg(4490),
        extent,
        tile_width: tile_size,
        tile_height: tile_size,
        matrices,
    }
}

/// Build the default registry of built-in GridSets (including common GeoServer/EPSG aliases).
#[must_use]
pub fn builtin_gridsets() -> BTreeMap<String, GridSet> {
    let mut map = BTreeMap::new();
    let wm = web_mercator_quad();
    let w84 = world_crs84_quad();
    let cgcs = cgcs2000_tianditu();
    map.insert(wm.name.clone(), wm);
    map.insert(w84.name.clone(), w84);
    map.insert(cgcs.name.clone(), cgcs);
    map
}

/// Resolve a GridSet by canonical name or common alias (`EPSG:3857`, `EPSG:900913`, `EPSG:4326`, `EPSG:4490`).
#[must_use]
pub fn resolve_gridset<'a>(
    gridsets: &'a BTreeMap<String, GridSet>,
    name: &str,
) -> Option<&'a GridSet> {
    if let Some(gs) = gridsets.get(name) {
        return Some(gs);
    }
    let normalized = name.trim();
    if normalized.eq_ignore_ascii_case("EPSG:3857")
        || normalized.eq_ignore_ascii_case("EPSG:900913")
        || normalized.eq_ignore_ascii_case("WebMercatorQuad")
    {
        return gridsets.get("WebMercatorQuad");
    }
    if normalized.eq_ignore_ascii_case("EPSG:4326")
        || normalized.eq_ignore_ascii_case("OGC:CRS84")
        || normalized.eq_ignore_ascii_case("CRS:84")
        || normalized.eq_ignore_ascii_case("WorldCRS84Quad")
    {
        return gridsets.get("WorldCRS84Quad");
    }
    if normalized.eq_ignore_ascii_case("EPSG:4490")
        || normalized.eq_ignore_ascii_case("CGCS2000")
        || normalized.eq_ignore_ascii_case("CGCS2000_Tianditu")
    {
        return gridsets.get("CGCS2000_Tianditu");
    }
    gridsets
        .values()
        .find(|g| g.name.eq_ignore_ascii_case(normalized))
}

/// Find a [`TileMatrix`] inside `gridset` by exact identifier, suffix after `:` (e.g. `EPSG:3857:5`), or zoom level.
#[must_use]
pub fn find_tile_matrix<'a>(gridset: &'a GridSet, raw_matrix: &str) -> Option<&'a TileMatrix> {
    let trimmed = raw_matrix.trim();
    if let Some(m) = gridset.matrices.iter().find(|m| m.identifier == trimmed) {
        return Some(m);
    }
    if let Some((_, suffix)) = trimmed.rsplit_once(':') {
        if let Some(m) = gridset.matrices.iter().find(|m| m.identifier == suffix) {
            return Some(m);
        }
        if let Ok(z) = suffix.parse::<u8>() {
            return gridset.matrices.iter().find(|m| m.zoom == z);
        }
    }
    if let Ok(z) = trimmed.parse::<u8>() {
        return gridset.matrices.iter().find(|m| m.zoom == z);
    }
    None
}

/// Compute the geographic/projected bounding box of a tile `(z, x=col, y=row)` (top-left origin).
pub fn tile_bbox(gridset: &GridSet, coord: TileCoord) -> GsResult<BBox2D> {
    let matrix = gridset
        .matrices
        .iter()
        .find(|m| m.zoom == coord.z)
        .ok_or_else(|| {
            GsError::invalid_param(
                "TileMatrix",
                format!(
                    "zoom level {} not defined in gridset '{}'",
                    coord.z, gridset.name
                ),
            )
        })?;
    if coord.x >= matrix.matrix_width || coord.y >= matrix.matrix_height {
        return Err(GsError::invalid_param(
            "TileCol/TileRow",
            format!(
                "tile ({}, {}, {}) out of matrix bounds ({}x{}) for gridset '{}'",
                coord.z, coord.x, coord.y, matrix.matrix_width, matrix.matrix_height, gridset.name
            ),
        ));
    }
    let tile_span_x = f64::from(matrix.tile_width) * matrix.resolution;
    let tile_span_y = f64::from(matrix.tile_height) * matrix.resolution;
    let min_x = matrix.top_left_x + f64::from(coord.x) * tile_span_x;
    let max_x = min_x + tile_span_x;
    let max_y = matrix.top_left_y - f64::from(coord.y) * tile_span_y;
    let min_y = max_y - tile_span_y;
    BBox2D::new(min_x, min_y, max_x, max_y)
        .ok_or_else(|| GsError::internal(format!("computed invalid tile bbox for {:?}", coord)))
}

/// Attempt to align a WMS `TILED=true` request (`bbox`, `width`, `height`) to an exact tile in `gridset`.
#[must_use]
pub fn match_wms_bbox_to_tile(
    gridset: &GridSet,
    bbox: BBox2D,
    width: u32,
    height: u32,
) -> Option<TileCoord> {
    if width != gridset.tile_width || height != gridset.tile_height {
        return None;
    }
    let req_res_x = bbox.width() / f64::from(width);
    let req_res_y = bbox.height() / f64::from(height);
    for matrix in &gridset.matrices {
        let rel_err_x = (req_res_x - matrix.resolution).abs() / matrix.resolution.max(1e-12);
        let rel_err_y = (req_res_y - matrix.resolution).abs() / matrix.resolution.max(1e-12);
        if rel_err_x > 0.02 || rel_err_y > 0.02 {
            continue;
        }
        let tile_span_x = f64::from(matrix.tile_width) * matrix.resolution;
        let tile_span_y = f64::from(matrix.tile_height) * matrix.resolution;
        let col_f = (bbox.min_x - matrix.top_left_x) / tile_span_x;
        let row_f = (matrix.top_left_y - bbox.max_y) / tile_span_y;
        let col_r = col_f.round();
        let row_r = row_f.round();
        if (col_f - col_r).abs() <= 0.05
            && (row_f - row_r).abs() <= 0.05
            && col_r >= 0.0
            && row_r >= 0.0
        {
            let col = col_r as u32;
            let row = row_r as u32;
            if col < matrix.matrix_width && row < matrix.matrix_height {
                return Some(TileCoord::new(matrix.zoom, col, row));
            }
        }
    }
    None
}
