//! Built-in and custom 2D tile pyramid GridSets (`TILE-01`, `TILE-02`, `WMTS-10`).
//!
//! Clean-room implementation referencing:
//! - OGC 17-083r4 (OGC Two Dimensional Tile Matrix Set and Tile Set Metadata 2.0)
//! - OGC 07-057r7 (WMTS 1.0.0)
//! - GB/T 22021 / Tianditu CGCS2000 20-level geographic tile pyramid specification

use dashmap::DashMap;
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GridSetId, GsError, GsResult};
use gs_store_api::TileCoord;
use gs_style::OGC_STANDARD_PIXEL_METRES;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;
use std::ops::RangeInclusive;
use std::sync::Arc;
use uuid::Uuid;

/// WGS84 / CGCS2000 equatorial semi-major axis in metres.
pub const EARTH_SEMI_MAJOR_AXIS_M: f64 = 6_378_137.0;

/// Web Mercator half-circumference (`PI * a`), matching OGC 17-083r4 Annex D.1.
pub const WEB_MERCATOR_HALF_EXTENT_M: f64 = PI * EARTH_SEMI_MAJOR_AXIS_M; // 20_037_508.342_789_244

/// Equatorial metres per degree (`2 * PI * a / 360`).
pub const METRES_PER_DEGREE_EQUATOR: f64 = (2.0 * PI * EARTH_SEMI_MAJOR_AXIS_M) / 360.0;

/// Well-known GridSet name for EPSG:3857 Web Mercator pyramid.
pub const GRIDSET_WEB_MERCATOR_QUAD: &str = "WebMercatorQuad";

/// Well-known GridSet name for EPSG:4326 / OGC CRS84 geographic pyramid.
pub const GRIDSET_WORLD_CRS84_QUAD: &str = "WorldCRS84Quad";

/// Well-known GridSet name for Tianditu CGCS2000 (`EPSG:4490`) 20-level standard matrix.
pub const GRIDSET_CGCS2000: &str = "CGCS2000";

/// Single zoom level matrix inside a [`GridSet`] (`TILE-01`, `TILE-02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileMatrix {
    pub identifier: String,
    pub zoom: u8,
    pub scale_denominator: f64,
    pub resolution: f64,
    pub top_left_x: f64,
    pub top_left_y: f64,
    pub tile_width: u32,
    pub tile_height: u32,
    pub matrix_width: u32,
    pub matrix_height: u32,
}

impl TileMatrix {
    /// Width of a single tile in CRS map units.
    #[must_use]
    pub fn tile_span_x(&self) -> f64 {
        f64::from(self.tile_width) * self.resolution
    }

    /// Height of a single tile in CRS map units.
    #[must_use]
    pub fn tile_span_y(&self) -> f64 {
        f64::from(self.tile_height) * self.resolution
    }

    /// Bounding box of tile `(x, y)` in top-left (XYZ/WMTS) row ordering.
    pub fn tile_bbox(&self, x: u32, y: u32) -> GsResult<BBox2D> {
        if x >= self.matrix_width || y >= self.matrix_height {
            return Err(GsError::invalid_param(
                "TileCoord",
                format!(
                    "tile ({z}, {x}, {y}) is outside matrix bounds ({w}x{h})",
                    z = self.zoom,
                    w = self.matrix_width,
                    h = self.matrix_height
                ),
            ));
        }
        let span_x = self.tile_span_x();
        let span_y = self.tile_span_y();
        let min_x = self.top_left_x + f64::from(x) * span_x;
        let max_x = min_x + span_x;
        let max_y = self.top_left_y - f64::from(y) * span_y;
        let min_y = max_y - span_y;
        BBox2D::new(min_x, min_y, max_x, max_y).ok_or_else(|| {
            GsError::invalid_param("TileMatrix", "computed non-finite tile bounding box")
        })
    }

    /// Total number of tiles in this zoom matrix.
    #[must_use]
    pub fn total_tiles(&self) -> u64 {
        u64::from(self.matrix_width) * u64::from(self.matrix_height)
    }
}

/// Inclusive range of tile coordinates at a single zoom level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TileRange {
    pub z: u8,
    pub min_x: u32,
    pub max_x: u32,
    pub min_y: u32,
    pub max_y: u32,
}

impl TileRange {
    /// Width of the range in tiles.
    #[must_use]
    pub const fn width(&self) -> u64 {
        (self.max_x as u64) - (self.min_x as u64) + 1
    }

    /// Height of the range in tiles.
    #[must_use]
    pub const fn height(&self) -> u64 {
        (self.max_y as u64) - (self.min_y as u64) + 1
    }

    /// Total number of tiles covered by this range.
    #[must_use]
    pub const fn tile_count(&self) -> u64 {
        self.width().saturating_mul(self.height())
    }

    /// Inclusive column range `min_x..=max_x`.
    #[must_use]
    pub const fn x_range(&self) -> RangeInclusive<u32> {
        self.min_x..=self.max_x
    }

    /// Inclusive row range `min_y..=max_y`.
    #[must_use]
    pub const fn y_range(&self) -> RangeInclusive<u32> {
        self.min_y..=self.max_y
    }

    /// Returns true if `coord` lies within this range.
    #[must_use]
    pub const fn contains(&self, coord: TileCoord) -> bool {
        coord.z == self.z
            && coord.x >= self.min_x
            && coord.x <= self.max_x
            && coord.y >= self.min_y
            && coord.y <= self.max_y
    }

