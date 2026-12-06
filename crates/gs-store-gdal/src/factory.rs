//! GDAL/OGR [`StoreFactory`] implementations, JSON Schema 2020-12 parameter descriptors,
//! and registry registration helpers (`SAPI-11`, `SAPI-12`, `GDAL-01`..`GDAL-03`).

#[cfg(feature = "gdal-ext")]
use crate::backend::{DatasetOpenSpec, DefaultGdalBackend};
use crate::config::{
    validate_driver_name, validate_gdal_option_pair, GdalExtensionConfig, GdalRuntimeConfig,
};
#[cfg(not(feature = "gdal-ext"))]
use crate::error::gdal_disabled_error;
#[cfg(feature = "gdal-ext")]
use crate::error::gdal_runtime_disabled_error;
#[cfg(feature = "gdal-ext")]
use crate::ipc::WorkerProcessClient;
#[cfg(feature = "gdal-ext")]
use crate::pool::ThreadLocalDatasetPool;
#[cfg(feature = "gdal-ext")]
use crate::raster::GdalCoverageReader;
#[cfg(feature = "gdal-ext")]
use crate::vector::OgrVectorStore;
use async_trait::async_trait;
use gs_crs::CrsRef;
use gs_kernel::{GsError, GsResult, RequestContext};
use gs_store_api::{
    ConnectionTestResult, JsonSchemaParamBuilder, OverviewPolicy, ParamFieldDescriptor,
    ResamplingMethod, StoreCapabilities, StoreFactory, StoreFactoryDescriptor,
    StoreFactoryRegistry, StoreHandle, StoreKind,
};
#[cfg(feature = "gdal-ext")]
use gs_store_api::{CoverageReader, VectorStore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
#[cfg(feature = "gdal-ext")]
use std::time::Instant;

/// Canonical store type identifiers registered by `gs-store-gdal`.
pub mod store_types {
    /// GDAL raster coverage store (`GDAL-02`).
    pub const GDAL_RASTER: &str = "gdal_raster";
    /// OGR vector feature store (`GDAL-03`).
    pub const OGR_VECTOR: &str = "ogr_vector";
}

/// Validated connection parameters for a GDAL raster coverage store (`GDAL-02`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GdalRasterParams {
    pub uri: String,
    pub driver: Option<String>,
    pub subdataset: Option<String>,
    pub open_options: BTreeMap<String, String>,
    pub overview_policy: OverviewPolicy,
    pub resampling: ResamplingMethod,
    pub declared_crs: Option<CrsRef>,
    pub auth_token: Option<String>,
}

impl GdalRasterParams {
    const ALLOWED_KEYS: &'static [&'static str] = &[
        "uri",
        "driver",
        "subdataset",
        "open_options",
        "overview_policy",
        "resampling",
        "declared_crs",
        "auth_token",
    ];

    /// Parse and validate connection parameters from a JSON object.
    pub fn from_json(params: &Value) -> GsResult<Self> {
        let map = params.as_object().ok_or_else(|| {
            GsError::invalid_param("params", "GDAL raster parameters must be a JSON object")
        })?;
        reject_unknown_keys(map, Self::ALLOWED_KEYS)?;

        let uri = parse_required_uri(map)?;
        let driver = parse_optional_driver(map)?;
        let subdataset = parse_optional_safe_string(map, "subdataset")?;
        let open_options = parse_open_options(map)?;
        let overview_policy = parse_overview_policy(map)?;
        let resampling = parse_resampling(map)?;
        let declared_crs = match parse_optional_safe_string(map, "declared_crs")? {
            Some(raw) => Some(CrsRef::parse(&raw)?),
            None => None,
        };
        let auth_token = parse_optional_safe_string(map, "auth_token")?;

        Ok(Self {
            uri,
            driver,
            subdataset,
            open_options,
            overview_policy,
            resampling,
            declared_crs,
            auth_token,
        })
    }

    /// Convert validated parameters into a [`DatasetOpenSpec`].
    #[cfg(feature = "gdal-ext")]
    #[must_use]
    pub fn to_open_spec(&self) -> DatasetOpenSpec {
        DatasetOpenSpec {
            uri: self.uri.clone(),
            driver: self.driver.clone(),
            open_options: self.open_options.clone(),
            subdataset: self.subdataset.clone(),
            read_only: true,
        }
    }
}

