//! Pluggable L2 tile storage backends (`TILE-07`, `TILE-14`):
//! - [`ObjectStoreTileBackend`] over `object_store` (Local FS GWC/XYZ layout, InMemory, S3/MinIO/Azure/GCS URI config)
//! - [`MbtilesTileBackend`] over SQLite (`sqlx`) with MBTiles 1.3 deduplicated `images`/`map`/`tiles` schema
//! - Content-addressed empty/blank tile deduplication

use crate::gridset::TileRange;
use crate::http_cache::compute_etag;
use crate::TileCacheKey;
use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, TimeZone, Utc};
use dashmap::{DashMap, DashSet};
use futures::StreamExt;
use gs_kernel::{GsError, GsResult, LayerId};
use gs_render::RenderFormat;
use object_store::local::LocalFileSystem;
use object_store::memory::InMemory;
use object_store::path::Path as ObjectPath;
use object_store::{ObjectStore, ObjectStoreExt, ObjectStoreScheme, PutPayload};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use url::Url;

/// Magic header written into coordinate blobs when empty-tile deduplication is active (`TILE-14`).
/// Chosen so it never collides with PNG, JPEG, WebP, GIF, SVG, TIFF, or valid MVT protobuf frames.
const EMPTY_SENTINEL_MAGIC: &[u8] = b"GS_EMPTY_REF_V1\0";

/// Directory hierarchy layout for [`ObjectStoreTileBackend`] (`TILE-07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TilePathLayout {
    /// Clean slippy-map hierarchy: `{prefix}/{layer_id}/{gridset}/{style}/{params_hash}/{z}/{x}/{y}.{ext}`.
    #[default]
    Xyz,
    /// Sharded two-level directory layout preventing huge single-directory inode bottlenecks:
    /// `{prefix}/{layer_id}/{gridset}/{style}/{params_hash}/z{z:02}/{sx:04}_{sy:04}/{x:08}_{y:08}.{ext}`.
    Gwc,
}

/// Recognized cloud or local blobstore provider parsed from a URI (`TILE-07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlobStoreProvider {
    LocalFs,
    Memory,
    S3Compatible,
    AzureBlob,
    GoogleCloudStorage,
    Http,
}

/// Parsed & validated blobstore URI descriptor (`TILE-07`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedBlobUri {
    pub provider: BlobStoreProvider,
    pub bucket_or_container: Option<String>,
    pub prefix: String,
    pub raw_uri: String,
}

/// Parse and validate an L2 object-store URI (`file://`, `memory://`, `s3://`, `s3a://`, `az://`, `abfss://`, `gs://`).
pub fn parse_blob_store_uri(uri: &str) -> GsResult<ParsedBlobUri> {
    let parsed = Url::parse(uri).map_err(|e| GsError::Config {
        message: format!("invalid L2 tile store URI '{uri}': {e}"),
    })?;
    let (scheme, path) = ObjectStoreScheme::parse(&parsed).map_err(|e| GsError::Config {
        message: format!("unsupported L2 tile store URI scheme in '{uri}': {e}"),
    })?;

    let provider = match scheme {
        ObjectStoreScheme::Local => BlobStoreProvider::LocalFs,
        ObjectStoreScheme::Memory => BlobStoreProvider::Memory,
        ObjectStoreScheme::AmazonS3 => BlobStoreProvider::S3Compatible,
        ObjectStoreScheme::MicrosoftAzure => BlobStoreProvider::AzureBlob,
        ObjectStoreScheme::GoogleCloudStorage => BlobStoreProvider::GoogleCloudStorage,
        ObjectStoreScheme::Http => BlobStoreProvider::Http,
        other => {
            return Err(GsError::Config {
                message: format!("unsupported object_store scheme {other:?} in '{uri}'"),
            });
        }
    };

    let bucket_or_container = parsed.host_str().map(ToOwned::to_owned);
    Ok(ParsedBlobUri {
        provider,
        bucket_or_container,
        prefix: path.to_string(),
        raw_uri: uri.to_owned(),
    })
}

/// Declarative L2 tile cache backend configuration (`TILE-07`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "backend", rename_all = "snake_case")]
pub enum L2StoreConfig {
    /// Pure in-memory object_store (ideal for ephemeral instances & tests).
    Memory {
        #[serde(default)]
        layout: TilePathLayout,
        #[serde(default = "default_prefix")]
        prefix: String,
        #[serde(default = "default_true")]
        dedup_empty_tiles: bool,
    },
    /// Local filesystem directory backed by `object_store::local::LocalFileSystem`.
    LocalFs {
        root_dir: PathBuf,
        #[serde(default)]
        layout: TilePathLayout,
        #[serde(default = "default_prefix")]
        prefix: String,
        #[serde(default = "default_true")]
        dedup_empty_tiles: bool,
    },
    /// Cloud / URI-configured `object_store` (`s3://bucket/prefix`, MinIO via `aws_endpoint`,
    /// `az://container/prefix`, `gs://bucket/prefix`, `file:///...`, `memory:///`).
    CloudUri {
        uri: String,
        #[serde(default)]
        options: BTreeMap<String, String>,
        #[serde(default)]
        layout: TilePathLayout,
        #[serde(default = "default_true")]
        dedup_empty_tiles: bool,
    },
    /// Single-file SQLite MBTiles 1.3 L2 backend.
    Mbtiles {
        path: PathBuf,
        #[serde(default = "default_mbtiles_name")]
        name: String,
    },
}