    /// Enumerate aligned metatile origins covering this range.
    #[must_use]
    pub fn metatile_origins(&self, meta_w: u32, meta_h: u32) -> Vec<TileCoord> {
        let mw = meta_w.max(1);
        let mh = meta_h.max(1);
        let start_mx = self.min_x / mw;
        let end_mx = self.max_x / mw;
        let start_my = self.min_y / mh;
        let end_my = self.max_y / mh;
        let mut origins = Vec::new();
        for my in start_my..=end_my {
            for mx in start_mx..=end_mx {
                origins.push(TileCoord::new(self.z, mx * mw, my * mh));
            }
        }
        origins
    }

    /// Total count of aligned metatiles covering this range.
    #[must_use]
    pub fn metatile_count(&self, meta_w: u32, meta_h: u32) -> u64 {
        let mw = u64::from(meta_w.max(1));
        let mh = u64::from(meta_h.max(1));
        let count_x = u64::from(self.max_x) / mw - u64::from(self.min_x) / mw + 1;
        let count_y = u64::from(self.max_y) / mh - u64::from(self.min_y) / mh + 1;
        count_x.saturating_mul(count_y)
    }
}

/// One individual tile slice location inside a rendered metatile image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MetaTileSubTile {
    pub coord: TileCoord,
    /// Horizontal offset in pixels inside the metatile image (already includes gutter offset).
    pub pixel_x: u32,
    /// Vertical offset in pixels inside the metatile image (already includes gutter offset).
    pub pixel_y: u32,
    pub width: u32,
    pub height: u32,
}

/// Fully resolved metatile render geometry including edge clamping and gutter expansion.
#[derive(Debug, Clone, PartialEq)]
pub struct MetaTileSpec {
    pub origin: TileCoord,
    /// Actual number of tiles horizontally (clamped at matrix right edge).
    pub tiles_x: u32,
    /// Actual number of tiles vertically (clamped at matrix bottom edge).
    pub tiles_y: u32,
    /// Gutter padding in pixels on all four sides.
    pub gutter_px: u32,
    /// Total render canvas width in pixels (`tiles_x * tile_width + 2 * gutter_px`).
    pub render_width: u32,
    /// Total render canvas height in pixels (`tiles_y * tile_height + 2 * gutter_px`).
    pub render_height: u32,
    /// Map bounding box of the un-guttered metatile.
    pub core_bbox: BBox2D,
    /// Map bounding box expanded by `gutter_px` pixels on all four sides for rendering.
    pub render_bbox: BBox2D,
    /// All individual tiles contained inside this metatile with their crop offsets.
    pub sub_tiles: Vec<MetaTileSubTile>,
}

/// Named tile pyramid grid set (`WebMercatorQuad`, `WorldCRS84Quad`, `CGCS2000`, custom).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridSet {
    pub id: GridSetId,
    pub name: String,
    pub crs: CrsRef,
    pub extent: BBox2D,
    pub tile_width: u32,
    pub tile_height: u32,
    pub matrices: Vec<TileMatrix>,
}

impl GridSet {
    /// Built-in OGC `WebMercatorQuad` (`EPSG:3857`) with levels `0..=22` (256x256 px).
    #[must_use]
    pub fn web_mercator_quad() -> Self {
        Self::web_mercator_quad_with_max_zoom(22)
    }

    /// Built-in OGC `WebMercatorQuad` (`EPSG:3857`) with configurable `0..=max_zoom`.
    #[must_use]
    pub fn web_mercator_quad_with_max_zoom(max_zoom: u8) -> Self {
        let clamped_max = max_zoom.min(24);
        let half = WEB_MERCATOR_HALF_EXTENT_M;
        let extent = BBox2D {
            min_x: -half,
            min_y: -half,
            max_x: half,
            max_y: half,
        };
        let tile_size = 256u32;
        let res0 = (2.0 * half) / f64::from(tile_size);
        let mut matrices = Vec::with_capacity(usize::from(clamped_max) + 1);
        for z in 0..=clamped_max {
            let dim = 1u32 << z;
            let resolution = res0 / f64::from(dim);
            let scale_denominator = resolution / OGC_STANDARD_PIXEL_METRES;
            matrices.push(TileMatrix {
                identifier: z.to_string(),
                zoom: z,
                scale_denominator,
                resolution,
                top_left_x: -half,
                top_left_y: half,
                tile_width: tile_size,
                tile_height: tile_size,
                matrix_width: dim,
                matrix_height: dim,
            });
        }
        Self {
            id: deterministic_gridset_id(GRIDSET_WEB_MERCATOR_QUAD),
            name: GRIDSET_WEB_MERCATOR_QUAD.to_owned(),
            crs: CrsRef::epsg(3857),
            extent,
            tile_width: tile_size,
            tile_height: tile_size,
            matrices,
        }
    }

    /// Built-in OGC `WorldCRS84Quad` (`EPSG:4326`, lon/lat) with levels `0..=21` (256x256 px).
    ///
    /// Level 0 has `matrixWidth = 2`, `matrixHeight = 1`, `resolution = 180 / 256 = 0.703125 deg/px`,
    /// per OGC 17-083r4 Annex D.2.
    #[must_use]
    pub fn world_crs84_quad() -> Self {
        Self::world_crs84_quad_with_max_zoom(21)
    }