/// Validated connection parameters for an OGR vector feature store (`GDAL-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OgrVectorParams {
    pub uri: String,
    pub driver: Option<String>,
    pub layer: Option<String>,
    pub open_options: BTreeMap<String, String>,
    pub sql_dialect: String,
    pub charset: Option<String>,
    pub connection_password: Option<String>,
}

impl OgrVectorParams {
    const ALLOWED_KEYS: &'static [&'static str] = &[
        "uri",
        "driver",
        "layer",
        "open_options",
        "sql_dialect",
        "charset",
        "connection_password",
    ];

    /// Parse and validate connection parameters from a JSON object.
    pub fn from_json(params: &Value) -> GsResult<Self> {
        let map = params.as_object().ok_or_else(|| {
            GsError::invalid_param("params", "OGR vector parameters must be a JSON object")
        })?;
        reject_unknown_keys(map, Self::ALLOWED_KEYS)?;

        let uri = parse_required_uri(map)?;
        let driver = parse_optional_driver(map)?;
        let layer = parse_optional_safe_string(map, "layer")?;
        let open_options = parse_open_options(map)?;
        let sql_dialect = match parse_optional_safe_string(map, "sql_dialect")? {
            Some(raw) => {
                let upper = raw.to_ascii_uppercase();
                match upper.as_str() {
                    "OGRSQL" | "SQLITE" => upper,
                    _ => {
                        return Err(GsError::invalid_param(
                            "sql_dialect",
                            format!(
                                "unsupported OGR SQL dialect '{raw}' (expected OGRSQL or SQLITE)"
                            ),
                        ));
                    }
                }
            }
            None => "OGRSQL".to_owned(),
        };
        let charset = parse_optional_safe_string(map, "charset")?;
        let connection_password = parse_optional_safe_string(map, "connection_password")?;

        Ok(Self {
            uri,
            driver,
            layer,
            open_options,
            sql_dialect,
            charset,
            connection_password,
        })
    }

    /// Convert validated parameters into a [`DatasetOpenSpec`].
    #[cfg(feature = "gdal-ext")]
    #[must_use]
    pub fn to_open_spec(&self) -> DatasetOpenSpec {
        DatasetOpenSpec {
            uri: self.uri.clone(),
            driver: self.driver.clone(),
            open_options: self.open_options.clone(),
            subdataset: None,
            read_only: true,
        }
    }
}

