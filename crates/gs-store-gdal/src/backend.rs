//! Safe backend abstraction separating GDAL/OGR dataset handles from thread-local pooling
//! and `gs-store-api` trait adapters (`GDAL-02`, `GDAL-03`, `GDAL-04`, `R9`).
//!
//! Notably, [`GdalDataset`] intentionally does **not** require `Send` or `Sync`, mirroring
//! the single-thread affinity constraint of native `GDALDatasetH` pointers (`R9`).

use crate::config::GdalRuntimeConfig;
use crate::driver_info::{standard_driver_catalog, GdalDriverDetails};
use crate::error::gdal_store_error;
use geo_types::Coord;
use gs_kernel::{BBox2D, GsError, GsResult};
use gs_store_api::{
    CoverageMetadata, DimensionSlice, Feature, FeatureSchema, FieldStats, NativeLayerMeta,
    RasterDataType, RasterPixelSample, RasterReadPlan, RasterSampleData, RasterTileBuffer,
    VectorQuery,
};
use parking_lot::RwLock;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};

/// Canonical specification for opening a GDAL/OGR dataset handle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatasetOpenSpec {
    pub uri: String,
    pub driver: Option<String>,
    pub open_options: BTreeMap<String, String>,
    pub subdataset: Option<String>,
    pub read_only: bool,
}

impl DatasetOpenSpec {
    /// Create a read-only open spec for `uri`.
    #[must_use]
    pub fn read_only(uri: impl Into<String>) -> Self {
        Self {
            uri: uri.into(),
            driver: None,
            open_options: BTreeMap::new(),
            subdataset: None,
            read_only: true,
        }
    }

    /// Produce a deterministic cache key used by [`crate::ThreadLocalDatasetPool`].
    #[must_use]
    pub fn cache_key(&self) -> String {
        let mut key = String::with_capacity(self.uri.len() + 64);
        key.push_str(if self.read_only { "ro|" } else { "rw|" });
        if let Some(drv) = &self.driver {
            key.push_str(&drv.to_ascii_uppercase());
        }
        key.push('|');
        key.push_str(&self.uri);
        if let Some(sds) = &self.subdataset {
            key.push_str("|sds=");
            key.push_str(sds);
        }
        for (k, v) in &self.open_options {
            key.push('|');
            key.push_str(k);
            key.push('=');
            key.push_str(v);
        }
        key
    }
}

/// Thread-confined GDAL/OGR dataset handle (`R9`).
///
/// Intentionally neither `Send` nor `Sync`: a handle opened inside
/// [`crate::ThreadLocalDatasetPool`] is statically guaranteed to remain on its owning OS thread.
pub trait GdalDataset: std::fmt::Debug {
    /// Original dataset URI or connection string.
    fn uri(&self) -> &str;

    /// Short name of the GDAL/OGR driver that opened this dataset.
    fn driver_name(&self) -> &str;

    /// Lightweight validity check before reusing a pooled handle.
    fn is_valid(&self) -> bool {
        true
    }

    /// Inspect static raster coverage metadata (`GDAL-02`).
    fn coverage_metadata(&self) -> GsResult<CoverageMetadata>;

    /// Read a windowed raster tile buffer using an optional selected overview level (`GDAL-02`).
    fn read_raster_window(
        &self,
        plan: &RasterReadPlan,
        overview_level: Option<usize>,
    ) -> GsResult<RasterTileBuffer>;

    /// Sample exact pixel values at a native CRS coordinate (`GDAL-02`).
    fn sample_raster_point(
        &self,
        coord: Coord<f64>,
        dimensions: &DimensionSlice,
    ) -> GsResult<Option<RasterPixelSample>>;

    /// Enumerate OGR vector layers exposed by this dataset (`GDAL-03`).
    fn list_vector_layers(&self) -> GsResult<Vec<NativeLayerMeta>>;

    /// Describe the schema of one OGR vector layer (`GDAL-03`).
    fn vector_layer_schema(&self, layer_name: &str) -> GsResult<FeatureSchema>;