    /// Built-in OGC `WorldCRS84Quad` (`EPSG:4326`) with configurable `0..=max_zoom`.
    #[must_use]
    pub fn world_crs84_quad_with_max_zoom(max_zoom: u8) -> Self {
        let clamped_max = max_zoom.min(23);
        let extent = BBox2D::world_wgs84();
        let tile_size = 256u32;
        let res0 = 180.0 / f64::from(tile_size); // 0.703125 deg/px
        let mut matrices = Vec::with_capacity(usize::from(clamped_max) + 1);
        for z in 0..=clamped_max {
            let matrix_height = 1u32 << z;
            let matrix_width = matrix_height << 1;
            let resolution = res0 / f64::from(matrix_height);
            let scale_denominator =
                (resolution * METRES_PER_DEGREE_EQUATOR) / OGC_STANDARD_PIXEL_METRES;
            matrices.push(TileMatrix {
                identifier: z.to_string(),
                zoom: z,
                scale_denominator,
                resolution,
                top_left_x: -180.0,
                top_left_y: 90.0,
                tile_width: tile_size,
                tile_height: tile_size,
                matrix_width,
                matrix_height,
            });
        }
        Self {
            id: deterministic_gridset_id(GRIDSET_WORLD_CRS84_QUAD),
            name: GRIDSET_WORLD_CRS84_QUAD.to_owned(),
            crs: CrsRef::epsg(4326),
            extent,
            tile_width: tile_size,
            tile_height: tile_size,
            matrices,
        }
    }

    /// Built-in Tianditu `CGCS2000` (`EPSG:4490`) 20-level standard matrix (`z = 1..=20`, 256x256 px).
    ///
    /// Per the National Platform for Common Geospatial Information Services (Tianditu) CGCS2000
    /// geographic WMTS matrix specification:
    /// - CRS: `EPSG:4490`, extent `[-180, -90, 180, 90]`, top-left origin `(-180, 90)`.
    /// - 20 zoom levels numbered `"1"` through `"20"`.
    /// - Level 1: `2 x 1` tiles, `resolution = 0.703125 deg/px` (`1.40625 / 2^1`).
    /// - Level `z` (`1..=20`): `matrix_width = 2^z`, `matrix_height = 2^(z-1)`,
    ///   `resolution = 1.40625 / 2^z`.
    #[must_use]
    pub fn cgcs2000_tianditu() -> Self {
        let extent = BBox2D::world_wgs84();
        let tile_size = 256u32;
        let mut matrices = Vec::with_capacity(20);
        for z in 1u8..=20 {
            let matrix_width = 1u32 << z;
            let matrix_height = 1u32 << (z - 1);
            let resolution = 1.40625_f64 / f64::from(matrix_width);
            let scale_denominator =
                (resolution * METRES_PER_DEGREE_EQUATOR) / OGC_STANDARD_PIXEL_METRES;
            matrices.push(TileMatrix {
                identifier: z.to_string(),
                zoom: z,
                scale_denominator,
                resolution,
                top_left_x: -180.0,
                top_left_y: 90.0,
                tile_width: tile_size,
                tile_height: tile_size,
                matrix_width,
                matrix_height,
            });
        }
        Self {
            id: deterministic_gridset_id(GRIDSET_CGCS2000),
            name: GRIDSET_CGCS2000.to_owned(),
            crs: CrsRef::epsg(4490),
            extent,
            tile_width: tile_size,
            tile_height: tile_size,
            matrices,
        }
    }

    /// Start building a custom [`GridSet`].
    #[must_use]
    pub fn builder(name: impl Into<String>, crs: CrsRef, extent: BBox2D) -> GridSetBuilder {
        GridSetBuilder::new(name, crs, extent)
    }

    /// Lookup a [`TileMatrix`] by numeric zoom level.
    #[must_use]
    pub fn matrix_by_zoom(&self, zoom: u8) -> Option<&TileMatrix> {
        self.matrices.iter().find(|m| m.zoom == zoom)
    }

    /// Lookup a [`TileMatrix`] by string identifier (e.g. `"0"`, `"EPSG:3857:5"`, or `"1"`).
    #[must_use]
    pub fn matrix_by_id(&self, identifier: &str) -> Option<&TileMatrix> {
        self.matrices.iter().find(|m| m.identifier == identifier)
    }

    /// Minimum numeric zoom level present in this gridset.
    #[must_use]
    pub fn min_zoom(&self) -> Option<u8> {
        self.matrices.iter().map(|m| m.zoom).min()
    }

    /// Maximum numeric zoom level present in this gridset.
    #[must_use]
    pub fn max_zoom(&self) -> Option<u8> {
        self.matrices.iter().map(|m| m.zoom).max()
    }

    /// Compute the exact CRS bounding box for tile `(z, x, y)` in top-left (XYZ/WMTS) ordering.
    pub fn tile_bbox(&self, coord: TileCoord) -> GsResult<BBox2D> {
        let matrix = self.matrix_by_zoom(coord.z).ok_or_else(|| {
            GsError::invalid_param(
                "TileMatrix",
                format!(
                    "zoom level {} does not exist in gridset '{}'",
                    coord.z, self.name
                ),
            )
        })?;
        matrix.tile_bbox(coord.x, coord.y)
    }