/// Build the JSON Schema 2020-12 [`StoreFactoryDescriptor`] for GDAL raster stores (`SAPI-11`).
#[must_use]
pub fn gdal_raster_factory_descriptor() -> StoreFactoryDescriptor {
    let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("GDAL Raster Coverage Store")
        .field(ParamFieldDescriptor {
            name: "uri".into(),
            title: "Dataset URI / Path".into(),
            description: "Local path, GDAL VSI URI (/vsicurl/, /vsis3/), or subdataset string (NETCDF:..., HDF5:...)."
                .into(),
            json_type: "string".into(),
            required: true,
            secret: false,
            default_value: None,
            enum_values: Vec::new(),
        })
        .field(ParamFieldDescriptor {
            name: "driver".into(),
            title: "GDAL Driver".into(),
            description: "Optional explicit GDAL raster driver short name (e.g. GTiff, HFA, JP2OpenJPEG, netCDF, HDF5, VRT)."
                .into(),
            json_type: "string".into(),
            required: false,
            secret: false,
            default_value: None,
            enum_values: Vec::new(),
        })
        .field(ParamFieldDescriptor {
            name: "subdataset".into(),
            title: "Subdataset Selector".into(),
            description: "Optional subdataset identifier for multi-dataset containers (NetCDF, HDF5, GRIB)."
                .into(),
            json_type: "string".into(),
            required: false,
            secret: false,
            default_value: None,
            enum_values: Vec::new(),
        })
        .field(ParamFieldDescriptor {
            name: "open_options".into(),
            title: "Driver Open Options".into(),
            description: "Optional map of GDAL driver open options (KEY -> VALUE).".into(),
            json_type: "object".into(),
            required: false,
            secret: false,
            default_value: Some(json!({})),
            enum_values: Vec::new(),
        })
        .field(ParamFieldDescriptor {
            name: "overview_policy".into(),
            title: "Overview Selection Policy".into(),
            description: "Pyramid overview selection strategy for WMS/WCS reads.".into(),
            json_type: "string".into(),
            required: false,
            secret: false,
            default_value: Some(json!("auto")),
            enum_values: vec![
                json!("auto"),
                json!("quality"),
                json!("speed"),
                json!("nearest"),
                json!("none"),
            ],
        })
        .field(ParamFieldDescriptor {
            name: "resampling".into(),
            title: "Resampling Method".into(),
            description: "Default raster resampling kernel.".into(),
            json_type: "string".into(),
            required: false,
            secret: false,
            default_value: Some(json!("bilinear")),
            enum_values: vec![json!("nearest"), json!("bilinear"), json!("bicubic")],
        })
        .field(ParamFieldDescriptor {
            name: "declared_crs".into(),
            title: "Declared CRS Override".into(),
            description: "Optional CRS identifier (e.g. EPSG:4326) overriding missing or custom dataset SRS."
                .into(),
            json_type: "string".into(),
            required: false,
            secret: false,
            default_value: None,
            enum_values: Vec::new(),
        })
        .field(ParamFieldDescriptor {
            name: "auth_token".into(),
            title: "Remote Auth Token".into(),
            description: "Optional bearer/API credential for authenticated /vsicurl/ or cloud VSI endpoints."
                .into(),
            json_type: "string".into(),
            required: false,
            secret: true,
            default_value: None,
            enum_values: Vec::new(),
        })
        .build();

    let status_note = if cfg!(feature = "gdal-ext") {
        "Read legacy and scientific raster formats via GDAL (gdal-ext enabled)."
    } else {
        "Read legacy and scientific raster formats via GDAL (disabled in this build; rebuild with --features gdal-ext)."
    };

    StoreFactoryDescriptor {
        type_id: store_types::GDAL_RASTER.to_owned(),
        display_name: "GDAL Raster Coverage (Optional Extension)".to_owned(),
        description: status_note.to_owned(),
        kind: StoreKind::Raster,
        capabilities: StoreCapabilities {
            raster_overviews: true,
            dimensions: true,
            ..StoreCapabilities::default()
        },
        param_schema,
        secret_fields,
        file_extensions: vec![
            ".img".into(),
            ".ecw".into(),
            ".sid".into(),
            ".jp2".into(),
            ".j2k".into(),
            ".nc".into(),
            ".nc4".into(),
            ".hdf".into(),
            ".h5".into(),
            ".he5".into(),
            ".vrt".into(),
            ".hdr".into(),
            ".bil".into(),
            ".bip".into(),
            ".bsq".into(),
            ".dem".into(),
            ".grb".into(),
            ".grib2".into(),
            ".nitf".into(),
        ],
    }
}