fn default_prefix() -> String {
    "tiles".to_owned()
}

fn default_mbtiles_name() -> String {
    "geoserver-rs-tilecache".to_owned()
}

const fn default_true() -> bool {
    true
}

impl L2StoreConfig {
    /// Instantiate a concrete [`TileBlobStore`] from this configuration.
    pub async fn build(&self) -> GsResult<Arc<dyn TileBlobStore>> {
        match self {
            Self::Memory {
                layout,
                prefix,
                dedup_empty_tiles,
            } => {
                let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
                Ok(Arc::new(ObjectStoreTileBackend::new(
                    store,
                    prefix.clone(),
                    *layout,
                    *dedup_empty_tiles,
                )))
            }
            Self::LocalFs {
                root_dir,
                layout,
                prefix,
                dedup_empty_tiles,
            } => {
                let backend = ObjectStoreTileBackend::local_fs(
                    root_dir,
                    prefix.clone(),
                    *layout,
                    *dedup_empty_tiles,
                )?;
                Ok(Arc::new(backend))
            }
            Self::CloudUri {
                uri,
                options,
                layout,
                dedup_empty_tiles,
            } => {
                let parsed_meta = parse_blob_store_uri(uri)?;
                let url = Url::parse(uri).map_err(|e| GsError::Config {
                    message: format!("invalid blobstore URI '{uri}': {e}"),
                })?;
                if parsed_meta.provider == BlobStoreProvider::LocalFs {
                    let fs_path = url.to_file_path().map_err(|()| GsError::Config {
                        message: format!("invalid file:// path in URI '{uri}'"),
                    })?;
                    let backend = ObjectStoreTileBackend::local_fs(
                        &fs_path,
                        "tiles".to_owned(),
                        *layout,
                        *dedup_empty_tiles,
                    )?;
                    return Ok(Arc::new(backend));
                }
                let opts_iter = options.iter().map(|(k, v)| (k.as_str(), v.as_str()));
                let (store, prefix_path) =
                    object_store::parse_url_opts(&url, opts_iter).map_err(|e| {
                        GsError::Config {
                            message: format!(
                                "failed to open {:?} L2 store for '{uri}' (ensure matching object_store cloud feature is enabled): {e}",
                                parsed_meta.provider
                            ),
                        }
                    })?;
                let store_arc: Arc<dyn ObjectStore> = Arc::from(store);
                Ok(Arc::new(ObjectStoreTileBackend::new(
                    store_arc,
                    prefix_path.to_string(),
                    *layout,
                    *dedup_empty_tiles,
                )))
            }
            Self::Mbtiles { path, name } => {
                let backend = MbtilesTileBackend::open_file(path, name).await?;
                Ok(Arc::new(backend))
            }
        }
    }
}

/// Stored tile payload and metadata persisted in L2 storage.
#[derive(Debug, Clone)]
pub struct StoredTile {
    pub bytes: Bytes,
    pub content_type: String,
    pub etag: String,
    pub last_modified: DateTime<Utc>,
    pub is_empty: bool,
}

impl StoredTile {
    /// Construct a new [`StoredTile`], computing a strong ETag automatically.
    #[must_use]
    pub fn new(bytes: Bytes, content_type: impl Into<String>, is_empty: bool) -> Self {
        let etag = compute_etag(&bytes);
        Self {
            bytes,
            content_type: content_type.into(),
            etag,
            last_modified: Utc::now(),
            is_empty,
        }
    }
}

/// Pluggable L2 persistent tile storage contract (`TILE-07`).
#[async_trait]
pub trait TileBlobStore: Send + Sync + Debug + 'static {
    /// Fetch a cached tile from L2, or `Ok(None)` on miss.
    async fn get(&self, key: &TileCacheKey) -> GsResult<Option<StoredTile>>;

    /// Persist a tile into L2. Returns the effective byte size written to storage
    /// (smaller than `tile.bytes.len()` when empty-tile deduplication triggers).
    async fn put(&self, key: &TileCacheKey, tile: &StoredTile) -> GsResult<u64>;

    /// Delete a single tile key. Returns `true` if an entry existed and was deleted.
    async fn delete(&self, key: &TileCacheKey) -> GsResult<bool>;

    /// Delete all cached tiles belonging to `layer_id`. Returns count of deleted tiles.
    async fn delete_layer(&self, layer_id: LayerId) -> GsResult<u64>;

    /// Delete cached tiles for `layer_id` inside `gridset_name` at zoom `z` within `[x_range, y_range]`.
    /// Optional `style_name` and `format` narrow deletion further when provided.
    #[allow(clippy::too_many_arguments)]
    async fn delete_range(
        &self,
        layer_id: LayerId,
        gridset_name: &str,
        style_name: Option<&str>,
        format: Option<RenderFormat>,
        z: u8,
        x_range: RangeInclusive<u32>,
        y_range: RangeInclusive<u32>,
    ) -> GsResult<u64>;

    /// Delete cached tiles for `layer_id` inside `gridset_name` across multiple zoom [`TileRange`]s.
    ///
    /// Default implementation delegates per range; backends like [`ObjectStoreTileBackend`]
    /// override this to perform a single prefix list scan across all zooms.
    async fn delete_ranges(
        &self,
        layer_id: LayerId,
        gridset_name: &str,
        style_name: Option<&str>,
        format: Option<RenderFormat>,
        ranges: &[TileRange],
    ) -> GsResult<u64> {
        let mut total = 0u64;
        for range in ranges {
            total += self
                .delete_range(
                    layer_id,
                    gridset_name,
                    style_name,
                    format,
                    range.z,
                    range.x_range(),
                    range.y_range(),
                )
                .await?;
        }
        Ok(total)
    }

    /// Compute total bytes currently stored in this L2 backend.
    async fn total_bytes(&self) -> GsResult<u64>;
}