    /// Convert a map point `(x, y)` in gridset CRS units into the containing [`TileCoord`] at zoom `z`.
    pub fn coord_for_point(&self, z: u8, x: f64, y: f64) -> GsResult<Option<TileCoord>> {
        if !x.is_finite() || !y.is_finite() {
            return Err(GsError::invalid_param(
                "coord",
                "point coordinates must be finite",
            ));
        }
        let matrix = self.matrix_by_zoom(z).ok_or_else(|| {
            GsError::invalid_param(
                "TileMatrix",
                format!("zoom level {z} does not exist in gridset '{}'", self.name),
            )
        })?;
        let span_x = matrix.tile_span_x();
        let span_y = matrix.tile_span_y();
        let col_f = (x - matrix.top_left_x) / span_x;
        let row_f = (matrix.top_left_y - y) / span_y;
        let eps = 1e-9;

        if col_f < -eps
            || row_f < -eps
            || col_f > f64::from(matrix.matrix_width) + eps
            || row_f > f64::from(matrix.matrix_height) + eps
        {
            return Ok(None);
        }

        let col = if (col_f - f64::from(matrix.matrix_width)).abs() <= eps {
            matrix.matrix_width.saturating_sub(1)
        } else {
            col_f.max(0.0).floor() as u32
        };
        let row = if (row_f - f64::from(matrix.matrix_height)).abs() <= eps {
            matrix.matrix_height.saturating_sub(1)
        } else {
            row_f.max(0.0).floor() as u32
        };

        if col < matrix.matrix_width && row < matrix.matrix_height {
            Ok(Some(TileCoord::new(z, col, row)))
        } else {
            Ok(None)
        }
    }

    /// Convert a CRS bounding box into the inclusive [`TileRange`] intersecting it at zoom `z`.
    ///
    /// Returns `Ok(None)` when `bbox` is completely outside the grid matrix extent.
    /// Boundary-exact tile edges do not spill into neighboring tiles (relative tolerance `1e-9`).
    pub fn bbox_to_tile_range(&self, z: u8, bbox: BBox2D) -> GsResult<Option<TileRange>> {
        let matrix = self.matrix_by_zoom(z).ok_or_else(|| {
            GsError::invalid_param(
                "TileMatrix",
                format!("zoom level {z} does not exist in gridset '{}'", self.name),
            )
        })?;
        let span_x = matrix.tile_span_x();
        let span_y = matrix.tile_span_y();
        let grid_min_x = matrix.top_left_x;
        let grid_max_x = matrix.top_left_x + f64::from(matrix.matrix_width) * span_x;
        let grid_max_y = matrix.top_left_y;
        let grid_min_y = matrix.top_left_y - f64::from(matrix.matrix_height) * span_y;

        let grid_bbox = BBox2D {
            min_x: grid_min_x,
            min_y: grid_min_y,
            max_x: grid_max_x,
            max_y: grid_max_y,
        };
        let Some(clipped) = bbox.intersection(&grid_bbox) else {
            return Ok(None);
        };

        let eps = 1e-9;
        let raw_min_x = (clipped.min_x - grid_min_x) / span_x;
        let raw_max_x = (clipped.max_x - grid_min_x) / span_x;
        // Top-left origin: smaller Y corresponds to larger row index.
        let raw_min_y = (grid_max_y - clipped.max_y) / span_y;
        let raw_max_y = (grid_max_y - clipped.min_y) / span_y;

        let min_x = (raw_min_x + eps).floor().max(0.0) as u32;
        let max_x = if (clipped.max_x - clipped.min_x).abs() <= span_x * eps {
            min_x
        } else {
            (raw_max_x - eps).floor().max(0.0) as u32
        };
        let min_y = (raw_min_y + eps).floor().max(0.0) as u32;
        let max_y = if (clipped.max_y - clipped.min_y).abs() <= span_y * eps {
            min_y
        } else {
            (raw_max_y - eps).floor().max(0.0) as u32
        };

        let max_col = matrix.matrix_width.saturating_sub(1);
        let max_row = matrix.matrix_height.saturating_sub(1);

        let min_x = min_x.min(max_col);
        let max_x = max_x.clamp(min_x, max_col);
        let min_y = min_y.min(max_row);
        let max_y = max_y.clamp(min_y, max_row);

        Ok(Some(TileRange {
            z,
            min_x,
            max_x,
            min_y,
            max_y,
        }))
    }

    /// Flip tile Y between XYZ/WMTS (top-left origin) and OSGeo TMS (bottom-left origin),
    /// using the matrix's exact `matrix_height` (supporting rectangular grids such as CRS84/CGCS2000).
    pub fn flip_y(&self, coord: TileCoord) -> GsResult<TileCoord> {
        let matrix = self.matrix_by_zoom(coord.z).ok_or_else(|| {
            GsError::invalid_param(
                "TileMatrix",
                format!(
                    "zoom level {} does not exist in gridset '{}'",
                    coord.z, self.name
                ),
            )
        })?;
        if coord.x >= matrix.matrix_width || coord.y >= matrix.matrix_height {
            return Err(GsError::invalid_param(
                "TileCoord",
                format!(
                    "tile ({}, {}, {}) out of bounds for gridset '{}'",
                    coord.z, coord.x, coord.y, self.name
                ),
            ));
        }
        Ok(TileCoord::new(
            coord.z,
            coord.x,
            matrix.matrix_height - 1 - coord.y,
        ))
    }