/// Build the JSON Schema 2020-12 [`StoreFactoryDescriptor`] for OGR vector stores (`SAPI-11`).
#[must_use]
pub fn ogr_vector_factory_descriptor() -> StoreFactoryDescriptor {
    let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("OGR Vector Data Store")
        .field(ParamFieldDescriptor {
            name: "uri".into(),
            title: "Dataset URI / Connection String".into(),
            description: "FileGDB (.gdb), MapInfo (.tab/.mif), DXF, KML/KMZ, GML, or OGR database connection string."
                .into(),
            json_type: "string".into(),
            required: true,
            secret: false,
            default_value: None,
            enum_values: Vec::new(),
        })
        .field(ParamFieldDescriptor {
            name: "driver".into(),
            title: "OGR Driver".into(),
            description: "Optional explicit OGR vector driver short name (e.g. OpenFileGDB, MapInfo File, DXF, LIBKML, GML)."
                .into(),
            json_type: "string".into(),
            required: false,
            secret: false,
            default_value: None,
            enum_values: Vec::new(),
        })
        .field(ParamFieldDescriptor {
            name: "layer".into(),
            title: "Layer Filter".into(),
            description: "Optional single OGR layer name to expose; omit to publish all native layers."
                .into(),
            json_type: "string".into(),
            required: false,
            secret: false,
            default_value: None,
            enum_values: Vec::new(),
        })
        .field(ParamFieldDescriptor {
            name: "open_options".into(),
            title: "OGR Open Options".into(),
            description: "Optional map of OGR driver open options (KEY -> VALUE).".into(),
            json_type: "object".into(),
            required: false,
            secret: false,
            default_value: Some(json!({})),
            enum_values: Vec::new(),
        })
        .field(ParamFieldDescriptor {
            name: "sql_dialect".into(),
            title: "OGR SQL Dialect".into(),
            description: "SQL dialect used for OGR attribute/spatial filter pushdown.".into(),
            json_type: "string".into(),
            required: false,
            secret: false,
            default_value: Some(json!("OGRSQL")),
            enum_values: vec![json!("OGRSQL"), json!("SQLITE")],
        })
        .field(ParamFieldDescriptor {
            name: "charset".into(),
            title: "Character Encoding".into(),
            description: "Optional legacy character encoding hint (e.g. UTF-8, GB18030).".into(),
            json_type: "string".into(),
            required: false,
            secret: false,
            default_value: None,
            enum_values: Vec::new(),
        })
        .field(ParamFieldDescriptor {
            name: "connection_password".into(),
            title: "Connection Password".into(),
            description: "Optional password for authenticated OGR database connectors (e.g. Oracle OCI, MSSQLSpatial)."
                .into(),
            json_type: "string".into(),
            required: false,
            secret: true,
            default_value: None,
            enum_values: Vec::new(),
        })
        .build();

    let status_note = if cfg!(feature = "gdal-ext") {
        "Read legacy vector formats via OGR (gdal-ext enabled)."
    } else {
        "Read legacy vector formats via OGR (disabled in this build; rebuild with --features gdal-ext)."
    };

    StoreFactoryDescriptor {
        type_id: store_types::OGR_VECTOR.to_owned(),
        display_name: "OGR Vector Store (Optional Extension)".to_owned(),
        description: status_note.to_owned(),
        kind: StoreKind::Vector,
        capabilities: StoreCapabilities {
            filter_pushdown: true,
            spatial_filter_pushdown: true,
            sort_pushdown: false,
            pagination_pushdown: true,
            fast_count: true,
            simplify_pushdown: false,
            native_mvt: false,
            transactions: false,
            sql_views: false,
            raster_overviews: false,
            dimensions: false,
        },
        param_schema,
        secret_fields,
        file_extensions: vec![
            ".gdb".into(),
            ".tab".into(),
            ".mif".into(),
            ".mid".into(),
            ".dxf".into(),
            ".kml".into(),
            ".kmz".into(),
            ".gml".into(),
            ".dgn".into(),
            ".gpx".into(),
            ".e00".into(),
        ],
    }
}

#[cfg(feature = "gdal-ext")]
#[derive(Debug, Clone)]
enum FactoryExecutionTarget {
    Pool(Arc<ThreadLocalDatasetPool>),
    Worker(Arc<WorkerProcessClient>),
}

/// [`StoreFactory`] implementation for GDAL raster coverage stores (`GDAL-02`).
#[derive(Debug, Clone)]
pub struct GdalRasterStoreFactory {
    config: GdalRuntimeConfig,
    #[cfg(feature = "gdal-ext")]
    target: FactoryExecutionTarget,
}

impl GdalRasterStoreFactory {
    /// Construct a raster factory using the provided validated runtime configuration.
    #[cfg(not(feature = "gdal-ext"))]
    pub fn new(config: GdalRuntimeConfig) -> GsResult<Self> {
        config.validate()?;
        Ok(Self { config })
    }

