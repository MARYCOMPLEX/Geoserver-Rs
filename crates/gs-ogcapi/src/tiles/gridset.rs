//! Built-in OGC 2D TileMatrixSet registry (`WebMercatorQuad`, `WorldCRS84Quad`, `CGCS2000Quad`) (`OAT-01`, `TILE-01`, `TILE-02`).

use crate::common::crs::crs_to_ogc_uri;
use crate::common::links::link;
use crate::common::negotiation::ResponseFormat;
use dashmap::DashMap;
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GridSetId, GsError, GsResult};
use gs_style::OGC_STANDARD_PIXEL_METRES;
use gs_tilecache::{GridSet, TileMatrix};
use serde_json::{json, Value};

const WEB_MERCATOR_HALF_EXTENT: f64 = 20_037_508.342_789_244;
const METRES_PER_DEGREE_EQUATOR: f64 = 111_319.490_793_273_58;

/// Thread-safe registry of OGC 2D TileMatrixSets (`GridSet`).
#[derive(Debug, Default)]
pub struct GridSetRegistry {
    sets: DashMap<String, GridSet>,
}

impl GridSetRegistry {
    /// Construct a registry preloaded with `WebMercatorQuad`, `WorldCRS84Quad`, and `CGCS2000Quad`.
    #[must_use]
    pub fn with_builtin_gridsets() -> Self {
        let reg = Self::default();
        reg.register(build_web_mercator_quad(24));
        reg.register(build_world_crs84_quad(20));
        reg.register(build_cgcs2000_quad(20));
        reg
    }

    /// Register or replace a [`GridSet`].
    pub fn register(&self, gridset: GridSet) {
        self.sets.insert(gridset.name.clone(), gridset);
    }

    /// Look up a [`GridSet`] by ID (case-insensitive fallback).
    #[must_use]
    pub fn get(&self, id: &str) -> Option<GridSet> {
        if let Some(exact) = self.sets.get(id) {
            return Some(exact.value().clone());
        }
        for entry in &self.sets {
            if entry.key().eq_ignore_ascii_case(id) {
                return Some(entry.value().clone());
            }
        }
        None
    }

    /// Return all registered [`GridSet`] definitions sorted by name.
    #[must_use]
    pub fn list(&self) -> Vec<GridSet> {
        let mut out: Vec<GridSet> = self.sets.iter().map(|e| e.value().clone()).collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }
}

