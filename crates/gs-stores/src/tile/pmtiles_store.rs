//! PMTiles v3 pre-tiled archive store implementing [`TileSource`] (`RAS-11`).
//!
//! Supports both local `.pmtiles` files (via `pmtiles::FileBackend` + `HashMapCache`) and
//! SSRF-guarded HTTP Range remote `.pmtiles` archives!

use crate::common::{extract_path_param, DefaultOutboundUrlGuard};
use crate::store_types;
use async_trait::async_trait;
use bytes::Bytes;
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_security::OutboundUrlGuard;
use gs_store_api::{
    ConnectionTestResult, JsonSchemaParamBuilder, ParamFieldDescriptor, StoreCapabilities,
    StoreFactory, StoreFactoryDescriptor, StoreHandle, StoreKind, TileCoord, TileFormat,
    TileSource, TileSourceMetadata,
};
use pmtiles::{
    AsyncBackend, AsyncPmTilesReader, BackendResponse, FileBackend, HashMapCache, PmtError,
    PmtResult, TileCoord as PmtTileCoord, TileType,
};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

/// Custom SSRF-checked HTTP Range backend for `pmtiles::AsyncPmTilesReader`.
struct GuardedHttpPmtBackend {
    url: Url,
    client: reqwest::Client,
    guard: Arc<dyn OutboundUrlGuard>,
}

impl AsyncBackend for GuardedHttpPmtBackend {
    async fn read(&self, offset: u64, length: usize) -> PmtResult<BackendResponse> {
        self.guard.validate_url(&self.url).map_err(|e| {
            PmtError::Reading(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                e.to_string(),
            ))
        })?;
        let end = offset.saturating_add(length as u64).saturating_sub(1);
        let range = format!("bytes={offset}-{end}");
        let resp = self
            .client
            .get(self.url.clone())
            .header(reqwest::header::RANGE, range)
            .send()
            .await
            .map_err(|e| PmtError::Reading(std::io::Error::other(e.to_string())))?;
        if !resp.status().is_success() && resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(PmtError::Reading(std::io::Error::other(format!(
                "PMTiles HTTP Range status {}",
                resp.status()
            ))));
        }
        let etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| PmtError::Reading(std::io::Error::other(e.to_string())))?;
        Ok(match etag {
            Some(ver) => BackendResponse::new_with_version(bytes, ver),
            None => BackendResponse::new(bytes),
        })
    }
}

enum PmTilesInner {
    Local(AsyncPmTilesReader<FileBackend, HashMapCache>),
    Http(AsyncPmTilesReader<GuardedHttpPmtBackend, HashMapCache>),
}

/// PMTiles v3 [`TileSource`] serving raster and MVT tiles with zero re-rendering.
pub struct PmTilesSource {
    inner: PmTilesInner,
    metadata: TileSourceMetadata,
    decompress_tiles: bool,
}

impl std::fmt::Debug for PmTilesSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PmTilesSource")
            .field("metadata", &self.metadata)
            .field("decompress_tiles", &self.decompress_tiles)
            .finish()
    }
}

impl PmTilesSource {
    /// Open a local `.pmtiles` v3 archive.
    pub async fn open_local(path: impl AsRef<Path>) -> GsResult<Self> {
        let p = path.as_ref();
        if !p.exists() {
            return Err(GsError::not_found("pmtiles_file", p.display().to_string()));
        }
        let reader = AsyncPmTilesReader::new_with_path_and_cache(p, HashMapCache::default())
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed to open PMTiles '{}': {e}", p.display()),
            })?;
        let fallback_name = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("pmtiles")
            .to_owned();
        let meta_json = reader.get_metadata().await.ok();
        let metadata =
            build_pmtiles_metadata(reader.get_header(), meta_json.as_deref(), fallback_name);
        Ok(Self {
            inner: PmTilesInner::Local(reader),
            metadata,
            decompress_tiles: true,
        })
    }

    /// Open a remote HTTP/HTTPS `.pmtiles` v3 archive guarded by `OutboundUrlGuard`.
    pub async fn open_http(url_str: &str, guard: Arc<dyn OutboundUrlGuard>) -> GsResult<Self> {
        let url = Url::parse(url_str).map_err(|e| {
            GsError::invalid_param("url", format!("invalid PMTiles URL '{url_str}': {e}"))
        })?;
        guard.validate_url(&url)?;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| GsError::Store {
                message: format!("failed to create HTTP client: {e}"),
            })?;
        let backend = GuardedHttpPmtBackend {
            url: url.clone(),
            client,
            guard,
        };
        let reader =
            AsyncPmTilesReader::try_from_source_and_cache(backend, HashMapCache::default())
                .await
                .map_err(|e| GsError::Store {
                    message: format!("failed to open remote PMTiles '{url}': {e}"),
                })?;
        let fallback_name = url
            .path_segments()
            .and_then(|mut s| s.next_back())
            .and_then(|seg| seg.strip_suffix(".pmtiles").or(Some(seg)))
            .filter(|s| !s.is_empty())
            .unwrap_or("pmtiles")
            .to_owned();
        let meta_json = reader.get_metadata().await.ok();
        let metadata =
            build_pmtiles_metadata(reader.get_header(), meta_json.as_deref(), fallback_name);
        Ok(Self {
            inner: PmTilesInner::Http(reader),
            metadata,
            decompress_tiles: true,
        })
    }
}