    /// Compute the aligned metatile top-left origin coordinate for `coord`.
    #[must_use]
    pub fn metatile_origin(coord: TileCoord, meta_w: u32, meta_h: u32) -> TileCoord {
        let mw = meta_w.max(1);
        let mh = meta_h.max(1);
        TileCoord::new(coord.z, (coord.x / mw) * mw, (coord.y / mh) * mh)
    }

    /// Compute full metatile render geometry (edge-clamped dimensions, gutter-expanded bbox, sub-tile crops).
    pub fn metatile_spec(
        &self,
        coord: TileCoord,
        meta_w: u32,
        meta_h: u32,
        gutter_px: u32,
    ) -> GsResult<MetaTileSpec> {
        let matrix = self.matrix_by_zoom(coord.z).ok_or_else(|| {
            GsError::invalid_param(
                "TileMatrix",
                format!(
                    "zoom level {} does not exist in gridset '{}'",
                    coord.z, self.name
                ),
            )
        })?;
        if coord.x >= matrix.matrix_width || coord.y >= matrix.matrix_height {
            return Err(GsError::invalid_param(
                "TileCoord",
                format!(
                    "tile ({}, {}, {}) out of bounds for gridset '{}'",
                    coord.z, coord.x, coord.y, self.name
                ),
            ));
        }

        let mw = meta_w.max(1);
        let mh = meta_h.max(1);
        let origin = Self::metatile_origin(coord, mw, mh);
        let tiles_x = mw.min(matrix.matrix_width - origin.x);
        let tiles_y = mh.min(matrix.matrix_height - origin.y);

        let top_left_bbox = matrix.tile_bbox(origin.x, origin.y)?;
        let bottom_right_bbox =
            matrix.tile_bbox(origin.x + tiles_x - 1, origin.y + tiles_y - 1)?;
        let core_bbox = BBox2D {
            min_x: top_left_bbox.min_x,
            min_y: bottom_right_bbox.min_y,
            max_x: bottom_right_bbox.max_x,
            max_y: top_left_bbox.max_y,
        };

        let gutter_units = f64::from(gutter_px) * matrix.resolution;
        let render_bbox = core_bbox.expand_by(gutter_units);

        let render_width = tiles_x
            .checked_mul(matrix.tile_width)
            .and_then(|v| v.checked_add(gutter_px.saturating_mul(2)))
            .ok_or_else(|| GsError::invalid_param("metatile", "metatile width overflow"))?;
        let render_height = tiles_y
            .checked_mul(matrix.tile_height)
            .and_then(|v| v.checked_add(gutter_px.saturating_mul(2)))
            .ok_or_else(|| GsError::invalid_param("metatile", "metatile height overflow"))?;

        let mut sub_tiles = Vec::with_capacity((tiles_x * tiles_y) as usize);
        for dy in 0..tiles_y {
            for dx in 0..tiles_x {
                sub_tiles.push(MetaTileSubTile {
                    coord: TileCoord::new(coord.z, origin.x + dx, origin.y + dy),
                    pixel_x: gutter_px + dx * matrix.tile_width,
                    pixel_y: gutter_px + dy * matrix.tile_height,
                    width: matrix.tile_width,
                    height: matrix.tile_height,
                });
            }
        }

        Ok(MetaTileSpec {
            origin,
            tiles_x,
            tiles_y,
            gutter_px,
            render_width,
            render_height,
            core_bbox,
            render_bbox,
            sub_tiles,
        })
    }

    /// Convert this [`GridSet`] to an OGC 17-083r4 Two Dimensional TileMatrixSet model (`TILE-02`).
    #[must_use]
    pub fn to_ogc_tile_matrix_set(&self) -> OgcTileMatrixSet {
        let crs_uri = crs_to_ogc_uri(&self.crs);
        let (uri, well_known_scale_set) = match self.name.as_str() {
            GRIDSET_WEB_MERCATOR_QUAD => (
                Some("http://www.opengis.net/def/tilematrixset/OGC/1.0/WebMercatorQuad".to_owned()),
                Some("http://www.opengis.net/def/wkss/OGC/1.0/GoogleMapsCompatible".to_owned()),
            ),
            GRIDSET_WORLD_CRS84_QUAD => (
                Some("http://www.opengis.net/def/tilematrixset/OGC/1.0/WorldCRS84Quad".to_owned()),
                Some("http://www.opengis.net/def/wkss/OGC/1.0/GoogleCRS84Quad".to_owned()),
            ),
            GRIDSET_CGCS2000 => (
                Some("urn:ogc:def:tms:CGCS2000:Tianditu".to_owned()),
                None,
            ),
            _ => (None, None),
        };

        let ordered_axes = if is_geographic_crs(&self.crs) {
            vec!["Lon".to_owned(), "Lat".to_owned()]
        } else {
            vec!["E".to_owned(), "N".to_owned()]
        };

        let tile_matrices = self
            .matrices
            .iter()
            .map(|m| OgcTileMatrix {
                id: m.identifier.clone(),
                scale_denominator: m.scale_denominator,
                cell_size: m.resolution,
                corner_of_origin: "topLeft".to_owned(),
                point_of_origin: [m.top_left_x, m.top_left_y],
                tile_width: m.tile_width,
                tile_height: m.tile_height,
                matrix_width: m.matrix_width,
                matrix_height: m.matrix_height,
            })
            .collect();

        OgcTileMatrixSet {
            id: self.name.clone(),
            title: Some(self.name.clone()),
            uri,
            crs: crs_uri.clone(),
            ordered_axes,
            well_known_scale_set,
            bounding_box: OgcBoundingBox {
                lower_left: [self.extent.min_x, self.extent.min_y],
                upper_right: [self.extent.max_x, self.extent.max_y],
                crs: crs_uri,
            },
            tile_matrices,
        }
    }

