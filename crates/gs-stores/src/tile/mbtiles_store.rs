//! MBTiles 1.3 SQLite pre-tiled archive store implementing [`TileSource`] (`RAS-12`).
//!
//! Reads standard Mapbox MBTiles SQLite tables (`metadata` and `tiles`), handles TMS Y-axis
//! flipping via [`TileCoord::flip_y`], and parses TileJSON `vector_layers` metadata.

use crate::store_types;
use async_trait::async_trait;
use bytes::Bytes;
use flate2::read::GzDecoder;
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{
    ConnectionTestResult, JsonSchemaParamBuilder, ParamFieldDescriptor, StoreCapabilities,
    StoreFactory, StoreFactoryDescriptor, StoreHandle, StoreKind, TileCoord, TileFormat,
    TileSource, TileSourceMetadata,
};
use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Instant;

/// MBTiles 1.3 SQLite [`TileSource`] implementation.
#[derive(Debug)]
pub struct MbTilesSource {
    path: PathBuf,
    pool: SqlitePool,
    metadata: TileSourceMetadata,
    decompress_gzip_mvt: bool,
}

impl MbTilesSource {
    /// Open an existing `.mbtiles` SQLite archive read-only.
    pub async fn open(path: impl AsRef<Path>) -> GsResult<Self> {
        let path_buf = path.as_ref().to_path_buf();
        if !path_buf.exists() {
            return Err(GsError::not_found(
                "mbtiles_file",
                path_buf.display().to_string(),
            ));
        }

        let opts = SqliteConnectOptions::from_str(&format!(
            "sqlite://{}",
            path_buf.to_string_lossy()
        ))
        .map_err(|e| GsError::Store {
            message: format!("invalid MBTiles path '{}': {e}", path_buf.display()),
        })?
        .filename(&path_buf)
        .create_if_missing(false)
        .read_only(true);

        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(opts)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed to open MBTiles '{}': {e}", path_buf.display()),
            })?;

        let rows = sqlx::query("SELECT name, value FROM metadata")
            .fetch_all(&pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed to read MBTiles metadata table: {e}"),
            })?;

        let mut kv: BTreeMap<String, String> = BTreeMap::new();
        for row in rows {
            let k: String = row.try_get("name").unwrap_or_default();
            let v: String = row.try_get("value").unwrap_or_default();
            kv.insert(k.to_ascii_lowercase(), v);
        }

        let fallback_name = path_buf
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("mbtiles")
            .to_owned();
        let name = kv
            .get("name")
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or(fallback_name);

        let format = match kv
            .get("format")
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("pbf" | "mvt") => TileFormat::Mvt,
            Some("jpg" | "jpeg") => TileFormat::Jpeg,
            Some("webp") => TileFormat::Webp,
            Some("json" | "geojson") => TileFormat::Json,
            _ => TileFormat::Png,
        };

        let min_zoom = kv
            .get("minzoom")
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(0);
        let max_zoom = kv
            .get("maxzoom")
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(14);

        let bounds = kv
            .get("bounds")
            .and_then(|s| {
                let parts: Vec<f64> = s
                    .split(',')
                    .filter_map(|p| p.trim().parse::<f64>().ok())
                    .collect();
                if parts.len() == 4 {
                    BBox2D::new(parts[0], parts[1], parts[2], parts[3])
                } else {
                    None
                }
            })
            .unwrap_or_else(BBox2D::world_wgs84);

        let center = kv.get("center").and_then(|s| {
            let parts: Vec<f64> = s
                .split(',')
                .filter_map(|p| p.trim().parse::<f64>().ok())
                .collect();
            if parts.len() == 3 {
                Some([parts[0], parts[1], parts[2]])
            } else {
                None
            }
        });

        let attribution = kv.get("attribution").cloned();
        let vector_layers = kv
            .get("json")
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|v| v.get("vector_layers").cloned());

        let metadata = TileSourceMetadata {
            name,
            format,
            min_zoom,
            max_zoom,
            bounds,
            center,
            tile_size: if format == TileFormat::Mvt { 512 } else { 256 },
            attribution,
            vector_layers,
        };

        Ok(Self {
            path: path_buf,
            pool,
            metadata,
            decompress_gzip_mvt: false,
        })
    }

    /// Enable automatic gzip decompression when returning MVT tiles.
    #[must_use]
    pub const fn with_decompress_gzip_mvt(mut self, enabled: bool) -> Self {
        self.decompress_gzip_mvt = enabled;
        self
    }

    /// Close underlying SQLite pool.
    pub async fn close(&self) {
        self.pool.close().await;
    }
}

#[async_trait]
impl TileSource for MbTilesSource {
    fn metadata(&self) -> &TileSourceMetadata {
        &self.metadata
    }

    async fn get_tile(&self, ctx: &RequestContext, coord: TileCoord) -> GsResult<Option<Bytes>> {
        ctx.check_cancelled()?;
        // MBTiles stores tile_row using TMS origin (bottom-left), whereas TileCoord uses XYZ (top-left).
        let tms = coord.flip_y();
        let row: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT tile_data FROM tiles WHERE zoom_level = ?1 AND tile_column = ?2 AND tile_row = ?3",
        )
        .bind(i64::from(tms.z))
        .bind(i64::from(tms.x))
        .bind(i64::from(tms.y))
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("MBTiles query error at {coord:?}: {e}"),
        })?;

        let Some(mut data) = row else {
            return Ok(None);
        };

        if self.decompress_gzip_mvt
            && self.metadata.format == TileFormat::Mvt
            && data.len() >= 2
            && data[0] == 0x1F
            && data[1] == 0x8B
        {
            let mut dec = GzDecoder::new(&data[..]);
            let mut out = Vec::new();
            dec.read_to_end(&mut out).map_err(|e| GsError::Store {
                message: format!("failed to gunzip MBTiles MVT payload: {e}"),
            })?;
            data = out;
        }

        Ok(Some(Bytes::from(data)))
    }
}

/// Factory for [`MbTilesSource`].
#[derive(Debug, Default, Clone, Copy)]
pub struct MbTilesStoreFactory;

#[async_trait]
impl StoreFactory for MbTilesStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("MBTiles SQLite Archive")
            .field(ParamFieldDescriptor {
                name: "path".to_owned(),
                title: "MBTiles File Path".to_owned(),
                description: "Path to a local .mbtiles 1.3 SQLite archive".to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .build();
        StoreFactoryDescriptor {
            type_id: store_types::MBTILES.to_owned(),
            display_name: "MBTiles 1.3".to_owned(),
            description: "SQLite MBTiles 1.3 pre-tiled raster and vector tile source with TMS Y-flip".to_owned(),
            kind: StoreKind::Tile,
            capabilities: StoreCapabilities::default(),
            param_schema,
            secret_fields,
            file_extensions: vec![".mbtiles".to_owned()],
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let path = params
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("path", "MBTiles 'path' is required"))?;
        if path.trim().is_empty() {
            return Err(GsError::invalid_param("path", "path cannot be empty"));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        let path = params
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        Ok(StoreHandle::Tile(Arc::new(MbTilesSource::open(path).await?)))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        ctx.check_cancelled()?;
        self.validate_params(params)?;
        let start = Instant::now();
        let path = params
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        let src = MbTilesSource::open(path).await?;
        let m = src.metadata();
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: start.elapsed().as_millis() as u64,
            server_version: Some("MBTiles-1.3".to_owned()),
            message: format!(
                "MBTiles '{}' ready (z{}..z{}, {:?})",
                src.path.display(),
                m.min_zoom,
                m.max_zoom,
                m.format
            ),
            native_layer_count: Some(1),
        })
    }
}