    /// Read vector features matching `query` (`GDAL-03`).
    fn read_vector_features(&self, query: &VectorQuery) -> GsResult<Vec<Feature>>;

    /// Count vector features matching `query`.
    fn count_vector_features(&self, query: &VectorQuery) -> GsResult<u64>;

    /// Compute the bounding box of vector features matching `query`.
    fn vector_bounds(&self, query: &VectorQuery) -> GsResult<Option<BBox2D>>;

    /// Optional field statistics for dynamic style classification (`SAPI-14`).
    fn field_stats(&self, _layer_name: &str, _field: &str) -> GsResult<Option<FieldStats>> {
        Ok(None)
    }
}

/// Thread-safe factory backend capable of enumerating GDAL/OGR drivers and opening
/// thread-local [`GdalDataset`] handles (`GDAL-01`..`GDAL-07`).
pub trait GdalDriverBackend: Send + Sync + std::fmt::Debug + 'static {
    /// Diagnostic identifier for this backend provider.
    fn backend_name(&self) -> &'static str;

    /// Reported GDAL library or adapter version string.
    fn gdal_version(&self) -> String;

    /// Apply GDAL CPL runtime options (e.g. `GDAL_CACHEMAX`, `GDAL_NUM_THREADS`, `GDAL-07`).
    fn apply_config(&self, config: &GdalRuntimeConfig) -> GsResult<()>;

    /// Enumerate available GDAL/OGR drivers (`GDAL-06`).
    fn enumerate_drivers(&self) -> GsResult<Vec<GdalDriverDetails>>;

    /// Open a new thread-local [`GdalDataset`] handle on the calling worker thread (`R9`).
    fn open_dataset(
        &self,
        spec: &DatasetOpenSpec,
        config: &GdalRuntimeConfig,
    ) -> GsResult<Box<dyn GdalDataset>>;
}

/// Default `gdal-ext` adapter backend advertising the standard GDAL 3.x driver catalog
/// without hard-linking a system `libgdal` shared library.
///
/// Deployments linking native GDAL bindings or isolated worker subprocesses inject their
/// concrete [`GdalDriverBackend`] implementation into [`crate::ThreadLocalDatasetPool`].
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultGdalBackend;

impl GdalDriverBackend for DefaultGdalBackend {
    fn backend_name(&self) -> &'static str {
        "gdal-ext-adapter"
    }

    fn gdal_version(&self) -> String {
        format!("gdal-ext-adapter/{}", env!("CARGO_PKG_VERSION"))
    }

    fn apply_config(&self, config: &GdalRuntimeConfig) -> GsResult<()> {
        config.validate()?;
        let effective = config.effective_gdal_options();
        tracing::debug!(
            option_count = effective.len(),
            execution_mode = ?config.execution_mode,
            "applied GDAL runtime options to adapter backend"
        );
        Ok(())
    }

    fn enumerate_drivers(&self) -> GsResult<Vec<GdalDriverDetails>> {
        Ok(standard_driver_catalog())
    }

    fn open_dataset(
        &self,
        spec: &DatasetOpenSpec,
        config: &GdalRuntimeConfig,
    ) -> GsResult<Box<dyn GdalDataset>> {
        if let Some(driver) = spec
            .driver
            .as_deref()
            .filter(|d| !config.is_driver_permitted(d))
        {
            return Err(GsError::Forbidden {
                message: format!("GDAL/OGR driver '{driver}' is blocked by runtime driver policy"),
            });
        }
        Err(gdal_store_error(format!(
            "cannot open '{}' with DefaultGdalBackend: no native libgdal provider or worker \
             transport is bound in this environment (configure worker_process IPC or bind a \
             native GdalDriverBackend implementation)",
            spec.uri
        )))
    }
}

/// In-memory raster dataset fixture for deterministic `gdal-ext` adapter & pool verification.
#[derive(Debug, Clone)]
pub struct MemoryRasterFixture {
    pub driver_name: String,
    pub metadata: CoverageMetadata,
    pub fill_value: f64,
}