/// L2 backend implemented over Apache Arrow `object_store::ObjectStore` (`TILE-07`, `TILE-14`).
///
/// Works seamlessly with local filesystems, in-memory stores, S3/MinIO, Azure Blob, and GCS.
#[derive(Debug)]
pub struct ObjectStoreTileBackend {
    store: Arc<dyn ObjectStore>,
    prefix: String,
    layout: TilePathLayout,
    dedup_empty_tiles: bool,
    known_empty_blobs: DashSet<String>,
    empty_blob_cache: DashMap<String, Bytes>,
}

impl ObjectStoreTileBackend {
    /// Wrap any [`ObjectStore`] implementation with the desired layout and prefix.
    #[must_use]
    pub fn new(
        store: Arc<dyn ObjectStore>,
        prefix: impl Into<String>,
        layout: TilePathLayout,
        dedup_empty_tiles: bool,
    ) -> Self {
        let cleaned = prefix.into().trim_matches('/').to_owned();
        Self {
            store,
            prefix: cleaned,
            layout,
            dedup_empty_tiles,
            known_empty_blobs: DashSet::new(),
            empty_blob_cache: DashMap::new(),
        }
    }

    /// Create an in-memory `object_store` tile backend.
    #[must_use]
    pub fn in_memory(layout: TilePathLayout) -> Self {
        Self::new(Arc::new(InMemory::new()), "tiles", layout, true)
    }

    /// Create a local filesystem `object_store` tile backend, creating `root_dir` if absent.
    pub fn local_fs(
        root_dir: &Path,
        prefix: impl Into<String>,
        layout: TilePathLayout,
        dedup_empty_tiles: bool,
    ) -> GsResult<Self> {
        std::fs::create_dir_all(root_dir).map_err(|e| GsError::Store {
            message: format!(
                "failed to create local tile cache directory '{}': {e}",
                root_dir.display()
            ),
        })?;
        let fs = LocalFileSystem::new_with_prefix(root_dir).map_err(|e| GsError::Store {
            message: format!(
                "failed to initialize LocalFileSystem at '{}': {e}",
                root_dir.display()
            ),
        })?;
        Ok(Self::new(Arc::new(fs), prefix, layout, dedup_empty_tiles))
    }

    /// Return the configured directory path layout.
    #[must_use]
    pub const fn layout(&self) -> TilePathLayout {
        self.layout
    }

    /// Borrow the underlying `object_store` handle.
    #[must_use]
    pub fn inner_store(&self) -> &Arc<dyn ObjectStore> {
        &self.store
    }

    /// Compute the canonical object path for `key` under this backend's layout.
    #[must_use]
    pub fn object_path_for_key(&self, key: &TileCacheKey) -> ObjectPath {
        let layer = key.layer_id.to_string();
        let gridset = sanitize_segment(&key.gridset_name);
        let style = sanitize_segment(&key.style_name);
        let params = sanitize_segment(&key.params_hash);
        let ext = format_extension(key.format);
        let z = key.coord.z;
        let x = key.coord.x;
        let y = key.coord.y;

        let rel = match self.layout {
            TilePathLayout::Xyz => {
                format!("{layer}/{gridset}/{style}/{params}/{z}/{x}/{y}.{ext}")
            }
            TilePathLayout::Gwc => {
                let sx = x / 256;
                let sy = y / 256;
                format!(
                    "{layer}/{gridset}/{style}/{params}/z{z:02}/{sx:04}_{sy:04}/{x:08}_{y:08}.{ext}"
                )
            }
        };

        if self.prefix.is_empty() {
            ObjectPath::from(rel)
        } else {
            ObjectPath::from(format!("{}/{rel}", self.prefix))
        }
    }

    fn layer_prefix(&self, layer_id: LayerId) -> ObjectPath {
        if self.prefix.is_empty() {
            ObjectPath::from(layer_id.to_string())
        } else {
            ObjectPath::from(format!("{}/{}", self.prefix, layer_id))
        }
    }