fn build_pmtiles_metadata(
    header: &pmtiles::Header,
    raw_meta_json: Option<&str>,
    fallback_name: String,
) -> TileSourceMetadata {
    let format = match header.tile_type {
        TileType::Mvt => TileFormat::Mvt,
        TileType::Png => TileFormat::Png,
        TileType::Jpeg => TileFormat::Jpeg,
        TileType::Webp => TileFormat::Webp,
        _ => TileFormat::Png,
    };

    let parsed: Option<Value> = raw_meta_json.and_then(|s| serde_json::from_str(s).ok());
    let name = parsed
        .as_ref()
        .and_then(|v| v.get("name"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map_or(fallback_name, ToOwned::to_owned);
    let attribution = parsed
        .as_ref()
        .and_then(|v| v.get("attribution"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let vector_layers = parsed
        .as_ref()
        .and_then(|v| v.get("vector_layers"))
        .cloned();

    let bounds = BBox2D::new(
        header.min_longitude,
        header.min_latitude,
        header.max_longitude,
        header.max_latitude,
    )
    .unwrap_or_else(BBox2D::world_wgs84);

    TileSourceMetadata {
        name,
        format,
        min_zoom: header.min_zoom,
        max_zoom: header.max_zoom,
        bounds,
        center: Some([
            header.center_longitude,
            header.center_latitude,
            f64::from(header.center_zoom),
        ]),
        tile_size: if format == TileFormat::Mvt { 512 } else { 256 },
        attribution,
        vector_layers,
    }
}

#[async_trait]
impl TileSource for PmTilesSource {
    fn metadata(&self) -> &TileSourceMetadata {
        &self.metadata
    }

    async fn get_tile(&self, ctx: &RequestContext, coord: TileCoord) -> GsResult<Option<Bytes>> {
        ctx.check_cancelled()?;
        let pmt_coord = PmtTileCoord::new(coord.z, coord.x, coord.y).map_err(|e| {
            GsError::invalid_param(
                "tile_coord",
                format!("invalid PMTiles coord {coord:?}: {e}"),
            )
        })?;

        let res = match (&self.inner, self.decompress_tiles) {
            (PmTilesInner::Local(r), true) => r.get_tile_decompressed(pmt_coord).await,
            (PmTilesInner::Local(r), false) => r.get_tile(pmt_coord).await,
            (PmTilesInner::Http(r), true) => r.get_tile_decompressed(pmt_coord).await,
            (PmTilesInner::Http(r), false) => r.get_tile(pmt_coord).await,
        };

        res.map_err(|e| GsError::Store {
            message: format!("PMTiles tile fetch error at {coord:?}: {e}"),
        })
    }
}

/// Factory for [`PmTilesSource`].
#[derive(Debug, Default, Clone, Copy)]
pub struct PmTilesStoreFactory;

#[async_trait]
impl StoreFactory for PmTilesStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("PMTiles v3 Archive")
            .field(ParamFieldDescriptor {
                name: "path".to_owned(),
                title: "Local File Path".to_owned(),
                description: "Path to a local .pmtiles v3 archive".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "url".to_owned(),
                title: "Remote HTTP Range URL".to_owned(),
                description: "HTTP/HTTPS URL to a remote PMTiles v3 archive".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .build();
        StoreFactoryDescriptor {
            type_id: store_types::PMTILES.to_owned(),
            display_name: "PMTiles v3".to_owned(),
            description: "Cloud-native single-file PMTiles v3 raster & vector tile source"
                .to_owned(),
            kind: StoreKind::Tile,
            capabilities: StoreCapabilities::default(),
            param_schema,
            secret_fields,
            file_extensions: vec![".pmtiles".to_owned()],
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let has_local = extract_path_param(params, &["path", "url", "file"]).is_some();
        let has_http = params
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|s| s.starts_with("http://") || s.starts_with("https://"));
        if !has_local && !has_http {
            return Err(GsError::missing_param(
                "path",
                "PMTiles requires either 'path' or 'url'",
            ));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        if let Some(url) = params
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        {
            let guard: Arc<dyn OutboundUrlGuard> = Arc::new(DefaultOutboundUrlGuard::strict());
            return Ok(StoreHandle::Tile(Arc::new(
                PmTilesSource::open_http(url, guard).await?,
            )));
        }
        let path = extract_path_param(params, &["path", "url", "file"])
            .ok_or_else(|| GsError::missing_param("path", "missing path"))?;
        Ok(StoreHandle::Tile(Arc::new(
            PmTilesSource::open_local(path).await?,
        )))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        let start = Instant::now();
        match self.open(ctx, params).await? {
            StoreHandle::Tile(t) => {
                let m = t.metadata();
                Ok(ConnectionTestResult {
                    ok: true,
                    latency_ms: start.elapsed().as_millis() as u64,
                    server_version: Some("PMTiles-v3".to_owned()),
                    message: format!(
                        "PMTiles '{}' ready (z{}..z{}, {:?})",
                        m.name, m.min_zoom, m.max_zoom, m.format
                    ),
                    native_layer_count: Some(1),
                })
            }
            _ => Err(GsError::internal("unexpected store handle kind")),
        }
    }
}