/// In-memory vector layer fixture for deterministic `gdal-ext` OGR adapter verification.
#[derive(Debug, Clone)]
pub struct MemoryVectorLayerFixture {
    pub meta: NativeLayerMeta,
    pub schema: FeatureSchema,
    pub features: Vec<Feature>,
}

/// In-memory vector dataset fixture containing one or more OGR layers.
#[derive(Debug, Clone)]
pub struct MemoryVectorFixture {
    pub driver_name: String,
    pub layers: Vec<MemoryVectorLayerFixture>,
}

#[derive(Debug, Clone)]
enum MemoryDatasetContent {
    Raster(Box<MemoryRasterFixture>),
    Vector(MemoryVectorFixture),
    PanicOnRead(String),
}

/// Clean-room in-memory [`GdalDriverBackend`] for testing `ThreadLocalDatasetPool`,
/// `GdalCoverageReader`, `OgrVectorStore`, and `StoreFactory` without requiring native `libgdal`.
#[derive(Debug, Default)]
pub struct MemoryGdalBackend {
    datasets: RwLock<HashMap<String, MemoryDatasetContent>>,
    drivers: RwLock<Vec<GdalDriverDetails>>,
    applied_options: RwLock<BTreeMap<String, String>>,
    open_calls: AtomicU64,
}

impl MemoryGdalBackend {
    /// Construct a new empty [`MemoryGdalBackend`] pre-populated with the standard driver catalog.
    #[must_use]
    pub fn new() -> Self {
        Self {
            datasets: RwLock::new(HashMap::new()),
            drivers: RwLock::new(standard_driver_catalog()),
            applied_options: RwLock::new(BTreeMap::new()),
            open_calls: AtomicU64::new(0),
        }
    }

    /// Register a synthetic raster dataset at `uri`.
    pub fn insert_raster(&self, uri: impl Into<String>, fixture: MemoryRasterFixture) {
        self.datasets
            .write()
            .insert(uri.into(), MemoryDatasetContent::Raster(Box::new(fixture)));
    }

    /// Register a synthetic vector dataset at `uri`.
    pub fn insert_vector(&self, uri: impl Into<String>, fixture: MemoryVectorFixture) {
        self.datasets
            .write()
            .insert(uri.into(), MemoryDatasetContent::Vector(fixture));
    }

    /// Register a faulty dataset whose read methods intentionally panic (for panic-isolation tests).
    pub fn insert_panicking(&self, uri: impl Into<String>, panic_message: impl Into<String>) {
        self.datasets.write().insert(
            uri.into(),
            MemoryDatasetContent::PanicOnRead(panic_message.into()),
        );
    }

    /// Total number of `open_dataset` invocations observed across all threads.
    #[must_use]
    pub fn open_count(&self) -> u64 {
        self.open_calls.load(Ordering::Relaxed)
    }

    /// Snapshot of the last applied GDAL CPL options map.
    #[must_use]
    pub fn last_applied_options(&self) -> BTreeMap<String, String> {
        self.applied_options.read().clone()
    }
}

#[derive(Debug)]
struct MemoryDatasetHandle {
    uri: String,
    content: MemoryDatasetContent,
    // Phantom marker documenting intentional !Send / !Sync thread affinity (R9).
    _not_send_sync: std::marker::PhantomData<*const ()>,
}

impl GdalDataset for MemoryDatasetHandle {
    fn uri(&self) -> &str {
        &self.uri
    }

    fn driver_name(&self) -> &str {
        match &self.content {
            MemoryDatasetContent::Raster(r) => &r.driver_name,
            MemoryDatasetContent::Vector(v) => &v.driver_name,
            MemoryDatasetContent::PanicOnRead(_) => "PANIC_TEST",
        }
    }

    fn coverage_metadata(&self) -> GsResult<CoverageMetadata> {
        match &self.content {
            MemoryDatasetContent::Raster(r) => Ok(r.metadata.clone()),
            MemoryDatasetContent::Vector(_) => Err(gdal_store_error(format!(
                "dataset '{}' is a vector dataset, not a raster coverage",
                self.uri
            ))),
            MemoryDatasetContent::PanicOnRead(msg) => panic!("{msg}"),
        }
    }