    fn layer_gridset_prefix(&self, layer_id: LayerId, gridset_name: &str) -> ObjectPath {
        let gs = sanitize_segment(gridset_name);
        if self.prefix.is_empty() {
            ObjectPath::from(format!("{layer_id}/{gs}"))
        } else {
            ObjectPath::from(format!("{}/{layer_id}/{gs}", self.prefix))
        }
    }

    fn empty_blob_path(&self, empty_ref: &str) -> ObjectPath {
        if self.prefix.is_empty() {
            ObjectPath::from(format!("_empty/{empty_ref}"))
        } else {
            ObjectPath::from(format!("{}/_empty/{empty_ref}", self.prefix))
        }
    }

    /// Parse `(style, z, x, y, ext)` back from an object key relative to `{prefix}/{layer_id}/{gridset}/`.
    fn parse_tile_suffix(&self, rel_after_gridset: &str) -> Option<(String, u8, u32, u32, String)> {
        let parts: Vec<&str> = rel_after_gridset.split('/').collect();
        match self.layout {
            TilePathLayout::Xyz => {
                // {style}/{params}/{z}/{x}/{y}.{ext}
                if parts.len() != 5 {
                    return None;
                }
                let style = parts[0].to_owned();
                let z: u8 = parts[2].parse().ok()?;
                let x: u32 = parts[3].parse().ok()?;
                let (y_str, ext) = parts[4].rsplit_once('.')?;
                let y: u32 = y_str.parse().ok()?;
                Some((style, z, x, y, ext.to_owned()))
            }
            TilePathLayout::Gwc => {
                // {style}/{params}/z{z:02}/{sx:04}_{sy:04}/{x:08}_{y:08}.{ext}
                if parts.len() != 5 {
                    return None;
                }
                let style = parts[0].to_owned();
                let z_str = parts[2].strip_prefix('z')?;
                let z: u8 = z_str.parse().ok()?;
                let (coords, ext) = parts[4].rsplit_once('.')?;
                let (x_str, y_str) = coords.split_once('_')?;
                let x: u32 = x_str.parse().ok()?;
                let y: u32 = y_str.parse().ok()?;
                Some((style, z, x, y, ext.to_owned()))
            }
        }
    }
}

#[async_trait]
impl TileBlobStore for ObjectStoreTileBackend {
    async fn get(&self, key: &TileCacheKey) -> GsResult<Option<StoredTile>> {
        let path = self.object_path_for_key(key);
        let result = match self.store.get(&path).await {
            Ok(r) => r,
            Err(object_store::Error::NotFound { .. }) => return Ok(None),
            Err(e) => {
                return Err(GsError::Store {
                    message: format!("L2 object_store get '{path}' failed: {e}"),
                });
            }
        };
        let last_modified = result.meta.last_modified;
        let raw = result.bytes().await.map_err(|e| GsError::Store {
            message: format!("L2 object_store read bytes '{path}' failed: {e}"),
        })?;

        if let Some(ref_bytes) = raw.strip_prefix(EMPTY_SENTINEL_MAGIC) {
            let empty_ref = std::str::from_utf8(ref_bytes).map_err(|e| GsError::Store {
                message: format!("corrupt empty-tile sentinel at '{path}': {e}"),
            })?;
            let payload = if let Some(cached) = self.empty_blob_cache.get(empty_ref) {
                cached.value().clone()
            } else {
                let blob_path = self.empty_blob_path(empty_ref);
                let blob = self
                    .store
                    .get(&blob_path)
                    .await
                    .map_err(|e| GsError::Store {
                        message: format!(
                            "failed to fetch deduplicated empty blob '{blob_path}': {e}"
                        ),
                    })?
                    .bytes()
                    .await
                    .map_err(|e| GsError::Store {
                        message: format!(
                            "failed to read deduplicated empty blob '{blob_path}': {e}"
                        ),
                    })?;
                self.empty_blob_cache
                    .insert(empty_ref.to_owned(), blob.clone());
                blob
            };
            let etag = compute_etag(&payload);
            return Ok(Some(StoredTile {
                bytes: payload,
                content_type: key.format.mime_type().to_owned(),
                etag,
                last_modified,
                is_empty: true,
            }));
        }

        let etag = compute_etag(&raw);
        let content_type = infer_content_type(key.format, &raw);
        Ok(Some(StoredTile {
            bytes: raw,
            content_type,
            etag,
            last_modified,
            is_empty: false,
        }))
    }