    /// Construct a raster factory backed by [`DefaultGdalBackend`] and a [`ThreadLocalDatasetPool`].
    #[cfg(feature = "gdal-ext")]
    pub fn new(config: GdalRuntimeConfig) -> GsResult<Self> {
        let pool = Arc::new(ThreadLocalDatasetPool::new(
            Arc::new(DefaultGdalBackend),
            config.clone(),
        )?);
        Ok(Self {
            config,
            target: FactoryExecutionTarget::Pool(pool),
        })
    }

    /// Construct a raster factory backed by an explicit [`ThreadLocalDatasetPool`].
    #[cfg(feature = "gdal-ext")]
    #[must_use]
    pub fn with_pool(pool: Arc<ThreadLocalDatasetPool>) -> Self {
        let config = pool.config().clone();
        Self {
            config,
            target: FactoryExecutionTarget::Pool(pool),
        }
    }

    /// Construct a raster factory backed by an isolated [`WorkerProcessClient`].
    #[cfg(feature = "gdal-ext")]
    #[must_use]
    pub fn with_worker(worker: Arc<WorkerProcessClient>) -> Self {
        let config = worker.config().clone();
        Self {
            config,
            target: FactoryExecutionTarget::Worker(worker),
        }
    }

    fn check_driver_policy(&self, parsed: &GdalRasterParams) -> GsResult<()> {
        if let Some(driver) = parsed
            .driver
            .as_deref()
            .filter(|d| !self.config.is_driver_permitted(d))
        {
            return Err(GsError::Forbidden {
                message: format!(
                    "GDAL raster driver '{driver}' is disallowed by runtime configuration"
                ),
            });
        }
        Ok(())
    }
}

#[async_trait]
impl StoreFactory for GdalRasterStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        gdal_raster_factory_descriptor()
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let parsed = GdalRasterParams::from_json(params)?;
        self.check_driver_policy(&parsed)
    }

    async fn open(&self, ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        ctx.check_cancelled()?;
        let parsed = GdalRasterParams::from_json(params)?;
        self.check_driver_policy(&parsed)?;

        #[cfg(not(feature = "gdal-ext"))]
        {
            let _ = parsed;
            Err(gdal_disabled_error("gdal_raster::open"))
        }

        #[cfg(feature = "gdal-ext")]
        {
            if !self.config.enabled {
                return Err(gdal_runtime_disabled_error("gdal_raster::open"));
            }
            let reader = match &self.target {
                FactoryExecutionTarget::Pool(pool) => {
                    GdalCoverageReader::open_in_process(ctx, Arc::clone(pool), parsed).await?
                }
                FactoryExecutionTarget::Worker(worker) => {
                    GdalCoverageReader::open_worker(ctx, Arc::clone(worker), parsed).await?
                }
            };
            Ok(StoreHandle::Raster(Arc::new(reader)))
        }
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        ctx.check_cancelled()?;
        let parsed = GdalRasterParams::from_json(params)?;
        self.check_driver_policy(&parsed)?;

        #[cfg(not(feature = "gdal-ext"))]
        {
            let _ = parsed;
            Err(gdal_disabled_error("gdal_raster::test_connection"))
        }

        #[cfg(feature = "gdal-ext")]
        {
            if !self.config.enabled {
                return Err(gdal_runtime_disabled_error("gdal_raster::test_connection"));
            }
            let started = Instant::now();
            let reader = match &self.target {
                FactoryExecutionTarget::Pool(pool) => {
                    GdalCoverageReader::open_in_process(ctx, Arc::clone(pool), parsed).await?
                }
                FactoryExecutionTarget::Worker(worker) => {
                    GdalCoverageReader::open_worker(ctx, Arc::clone(worker), parsed).await?
                }
            };
            let meta = reader.metadata();
            let version = match &self.target {
                FactoryExecutionTarget::Pool(pool) => Some(pool.backend().gdal_version()),
                FactoryExecutionTarget::Worker(_) => Some("gdal-worker-ipc".to_owned()),
            };
            Ok(ConnectionTestResult {
                ok: true,
                latency_ms: started.elapsed().as_millis() as u64,
                server_version: version,
                message: format!(
                    "GDAL raster '{}' accessible ({}x{}, {} bands)",
                    meta.native_name,
                    meta.width,
                    meta.height,
                    meta.bands.len()
                ),
                native_layer_count: Some(1),
            })
        }
    }
}