    fn read_raster_window(
        &self,
        plan: &RasterReadPlan,
        _overview_level: Option<usize>,
    ) -> GsResult<RasterTileBuffer> {
        match &self.content {
            MemoryDatasetContent::Raster(r) => {
                let band_indices: Vec<usize> = match &plan.bands {
                    Some(b) => b.clone(),
                    None => (0..r.metadata.bands.len()).collect(),
                };
                if band_indices.is_empty() {
                    return Err(GsError::invalid_param(
                        "bands",
                        "at least one raster band must be selected",
                    ));
                }
                for &idx in &band_indices {
                    if idx >= r.metadata.bands.len() {
                        return Err(GsError::invalid_param(
                            "bands",
                            format!(
                                "band index {idx} out of range (coverage has {} bands)",
                                r.metadata.bands.len()
                            ),
                        ));
                    }
                }
                let band_count = band_indices.len();
                let pixel_count = (plan.out_width as usize)
                    .checked_mul(plan.out_height as usize)
                    .ok_or_else(|| gdal_store_error("requested raster window overflows usize"))?;
                let sample_count = pixel_count
                    .checked_mul(band_count)
                    .ok_or_else(|| gdal_store_error("requested raster samples overflow usize"))?;
                let first_dt = r
                    .metadata
                    .bands
                    .get(band_indices[0])
                    .map_or(RasterDataType::Float32, |b| b.data_type);
                let nodata: Vec<Option<f64>> = band_indices
                    .iter()
                    .map(|&idx| r.metadata.bands.get(idx).and_then(|b| b.nodata))
                    .collect();

                let data = match first_dt {
                    RasterDataType::UInt8 => RasterSampleData::U8(vec![
                        r.fill_value.clamp(0.0, 255.0)
                            as u8;
                        sample_count
                    ]),
                    RasterDataType::Int8 => RasterSampleData::I8(vec![
                        r.fill_value.clamp(-128.0, 127.0)
                            as i8;
                        sample_count
                    ]),
                    RasterDataType::UInt16 => RasterSampleData::U16(vec![
                        r.fill_value.clamp(0.0, 65535.0)
                            as u16;
                        sample_count
                    ]),
                    RasterDataType::Int16 => RasterSampleData::I16(vec![
                        r.fill_value.clamp(f64::from(i16::MIN), f64::from(i16::MAX))
                            as i16;
                        sample_count
                    ]),
                    RasterDataType::UInt32 => RasterSampleData::U32(vec![
                        r.fill_value.clamp(0.0, f64::from(u32::MAX))
                            as u32;
                        sample_count
                    ]),
                    RasterDataType::Int32 => RasterSampleData::I32(vec![
                        r.fill_value.clamp(f64::from(i32::MIN), f64::from(i32::MAX))
                            as i32;
                        sample_count
                    ]),
                    RasterDataType::Float32 => {
                        RasterSampleData::F32(vec![r.fill_value as f32; sample_count])
                    }
                    RasterDataType::Float64 => {
                        RasterSampleData::F64(vec![r.fill_value; sample_count])
                    }
                };

                Ok(RasterTileBuffer {
                    width: plan.out_width,
                    height: plan.out_height,
                    band_count,
                    bounds: plan.bbox,
                    crs: plan
                        .target_crs
                        .clone()
                        .unwrap_or_else(|| r.metadata.crs.clone()),
                    nodata,
                    data,
                    alpha_mask: None,
                })
            }
            MemoryDatasetContent::Vector(_) => Err(gdal_store_error(format!(
                "dataset '{}' is not a raster coverage",
                self.uri
            ))),
            MemoryDatasetContent::PanicOnRead(msg) => panic!("{msg}"),
        }
    }

