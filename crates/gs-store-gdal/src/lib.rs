//! Optional GDAL/OGR Extension Crate (`gs-store-gdal`, `GDAL-01`..`GDAL-08`).
//!
//! Clean-room dual-mode adapter (`Apache-2.0 OR MIT`) built against GeoServer-RS
//! `gs-store-api` traits and OGC coverage/feature contracts:
//!
//! - **Default build (`gdal-ext` OFF)**: compiles with **zero** C/GDAL dependencies
//!   (`D-03`, `B2`). Exposes [`is_gdal_available`], [`GdalRuntimeConfig`],
//!   [`GdalWorkerRequest`]/[`GdalWorkerResponse`] worker-process IPC contracts (`R9`, `R12`),
//!   JSON Schema store factory descriptors, and structured `GsError::UnsupportedOperation`
//!   diagnostics explaining how to rebuild with `--features gdal-ext`.
//! - **Extension build (`--features gdal-ext`)**: activates `ThreadLocalDatasetPool`
//!   (per-thread `!Send`/`!Sync` dataset affinity + Tokio blocking offload + `catch_unwind`
//!   panic isolation per `R9`/`R12`), `GdalCoverageReader` implementing `CoverageReader`,
//!   `OgrVectorStore` implementing `VectorStore`, `GdalDriverEnumerator`, and live
//!   `StoreFactory` wiring via [`register_gdal_factories`].

pub mod config;
pub mod driver_info;
pub mod error;
pub mod factory;
pub mod ipc;

#[cfg(feature = "gdal-ext")]
pub mod backend;
#[cfg(feature = "gdal-ext")]
pub mod drivers;
#[cfg(feature = "gdal-ext")]
pub mod pool;
#[cfg(feature = "gdal-ext")]
pub mod raster;
#[cfg(feature = "gdal-ext")]
pub mod vector;

pub use config::{
    GdalExecutionMode, GdalExtensionConfig, GdalRuntimeConfig, GdalThreadSetting,
    DEFAULT_IPC_FRAME_BYTES, MAX_CACHE_MB, MAX_DATASETS_PER_THREAD, MAX_IPC_FRAME_BYTES,
    MAX_WORKER_POOL_SIZE, MAX_WORKER_TIMEOUT_MS, MIN_IPC_FRAME_BYTES, MIN_WORKER_TIMEOUT_MS,
};
pub use driver_info::{standard_driver_catalog, GdalDriverDetails, GdalDriverInfo};
pub use error::{
    gdal_disabled_error, gdal_runtime_disabled_error, gdal_store_error, gdal_worker_error,
    unsupported_format_needs_gdal, GDAL_EXT_FEATURE, GDAL_REBUILD_HINT,
};
pub use factory::{
    gdal_raster_factory_descriptor, ogr_vector_factory_descriptor, register_gdal_factories,
    register_gdal_factories_with_config, register_gdal_stores, store_types, GdalRasterParams,
    GdalRasterStoreFactory, OgrVectorParams, OgrVectorStoreFactory,
};
pub use ipc::{
    decode_frame, decode_ndjson_line, encode_frame, encode_ndjson_line, DisabledWorkerTransport,
    GdalWorkerOp, GdalWorkerPayload, GdalWorkerRequest, GdalWorkerResponse, GdalWorkerResult,
    GdalWorkerTransport, WireNoDataValue, WireRasterTileBuffer, WorkerErrorPayload,
    WorkerProcessClient, DEFAULT_MAX_FRAME_BYTES, IPC_PROTOCOL_VERSION,
};

#[cfg(feature = "gdal-ext")]
pub use backend::{
    DatasetOpenSpec, DefaultGdalBackend, GdalDataset, GdalDriverBackend, MemoryGdalBackend,
    MemoryRasterFixture, MemoryVectorFixture, MemoryVectorLayerFixture,
};
#[cfg(feature = "gdal-ext")]
pub use drivers::GdalDriverEnumerator;
#[cfg(feature = "gdal-ext")]
pub use factory::{register_gdal_factories_with_pool, register_gdal_factories_with_worker};
#[cfg(feature = "gdal-ext")]
pub use pool::{PoolStatsSnapshot, ThreadLocalDatasetPool};
#[cfg(feature = "gdal-ext")]
pub use raster::GdalCoverageReader;
#[cfg(feature = "gdal-ext")]
pub use vector::OgrVectorStore;

use gs_kernel::{GsResult, ModuleCategory, ModuleStatus};

/// Returns `true` if this binary was compiled with the `gdal-ext` feature (`GDAL-01`).
#[must_use]
pub const fn is_gdal_available() -> bool {
    cfg!(feature = "gdal-ext")
}

/// Alias for [`is_gdal_available`] preserved for backward compatibility.
#[must_use]
pub const fn is_compiled_in() -> bool {
    is_gdal_available()
}

/// Returns `true` when `gdal-ext` is compiled in **and** enabled in `config`.
#[must_use]
pub const fn is_gdal_runtime_available(config: &GdalRuntimeConfig) -> bool {
    is_gdal_available() && config.enabled
}

/// Probe available GDAL/OGR drivers (`GDAL-06`).
///
/// When compiled without `--features gdal-ext`, returns a structured
/// [`gs_kernel::GsError::UnsupportedOperation`] explaining how to rebuild with GDAL enabled.
pub fn probe_drivers() -> GsResult<Vec<GdalDriverInfo>> {
    #[cfg(not(feature = "gdal-ext"))]
    {
        Err(gdal_disabled_error("probe_drivers"))
    }

    #[cfg(feature = "gdal-ext")]
    {
        let enumerator = GdalDriverEnumerator::new(std::sync::Arc::new(DefaultGdalBackend));
        enumerator.enumerate_summaries()
    }
}

/// Return [`ModuleStatus`] reporting compile-time GDAL availability (`KRN-23`, `GDAL-06`).
#[must_use]
pub fn module_status() -> ModuleStatus {
    module_status_with_config(&GdalRuntimeConfig::default())
}