    /// Serialize this [`GridSet`] directly to OGC 17-083r4 TileMatrixSet JSON (`TILE-02`).
    pub fn to_ogc_json(&self) -> GsResult<String> {
        serde_json::to_string_pretty(&self.to_ogc_tile_matrix_set())
            .map_err(|e| GsError::internal(format!("failed to serialize OGC TileMatrixSet: {e}")))
    }
}

/// Fluent builder for custom [`GridSet`] definitions (`TILE-01`).
#[derive(Debug, Clone)]
pub struct GridSetBuilder {
    id: Option<GridSetId>,
    name: String,
    crs: CrsRef,
    extent: BBox2D,
    tile_width: u32,
    tile_height: u32,
    origin: Option<(f64, f64)>,
    meters_per_unit: Option<f64>,
    matrices: Vec<TileMatrix>,
    resolutions: Option<(u8, Vec<f64>)>,
    scale_denominators: Option<(u8, Vec<f64>)>,
}

impl GridSetBuilder {
    /// Start a new custom gridset builder.
    #[must_use]
    pub fn new(name: impl Into<String>, crs: CrsRef, extent: BBox2D) -> Self {
        Self {
            id: None,
            name: name.into(),
            crs,
            extent,
            tile_width: 256,
            tile_height: 256,
            origin: None,
            meters_per_unit: None,
            matrices: Vec::new(),
            resolutions: None,
            scale_denominators: None,
        }
    }

    /// Assign an explicit [`GridSetId`].
    #[must_use]
    pub fn id(mut self, id: GridSetId) -> Self {
        self.id = Some(id);
        self
    }

    /// Set tile pixel dimensions (default `256 x 256`).
    #[must_use]
    pub fn tile_size(mut self, width: u32, height: u32) -> Self {
        self.tile_width = width;
        self.tile_height = height;
        self
    }

    /// Set explicit top-left origin `(top_left_x, top_left_y)`. Defaults to `(extent.min_x, extent.max_y)`.
    #[must_use]
    pub fn top_left_origin(mut self, x: f64, y: f64) -> Self {
        self.origin = Some((x, y));
        self
    }

    /// Override linear metres-per-CRS-unit used when converting between resolutions and OGC scale denominators.
    #[must_use]
    pub fn meters_per_unit(mut self, mpu: f64) -> Self {
        self.meters_per_unit = Some(mpu);
        self
    }

    /// Define zoom levels from explicit resolutions (`map units / pixel`) starting at `start_zoom`.
    #[must_use]
    pub fn resolutions(mut self, start_zoom: u8, resolutions: Vec<f64>) -> Self {
        self.resolutions = Some((start_zoom, resolutions));
        self.scale_denominators = None;
        self
    }

    /// Define zoom levels from explicit OGC scale denominators starting at `start_zoom`.
    #[must_use]
    pub fn scale_denominators(mut self, start_zoom: u8, scales: Vec<f64>) -> Self {
        self.scale_denominators = Some((start_zoom, scales));
        self.resolutions = None;
        self
    }

    /// Define a power-of-two geometric pyramid with `level_count` levels starting at `start_zoom`.
    #[must_use]
    pub fn geometric_pyramid(
        mut self,
        start_zoom: u8,
        level_count: u8,
        base_resolution: f64,
    ) -> Self {
        let mut res = Vec::with_capacity(usize::from(level_count));
        for i in 0..level_count {
            res.push(base_resolution / 2.0_f64.powi(i32::from(i)));
        }
        self.resolutions = Some((start_zoom, res));
        self.scale_denominators = None;
        self
    }

    /// Append an explicit pre-computed [`TileMatrix`].
    #[must_use]
    pub fn add_matrix(mut self, matrix: TileMatrix) -> Self {
        self.matrices.push(matrix);
        self
    }