    fn sample_raster_point(
        &self,
        coord: Coord<f64>,
        _dimensions: &DimensionSlice,
    ) -> GsResult<Option<RasterPixelSample>> {
        match &self.content {
            MemoryDatasetContent::Raster(r) => {
                let b = r.metadata.bounds;
                if coord.x < b.min_x || coord.x > b.max_x || coord.y < b.min_y || coord.y > b.max_y
                {
                    return Ok(None);
                }
                let col_f = ((coord.x - b.min_x) / b.width().max(f64::EPSILON))
                    * f64::from(r.metadata.width);
                let row_f = ((b.max_y - coord.y) / b.height().max(f64::EPSILON))
                    * f64::from(r.metadata.height);
                let col = (col_f.floor().max(0.0) as u32).min(r.metadata.width.saturating_sub(1));
                let row = (row_f.floor().max(0.0) as u32).min(r.metadata.height.saturating_sub(1));
                let band_names = r
                    .metadata
                    .bands
                    .iter()
                    .map(|band| band.name.clone())
                    .collect();
                let values = r
                    .metadata
                    .bands
                    .iter()
                    .map(|band| {
                        if band
                            .nodata
                            .is_some_and(|nd| (r.fill_value - nd).abs() <= f64::EPSILON)
                        {
                            None
                        } else {
                            Some(r.fill_value)
                        }
                    })
                    .collect();
                Ok(Some(RasterPixelSample {
                    coord,
                    col,
                    row,
                    band_names,
                    values,
                    rat_attributes: None,
                }))
            }
            MemoryDatasetContent::Vector(_) => Err(gdal_store_error(format!(
                "dataset '{}' is not a raster coverage",
                self.uri
            ))),
            MemoryDatasetContent::PanicOnRead(msg) => panic!("{msg}"),
        }
    }

    fn list_vector_layers(&self) -> GsResult<Vec<NativeLayerMeta>> {
        match &self.content {
            MemoryDatasetContent::Vector(v) => {
                Ok(v.layers.iter().map(|layer| layer.meta.clone()).collect())
            }
            MemoryDatasetContent::Raster(_) => Err(gdal_store_error(format!(
                "dataset '{}' is a raster dataset, not an OGR vector store",
                self.uri
            ))),
            MemoryDatasetContent::PanicOnRead(msg) => panic!("{msg}"),
        }
    }

    fn vector_layer_schema(&self, layer_name: &str) -> GsResult<FeatureSchema> {
        match &self.content {
            MemoryDatasetContent::Vector(v) => v
                .layers
                .iter()
                .find(|l| l.schema.native_name == layer_name)
                .map(|l| l.schema.clone())
                .ok_or_else(|| GsError::not_found("ogr_layer", layer_name)),
            MemoryDatasetContent::Raster(_) => Err(gdal_store_error(format!(
                "dataset '{}' is not an OGR vector store",
                self.uri
            ))),
            MemoryDatasetContent::PanicOnRead(msg) => panic!("{msg}"),
        }
    }

    fn read_vector_features(&self, query: &VectorQuery) -> GsResult<Vec<Feature>> {
        let layer = self.find_vector_layer(&query.native_name)?;
        let filtered = filter_memory_features(&layer.features, query);
        Ok(filtered)
    }

    fn count_vector_features(&self, query: &VectorQuery) -> GsResult<u64> {
        let layer = self.find_vector_layer(&query.native_name)?;
        let filtered = filter_memory_features(&layer.features, query);
        Ok(filtered.len() as u64)
    }

    fn vector_bounds(&self, query: &VectorQuery) -> GsResult<Option<BBox2D>> {
        let layer = self.find_vector_layer(&query.native_name)?;
        let filtered = filter_memory_features(&layer.features, query);
        let mut acc: Option<BBox2D> = None;
        for feat in &filtered {
            if let Some(fb) = feat.bbox() {
                acc = Some(match acc {
                    Some(cur) => cur.union(&fb),
                    None => fb,
                });
            }
        }
        Ok(acc)
    }