/// [`StoreFactory`] implementation for OGR vector stores (`GDAL-03`).
#[derive(Debug, Clone)]
pub struct OgrVectorStoreFactory {
    config: GdalRuntimeConfig,
    #[cfg(feature = "gdal-ext")]
    target: FactoryExecutionTarget,
}

impl OgrVectorStoreFactory {
    /// Construct an OGR vector factory using the provided validated runtime configuration.
    #[cfg(not(feature = "gdal-ext"))]
    pub fn new(config: GdalRuntimeConfig) -> GsResult<Self> {
        config.validate()?;
        Ok(Self { config })
    }

    /// Construct an OGR vector factory backed by [`DefaultGdalBackend`] and a [`ThreadLocalDatasetPool`].
    #[cfg(feature = "gdal-ext")]
    pub fn new(config: GdalRuntimeConfig) -> GsResult<Self> {
        let pool = Arc::new(ThreadLocalDatasetPool::new(
            Arc::new(DefaultGdalBackend),
            config.clone(),
        )?);
        Ok(Self {
            config,
            target: FactoryExecutionTarget::Pool(pool),
        })
    }

    /// Construct an OGR vector factory backed by an explicit [`ThreadLocalDatasetPool`].
    #[cfg(feature = "gdal-ext")]
    #[must_use]
    pub fn with_pool(pool: Arc<ThreadLocalDatasetPool>) -> Self {
        let config = pool.config().clone();
        Self {
            config,
            target: FactoryExecutionTarget::Pool(pool),
        }
    }

    /// Construct an OGR vector factory backed by an isolated [`WorkerProcessClient`].
    #[cfg(feature = "gdal-ext")]
    #[must_use]
    pub fn with_worker(worker: Arc<WorkerProcessClient>) -> Self {
        let config = worker.config().clone();
        Self {
            config,
            target: FactoryExecutionTarget::Worker(worker),
        }
    }

    fn check_driver_policy(&self, parsed: &OgrVectorParams) -> GsResult<()> {
        if let Some(driver) = parsed
            .driver
            .as_deref()
            .filter(|d| !self.config.is_driver_permitted(d))
        {
            return Err(GsError::Forbidden {
                message: format!(
                    "OGR vector driver '{driver}' is disallowed by runtime configuration"
                ),
            });
        }
        Ok(())
    }
}

#[async_trait]
impl StoreFactory for OgrVectorStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        ogr_vector_factory_descriptor()
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let parsed = OgrVectorParams::from_json(params)?;
        self.check_driver_policy(&parsed)
    }

    async fn open(&self, ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        ctx.check_cancelled()?;
        let parsed = OgrVectorParams::from_json(params)?;
        self.check_driver_policy(&parsed)?;

        #[cfg(not(feature = "gdal-ext"))]
        {
            let _ = parsed;
            Err(gdal_disabled_error("ogr_vector::open"))
        }

        #[cfg(feature = "gdal-ext")]
        {
            if !self.config.enabled {
                return Err(gdal_runtime_disabled_error("ogr_vector::open"));
            }
            let store = match &self.target {
                FactoryExecutionTarget::Pool(pool) => {
                    OgrVectorStore::open_in_process(ctx, Arc::clone(pool), parsed).await?
                }
                FactoryExecutionTarget::Worker(worker) => {
                    OgrVectorStore::open_worker(ctx, Arc::clone(worker), parsed).await?
                }
            };
            Ok(StoreHandle::Vector(Arc::new(store)))
        }
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        ctx.check_cancelled()?;
        let parsed = OgrVectorParams::from_json(params)?;
        self.check_driver_policy(&parsed)?;

        #[cfg(not(feature = "gdal-ext"))]
        {
            let _ = parsed;
            Err(gdal_disabled_error("ogr_vector::test_connection"))
        }

        #[cfg(feature = "gdal-ext")]
        {
            if !self.config.enabled {
                return Err(gdal_runtime_disabled_error("ogr_vector::test_connection"));
            }
            let store = match &self.target {
                FactoryExecutionTarget::Pool(pool) => {
                    OgrVectorStore::open_in_process(ctx, Arc::clone(pool), parsed).await?
                }
                FactoryExecutionTarget::Worker(worker) => {
                    OgrVectorStore::open_worker(ctx, Arc::clone(worker), parsed).await?
                }
            };
            store.test_connection(ctx).await
        }
    }
}