    async fn put(&self, key: &TileCacheKey, tile: &StoredTile) -> GsResult<u64> {
        let path = self.object_path_for_key(key);
        if self.dedup_empty_tiles && tile.is_empty {
            let hash = sha256_hex(&tile.bytes);
            let ext = format_extension(key.format);
            let empty_ref = format!("{ext}/{hash}");

            if self.known_empty_blobs.insert(empty_ref.clone()) {
                let blob_path = self.empty_blob_path(&empty_ref);
                self.store
                    .put(&blob_path, PutPayload::from_bytes(tile.bytes.clone()))
                    .await
                    .map_err(|e| GsError::Store {
                        message: format!(
                            "failed to write deduplicated empty blob '{blob_path}': {e}"
                        ),
                    })?;
                self.empty_blob_cache
                    .insert(empty_ref.clone(), tile.bytes.clone());
            }

            let mut sentinel = Vec::with_capacity(EMPTY_SENTINEL_MAGIC.len() + empty_ref.len());
            sentinel.extend_from_slice(EMPTY_SENTINEL_MAGIC);
            sentinel.extend_from_slice(empty_ref.as_bytes());
            let written = sentinel.len() as u64;
            self.store
                .put(&path, PutPayload::from_bytes(Bytes::from(sentinel)))
                .await
                .map_err(|e| GsError::Store {
                    message: format!("L2 object_store put empty sentinel '{path}' failed: {e}"),
                })?;
            return Ok(written);
        }

        let written = tile.bytes.len() as u64;
        self.store
            .put(&path, PutPayload::from_bytes(tile.bytes.clone()))
            .await
            .map_err(|e| GsError::Store {
                message: format!("L2 object_store put '{path}' failed: {e}"),
            })?;
        Ok(written)
    }

    async fn delete(&self, key: &TileCacheKey) -> GsResult<bool> {
        let path = self.object_path_for_key(key);
        match self.store.delete(&path).await {
            Ok(()) => Ok(true),
            Err(object_store::Error::NotFound { .. }) => Ok(false),
            Err(e) => Err(GsError::Store {
                message: format!("L2 object_store delete '{path}' failed: {e}"),
            }),
        }
    }

    async fn delete_layer(&self, layer_id: LayerId) -> GsResult<u64> {
        let prefix = self.layer_prefix(layer_id);
        let mut stream = self.store.list(Some(&prefix));
        let mut deleted = 0u64;
        while let Some(item) = stream.next().await {
            let meta = item.map_err(|e| GsError::Store {
                message: format!("L2 list error under '{prefix}': {e}"),
            })?;
            match self.store.delete(&meta.location).await {
                Ok(()) => deleted += 1,
                Err(object_store::Error::NotFound { .. }) => {}
                Err(e) => {
                    return Err(GsError::Store {
                        message: format!("L2 delete '{}' failed: {e}", meta.location),
                    });
                }
            }
        }
        Ok(deleted)
    }

    async fn delete_range(
        &self,
        layer_id: LayerId,
        gridset_name: &str,
        style_name: Option<&str>,
        format: Option<RenderFormat>,
        z: u8,
        x_range: RangeInclusive<u32>,
        y_range: RangeInclusive<u32>,
    ) -> GsResult<u64> {
        let prefix = self.layer_gridset_prefix(layer_id, gridset_name);
        let prefix_str = format!("{}/", prefix.as_ref().trim_end_matches('/'));
        let expected_style = style_name.map(sanitize_segment);
        let expected_ext = format.map(format_extension);

        let mut stream = self.store.list(Some(&prefix));
        let mut deleted = 0u64;
        while let Some(item) = stream.next().await {
            let meta = item.map_err(|e| GsError::Store {
                message: format!("L2 list error under '{prefix}': {e}"),
            })?;
            let loc_str = meta.location.as_ref();
            let Some(suffix) = loc_str.strip_prefix(&prefix_str) else {
                continue;
            };
            let Some((style, obj_z, obj_x, obj_y, ext)) = self.parse_tile_suffix(suffix) else {
                continue;
            };
            if obj_z != z || !x_range.contains(&obj_x) || !y_range.contains(&obj_y) {
                continue;
            }
            if let Some(ref want_style) = expected_style {
                if &style != want_style {
                    continue;
                }
            }
            if let Some(want_ext) = expected_ext {
                if ext != want_ext {
                    continue;
                }
            }
            match self.store.delete(&meta.location).await {
                Ok(()) => deleted += 1,
                Err(object_store::Error::NotFound { .. }) => {}
                Err(e) => {
                    return Err(GsError::Store {
                        message: format!("L2 delete '{}' failed: {e}", meta.location),
                    });
                }
            }
        }
        Ok(deleted)
    }

    async fn delete_ranges(
        &self,
        layer_id: LayerId,
        gridset_name: &str,
        style_name: Option<&str>,
        format: Option<RenderFormat>,
        ranges: &[TileRange],
    ) -> GsResult<u64> {
        if ranges.is_empty() {
            return Ok(0);
        }
        let range_by_zoom: std::collections::HashMap<u8, TileRange> =
            ranges.iter().map(|r| (r.z, *r)).collect();
        let prefix = self.layer_gridset_prefix(layer_id, gridset_name);
        let prefix_str = format!("{}/", prefix.as_ref().trim_end_matches('/'));
        let expected_style = style_name.map(sanitize_segment);
        let expected_ext = format.map(format_extension);

        let mut stream = self.store.list(Some(&prefix));
        let mut deleted = 0u64;
        while let Some(item) = stream.next().await {
            let meta = item.map_err(|e| GsError::Store {
                message: format!("L2 list error under '{prefix}': {e}"),
            })?;
            let loc_str = meta.location.as_ref();
            let Some(suffix) = loc_str.strip_prefix(&prefix_str) else {
                continue;
            };
            let Some((style, obj_z, obj_x, obj_y, ext)) = self.parse_tile_suffix(suffix) else {
                continue;
            };
            let Some(range) = range_by_zoom.get(&obj_z) else {
                continue;
            };
            if !range.x_range().contains(&obj_x) || !range.y_range().contains(&obj_y) {
                continue;
            }
            if let Some(ref want_style) = expected_style {
                if &style != want_style {
                    continue;
                }
            }
            if let Some(want_ext) = expected_ext {
                if ext != want_ext {
                    continue;
                }
            }
            match self.store.delete(&meta.location).await {
                Ok(()) => deleted += 1,
                Err(object_store::Error::NotFound { .. }) => {}
                Err(e) => {
                    return Err(GsError::Store {
                        message: format!("L2 delete '{}' failed: {e}", meta.location),
                    });
                }
            }
        }
        Ok(deleted)
    }