    fn field_stats(&self, layer_name: &str, field: &str) -> GsResult<Option<FieldStats>> {
        let layer = self.find_vector_layer(layer_name)?;
        if layer.schema.field(field).is_none() {
            return Err(GsError::not_found("field", field));
        }
        let mut count = 0u64;
        let mut null_count = 0u64;
        let mut min_val: Option<f64> = None;
        let mut max_val: Option<f64> = None;
        let mut sum = 0.0_f64;
        let mut numeric_count = 0u64;
        let mut distinct = Vec::new();

        for feat in &layer.features {
            count += 1;
            match feat.get(field) {
                None => null_count += 1,
                Some(val) if val.is_null() => null_count += 1,
                Some(val) => {
                    if let Some(num) = val.as_f64() {
                        min_val = Some(min_val.map_or(num, |m| m.min(num)));
                        max_val = Some(max_val.map_or(num, |m| m.max(num)));
                        sum += num;
                        numeric_count += 1;
                    }
                    let jv = val.to_json_value();
                    if distinct.len() < 128 && !distinct.contains(&jv) {
                        distinct.push(jv);
                    }
                }
            }
        }

        let mean = if numeric_count > 0 {
            Some(sum / (numeric_count as f64))
        } else {
            None
        };

        Ok(Some(FieldStats {
            field_name: field.to_owned(),
            count,
            null_count,
            min: min_val,
            max: max_val,
            mean,
            stddev: None,
            distinct_values: distinct,
        }))
    }
}

impl MemoryDatasetHandle {
    fn find_vector_layer(&self, layer_name: &str) -> GsResult<&MemoryVectorLayerFixture> {
        match &self.content {
            MemoryDatasetContent::Vector(v) => v
                .layers
                .iter()
                .find(|l| l.schema.native_name == layer_name)
                .ok_or_else(|| GsError::not_found("ogr_layer", layer_name)),
            MemoryDatasetContent::Raster(_) => Err(gdal_store_error(format!(
                "dataset '{}' is not an OGR vector store",
                self.uri
            ))),
            MemoryDatasetContent::PanicOnRead(msg) => panic!("{msg}"),
        }
    }
}

fn filter_memory_features(features: &[Feature], query: &VectorQuery) -> Vec<Feature> {
    features
        .iter()
        .filter(|feat| match query.bbox {
            Some(req_bbox) => feat.bbox().is_some_and(|fb| fb.intersects(&req_bbox)),
            None => true,
        })
        .cloned()
        .collect()
}

impl GdalDriverBackend for MemoryGdalBackend {
    fn backend_name(&self) -> &'static str {
        "memory-gdal-test-backend"
    }

    fn gdal_version(&self) -> String {
        "GDAL 3.9.0-memory-adapter".to_owned()
    }

    fn apply_config(&self, config: &GdalRuntimeConfig) -> GsResult<()> {
        config.validate()?;
        *self.applied_options.write() = config.effective_gdal_options();
        Ok(())
    }

    fn enumerate_drivers(&self) -> GsResult<Vec<GdalDriverDetails>> {
        Ok(self.drivers.read().clone())
    }

    fn open_dataset(
        &self,
        spec: &DatasetOpenSpec,
        config: &GdalRuntimeConfig,
    ) -> GsResult<Box<dyn GdalDataset>> {
        if let Some(drv) = spec
            .driver
            .as_deref()
            .filter(|d| !config.is_driver_permitted(d))
        {
            return Err(GsError::Forbidden {
                message: format!("GDAL/OGR driver '{drv}' is blocked by runtime driver policy"),
            });
        }
        let content = self
            .datasets
            .read()
            .get(&spec.uri)
            .cloned()
            .ok_or_else(|| GsError::not_found("gdal_dataset", &spec.uri))?;

        let drv_name = match &content {
            MemoryDatasetContent::Raster(r) => r.driver_name.as_str(),
            MemoryDatasetContent::Vector(v) => v.driver_name.as_str(),
            MemoryDatasetContent::PanicOnRead(_) => "PANIC_TEST",
        };
        if !config.is_driver_permitted(drv_name) {
            return Err(GsError::Forbidden {
                message: format!(
                    "GDAL/OGR driver '{drv_name}' for '{}' is blocked by runtime driver policy",
                    spec.uri
                ),
            });
        }

        self.open_calls.fetch_add(1, Ordering::Relaxed);
        Ok(Box::new(MemoryDatasetHandle {
            uri: spec.uri.clone(),
            content,
            _not_send_sync: std::marker::PhantomData,
        }))
    }
}