/// Return [`ModuleStatus`] reflecting both compile-time support and runtime configuration.
#[must_use]
pub fn module_status_with_config(config: &GdalRuntimeConfig) -> ModuleStatus {
    let available = is_gdal_available();
    let enabled = available && config.enabled;
    let message = if !available {
        format!("Disabled by default (rebuild with `--features {GDAL_EXT_FEATURE}`)")
    } else if !config.enabled {
        "Compiled in (`gdal-ext`), currently disabled by runtime configuration".to_owned()
    } else {
        match config.execution_mode {
            GdalExecutionMode::InProcess => {
                "GDAL/OGR extension active (in-process per-thread Dataset pool)".to_owned()
            }
            GdalExecutionMode::WorkerProcess => {
                "GDAL/OGR extension active (isolated worker subprocess IPC)".to_owned()
            }
        }
    };

    ModuleStatus {
        id: "gs-store-gdal".to_owned(),
        name: "GDAL/OGR Optional Extension".to_owned(),
        component: "gs-store-gdal".to_owned(),
        category: ModuleCategory::Extension,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        is_available: available,
        is_enabled: enabled,
        message: Some(message),
        standards: vec!["GDAL/OGR".to_owned()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gs_crs::CrsRef;
    use gs_geo::GeometryType;
    use gs_kernel::{BBox2D, ErrorCode, GsError, RequestContext, RuntimeMode};
    use gs_store_api::{
        BandMetadata, ColorInterpretation, CoverageMetadata, DimensionSlice, Feature,
        FeatureSchema, FieldDef, FieldType, NativeLayerMeta, OverviewMeta, OverviewPolicy,
        RasterDataType, RasterPixelSample, RasterReadPlan, RasterSampleData, RasterTileBuffer,
        ResamplingMethod, StoreFactoryRegistry, StoreKind, VectorQuery,
    };
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::Arc;
    use uuid::Uuid;

    fn sample_coverage_metadata() -> CoverageMetadata {
        CoverageMetadata {
            native_name: "dem_srtm".to_owned(),
            crs: CrsRef::epsg(4326),
            bounds: BBox2D::new(115.0, 39.0, 117.0, 41.0).unwrap(),
            width: 1024,
            height: 1024,
            pixel_size_x: 2.0 / 1024.0,
            pixel_size_y: 2.0 / 1024.0,
            bands: vec![BandMetadata {
                index: 0,
                name: "elevation".to_owned(),
                data_type: RasterDataType::Float32,
                nodata: Some(-9999.0),
                scale: Some(1.0),
                offset: Some(0.0),
                color_interpretation: ColorInterpretation::GrayIndex,
                min_value: Some(-10.0),
                max_value: Some(2500.0),
                has_rat: false,
            }],
            overviews: vec![OverviewMeta {
                level: 1,
                width: 512,
                height: 512,
                res_x: 4.0 / 1024.0,
                res_y: 4.0 / 1024.0,
            }],
            has_internal_mask: false,
            dimensions: Vec::new(),
            metadata_tags: BTreeMap::from([("AREA_OR_POINT".to_owned(), "Area".to_owned())]),
        }
    }

    // -----------------------------------------------------------------------
    // 1. Default build behavior & capability probe tests
    // -----------------------------------------------------------------------

    #[test]
    fn capability_probe_and_module_status_match_feature_flag() {
        let compiled = cfg!(feature = "gdal-ext");
        assert_eq!(is_gdal_available(), compiled);
        assert_eq!(is_compiled_in(), compiled);

        let status = module_status();
        assert_eq!(status.id, "gs-store-gdal");
        assert_eq!(status.is_available, compiled);
        assert_eq!(status.is_enabled, compiled);

        let msg = status.message.as_deref().unwrap_or_default();
        if compiled {
            assert!(msg.contains("active"));
        } else {
            assert!(msg.contains("--features gdal-ext"));
        }
    }

    #[cfg(not(feature = "gdal-ext"))]
    #[tokio::test]
    async fn default_build_returns_structured_error_with_rebuild_hint() {
        let probe_err = probe_drivers().unwrap_err();
        assert_eq!(probe_err.code(), ErrorCode::UnsupportedOperation);
        assert!(probe_err.to_string().contains("--features gdal-ext"));

        let mut registry = StoreFactoryRegistry::default();
        register_gdal_factories(&mut registry);

        let ctx = RequestContext::anonymous(RuntimeMode::ServerHeadless);
        let raster_err = registry
            .open(
                &ctx,
                store_types::GDAL_RASTER,
                &json!({ "uri": "/data/scene.jp2", "driver": "JP2OpenJPEG" }),
            )
            .await
            .unwrap_err();
        assert_eq!(raster_err.code(), ErrorCode::UnsupportedOperation);
        assert!(raster_err.to_string().contains("--features gdal-ext"));

        let vector_err = registry
            .open(
                &ctx,
                store_types::OGR_VECTOR,
                &json!({ "uri": "/data/parcels.gdb", "driver": "OpenFileGDB" }),
            )
            .await
            .unwrap_err();
        assert_eq!(vector_err.code(), ErrorCode::UnsupportedOperation);
        assert!(vector_err.to_string().contains("--features gdal-ext"));

        let fmt_err =
            unsupported_format_needs_gdal("LERC", "LERC codec is not supported in pure Rust");
        assert_eq!(fmt_err.code(), ErrorCode::UnsupportedFormat);
        assert!(fmt_err.to_string().contains("--features gdal-ext"));

        let client = WorkerProcessClient::new(
            Arc::new(DisabledWorkerTransport),
            GdalRuntimeConfig::default(),
        )
        .unwrap();
        let ipc_err = client.ping(&ctx).await.unwrap_err();
        assert_eq!(ipc_err.code(), ErrorCode::UnsupportedOperation);
        assert!(ipc_err.to_string().contains("--features gdal-ext"));
    }

    // -----------------------------------------------------------------------
    // 2. Runtime configuration validation & CPL option pass-through tests
    // -----------------------------------------------------------------------

    #[test]
    fn runtime_config_defaults_and_mode_recommendations() {
        let default_cfg = GdalRuntimeConfig::default();
        assert!(default_cfg.validate().is_ok());

        let desktop = GdalRuntimeConfig::recommended_for_mode(RuntimeMode::DesktopLocal);
        assert_eq!(desktop.execution_mode, GdalExecutionMode::InProcess);
        assert!(!desktop.uses_worker_isolation());
        assert!(desktop.validate().is_ok());

        let server = GdalRuntimeConfig::recommended_for_mode(RuntimeMode::ServerHeadless);
        assert_eq!(server.execution_mode, GdalExecutionMode::WorkerProcess);
        assert!(server.uses_worker_isolation());
        assert!(server.validate().is_ok());

        // Legacy GdalExtensionConfig bidirectional conversion
        let legacy = GdalExtensionConfig {
            enabled: true,
            worker_isolation: true,
            cache_max_mb: Some(512),
            options: BTreeMap::from([("AWS_NO_SIGN_REQUEST".to_owned(), "YES".to_owned())]),
        };
        let converted = GdalRuntimeConfig::from(&legacy);
        assert!(converted.enabled);
        assert!(converted.uses_worker_isolation());
        assert_eq!(converted.cache_max_mb, Some(512));
        assert_eq!(
            converted
                .config_options
                .get("AWS_NO_SIGN_REQUEST")
                .map(String::as_str),
            Some("YES")
        );
        let back = GdalExtensionConfig::from(&converted);
        assert_eq!(back, legacy);
    }

    #[test]
    fn runtime_config_validation_rejects_invalid_bounds_and_injections() {
        let bad_cache = GdalRuntimeConfig {
            cache_max_mb: Some(0),
            ..GdalRuntimeConfig::default()
        };
        assert!(bad_cache.validate().is_err());

        let huge_cache = GdalRuntimeConfig {
            cache_max_mb: Some(MAX_CACHE_MB + 1),
            ..GdalRuntimeConfig::default()
        };
        assert!(huge_cache.validate().is_err());

        let bad_threads = GdalRuntimeConfig {
            num_threads: GdalThreadSetting::Count(0),
            ..GdalRuntimeConfig::default()
        };
        assert!(bad_threads.validate().is_err());

        let bad_pool = GdalRuntimeConfig {
            max_datasets_per_thread: 0,
            ..GdalRuntimeConfig::default()
        };
        assert!(bad_pool.validate().is_err());

        let bad_ttl = GdalRuntimeConfig {
            dataset_idle_ttl_secs: Some(0),
            ..GdalRuntimeConfig::default()
        };
        assert!(bad_ttl.validate().is_err());

        let mut bad_workers = GdalRuntimeConfig::recommended_for_mode(RuntimeMode::ServerHeadless);
        bad_workers.worker_pool_size = 0;
        assert!(bad_workers.validate().is_err());

        let bad_timeout = GdalRuntimeConfig {
            worker_request_timeout_ms: 10,
            ..GdalRuntimeConfig::default()
        };
        assert!(bad_timeout.validate().is_err());

        let bad_frame = GdalRuntimeConfig {
            worker_max_frame_bytes: 1024,
            ..GdalRuntimeConfig::default()
        };
        assert!(bad_frame.validate().is_err());

        let bad_bin = GdalRuntimeConfig {
            worker_binary: Some(PathBuf::from("   ")),
            ..GdalRuntimeConfig::default()
        };
        assert!(bad_bin.validate().is_err());

        // Driver allow/deny overlap rejected
        let overlap = GdalRuntimeConfig {
            allowed_drivers: vec!["GTiff".to_owned(), "HFA".to_owned()],
            denied_drivers: vec!["hfa".to_owned()],
            ..GdalRuntimeConfig::default()
        };
        assert!(overlap.validate().is_err());

        // Key injection rejected
        let bad_key = GdalRuntimeConfig {
            config_options: BTreeMap::from([("GDAL_CACHEMAX=100".to_owned(), "512".to_owned())]),
            ..GdalRuntimeConfig::default()
        };
        assert!(bad_key.validate().is_err());

        // Value newline injection rejected
        let bad_val = GdalRuntimeConfig {
            config_options: BTreeMap::from([("CPL_LOG".to_owned(), "/tmp/a\nEVIL=1".to_owned())]),
            ..GdalRuntimeConfig::default()
        };
        assert!(bad_val.validate().is_err());
    }

    #[test]
    fn runtime_config_renders_effective_gdal_options_and_driver_policy() {
        let cfg = GdalRuntimeConfig {
            cache_max_mb: Some(512),
            num_threads: GdalThreadSetting::AllCpus,
            vsi_cache: true,
            http_timeout_secs: Some(45),
            disable_readdir_on_open: true,
            allowed_drivers: vec!["GTiff".to_owned(), "OpenFileGDB".to_owned()],
            denied_drivers: vec!["ECW".to_owned()],
            config_options: BTreeMap::from([(
                "CPL_VSIL_CURL_CHUNK_SIZE".to_owned(),
                "1048576".to_owned(),
            )]),
            ..GdalRuntimeConfig::default()
        };
        assert!(cfg.validate().is_ok());

        let opts = cfg.effective_gdal_options();
        assert_eq!(opts.get("GDAL_CACHEMAX").map(String::as_str), Some("512"));
        assert_eq!(
            opts.get("GDAL_NUM_THREADS").map(String::as_str),
            Some("ALL_CPUS")
        );
        assert_eq!(opts.get("VSI_CACHE").map(String::as_str), Some("TRUE"));
        assert_eq!(
            opts.get("GDAL_HTTP_TIMEOUT").map(String::as_str),
            Some("45")
        );
        assert_eq!(
            opts.get("GDAL_DISABLE_READDIR_ON_OPEN").map(String::as_str),
            Some("EMPTY_DIR")
        );
        assert_eq!(
            opts.get("CPL_VSIL_CURL_CHUNK_SIZE").map(String::as_str),
            Some("1048576")
        );

        assert!(cfg.is_driver_permitted("gtiff"));
        assert!(cfg.is_driver_permitted("OpenFileGDB"));
        assert!(!cfg.is_driver_permitted("ECW"));
        assert!(!cfg.is_driver_permitted("DXF"));
    }

    // -----------------------------------------------------------------------
    // 3. Worker IPC JSON, binary frame, NDJSON & RasterTileBuffer round-trip tests
    // -----------------------------------------------------------------------

    #[test]
    fn worker_ipc_requests_and_responses_round_trip_json_and_frames() {
        let meta = sample_coverage_metadata();
        let plan = RasterReadPlan {
            bbox: meta.bounds,
            target_crs: Some(CrsRef::epsg(3857)),
            out_width: 2,
            out_height: 2,
            bands: Some(vec![0]),
            overview_policy: OverviewPolicy::Quality,
            resampling: ResamplingMethod::Bicubic,
            dimensions: DimensionSlice::default(),
            acl_clip_geometry: None,
        };

        let requests = vec![
            GdalWorkerRequest::new(GdalWorkerOp::Ping),
            GdalWorkerRequest::new(GdalWorkerOp::Shutdown),
            GdalWorkerRequest::new(GdalWorkerOp::Cancel {
                target_request_id: Uuid::now_v7(),
            }),
            GdalWorkerRequest::new(GdalWorkerOp::ProbeDrivers),
            GdalWorkerRequest::new(GdalWorkerOp::TestConnection {
                uri: "/data/dem.img".to_owned(),
                driver: Some("HFA".to_owned()),
                open_options: BTreeMap::from([("OVERVIEW_LEVEL".to_owned(), "1".to_owned())]),
                kind: StoreKind::Raster,
            }),
            GdalWorkerRequest::new(GdalWorkerOp::ReadRasterWindow {
                uri: "/data/dem.img".to_owned(),
                driver: Some("HFA".to_owned()),
                open_options: BTreeMap::new(),
                subdataset: None,
                plan,
            })
            .with_timeout_ms(15_000)
            .with_gdal_options(BTreeMap::from([(
                "GDAL_CACHEMAX".to_owned(),
                "256".to_owned(),
            )])),
            GdalWorkerRequest::new(GdalWorkerOp::QueryVectorFeatures {
                uri: "/data/city.gdb".to_owned(),
                driver: Some("OpenFileGDB".to_owned()),
                open_options: BTreeMap::new(),
                query: VectorQuery::new("roads")
                    .with_bbox(
                        BBox2D::new(116.0, 39.0, 117.0, 40.0).unwrap(),
                        Some(CrsRef::epsg(4326)),
                    )
                    .with_limit(50),
            }),
            GdalWorkerRequest::new(GdalWorkerOp::EvictDatasetCache {
                uri: Some("/data/dem.img".to_owned()),
            }),
        ];

        for req in requests {
            assert!(req.validate().is_ok());

            // Plain JSON round-trip
            let json_str = serde_json::to_string(&req).unwrap();
            let decoded_json: GdalWorkerRequest = serde_json::from_str(&json_str).unwrap();
            assert_eq!(decoded_json, req);

            // Length-prefixed binary frame round-trip
            let frame = encode_frame(&req, DEFAULT_MAX_FRAME_BYTES).unwrap();
            let decoded_frame: GdalWorkerRequest =
                decode_frame(&frame, DEFAULT_MAX_FRAME_BYTES).unwrap();
            assert_eq!(decoded_frame, req);

            // NDJSON line round-trip
            let line = encode_ndjson_line(&req, DEFAULT_MAX_FRAME_BYTES).unwrap();
            assert!(line.ends_with('\n'));
            let decoded_line: GdalWorkerRequest =
                decode_ndjson_line(&line, DEFAULT_MAX_FRAME_BYTES).unwrap();
            assert_eq!(decoded_line, req);
        }

        // Responses: RasterTileBuffer with Float32 + NaN NoData + alpha mask!
        let buf = RasterTileBuffer {
            width: 2,
            height: 2,
            band_count: 1,
            bounds: meta.bounds,
            crs: CrsRef::epsg(4326),
            nodata: vec![Some(f64::NAN)],
            data: RasterSampleData::F32(vec![12.5, f32::NAN, 45.25, -3.5]),
            alpha_mask: Some(vec![255, 0, 255, 255]),
        };
        let wire = WireRasterTileBuffer::from_buffer(&buf);
        let req_id = Uuid::now_v7();
        let resp =
            GdalWorkerResponse::ok(req_id, 12, GdalWorkerPayload::RasterWindow { tile: wire });
        let resp_json = serde_json::to_string(&resp).unwrap();
        let decoded_resp: GdalWorkerResponse = serde_json::from_str(&resp_json).unwrap();
        let payload = decoded_resp.into_payload(req_id).unwrap();
        match payload {
            GdalWorkerPayload::RasterWindow { tile } => {
                let restored = tile.try_into_buffer().unwrap();
                assert_eq!(restored.width, 2);
                assert_eq!(restored.height, 2);
                assert_eq!(restored.sample_as_f64(0, 0, 0), Some(12.5));
                assert_eq!(restored.sample_as_f64(0, 1, 0), None);
                assert_eq!(restored.sample_as_f64(0, 0, 1), Some(45.25));
                assert_eq!(restored.sample_as_f64(0, 1, 1), Some(-3.5));
                assert!(restored.nodata[0].is_some_and(f64::is_nan));
            }
            other => panic!("unexpected payload: {other:?}"),
        }

        // Vector & RasterPointSample IPC payload round-trip
        let sample_schema = FeatureSchema::new(
            "parcels",
            vec![
                FieldDef::new("id", FieldType::Int64).not_null(),
                FieldDef::geometry("geom", GeometryType::Point, Some(4326)),
            ],
        );
        let vec_resp = GdalWorkerResponse::ok(
            req_id,
            4,
            GdalWorkerPayload::VectorFeatures {
                schema: sample_schema,
                features: vec![Feature::new("parcels.1", None).with_property("id", 1_i64)],
                has_more: false,
                next_offset: None,
            },
        );
        let vec_round: GdalWorkerResponse =
            serde_json::from_str(&serde_json::to_string(&vec_resp).unwrap()).unwrap();
        assert_eq!(vec_round, vec_resp);

        let layers_resp = GdalWorkerResponse::ok(
            req_id,
            1,
            GdalWorkerPayload::VectorLayers {
                layers: vec![NativeLayerMeta {
                    native_name: "parcels".to_owned(),
                    title: None,
                    geometry_type: Some(GeometryType::Point),
                    native_crs: Some(CrsRef::epsg(4326)),
                    native_bbox: Some(meta.bounds),
                    estimated_feature_count: Some(1),
                    is_view: false,
                }],
            },
        );
        let layers_round: GdalWorkerResponse =
            serde_json::from_str(&serde_json::to_string(&layers_resp).unwrap()).unwrap();
        assert_eq!(layers_round, layers_resp);

        let point_resp = GdalWorkerResponse::ok(
            req_id,
            1,
            GdalWorkerPayload::RasterPointSample {
                sample: Some(RasterPixelSample {
                    coord: geo_types::Coord { x: 116.0, y: 40.0 },
                    col: 512,
                    row: 512,
                    band_names: vec!["elevation".to_owned()],
                    values: vec![Some(310.0)],
                    rat_attributes: None,
                }),
            },
        );
        let point_round: GdalWorkerResponse =
            serde_json::from_str(&serde_json::to_string(&point_resp).unwrap()).unwrap();
        assert_eq!(point_round, point_resp);

        // Error response round-trip preserves ErrorCode & GDAL errno
        let err_payload = WorkerErrorPayload {
            code: ErrorCode::UnsupportedFormat,
            message: "codec LERC unsupported".to_owned(),
            locator: Some("LERC".to_owned()),
            gdal_error_num: Some(4),
            retryable: false,
        };
        let err_resp = GdalWorkerResponse::err(req_id, 2, err_payload);
        let err_frame = encode_frame(&err_resp, DEFAULT_MAX_FRAME_BYTES).unwrap();
        let decoded_err_resp: GdalWorkerResponse =
            decode_frame(&err_frame, DEFAULT_MAX_FRAME_BYTES).unwrap();
        let gs_err = decoded_err_resp.into_payload(req_id).unwrap_err();
        assert_eq!(gs_err.code(), ErrorCode::UnsupportedFormat);
        assert!(gs_err.to_string().contains("GDAL errno=4"));
    }

    #[test]
    fn ipc_framing_rejects_malformed_and_oversized_frames() {
        let req = GdalWorkerRequest::new(GdalWorkerOp::Ping);
        assert!(matches!(
            encode_frame(&req, 8),
            Err(GsError::PayloadTooLarge { .. })
        ));
        assert!(decode_frame::<GdalWorkerRequest>(&[0, 1], 1024).is_err());
        assert!(decode_frame::<GdalWorkerRequest>(&[0, 0, 0, 0], 1024).is_err());
        assert!(matches!(
            decode_frame::<GdalWorkerRequest>(&[0, 0, 10, 0, b'{', b'}'], 64),
            Err(GsError::PayloadTooLarge { .. })
        ));
        assert!(decode_ndjson_line::<GdalWorkerRequest>("   \n", 1024).is_err());
        assert!(decode_ndjson_line::<GdalWorkerRequest>("{bad json", 1024).is_err());

        // Protocol version & request ID mismatch checks
        let req_id = Uuid::now_v7();
        let wrong_id_resp = GdalWorkerResponse::ok(Uuid::now_v7(), 1, GdalWorkerPayload::Ack);
        assert!(wrong_id_resp.into_payload(req_id).is_err());

        let mut wrong_ver_resp = GdalWorkerResponse::ok(req_id, 1, GdalWorkerPayload::Ack);
        wrong_ver_resp.protocol_version = 999;
        assert!(wrong_ver_resp.into_payload(req_id).is_err());
    }

    // -----------------------------------------------------------------------
    // 4. Factory registration, JSON Schema & parameter validation tests
    // -----------------------------------------------------------------------

    #[test]
    fn factory_registration_descriptors_redaction_and_validation() {
        let mut registry = StoreFactoryRegistry::default();
        register_gdal_factories(&mut registry);

        let descs = registry.list_descriptors();
        assert_eq!(descs.len(), 2);
        assert!(registry.get(store_types::GDAL_RASTER).is_some());
        assert!(registry.get(store_types::OGR_VECTOR).is_some());

        let raster_desc = gdal_raster_factory_descriptor();
        assert_eq!(raster_desc.kind, StoreKind::Raster);
        assert_eq!(raster_desc.secret_fields, vec!["auth_token"]);
        assert_eq!(
            raster_desc.param_schema["properties"]["auth_token"]["writeOnly"],
            true
        );
        assert!(registry
            .match_extension(".jp2")
            .contains(&store_types::GDAL_RASTER.to_owned()));
        assert!(registry
            .match_extension(".gdb")
            .contains(&store_types::OGR_VECTOR.to_owned()));

        let ogr_desc = ogr_vector_factory_descriptor();
        assert_eq!(ogr_desc.kind, StoreKind::Vector);
        assert_eq!(ogr_desc.secret_fields, vec!["connection_password"]);
        assert!(!ogr_desc.capabilities.transactions);

        // Secret redaction check (SEC-12)
        let redacted = registry.redact_params(
            store_types::OGR_VECTOR,
            &json!({
                "uri": "OCI:user/pass@db",
                "connection_password": "top-secret-password"
            }),
        );
        assert_eq!(redacted["connection_password"], gs_kernel::REDACTED_MARKER);
        assert_eq!(redacted["uri"], "OCI:user/pass@db");

        // Parameter validation: valid vs invalid
        assert!(registry
            .validate_params(
                store_types::GDAL_RASTER,
                &json!({
                    "uri": "/data/mosaic.vrt",
                    "driver": "VRT",
                    "overview_policy": "quality",
                    "resampling": "bicubic",
                    "declared_crs": "EPSG:4490",
                    "open_options": { "NUM_THREADS": 4 }
                })
            )
            .is_ok());
        assert!(registry
            .validate_params(store_types::GDAL_RASTER, &json!({}))
            .is_err());
        assert!(registry
            .validate_params(
                store_types::GDAL_RASTER,
                &json!({ "uri": "/data/a.tif", "overview_policy": "invalid" })
            )
            .is_err());
        assert!(registry
            .validate_params(
                store_types::GDAL_RASTER,
                &json!({ "uri": "/data/a.tif", "unknown_field": 1 })
            )
            .is_err());
        assert!(registry
            .validate_params(
                store_types::OGR_VECTOR,
                &json!({ "uri": "/data/roads.gdb", "sql_dialect": "SQLITE" })
            )
            .is_ok());
        assert!(registry
            .validate_params(
                store_types::OGR_VECTOR,
                &json!({ "uri": "/data/roads.gdb", "sql_dialect": "POSTGRES" })
            )
            .is_err());
    }

    #[test]
    fn driver_allow_deny_policy_enforced_during_factory_validation() {
        let registry = StoreFactoryRegistry::default();
        let cfg = GdalRuntimeConfig {
            denied_drivers: vec!["ECW".to_owned()],
            ..GdalRuntimeConfig::default()
        };
        register_gdal_factories_with_config(&registry, &cfg).unwrap();

        let err = registry
            .validate_params(
                store_types::GDAL_RASTER,
                &json!({ "uri": "/data/ortho.ecw", "driver": "ECW" }),
            )
            .unwrap_err();
        assert_eq!(err.code(), ErrorCode::Forbidden);
    }

    // -----------------------------------------------------------------------
    // 5. Feature-gated (`gdal-ext`) adapter, pooling, raster & vector tests
    // -----------------------------------------------------------------------

    #[cfg(feature = "gdal-ext")]
    mod gdal_ext_tests {
        use super::*;
        use futures::StreamExt;
        use geo_types::{Coord, Geometry, Point};
        use gs_store_api::StoreHandle;

        fn build_memory_backend() -> Arc<MemoryGdalBackend> {
            let backend = Arc::new(MemoryGdalBackend::new());
            backend.insert_raster(
                "/data/dem.img",
                MemoryRasterFixture {
                    driver_name: "HFA".to_owned(),
                    metadata: sample_coverage_metadata(),
                    fill_value: 325.5,
                },
            );
            backend.insert_raster(
                "/data/ortho.jp2",
                MemoryRasterFixture {
                    driver_name: "JP2OpenJPEG".to_owned(),
                    metadata: sample_coverage_metadata(),
                    fill_value: 120.0,
                },
            );
            backend.insert_panicking("/data/corrupt.img", "simulated native driver fault");

            let schema = FeatureSchema::new(
                "roads",
                vec![
                    FieldDef::new("fid", FieldType::Int64).not_null(),
                    FieldDef::new("name", FieldType::String),
                    FieldDef::new("lanes", FieldType::Int32),
                    FieldDef::geometry("geom", GeometryType::Point, Some(4326)),
                ],
            );
            let f1 = Feature::new("roads.1", Some(Geometry::Point(Point::new(116.3, 39.9))))
                .with_property("fid", 1_i64)
                .with_property("name", "ChangAn Ave")
                .with_property("lanes", 8_i32);
            let f2 = Feature::new("roads.2", Some(Geometry::Point(Point::new(121.4, 31.2))))
                .with_property("fid", 2_i64)
                .with_property("name", "Nanjing Rd")
                .with_property("lanes", 4_i32);

            backend.insert_vector(
                "/data/transport.gdb",
                MemoryVectorFixture {
                    driver_name: "OpenFileGDB".to_owned(),
                    layers: vec![MemoryVectorLayerFixture {
                        meta: NativeLayerMeta {
                            native_name: "roads".to_owned(),
                            title: Some("Primary Roads".to_owned()),
                            geometry_type: Some(GeometryType::Point),
                            native_crs: Some(CrsRef::epsg(4326)),
                            native_bbox: BBox2D::new(116.3, 31.2, 121.4, 39.9),
                            estimated_feature_count: Some(2),
                            is_view: false,
                        },
                        schema,
                        features: vec![f1, f2],
                    }],
                },
            );
            backend
        }

        #[test]
        fn driver_enumerator_lists_filters_and_matches_extensions() {
            let drivers = probe_drivers().unwrap();
            assert!(!drivers.is_empty());

            let enumerator = GdalDriverEnumerator::new(Arc::new(DefaultGdalBackend));
            assert!(enumerator.find_by_short_name("gtiff").unwrap().is_some());
            assert!(!enumerator.find_by_extension(".jp2").unwrap().is_empty());
            assert!(!enumerator.enumerate_raster().unwrap().is_empty());
            assert!(!enumerator.enumerate_vector().unwrap().is_empty());

            let cfg = GdalRuntimeConfig {
                allowed_drivers: vec!["HFA".to_owned(), "OpenFileGDB".to_owned()],
                ..GdalRuntimeConfig::default()
            };
            let filtered = enumerator.enumerate_filtered(&cfg).unwrap();
            assert_eq!(filtered.len(), 2);
        }

        #[tokio::test]
        async fn thread_local_dataset_pool_caches_evicts_invalidates_and_isolates_panics() {
            let backend = build_memory_backend();
            let cfg = GdalRuntimeConfig {
                max_datasets_per_thread: 1,
                ..GdalRuntimeConfig::default()
            };
            let pool = ThreadLocalDatasetPool::new(backend, cfg).unwrap();

            let spec_a = DatasetOpenSpec::read_only("/data/dem.img");
            let spec_b = DatasetOpenSpec::read_only("/data/ortho.jp2");

            // First access -> miss & open; second access on same thread -> cache hit!
            pool.with_dataset(&spec_a, |ds| Ok(ds.driver_name().to_owned()))
                .unwrap();
            pool.with_dataset(&spec_a, |ds| Ok(ds.driver_name().to_owned()))
                .unwrap();
            let stats = pool.stats();
            assert_eq!(stats.opens, 1);
            assert_eq!(stats.cache_misses, 1);
            assert_eq!(stats.cache_hits, 1);
            assert_eq!(pool.current_thread_cached_count(), 1);

            // Opening spec_b evicts spec_a due to max_datasets_per_thread = 1
            pool.with_dataset(&spec_b, |ds| Ok(ds.driver_name().to_owned()))
                .unwrap();
            assert_eq!(pool.stats().evictions_capacity, 1);

            // Cross-thread URI invalidation forces reopen on next access
            pool.invalidate_uri("/data/ortho.jp2");
            pool.with_dataset(&spec_b, |ds| Ok(ds.driver_name().to_owned()))
                .unwrap();
            assert_eq!(pool.stats().opens, 3);

            // Global invalidation clears thread-local cache
            pool.invalidate_all();
            pool.with_dataset(&spec_b, |ds| Ok(ds.driver_name().to_owned()))
                .unwrap();
            assert_eq!(pool.stats().opens, 4);

            // Panic isolation on blocking pool returns structured GsError::Internal instead of crashing!
            let ctx = RequestContext::system(RuntimeMode::ServerHeadless);
            let panic_spec = DatasetOpenSpec::read_only("/data/corrupt.img");
            let err = pool
                .execute_blocking(&ctx, panic_spec, |ds| ds.coverage_metadata())
                .await
                .unwrap_err();
            assert_eq!(err.code(), ErrorCode::Internal);
            assert!(err.to_string().contains("simulated native driver fault"));

            pool.clear_current_thread();
            assert_eq!(pool.current_thread_cached_count(), 0);
        }

        #[tokio::test]
        async fn gdal_coverage_reader_and_ogr_vector_store_end_to_end() {
            let backend = build_memory_backend();
            let pool = Arc::new(
                ThreadLocalDatasetPool::new(backend, GdalRuntimeConfig::default()).unwrap(),
            );
            let registry = StoreFactoryRegistry::default();
            register_gdal_factories_with_pool(&registry, pool);

            let ctx = RequestContext::system(RuntimeMode::DesktopLocal);

            // 1. Open and read GDAL raster coverage through StoreFactoryRegistry
            let raster_handle = registry
                .open(
                    &ctx,
                    store_types::GDAL_RASTER,
                    &json!({ "uri": "/data/dem.img", "driver": "HFA" }),
                )
                .await
                .unwrap();
            let StoreHandle::Raster(reader) = raster_handle else {
                panic!("expected StoreHandle::Raster");
            };
            assert_eq!(reader.metadata().native_name, "dem_srtm");

            let plan = RasterReadPlan {
                bbox: reader.metadata().bounds,
                target_crs: None,
                out_width: 4,
                out_height: 4,
                bands: Some(vec![0]),
                overview_policy: OverviewPolicy::Auto,
                resampling: ResamplingMethod::Bilinear,
                dimensions: DimensionSlice::default(),
                acl_clip_geometry: None,
            };
            let tile = reader.read_window(&ctx, &plan).await.unwrap();
            assert_eq!(tile.width, 4);
            assert_eq!(tile.height, 4);
            assert_eq!(tile.sample_as_f64(0, 2, 2), Some(325.5));

            let sample = reader
                .sample_point(
                    &ctx,
                    Coord { x: 116.0, y: 40.0 },
                    &DimensionSlice::default(),
                )
                .await
                .unwrap()
                .unwrap();
            assert_eq!(sample.values, vec![Some(325.5)]);
            assert!(reader
                .sample_point(&ctx, Coord { x: 0.0, y: 0.0 }, &DimensionSlice::default())
                .await
                .unwrap()
                .is_none());

            // 2. Open and query OGR vector store through StoreFactoryRegistry
            let vec_handle = registry
                .open(
                    &ctx,
                    store_types::OGR_VECTOR,
                    &json!({ "uri": "/data/transport.gdb", "driver": "OpenFileGDB" }),
                )
                .await
                .unwrap();
            let StoreHandle::Vector(store) = vec_handle else {
                panic!("expected StoreHandle::Vector");
            };
            assert_eq!(store.store_type(), store_types::OGR_VECTOR);

            let conn = store.test_connection(&ctx).await.unwrap();
            assert!(conn.ok);
            assert_eq!(conn.native_layer_count, Some(1));

            let layers = store.list_native_layers(&ctx).await.unwrap();
            assert_eq!(layers.len(), 1);
            assert_eq!(layers[0].native_name, "roads");

            let mut query = VectorQuery::new("roads").with_bbox(
                BBox2D::new(115.0, 39.0, 117.0, 41.0).unwrap(),
                Some(CrsRef::epsg(4326)),
            );
            query.properties = Some(vec!["name".to_owned()]);
            assert_eq!(store.count_features(&ctx, &query).await.unwrap(), 1);

            let bounds = store.bounds(&ctx, &query).await.unwrap().unwrap();
            assert!((bounds.min_x - 116.3).abs() < 1e-9);

            let mut stream = store.query_features(&ctx, &query).await.unwrap();
            let batch = stream.next().await.unwrap().unwrap();
            assert_eq!(batch.len(), 1);
            assert_eq!(batch.features[0].id, "roads.1");
            assert_eq!(
                batch.features[0].get("name").and_then(|v| v.as_str()),
                Some("ChangAn Ave")
            );
            assert!(batch.features[0].get("lanes").is_none()); // Projected out!

            let stats = store
                .field_stats(&ctx, "roads", "lanes")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(stats.min, Some(4.0));
            assert_eq!(stats.max, Some(8.0));
            assert_eq!(stats.mean, Some(6.0));
        }

        #[tokio::test]
        async fn worker_ipc_transport_drives_coverage_and_vector_adapters() {
            #[derive(Debug)]
            struct LoopbackWorkerTransport {
                pool: Arc<ThreadLocalDatasetPool>,
            }

            #[async_trait::async_trait]
            impl GdalWorkerTransport for LoopbackWorkerTransport {
                async fn send(&self, request: GdalWorkerRequest) -> GsResult<GdalWorkerResponse> {
                    let req_id = request.request_id;
                    let payload = match request.operation {
                        GdalWorkerOp::Ping => GdalWorkerPayload::Pong {
                            worker_pid: std::process::id(),
                            gdal_version: Some(self.pool.backend().gdal_version()),
                            compiled_in: true,
                            uptime_secs: 1,
                            cached_datasets: self.pool.current_thread_cached_count(),
                        },
                        GdalWorkerOp::InspectCoverage {
                            uri,
                            driver,
                            open_options,
                            subdataset,
                        } => {
                            let spec = DatasetOpenSpec {
                                uri,
                                driver,
                                open_options,
                                subdataset,
                                read_only: true,
                            };
                            let meta =
                                self.pool.with_dataset(&spec, |ds| ds.coverage_metadata())?;
                            GdalWorkerPayload::CoverageMetadata { metadata: meta }
                        }
                        GdalWorkerOp::ReadRasterWindow {
                            uri,
                            driver,
                            open_options,
                            subdataset,
                            plan,
                        } => {
                            let spec = DatasetOpenSpec {
                                uri,
                                driver,
                                open_options,
                                subdataset,
                                read_only: true,
                            };
                            let buf = self
                                .pool
                                .with_dataset(&spec, |ds| ds.read_raster_window(&plan, None))?;
                            let tile = WireRasterTileBuffer::from_buffer(&buf);
                            GdalWorkerPayload::RasterWindow { tile }
                        }
                        GdalWorkerOp::SampleRasterPoint {
                            uri,
                            driver,
                            open_options,
                            subdataset,
                            coord,
                            dimensions,
                        } => {
                            let spec = DatasetOpenSpec {
                                uri,
                                driver,
                                open_options,
                                subdataset,
                                read_only: true,
                            };
                            let sample = self.pool.with_dataset(&spec, |ds| {
                                ds.sample_raster_point(
                                    Coord {
                                        x: coord[0],
                                        y: coord[1],
                                    },
                                    &dimensions,
                                )
                            })?;
                            GdalWorkerPayload::RasterPointSample { sample }
                        }
                        GdalWorkerOp::ListVectorLayers {
                            uri,
                            driver,
                            open_options,
                        } => {
                            let spec = DatasetOpenSpec {
                                uri,
                                driver,
                                open_options,
                                subdataset: None,
                                read_only: true,
                            };
                            let layers = self
                                .pool
                                .with_dataset(&spec, |ds| ds.list_vector_layers())?;
                            GdalWorkerPayload::VectorLayers { layers }
                        }
                        GdalWorkerOp::CountVectorFeatures {
                            uri,
                            driver,
                            open_options,
                            query,
                        } => {
                            let spec = DatasetOpenSpec {
                                uri,
                                driver,
                                open_options,
                                subdataset: None,
                                read_only: true,
                            };
                            let count = self
                                .pool
                                .with_dataset(&spec, |ds| ds.count_vector_features(&query))?;
                            GdalWorkerPayload::VectorCount { count }
                        }
                        other => {
                            return Ok(GdalWorkerResponse::err(
                                req_id,
                                0,
                                WorkerErrorPayload {
                                    code: ErrorCode::UnsupportedOperation,
                                    message: format!("unhandled test op {other:?}"),
                                    locator: None,
                                    gdal_error_num: None,
                                    retryable: false,
                                },
                            ));
                        }
                    };
                    Ok(GdalWorkerResponse::ok(req_id, 1, payload))
                }
            }

            let backend = build_memory_backend();
            let pool = Arc::new(
                ThreadLocalDatasetPool::new(backend, GdalRuntimeConfig::default()).unwrap(),
            );
            let cfg = GdalRuntimeConfig::recommended_for_mode(RuntimeMode::ServerHeadless);
            let worker = Arc::new(
                WorkerProcessClient::new(Arc::new(LoopbackWorkerTransport { pool }), cfg).unwrap(),
            );

            let registry = StoreFactoryRegistry::default();
            register_gdal_factories_with_worker(&registry, Arc::clone(&worker));
            let ctx = RequestContext::system(RuntimeMode::ServerHeadless);

            assert!(matches!(
                worker.ping(&ctx).await.unwrap(),
                GdalWorkerPayload::Pong {
                    compiled_in: true,
                    ..
                }
            ));

            let StoreHandle::Raster(reader) = registry
                .open(
                    &ctx,
                    store_types::GDAL_RASTER,
                    &json!({ "uri": "/data/dem.img" }),
                )
                .await
                .unwrap()
            else {
                panic!("expected raster handle");
            };
            let tile = reader
                .read_window(
                    &ctx,
                    &RasterReadPlan {
                        bbox: reader.metadata().bounds,
                        target_crs: None,
                        out_width: 2,
                        out_height: 2,
                        bands: Some(vec![0]),
                        overview_policy: OverviewPolicy::None,
                        resampling: ResamplingMethod::Nearest,
                        dimensions: DimensionSlice::default(),
                        acl_clip_geometry: None,
                    },
                )
                .await
                .unwrap();
            assert_eq!(tile.sample_as_f64(0, 0, 0), Some(325.5));

            let StoreHandle::Vector(store) = registry
                .open(
                    &ctx,
                    store_types::OGR_VECTOR,
                    &json!({ "uri": "/data/transport.gdb" }),
                )
                .await
                .unwrap()
            else {
                panic!("expected vector handle");
            };
            assert_eq!(
                store
                    .count_features(&ctx, &VectorQuery::new("roads"))
                    .await
                    .unwrap(),
                2
            );
        }
    }
}