    /// Validate and construct the [`GridSet`].
    pub fn build(self) -> GsResult<GridSet> {
        if self.name.trim().is_empty() {
            return Err(GsError::invalid_param("name", "gridset name cannot be empty"));
        }
        if self.tile_width == 0 || self.tile_height == 0 {
            return Err(GsError::invalid_param(
                "tile_size",
                "tile width and height must be positive",
            ));
        }
        if self.extent.width() <= 0.0 || self.extent.height() <= 0.0 {
            return Err(GsError::invalid_param(
                "extent",
                "gridset extent must have positive width and height",
            ));
        }

        let (top_left_x, top_left_y) = self
            .origin
            .unwrap_or((self.extent.min_x, self.extent.max_y));
        if !top_left_x.is_finite() || !top_left_y.is_finite() {
            return Err(GsError::invalid_param(
                "origin",
                "top-left origin must be finite",
            ));
        }

        let mpu = self.meters_per_unit.unwrap_or_else(|| {
            if is_geographic_crs(&self.crs) {
                METRES_PER_DEGREE_EQUATOR
            } else {
                1.0
            }
        });
        if !mpu.is_finite() || mpu <= 0.0 {
            return Err(GsError::invalid_param(
                "meters_per_unit",
                "meters_per_unit must be positive and finite",
            ));
        }

        let mut matrices = self.matrices;
        if let Some((start_zoom, resolutions)) = self.resolutions {
            for (idx, resolution) in resolutions.into_iter().enumerate() {
                if !resolution.is_finite() || resolution <= 0.0 {
                    return Err(GsError::invalid_param(
                        "resolutions",
                        format!("resolution at index {idx} must be positive and finite"),
                    ));
                }
                let zoom = start_zoom
                    .checked_add(u8::try_from(idx).map_err(|_| {
                        GsError::invalid_param("resolutions", "zoom level exceeds u8::MAX")
                    })?)
                    .ok_or_else(|| {
                        GsError::invalid_param("resolutions", "zoom level overflow")
                    })?;
                let span_x = f64::from(self.tile_width) * resolution;
                let span_y = f64::from(self.tile_height) * resolution;
                let mw = ((self.extent.max_x - top_left_x) / span_x).ceil().max(1.0);
                let mh = ((top_left_y - self.extent.min_y) / span_y).ceil().max(1.0);
                if mw > f64::from(u32::MAX) || mh > f64::from(u32::MAX) {
                    return Err(GsError::invalid_param(
                        "resolutions",
                        "computed matrix dimensions exceed u32::MAX",
                    ));
                }
                let scale_denominator = (resolution * mpu) / OGC_STANDARD_PIXEL_METRES;
                matrices.push(TileMatrix {
                    identifier: zoom.to_string(),
                    zoom,
                    scale_denominator,
                    resolution,
                    top_left_x,
                    top_left_y,
                    tile_width: self.tile_width,
                    tile_height: self.tile_height,
                    matrix_width: mw as u32,
                    matrix_height: mh as u32,
                });
            }
        } else if let Some((start_zoom, scales)) = self.scale_denominators {
            for (idx, scale_denominator) in scales.into_iter().enumerate() {
                if !scale_denominator.is_finite() || scale_denominator <= 0.0 {
                    return Err(GsError::invalid_param(
                        "scale_denominators",
                        format!("scale denominator at index {idx} must be positive and finite"),
                    ));
                }
                let zoom = start_zoom
                    .checked_add(u8::try_from(idx).map_err(|_| {
                        GsError::invalid_param("scale_denominators", "zoom level exceeds u8::MAX")
                    })?)
                    .ok_or_else(|| {
                        GsError::invalid_param("scale_denominators", "zoom level overflow")
                    })?;
                let resolution = (scale_denominator * OGC_STANDARD_PIXEL_METRES) / mpu;
                let span_x = f64::from(self.tile_width) * resolution;
                let span_y = f64::from(self.tile_height) * resolution;
                let mw = ((self.extent.max_x - top_left_x) / span_x).ceil().max(1.0);
                let mh = ((top_left_y - self.extent.min_y) / span_y).ceil().max(1.0);
                if mw > f64::from(u32::MAX) || mh > f64::from(u32::MAX) {
                    return Err(GsError::invalid_param(
                        "scale_denominators",
                        "computed matrix dimensions exceed u32::MAX",
                    ));
                }
                matrices.push(TileMatrix {
                    identifier: zoom.to_string(),
                    zoom,
                    scale_denominator,
                    resolution,
                    top_left_x,
                    top_left_y,
                    tile_width: self.tile_width,
                    tile_height: self.tile_height,
                    matrix_width: mw as u32,
                    matrix_height: mh as u32,
                });
            }
        }

        if matrices.is_empty() {
            return Err(GsError::invalid_param(
                "matrices",
                "gridset must contain at least one tile matrix",
            ));
        }

        for m in &matrices {
            if !m.resolution.is_finite()
                || m.resolution <= 0.0
                || !m.scale_denominator.is_finite()
                || m.scale_denominator <= 0.0
                || m.tile_width == 0
                || m.tile_height == 0
                || m.matrix_width == 0
                || m.matrix_height == 0
            {
                return Err(GsError::invalid_param(
                    "matrices",
                    format!("invalid matrix definition for zoom {}", m.zoom),
                ));
            }
        }

        let id = self
            .id
            .unwrap_or_else(|| deterministic_gridset_id(&self.name));
        Ok(GridSet {
            id,
            name: self.name,
            crs: self.crs,
            extent: self.extent,
            tile_width: self.tile_width,
            tile_height: self.tile_height,
            matrices,
        })
    }
}

/// OGC 17-083r4 BoundingBox representation for TileMatrixSet JSON (`TILE-02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OgcBoundingBox {
    pub lower_left: [f64; 2],
    pub upper_right: [f64; 2],
    pub crs: String,
}

/// OGC 17-083r4 TileMatrix entry inside [`OgcTileMatrixSet`] (`TILE-02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OgcTileMatrix {
    pub id: String,
    pub scale_denominator: f64,
    pub cell_size: f64,
    pub corner_of_origin: String,
    pub point_of_origin: [f64; 2],
    pub tile_width: u32,
    pub tile_height: u32,
    pub matrix_width: u32,
    pub matrix_height: u32,
}