/// Register both GDAL raster (`"gdal_raster"`) and OGR vector (`"ogr_vector"`) factories
/// into `registry` using default [`GdalRuntimeConfig`] (`SAPI-11`, `GDAL-01`..`GDAL-03`).
///
/// - When compiled with `--features gdal-ext`, registered factories open live
///   `GdalCoverageReader` and `OgrVectorStore` handles via `ThreadLocalDatasetPool`.
/// - In the default build (`gdal-ext` OFF), registered factories advertise their JSON Schema
///   descriptors and parameter validation while returning a clear [`GsError::UnsupportedOperation`]
///   explaining how to rebuild with `--features gdal-ext`.
pub fn register_gdal_factories(registry: &mut StoreFactoryRegistry) {
    let config = GdalRuntimeConfig::default();
    if let Err(err) = register_gdal_factories_with_config(registry, &config) {
        tracing::error!(error = %err, "failed to register default GDAL factories");
    }
}

/// Register GDAL/OGR store factories into `registry` using an explicit validated [`GdalRuntimeConfig`].
pub fn register_gdal_factories_with_config(
    registry: &StoreFactoryRegistry,
    config: &GdalRuntimeConfig,
) -> GsResult<()> {
    config.validate()?;

    #[cfg(not(feature = "gdal-ext"))]
    {
        registry.register(Arc::new(GdalRasterStoreFactory::new(config.clone())?));
        registry.register(Arc::new(OgrVectorStoreFactory::new(config.clone())?));
        Ok(())
    }

    #[cfg(feature = "gdal-ext")]
    {
        let pool = Arc::new(ThreadLocalDatasetPool::new(
            Arc::new(DefaultGdalBackend),
            config.clone(),
        )?);
        register_gdal_factories_with_pool(registry, pool);
        Ok(())
    }
}

/// Register GDAL/OGR store factories backed by a shared [`ThreadLocalDatasetPool`] (`GDAL-04`).
#[cfg(feature = "gdal-ext")]
pub fn register_gdal_factories_with_pool(
    registry: &StoreFactoryRegistry,
    pool: Arc<ThreadLocalDatasetPool>,
) {
    registry.register(Arc::new(GdalRasterStoreFactory::with_pool(Arc::clone(
        &pool,
    ))));
    registry.register(Arc::new(OgrVectorStoreFactory::with_pool(pool)));
}

/// Register GDAL/OGR store factories backed by a process-isolated [`WorkerProcessClient`] (`GDAL-05`).
#[cfg(feature = "gdal-ext")]
pub fn register_gdal_factories_with_worker(
    registry: &StoreFactoryRegistry,
    worker: Arc<WorkerProcessClient>,
) {
    registry.register(Arc::new(GdalRasterStoreFactory::with_worker(Arc::clone(
        &worker,
    ))));
    registry.register(Arc::new(OgrVectorStoreFactory::with_worker(worker)));
}

/// Backward-compatible registration entry point preserved from the initial crate skeleton.
pub fn register_gdal_stores(registry: &StoreFactoryRegistry, config: &GdalExtensionConfig) {
    let runtime_cfg = GdalRuntimeConfig::from(config);
    if !runtime_cfg.enabled && !crate::is_gdal_available() {
        return;
    }
    if let Err(err) = register_gdal_factories_with_config(registry, &runtime_cfg) {
        tracing::warn!(error = %err, "skipping GDAL store registration due to invalid config");
    }
}

// ---------------------------------------------------------------------------
// Internal parameter parsing helpers (strict validation, zero panics)
// ---------------------------------------------------------------------------

fn reject_unknown_keys(map: &serde_json::Map<String, Value>, allowed: &[&str]) -> GsResult<()> {
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(GsError::invalid_param(
                key.clone(),
                format!("unknown connection parameter '{key}'"),
            ));
        }
    }
    Ok(())
}