/// Build the standard `WebMercatorQuad` (`EPSG:3857`) TileMatrixSet (`z = 0..=max_zoom`).
#[must_use]
pub fn build_web_mercator_quad(max_zoom: u8) -> GridSet {
    let extent = BBox2D::new(
        -WEB_MERCATOR_HALF_EXTENT,
        -WEB_MERCATOR_HALF_EXTENT,
        WEB_MERCATOR_HALF_EXTENT,
        WEB_MERCATOR_HALF_EXTENT,
    )
    .expect("valid WebMercator extent");
    let tile_size = 256u32;
    let world_span = WEB_MERCATOR_HALF_EXTENT * 2.0;

    let mut matrices = Vec::with_capacity(usize::from(max_zoom) + 1);
    for z in 0..=max_zoom {
        let count = 1u32.checked_shl(u32::from(z)).unwrap_or(u32::MAX);
        let res = world_span / (f64::from(tile_size) * 2.0_f64.powi(i32::from(z)));
        let scale_denom = res / OGC_STANDARD_PIXEL_METRES;
        matrices.push(TileMatrix {
            identifier: z.to_string(),
            zoom: z,
            scale_denominator: scale_denom,
            resolution: res,
            top_left_x: -WEB_MERCATOR_HALF_EXTENT,
            top_left_y: WEB_MERCATOR_HALF_EXTENT,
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

/// Build the standard `WorldCRS84Quad` (`OGC:CRS84`, 2×1 tiles at zoom 0) TileMatrixSet.
#[must_use]
pub fn build_world_crs84_quad(max_zoom: u8) -> GridSet {
    let extent = BBox2D::world_wgs84();
    let tile_size = 256u32;

    let mut matrices = Vec::with_capacity(usize::from(max_zoom) + 1);
    for z in 0..=max_zoom {
        let matrix_h = 1u32.checked_shl(u32::from(z)).unwrap_or(u32::MAX);
        let matrix_w = matrix_h.saturating_mul(2);
        let deg_per_px = 180.0 / (f64::from(tile_size) * 2.0_f64.powi(i32::from(z)));
        let scale_denom = (deg_per_px * METRES_PER_DEGREE_EQUATOR) / OGC_STANDARD_PIXEL_METRES;
        matrices.push(TileMatrix {
            identifier: z.to_string(),
            zoom: z,
            scale_denominator: scale_denom,
            resolution: deg_per_px,
            top_left_x: -180.0,
            top_left_y: 90.0,
            tile_width: tile_size,
            tile_height: tile_size,
            matrix_width: matrix_w,
            matrix_height: matrix_h,
        });
    }

    GridSet {
        id: GridSetId::new(),
        name: "WorldCRS84Quad".to_owned(),
        crs: CrsRef::crs84(),
        extent,
        tile_width: tile_size,
        tile_height: tile_size,
        matrices,
    }
}

/// Build China TianDiTu-compatible `CGCS2000Quad` (`EPSG:4490`) TileMatrixSet.
#[must_use]
pub fn build_cgcs2000_quad(max_zoom: u8) -> GridSet {
    let mut gs = build_world_crs84_quad(max_zoom);
    gs.id = GridSetId::new();
    gs.name = "CGCS2000Quad".to_owned();
    gs.crs = CrsRef::epsg(4490);
    gs
}

/// Compute the 2D bounding box of tile `(z, row=y, col=x)` inside `gridset`, validating bounds.
pub fn compute_tile_bbox(gridset: &GridSet, z: u8, y: u32, x: u32) -> GsResult<BBox2D> {
    let matrix = gridset
        .matrices
        .iter()
        .find(|m| m.zoom == z)
        .ok_or_else(|| {
            GsError::not_found("tileMatrix", format!("{}/{z}", gridset.name))
        })?;

    if x >= matrix.matrix_width || y >= matrix.matrix_height {
        return Err(GsError::invalid_param(
            "tileCoord",
            format!(
                "tile ({z}/{y}/{x}) out of bounds for {} (matrix {}x{})",
                gridset.name, matrix.matrix_width, matrix.matrix_height
            ),
        ));
    }

    let tile_span_x = matrix.resolution * f64::from(matrix.tile_width);
    let tile_span_y = matrix.resolution * f64::from(matrix.tile_height);

    let min_x = matrix.top_left_x + f64::from(x) * tile_span_x;
    let max_x = min_x + tile_span_x;
    let max_y = matrix.top_left_y - f64::from(y) * tile_span_y;
    let min_y = max_y - tile_span_y;

    BBox2D::new(min_x, min_y, max_x, max_y).ok_or_else(|| {
        GsError::internal(format!("computed invalid bbox for tile {z}/{y}/{x}"))
    })
}

/// Serialize a [`GridSet`] to OGC 2D TileMatrixSet v2.0 JSON (`TILE-02`, `OAT-01`).
#[must_use]
pub fn serialize_tile_matrix_set(gridset: &GridSet, self_href: &str) -> Value {
    let crs_uri = crs_to_ogc_uri(&gridset.crs);
    let (axes, wkss) = match gridset.name.as_str() {
        "WebMercatorQuad" => (
            vec!["X", "Y"],
            Some("http://www.opengis.net/def/wkss/OGC/1.0/GoogleMapsCompatible"),
        ),
        "WorldCRS84Quad" => (
            vec!["Lon", "Lat"],
            Some("http://www.opengis.net/def/wkss/OGC/1.0/WorldCRS84Quad"),
        ),
        _ => (vec!["Lon", "Lat"], None),
    };

    let matrices: Vec<Value> = gridset
        .matrices
        .iter()
        .map(|m| {
            json!({
                "id": m.identifier,
                "scaleDenominator": m.scale_denominator,
                "cellSize": m.resolution,
                "cornerOfOrigin": "topLeft",
                "pointOfOrigin": [m.top_left_x, m.top_left_y],
                "tileWidth": m.tile_width,
                "tileHeight": m.tile_height,
                "matrixWidth": m.matrix_width,
                "matrixHeight": m.matrix_height,
            })
        })
        .collect();

    let mut doc = json!({
        "id": gridset.name,
        "title": gridset.name,
        "uri": format!("http://www.opengis.net/def/tilematrixset/OGC/1.0/{}", gridset.name),
        "crs": crs_uri,
        "orderedAxes": axes,
        "boundingBox": {
            "lowerLeft": [gridset.extent.min_x, gridset.extent.min_y],
            "upperRight": [gridset.extent.max_x, gridset.extent.max_y],
            "crs": crs_uri,
        },
        "tileMatrices": matrices,
        "links": [
            link(self_href, "self", Some(ResponseFormat::Json.media_type()), Some(&gridset.name))
        ]
    });
    if let Some(w) = wkss {
        doc["wellKnownScaleSet"] = Value::String(w.to_owned());
    }
    doc
}