/// OGC 17-083r4 Two Dimensional TileMatrixSet JSON document (`TILE-02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OgcTileMatrixSet {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    pub crs: String,
    pub ordered_axes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub well_known_scale_set: Option<String>,
    pub bounding_box: OgcBoundingBox,
    pub tile_matrices: Vec<OgcTileMatrix>,
}

/// Thread-safe registry of built-in and custom [`GridSet`] definitions (`TILE-01`).
#[derive(Debug)]
pub struct GridSetRegistry {
    gridsets: DashMap<String, Arc<GridSet>>,
    aliases: DashMap<String, String>,
}

impl Default for GridSetRegistry {
    fn default() -> Self {
        Self::with_builtins()
    }
}

impl GridSetRegistry {
    /// Create a registry pre-populated with `WebMercatorQuad`, `WorldCRS84Quad`, and `CGCS2000`.
    #[must_use]
    pub fn with_builtins() -> Self {
        let reg = Self {
            gridsets: DashMap::new(),
            aliases: DashMap::new(),
        };
        reg.register(GridSet::web_mercator_quad());
        reg.register(GridSet::world_crs84_quad());
        reg.register(GridSet::cgcs2000_tianditu());

        // Common EPSG & legacy aliases
        reg.register_alias("EPSG:3857", GRIDSET_WEB_MERCATOR_QUAD);
        reg.register_alias("EPSG:900913", GRIDSET_WEB_MERCATOR_QUAD);
        reg.register_alias("GoogleMapsCompatible", GRIDSET_WEB_MERCATOR_QUAD);
        reg.register_alias("EPSG:4326", GRIDSET_WORLD_CRS84_QUAD);
        reg.register_alias("OGC:CRS84", GRIDSET_WORLD_CRS84_QUAD);
        reg.register_alias("CRS:84", GRIDSET_WORLD_CRS84_QUAD);
        reg.register_alias("EPSG:4490", GRIDSET_CGCS2000);
        reg.register_alias("TiandituCGCS2000", GRIDSET_CGCS2000);
        reg
    }

    /// Register or replace a [`GridSet`] by its canonical name.
    pub fn register(&self, gridset: GridSet) {
        self.gridsets.insert(gridset.name.clone(), Arc::new(gridset));
    }

    /// Register a lookup alias pointing to an existing canonical gridset name.
    pub fn register_alias(&self, alias: impl Into<String>, canonical_name: impl Into<String>) {
        self.aliases.insert(alias.into(), canonical_name.into());
    }

    /// Resolve a [`GridSet`] by canonical name or registered alias.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<Arc<GridSet>> {
        if let Some(gs) = self.gridsets.get(name) {
            return Some(Arc::clone(gs.value()));
        }
        if let Some(target) = self.aliases.get(name) {
            return self
                .gridsets
                .get(target.value())
                .map(|g| Arc::clone(g.value()));
        }
        None
    }

    /// Find all registered gridsets matching a given [`CrsRef`].
    #[must_use]
    pub fn find_by_crs(&self, crs: &CrsRef) -> Vec<Arc<GridSet>> {
        self.gridsets
            .iter()
            .filter(|e| crs_equivalent(&e.value().crs, crs))
            .map(|e| Arc::clone(e.value()))
            .collect()
    }

    /// List all registered gridsets sorted by name.
    #[must_use]
    pub fn list(&self) -> Vec<Arc<GridSet>> {
        let mut all: Vec<Arc<GridSet>> = self
            .gridsets
            .iter()
            .map(|e| Arc::clone(e.value()))
            .collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    }

    /// Remove a custom gridset by canonical name.
    pub fn remove(&self, name: &str) -> Option<Arc<GridSet>> {
        self.gridsets.remove(name).map(|(_, gs)| gs)
    }
}

/// Determine whether two [`CrsRef`] identifiers refer to equivalent coordinate systems for tile matching.
#[must_use]
pub fn crs_equivalent(a: &CrsRef, b: &CrsRef) -> bool {
    if a == b {
        return true;
    }
    let is_wgs84 = |c: &CrsRef| {
        (c.authority == "EPSG" && c.code == "4326")
            || (c.authority == "OGC" && c.code == "CRS84")
    };
    let is_web_merc = |c: &CrsRef| {
        c.authority == "EPSG" && (c.code == "3857" || c.code == "900913")
    };
    (is_wgs84(a) && is_wgs84(b)) || (is_web_merc(a) && is_web_merc(b))
}

fn is_geographic_crs(crs: &CrsRef) -> bool {
    matches!(
        (crs.authority.as_str(), crs.code.as_str()),
        ("EPSG", "4326" | "4490" | "4269" | "4258") | ("OGC", "CRS84")
    )
}

fn crs_to_ogc_uri(crs: &CrsRef) -> String {
    if crs.authority == "OGC" && crs.code == "CRS84" {
        "http://www.opengis.net/def/crs/OGC/1.3/CRS84".to_owned()
    } else if crs.authority == "EPSG" {
        format!("http://www.opengis.net/def/crs/EPSG/0/{}", crs.code)
    } else {
        format!("urn:ogc:def:crs:{}::{}", crs.authority, crs.code)
    }
}

fn deterministic_gridset_id(name: &str) -> GridSetId {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"geoserver-rs:gridset:");
    hasher.update(name.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    // Set RFC 4122/9562 variant & version 5 bits for valid UUID formatting.
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    GridSetId::from_uuid(Uuid::from_bytes(bytes))
}