fn parse_required_uri(map: &serde_json::Map<String, Value>) -> GsResult<String> {
    let val = map
        .get("uri")
        .ok_or_else(|| GsError::missing_param("uri", "dataset 'uri' parameter is required"))?;
    let s = val
        .as_str()
        .ok_or_else(|| GsError::invalid_param("uri", "'uri' must be a string"))?;
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err(GsError::invalid_param("uri", "'uri' must not be empty"));
    }
    if trimmed.chars().any(|c| matches!(c, '\0' | '\r' | '\n')) {
        return Err(GsError::invalid_param(
            "uri",
            "'uri' must not contain NUL, CR, or LF control characters",
        ));
    }
    Ok(trimmed.to_owned())
}

fn parse_optional_driver(map: &serde_json::Map<String, Value>) -> GsResult<Option<String>> {
    match map.get("driver") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            validate_driver_name(trimmed, "driver")?;
            Ok(Some(trimmed.to_owned()))
        }
        Some(_) => Err(GsError::invalid_param(
            "driver",
            "'driver' must be a string",
        )),
    }
}

fn parse_optional_safe_string(
    map: &serde_json::Map<String, Value>,
    key: &str,
) -> GsResult<Option<String>> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if trimmed.chars().any(|c| matches!(c, '\0' | '\r' | '\n')) {
                return Err(GsError::invalid_param(
                    key,
                    format!("'{key}' must not contain NUL, CR, or LF control characters"),
                ));
            }
            Ok(Some(trimmed.to_owned()))
        }
        Some(_) => Err(GsError::invalid_param(
            key,
            format!("'{key}' must be a string"),
        )),
    }
}

fn parse_open_options(map: &serde_json::Map<String, Value>) -> GsResult<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    match map.get("open_options") {
        None | Some(Value::Null) => Ok(out),
        Some(Value::Object(opts)) => {
            for (k, v) in opts {
                let value_str = match v {
                    Value::String(s) => s.clone(),
                    Value::Bool(b) => if *b { "YES" } else { "NO" }.to_owned(),
                    Value::Number(n) => n.to_string(),
                    _ => {
                        return Err(GsError::invalid_param(
                            "open_options",
                            format!(
                                "open option '{k}' must have a string, number, or boolean value"
                            ),
                        ));
                    }
                };
                validate_gdal_option_pair(k, &value_str)?;
                out.insert(k.clone(), value_str);
            }
            Ok(out)
        }
        Some(_) => Err(GsError::invalid_param(
            "open_options",
            "'open_options' must be a JSON object of string key-value pairs",
        )),
    }
}

fn parse_overview_policy(map: &serde_json::Map<String, Value>) -> GsResult<OverviewPolicy> {
    match parse_optional_safe_string(map, "overview_policy")? {
        None => Ok(OverviewPolicy::Auto),
        Some(raw) => match raw.to_ascii_lowercase().as_str() {
            "auto" => Ok(OverviewPolicy::Auto),
            "quality" => Ok(OverviewPolicy::Quality),
            "speed" => Ok(OverviewPolicy::Speed),
            "nearest" => Ok(OverviewPolicy::Nearest),
            "none" => Ok(OverviewPolicy::None),
            _ => Err(GsError::invalid_param(
                "overview_policy",
                format!(
                    "unsupported overview_policy '{raw}' (expected auto, quality, speed, nearest, or none)"
                ),
            )),
        },
    }
}

fn parse_resampling(map: &serde_json::Map<String, Value>) -> GsResult<ResamplingMethod> {
    match parse_optional_safe_string(map, "resampling")? {
        None => Ok(ResamplingMethod::Bilinear),
        Some(raw) => match raw.to_ascii_lowercase().as_str() {
            "nearest" => Ok(ResamplingMethod::Nearest),
            "bilinear" => Ok(ResamplingMethod::Bilinear),
            "bicubic" => Ok(ResamplingMethod::Bicubic),
            _ => Err(GsError::invalid_param(
                "resampling",
                format!("unsupported resampling '{raw}' (expected nearest, bilinear, or bicubic)"),
            )),
        },
    }
}