    async fn total_bytes(&self) -> GsResult<u64> {
        let prefix_opt = if self.prefix.is_empty() {
            None
        } else {
            Some(ObjectPath::from(self.prefix.clone()))
        };
        let mut stream = self.store.list(prefix_opt.as_ref());
        let mut total = 0u64;
        while let Some(item) = stream.next().await {
            let meta = item.map_err(|e| GsError::Store {
                message: format!("L2 list total_bytes failed: {e}"),
            })?;
            total = total.saturating_add(meta.size);
        }
        Ok(total)
    }
}

/// SQLite MBTiles 1.3 L2 backend (`TILE-07`, `TILE-14`).
///
/// Implements the MBTiles 1.3 deduplicated `images` + `map` + `tiles` view schema alongside
/// a multi-layer `gs_tile_cache` index so identical/empty tiles are stored once in `images`
/// while preserving standard MBTiles compatibility and indexed spatial truncation.
#[derive(Debug, Clone)]
pub struct MbtilesTileBackend {
    pool: SqlitePool,
}

impl MbtilesTileBackend {
    /// Open or create a file-backed SQLite MBTiles database (WAL journal mode).
    pub async fn open_file(path: &Path, name: &str) -> GsResult<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| GsError::Store {
                    message: format!(
                        "failed to create parent directory for MBTiles '{}': {e}",
                        path.display()
                    ),
                })?;
            }
        }
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal);
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(opts)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed to open MBTiles '{}': {e}", path.display()),
            })?;
        let backend = Self { pool };
        backend.init_schema(name).await?;
        Ok(backend)
    }

    /// Create an in-memory SQLite MBTiles backend (ideal for tests and ephemeral caches).
    pub async fn open_in_memory(name: &str) -> GsResult<Self> {
        let opts =
            SqliteConnectOptions::from_str("sqlite::memory:").map_err(|e| GsError::Store {
                message: format!("failed to configure in-memory SQLite: {e}"),
            })?;
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed to open in-memory MBTiles: {e}"),
            })?;
        let backend = Self { pool };
        backend.init_schema(name).await?;
        Ok(backend)
    }

    async fn init_schema(&self, name: &str) -> GsResult<()> {
        let ddl = [
            "CREATE TABLE IF NOT EXISTS metadata (name TEXT PRIMARY KEY, value TEXT NOT NULL)",
            "CREATE TABLE IF NOT EXISTS images (tile_id TEXT PRIMARY KEY, tile_data BLOB NOT NULL)",
            "CREATE TABLE IF NOT EXISTS map (
                zoom_level INTEGER NOT NULL,
                tile_column INTEGER NOT NULL,
                tile_row INTEGER NOT NULL,
                tile_id TEXT NOT NULL,
                PRIMARY KEY (zoom_level, tile_column, tile_row)
            )",
            "CREATE VIEW IF NOT EXISTS tiles AS
                SELECT m.zoom_level, m.tile_column, m.tile_row, i.tile_data
                FROM map m JOIN images i ON m.tile_id = i.tile_id",
            "CREATE TABLE IF NOT EXISTS gs_tile_cache (
                layer_id TEXT NOT NULL,
                gridset TEXT NOT NULL,
                style TEXT NOT NULL,
                params_hash TEXT NOT NULL,
                format TEXT NOT NULL,
                z INTEGER NOT NULL,
                x INTEGER NOT NULL,
                y INTEGER NOT NULL,
                tile_id TEXT NOT NULL,
                content_type TEXT NOT NULL,
                etag TEXT NOT NULL,
                is_empty INTEGER NOT NULL,
                size_bytes INTEGER NOT NULL,
                last_modified_ms INTEGER NOT NULL,
                PRIMARY KEY (layer_id, gridset, style, params_hash, format, z, x, y)
            )",
            "CREATE INDEX IF NOT EXISTS idx_gs_tile_cache_spatial
                ON gs_tile_cache (layer_id, gridset, z, x, y)",
        ];
        for stmt in ddl {
            sqlx::query(stmt)
                .execute(&self.pool)
                .await
                .map_err(|e| GsError::Store {
                    message: format!("MBTiles schema init failed: {e}"),
                })?;
        }
        sqlx::query("INSERT OR IGNORE INTO metadata (name, value) VALUES ('name', ?)")
            .bind(name)
            .execute(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("MBTiles metadata insert failed: {e}"),
            })?;
        sqlx::query("INSERT OR IGNORE INTO metadata (name, value) VALUES ('type', 'overlay')")
            .execute(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("MBTiles metadata insert failed: {e}"),
            })?;
        Ok(())
    }

    /// Count distinct deduplicated payloads currently stored in the `images` table (`TILE-14`).
    pub async fn distinct_image_count(&self) -> GsResult<u64> {
        let row = sqlx::query("SELECT COUNT(*) AS cnt FROM images")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("MBTiles count images failed: {e}"),
            })?;
        let cnt: i64 = row.get("cnt");
        Ok(cnt.max(0) as u64)
    }

    /// Count tile rows visible in the standard MBTiles 1.3 `tiles` view.
    pub async fn mbtiles_view_count(&self) -> GsResult<u64> {
        let row = sqlx::query("SELECT COUNT(*) AS cnt FROM tiles")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("MBTiles count tiles view failed: {e}"),
            })?;
        let cnt: i64 = row.get("cnt");
        Ok(cnt.max(0) as u64)
    }
}

