//! Pre-tiled source abstraction (PMTiles, MBTiles, remote XYZ/WMTS) (`SAPI-10`).

use async_trait::async_trait;
use bytes::Bytes;
use gs_kernel::{BBox2D, GsResult, RequestContext};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Wire encoding of tiles returned by a [`TileSource`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TileFormat {
    Png,
    Jpeg,
    Webp,
    Mvt,
    Json,
}

impl TileFormat {
    #[must_use]
    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Mvt => "application/vnd.mapbox-vector-tile",
            Self::Json => "application/json",
        }
    }

    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Mvt => "pbf",
            Self::Json => "json",
        }
    }
}

/// XYZ / Slippy tile coordinate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TileCoord {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl TileCoord {
    #[must_use]
    pub const fn new(z: u8, x: u32, y: u32) -> Self {
        Self { z, x, y }
    }

    /// Flip Y axis between XYZ (top-left origin) and TMS (bottom-left origin).
    #[must_use]
    pub const fn flip_y(self) -> Self {
        let max_y = (1u32 << self.z).saturating_sub(1);
        Self {
            z: self.z,
            x: self.x,
            y: max_y.saturating_sub(self.y),
        }
    }
}

/// Metadata describing a pre-tiled [`TileSource`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileSourceMetadata {
    pub name: String,
    pub format: TileFormat,
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub bounds: BBox2D,
    pub center: Option<[f64; 3]>,
    pub tile_size: u32,
    pub attribution: Option<String>,
    /// Optional TileJSON 3.0 `vector_layers` array for MVT sources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector_layers: Option<Value>,
}

/// Pre-tiled store contract for zero-re-render serving of PMTiles, MBTiles, and remote XYZ (`SAPI-10`).
#[async_trait]
pub trait TileSource: Send + Sync + 'static {
    fn metadata(&self) -> &TileSourceMetadata;

    /// Fetch raw encoded tile bytes, or `Ok(None)` if the tile does not exist (empty/sparse).
    async fn get_tile(&self, ctx: &RequestContext, coord: TileCoord) -> GsResult<Option<Bytes>>;

    /// Generate a TileJSON 3.0 descriptor referencing `tile_url_template`.
    fn tilejson(&self, tile_url_template: &str) -> Value {
        let meta = self.metadata();
        let mut obj = serde_json::json!({
            "tilejson": "3.0.0",
            "name": meta.name,
            "tiles": [tile_url_template],
            "minzoom": meta.min_zoom,
            "maxzoom": meta.max_zoom,
            "bounds": meta.bounds.to_array(),
        });
        if let Some(center) = meta.center {
            obj["center"] = serde_json::json!(center);
        }
        if let Some(attr) = &meta.attribution {
            obj["attribution"] = serde_json::json!(attr);
        }
        if let Some(vl) = &meta.vector_layers {
            obj["vector_layers"] = vl.clone();
        }
        obj
    }
}