#[async_trait]
impl TileBlobStore for MbtilesTileBackend {
    async fn get(&self, key: &TileCacheKey) -> GsResult<Option<StoredTile>> {
        let row = sqlx::query(
            "SELECT i.tile_data, c.content_type, c.etag, c.is_empty, c.last_modified_ms
             FROM gs_tile_cache c
             JOIN images i ON c.tile_id = i.tile_id
             WHERE c.layer_id = ? AND c.gridset = ? AND c.style = ?
               AND c.params_hash = ? AND c.format = ?
               AND c.z = ? AND c.x = ? AND c.y = ?",
        )
        .bind(key.layer_id.to_string())
        .bind(&key.gridset_name)
        .bind(&key.style_name)
        .bind(&key.params_hash)
        .bind(format_key_tag(key.format))
        .bind(i64::from(key.coord.z))
        .bind(i64::from(key.coord.x))
        .bind(i64::from(key.coord.y))
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("MBTiles get failed: {e}"),
        })?;

        let Some(row) = row else {
            return Ok(None);
        };
        let data: Vec<u8> = row.get("tile_data");
        let content_type: String = row.get("content_type");
        let etag: String = row.get("etag");
        let is_empty: i64 = row.get("is_empty");
        let ts_ms: i64 = row.get("last_modified_ms");
        let last_modified = Utc
            .timestamp_millis_opt(ts_ms)
            .single()
            .unwrap_or_else(Utc::now);

        Ok(Some(StoredTile {
            bytes: Bytes::from(data),
            content_type,
            etag,
            last_modified,
            is_empty: is_empty != 0,
        }))
    }

    async fn put(&self, key: &TileCacheKey, tile: &StoredTile) -> GsResult<u64> {
        let tile_id = sha256_hex(&tile.bytes);
        let insert_img =
            sqlx::query("INSERT OR IGNORE INTO images (tile_id, tile_data) VALUES (?, ?)")
                .bind(&tile_id)
                .bind(tile.bytes.as_ref())
                .execute(&self.pool)
                .await
                .map_err(|e| GsError::Store {
                    message: format!("MBTiles insert image failed: {e}"),
                })?;

        let newly_written_bytes = if insert_img.rows_affected() > 0 {
            tile.bytes.len() as u64
        } else {
            // Content-addressed dedup hit (identical or empty tile already stored once).
            64
        };

        sqlx::query(
            "INSERT OR REPLACE INTO gs_tile_cache (
                layer_id, gridset, style, params_hash, format, z, x, y,
                tile_id, content_type, etag, is_empty, size_bytes, last_modified_ms
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(key.layer_id.to_string())
        .bind(&key.gridset_name)
        .bind(&key.style_name)
        .bind(&key.params_hash)
        .bind(format_key_tag(key.format))
        .bind(i64::from(key.coord.z))
        .bind(i64::from(key.coord.x))
        .bind(i64::from(key.coord.y))
        .bind(&tile_id)
        .bind(&tile.content_type)
        .bind(&tile.etag)
        .bind(if tile.is_empty { 1i64 } else { 0i64 })
        .bind(tile.bytes.len() as i64)
        .bind(tile.last_modified.timestamp_millis())
        .execute(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("MBTiles upsert cache index failed: {e}"),
        })?;

        // Mirror into standard MBTiles 1.3 TMS `map` table (flipped Y).
        let tms = key.coord.flip_y();
        sqlx::query(
            "INSERT OR REPLACE INTO map (zoom_level, tile_column, tile_row, tile_id)
             VALUES (?, ?, ?, ?)",
        )
        .bind(i64::from(tms.z))
        .bind(i64::from(tms.x))
        .bind(i64::from(tms.y))
        .bind(&tile_id)
        .execute(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("MBTiles upsert map failed: {e}"),
        })?;

        Ok(newly_written_bytes)
    }

    async fn delete(&self, key: &TileCacheKey) -> GsResult<bool> {
        let res = sqlx::query(
            "DELETE FROM gs_tile_cache
             WHERE layer_id = ? AND gridset = ? AND style = ?
               AND params_hash = ? AND format = ?
               AND z = ? AND x = ? AND y = ?",
        )
        .bind(key.layer_id.to_string())
        .bind(&key.gridset_name)
        .bind(&key.style_name)
        .bind(&key.params_hash)
        .bind(format_key_tag(key.format))
        .bind(i64::from(key.coord.z))
        .bind(i64::from(key.coord.x))
        .bind(i64::from(key.coord.y))
        .execute(&self.pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("MBTiles delete failed: {e}"),
        })?;

        let tms = key.coord.flip_y();
        let _ = sqlx::query(
            "DELETE FROM map WHERE zoom_level = ? AND tile_column = ? AND tile_row = ?",
        )
        .bind(i64::from(tms.z))
        .bind(i64::from(tms.x))
        .bind(i64::from(tms.y))
        .execute(&self.pool)
        .await;

        Ok(res.rows_affected() > 0)
    }

    async fn delete_layer(&self, layer_id: LayerId) -> GsResult<u64> {
        let res = sqlx::query("DELETE FROM gs_tile_cache WHERE layer_id = ?")
            .bind(layer_id.to_string())
            .execute(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("MBTiles delete_layer failed: {e}"),
            })?;
        // Prune unreferenced blobs from images table.
        let _ = sqlx::query(
            "DELETE FROM images
             WHERE tile_id NOT IN (SELECT tile_id FROM gs_tile_cache)
               AND tile_id NOT IN (SELECT tile_id FROM map)",
        )
        .execute(&self.pool)
        .await;
        Ok(res.rows_affected())
    }

    async fn delete_range(
        &self,
        layer_id: LayerId,
        gridset_name: &str,
        style_name: Option<&str>,
        format: Option<RenderFormat>,
        z: u8,
        x_range: RangeInclusive<u32>,
        y_range: RangeInclusive<u32>,
    ) -> GsResult<u64> {
        let mut sql = String::from(
            "DELETE FROM gs_tile_cache
             WHERE layer_id = ? AND gridset = ? AND z = ?
               AND x >= ? AND x <= ? AND y >= ? AND y <= ?",
        );
        if style_name.is_some() {
            sql.push_str(" AND style = ?");
        }
        if format.is_some() {
            sql.push_str(" AND format = ?");
        }

        let mut query = sqlx::query(&sql)
            .bind(layer_id.to_string())
            .bind(gridset_name)
            .bind(i64::from(z))
            .bind(i64::from(*x_range.start()))
            .bind(i64::from(*x_range.end()))
            .bind(i64::from(*y_range.start()))
            .bind(i64::from(*y_range.end()));

        if let Some(style) = style_name {
            query = query.bind(style);
        }
        if let Some(fmt) = format {
            query = query.bind(format_key_tag(fmt));
        }

        let res = query
            .execute(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("MBTiles delete_range failed: {e}"),
            })?;
        Ok(res.rows_affected())
    }

    async fn total_bytes(&self) -> GsResult<u64> {
        let row = sqlx::query("SELECT COALESCE(SUM(LENGTH(tile_data)), 0) AS total FROM images")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("MBTiles total_bytes failed: {e}"),
            })?;
        let total: i64 = row.get("total");
        Ok(total.max(0) as u64)
    }
}

/// File extension corresponding to a [`RenderFormat`].
#[must_use]
pub const fn format_extension(format: RenderFormat) -> &'static str {
    match format {
        RenderFormat::Png => "png",
        RenderFormat::Png8 => "png8",
        RenderFormat::Jpeg { .. } => "jpg",
        RenderFormat::JpegPng { .. } => "jpn",
        RenderFormat::WebpLossless => "webp",
        RenderFormat::Gif => "gif",
        RenderFormat::GeoTiff => "tif",
        RenderFormat::Svg => "svg",
        RenderFormat::Mvt => "pbf",
    }
}

fn format_key_tag(format: RenderFormat) -> String {
    match format {
        RenderFormat::Png => "png".to_owned(),
        RenderFormat::Png8 => "png8".to_owned(),
        RenderFormat::Jpeg { quality } => format!("jpeg_q{quality}"),
        RenderFormat::JpegPng { quality } => format!("jpegpng_q{quality}"),
        RenderFormat::WebpLossless => "webp".to_owned(),
        RenderFormat::Gif => "gif".to_owned(),
        RenderFormat::GeoTiff => "tiff".to_owned(),
        RenderFormat::Svg => "svg".to_owned(),
        RenderFormat::Mvt => "mvt".to_owned(),
    }
}

fn infer_content_type(format: RenderFormat, bytes: &[u8]) -> String {
    if matches!(format, RenderFormat::JpegPng { .. }) {
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return "image/jpeg".to_owned();
        }
        return "image/png".to_owned();
    }
    format.mime_type().to_owned()
}

fn sanitize_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || out == "." || out == ".." {
        "default".to_owned()
    } else {
        out
    }
}

fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}
