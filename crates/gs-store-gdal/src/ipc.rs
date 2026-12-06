//! Worker-process IPC protocol for process-isolated GDAL/OGR execution (`GDAL-05`, `R9`, `R12`).
//!
//! In `RuntimeMode::ServerHeadless`, GDAL/OGR C/C++ drivers may run inside a dedicated
//! worker subprocess (`gs-gdal-worker`) rather than in-process, ensuring native faults or
//! excessive memory growth inside legacy drivers cannot crash the main HTTP/OGC server.
//!
//! Wire format options:
//! - Length-prefixed binary frames (`[u32 big-endian length][UTF-8 JSON payload]`) for
//!   pipe / Unix domain socket / named pipe transports.
//! - Newline-delimited JSON (NDJSON) lines for lightweight stdio supervision.

use crate::config::{GdalRuntimeConfig, DEFAULT_IPC_FRAME_BYTES};
use crate::driver_info::GdalDriverInfo;
use crate::error::{gdal_disabled_error, gdal_worker_error};
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, ErrorCode, GsError, GsResult, RequestContext};
use gs_store_api::{
    ConnectionTestResult, CoverageMetadata, DimensionSlice, Feature, FeatureSchema,
    NativeLayerMeta, RasterDataType, RasterPixelSample, RasterReadPlan, RasterSampleData,
    RasterTileBuffer, StoreKind, VectorQuery,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// Current version of the GDAL worker IPC wire protocol.
pub const IPC_PROTOCOL_VERSION: u32 = 1;

/// Re-exported default maximum IPC frame size (64 MiB).
pub const DEFAULT_MAX_FRAME_BYTES: usize = DEFAULT_IPC_FRAME_BYTES;

/// Framed request envelope sent from the GeoServer-RS engine to an isolated GDAL worker (`GDAL-05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GdalWorkerRequest {
    pub protocol_version: u32,
    pub request_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub gdal_options: BTreeMap<String, String>,
    pub operation: GdalWorkerOp,
}

impl GdalWorkerRequest {
    /// Construct a new protocol-v1 worker request with a fresh UUIDv7 correlation ID.
    #[must_use]
    pub fn new(operation: GdalWorkerOp) -> Self {
        Self {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id: Uuid::now_v7(),
            timeout_ms: None,
            gdal_options: BTreeMap::new(),
            operation,
        }
    }

    /// Attach a per-request deadline in milliseconds.
    #[must_use]
    pub const fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = Some(timeout_ms);
        self
    }

    /// Attach GDAL CPL configuration overrides (`GDAL_CACHEMAX`, `GDAL_HTTP_TIMEOUT`, etc.).
    #[must_use]
    pub fn with_gdal_options(mut self, options: BTreeMap<String, String>) -> Self {
        self.gdal_options = options;
        self
    }

    /// Validate wire envelope invariants prior to dispatch.
    pub fn validate(&self) -> GsResult<()> {
        if self.protocol_version != IPC_PROTOCOL_VERSION {
            return Err(GsError::InvalidParameter {
                locator: "protocol_version".to_owned(),
                message: format!(
                    "unsupported GDAL worker IPC protocol version {} (expected {IPC_PROTOCOL_VERSION})",
                    self.protocol_version
                ),
            });
        }
        if let Some(0) = self.timeout_ms {
            return Err(GsError::InvalidParameter {
                locator: "timeout_ms".to_owned(),
                message: "worker request timeout_ms must be > 0".to_owned(),
            });
        }
        Ok(())
    }
}

/// Operation dispatched to an isolated GDAL/OGR worker subprocess (`GDAL-05`, `R9`, `R12`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum GdalWorkerOp {
    /// Liveness and capability handshake.
    Ping,
    /// Graceful worker shutdown signal.
    Shutdown,
    /// Cooperative cancellation of an in-flight worker request (`KRN-05`, `B7`).
    Cancel { target_request_id: Uuid },
    /// Enumerate available GDAL/OGR drivers inside the worker process (`GDAL-06`).
    ProbeDrivers,
    /// Verify connectivity and inspect a raster or vector dataset (`SAPI-12`).
    TestConnection {
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        driver: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        open_options: BTreeMap<String, String>,
        kind: StoreKind,
    },
    /// Inspect static coverage metadata (CRS, bounds, bands, overviews, dimensions).
    InspectCoverage {
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        driver: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        open_options: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subdataset: Option<String>,
    },
    /// Read a windowed raster tile buffer (`GDAL-02`).
    ReadRasterWindow {
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        driver: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        open_options: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subdataset: Option<String>,
        plan: RasterReadPlan,
    },
    /// Sample a single native coordinate for WMS `GetFeatureInfo` (`GDAL-02`).
    SampleRasterPoint {
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        driver: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        open_options: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subdataset: Option<String>,
        coord: [f64; 2],
        dimensions: DimensionSlice,
    },
    /// Enumerate native OGR vector layers in a dataset (`GDAL-03`).
    ListVectorLayers {
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        driver: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        open_options: BTreeMap<String, String>,
    },
    /// Inspect schema of an OGR vector layer (`GDAL-03`).
    DescribeVectorSchema {
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        driver: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        open_options: BTreeMap<String, String>,
        layer_name: String,
    },
    /// Query a bounded batch of OGR vector features (`GDAL-03`).
    QueryVectorFeatures {
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        driver: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        open_options: BTreeMap<String, String>,
        query: VectorQuery,
    },
    /// Count OGR vector features matching `query`.
    CountVectorFeatures {
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        driver: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        open_options: BTreeMap<String, String>,
        query: VectorQuery,
    },
    /// Compute bounding box of OGR vector features matching `query`.
    VectorBounds {
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        driver: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        open_options: BTreeMap<String, String>,
        query: VectorQuery,
    },
    /// Invalidate cached thread-local datasets inside the worker (`POOL-10`).
    EvictDatasetCache {
        /// Specific dataset URI to evict, or `None` to flush the entire worker cache.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uri: Option<String>,
    },
}

/// Framed response envelope returned by an isolated GDAL worker (`GDAL-05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GdalWorkerResponse {
    pub protocol_version: u32,
    pub request_id: Uuid,
    pub elapsed_ms: u64,
    pub result: GdalWorkerResult,
}

impl GdalWorkerResponse {
    /// Construct a successful protocol-v1 response.
    #[must_use]
    pub const fn ok(request_id: Uuid, elapsed_ms: u64, payload: GdalWorkerPayload) -> Self {
        Self {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id,
            elapsed_ms,
            result: GdalWorkerResult::Ok { payload },
        }
    }

    /// Construct an error protocol-v1 response.
    #[must_use]
    pub const fn err(request_id: Uuid, elapsed_ms: u64, error: WorkerErrorPayload) -> Self {
        Self {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id,
            elapsed_ms,
            result: GdalWorkerResult::Err { error },
        }
    }

    /// Unwrap the response payload or convert a worker error into a structured [`GsError`].
    pub fn into_payload(self, expected_request_id: Uuid) -> GsResult<GdalWorkerPayload> {
        if self.protocol_version != IPC_PROTOCOL_VERSION {
            return Err(gdal_worker_error(format!(
                "protocol version mismatch: got {}, expected {IPC_PROTOCOL_VERSION}",
                self.protocol_version
            )));
        }
        if self.request_id != expected_request_id {
            return Err(gdal_worker_error(format!(
                "request_id mismatch: got {}, expected {expected_request_id}",
                self.request_id
            )));
        }
        match self.result {
            GdalWorkerResult::Ok { payload } => Ok(payload),
            GdalWorkerResult::Err { error } => Err(error.into_gs_error()),
        }
    }
}

/// Success or error outcome inside [`GdalWorkerResponse`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum GdalWorkerResult {
    Ok { payload: GdalWorkerPayload },
    Err { error: WorkerErrorPayload },
}

/// Structured error transported across the GDAL worker IPC boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerErrorPayload {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gdal_error_num: Option<i32>,
    #[serde(default)]
    pub retryable: bool,
}

impl WorkerErrorPayload {
    /// Convert a [`GsError`] into a wire-safe [`WorkerErrorPayload`].
    #[must_use]
    pub fn from_gs_error(err: &GsError) -> Self {
        let code = err.code();
        let retryable = matches!(
            code,
            ErrorCode::Timeout | ErrorCode::ExternalServiceError | ErrorCode::MemoryBudgetExceeded
        );
        Self {
            code,
            message: err.to_string(),
            locator: err.locator().map(ToOwned::to_owned),
            gdal_error_num: None,
            retryable,
        }
    }

    /// Reconstruct a [`GsError`] preserving the semantic [`ErrorCode`] and locator.
    #[must_use]
    pub fn into_gs_error(self) -> GsError {
        let detail = match self.gdal_error_num {
            Some(num) => format!("{} (GDAL errno={num})", self.message),
            None => self.message,
        };
        match self.code {
            ErrorCode::MissingParameter => GsError::MissingParameter {
                locator: self.locator.unwrap_or_else(|| "parameter".to_owned()),
                message: detail,
            },
            ErrorCode::InvalidParameter => GsError::InvalidParameter {
                locator: self.locator.unwrap_or_else(|| "parameter".to_owned()),
                message: detail,
            },
            ErrorCode::ValidationFailed => GsError::Validation {
                message: detail,
                locator: self.locator,
            },
            ErrorCode::NotFound => GsError::NotFound {
                entity: self.locator.unwrap_or_else(|| "resource".to_owned()),
                identifier: detail,
            },
            ErrorCode::UnsupportedFormat => GsError::UnsupportedFormat {
                format: self.locator.unwrap_or_else(|| "unknown".to_owned()),
                message: detail,
            },
            ErrorCode::UnsupportedOperation => GsError::UnsupportedOperation {
                operation: self.locator.unwrap_or_else(|| "gdal-ext".to_owned()),
                message: detail,
            },
            ErrorCode::UnsupportedCrs | ErrorCode::CrsError => GsError::Crs {
                message: detail,
                code: self.locator,
            },
            ErrorCode::Timeout => GsError::Timeout { message: detail },
            ErrorCode::Cancelled => GsError::Cancelled,
            ErrorCode::ConfigError => GsError::Config { message: detail },
            ErrorCode::QueryError => GsError::Query { message: detail },
            ErrorCode::ExternalServiceError => GsError::ExternalService { message: detail },
            ErrorCode::StoreError => GsError::Store { message: detail },
            _ => GsError::Internal { message: detail },
        }
    }
}

/// JSON-safe representation of an IEEE 754 `f64` NoData sentinel (preserves `NaN` and `±Inf`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum WireNoDataValue {
    Finite(f64),
    NaN,
    PosInfinity,
    NegInfinity,
}

impl From<f64> for WireNoDataValue {
    fn from(v: f64) -> Self {
        if v.is_nan() {
            Self::NaN
        } else if v.is_infinite() {
            if v.is_sign_positive() {
                Self::PosInfinity
            } else {
                Self::NegInfinity
            }
        } else {
            Self::Finite(v)
        }
    }
}

impl From<WireNoDataValue> for f64 {
    fn from(w: WireNoDataValue) -> Self {
        match w {
            WireNoDataValue::Finite(v) => v,
            WireNoDataValue::NaN => Self::NAN,
            WireNoDataValue::PosInfinity => Self::INFINITY,
            WireNoDataValue::NegInfinity => Self::NEG_INFINITY,
        }
    }
}

/// Wire-serializable raster window buffer using Base64 little-endian sample encoding.
///
/// Encoding raw typed samples in Base64 avoids JSON float lossiness (including `NaN`/`Inf`
/// in `Float32`/`Float64` rasters) and keeps raster IPC frames compact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WireRasterTileBuffer {
    pub width: u32,
    pub height: u32,
    pub band_count: usize,
    pub bounds: BBox2D,
    pub crs: CrsRef,
    pub data_type: RasterDataType,
    pub nodata: Vec<Option<WireNoDataValue>>,
    /// Base64-encoded little-endian band-interleaved-by-pixel (BIP) samples.
    pub samples_le_base64: String,
    /// Optional Base64-encoded per-pixel alpha/validity mask (`0` = masked, `255` = valid).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_mask_base64: Option<String>,
}

impl WireRasterTileBuffer {
    /// Encode a [`RasterTileBuffer`] into its lossless wire representation.
    #[must_use]
    pub fn from_buffer(buf: &RasterTileBuffer) -> Self {
        let raw_bytes: Vec<u8> = match &buf.data {
            RasterSampleData::U8(v) => v.clone(),
            RasterSampleData::I8(v) => v.iter().map(|&x| x.to_le_bytes()[0]).collect(),
            RasterSampleData::U16(v) => {
                let mut out = Vec::with_capacity(v.len().saturating_mul(2));
                for &x in v {
                    out.extend_from_slice(&x.to_le_bytes());
                }
                out
            }
            RasterSampleData::I16(v) => {
                let mut out = Vec::with_capacity(v.len().saturating_mul(2));
                for &x in v {
                    out.extend_from_slice(&x.to_le_bytes());
                }
                out
            }
            RasterSampleData::U32(v) => {
                let mut out = Vec::with_capacity(v.len().saturating_mul(4));
                for &x in v {
                    out.extend_from_slice(&x.to_le_bytes());
                }
                out
            }
            RasterSampleData::I32(v) => {
                let mut out = Vec::with_capacity(v.len().saturating_mul(4));
                for &x in v {
                    out.extend_from_slice(&x.to_le_bytes());
                }
                out
            }
            RasterSampleData::F32(v) => {
                let mut out = Vec::with_capacity(v.len().saturating_mul(4));
                for &x in v {
                    out.extend_from_slice(&x.to_le_bytes());
                }
                out
            }
            RasterSampleData::F64(v) => {
                let mut out = Vec::with_capacity(v.len().saturating_mul(8));
                for &x in v {
                    out.extend_from_slice(&x.to_le_bytes());
                }
                out
            }
        };

        Self {
            width: buf.width,
            height: buf.height,
            band_count: buf.band_count,
            bounds: buf.bounds,
            crs: buf.crs.clone(),
            data_type: buf.data.data_type(),
            nodata: buf
                .nodata
                .iter()
                .map(|opt| opt.map(WireNoDataValue::from))
                .collect(),
            samples_le_base64: BASE64_STANDARD.encode(raw_bytes),
            alpha_mask_base64: buf
                .alpha_mask
                .as_ref()
                .map(|mask| BASE64_STANDARD.encode(mask)),
        }
    }

    /// Decode back into a [`RasterTileBuffer`], validating exact sample and mask lengths.
    pub fn try_into_buffer(self) -> GsResult<RasterTileBuffer> {
        let raw = BASE64_STANDARD
            .decode(self.samples_le_base64.as_bytes())
            .map_err(|e| gdal_worker_error(format!("invalid base64 raster sample payload: {e}")))?;

        let pixel_count = (self.width as usize)
            .checked_mul(self.height as usize)
            .ok_or_else(|| gdal_worker_error("raster tile dimensions overflow usize"))?;
        let expected_samples = pixel_count
            .checked_mul(self.band_count)
            .ok_or_else(|| gdal_worker_error("raster sample count overflows usize"))?;
        let expected_bytes = expected_samples
            .checked_mul(self.data_type.byte_size())
            .ok_or_else(|| gdal_worker_error("raster byte length overflows usize"))?;

        if raw.len() != expected_bytes {
            return Err(gdal_worker_error(format!(
                "raster sample payload length mismatch: got {} bytes, expected {expected_bytes}",
                raw.len()
            )));
        }

        let data = decode_sample_bytes(self.data_type, &raw)?;

        let alpha_mask = match self.alpha_mask_base64 {
            Some(encoded) => {
                let decoded = BASE64_STANDARD.decode(encoded.as_bytes()).map_err(|e| {
                    gdal_worker_error(format!("invalid base64 raster alpha mask: {e}"))
                })?;
                if decoded.len() != pixel_count {
                    return Err(gdal_worker_error(format!(
                        "raster alpha mask length mismatch: got {} bytes, expected {pixel_count}",
                        decoded.len()
                    )));
                }
                Some(decoded)
            }
            None => None,
        };

        Ok(RasterTileBuffer {
            width: self.width,
            height: self.height,
            band_count: self.band_count,
            bounds: self.bounds,
            crs: self.crs,
            nodata: self
                .nodata
                .into_iter()
                .map(|opt| opt.map(f64::from))
                .collect(),
            data,
            alpha_mask,
        })
    }
}

fn decode_sample_bytes(data_type: RasterDataType, raw: &[u8]) -> GsResult<RasterSampleData> {
    match data_type {
        RasterDataType::UInt8 => Ok(RasterSampleData::U8(raw.to_vec())),
        RasterDataType::Int8 => Ok(RasterSampleData::I8(
            raw.iter().map(|&b| i8::from_le_bytes([b])).collect(),
        )),
        RasterDataType::UInt16 => {
            decode_chunks(raw, 2, |c| u16::from_le_bytes([c[0], c[1]])).map(RasterSampleData::U16)
        }
        RasterDataType::Int16 => {
            decode_chunks(raw, 2, |c| i16::from_le_bytes([c[0], c[1]])).map(RasterSampleData::I16)
        }
        RasterDataType::UInt32 => {
            decode_chunks(raw, 4, |c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .map(RasterSampleData::U32)
        }
        RasterDataType::Int32 => {
            decode_chunks(raw, 4, |c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .map(RasterSampleData::I32)
        }
        RasterDataType::Float32 => {
            decode_chunks(raw, 4, |c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .map(RasterSampleData::F32)
        }
        RasterDataType::Float64 => decode_chunks(raw, 8, |c| {
            f64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]])
        })
        .map(RasterSampleData::F64),
    }
}

fn decode_chunks<T, F>(raw: &[u8], width: usize, parse: F) -> GsResult<Vec<T>>
where
    F: Fn(&[u8]) -> T,
{
    let chunks = raw.chunks_exact(width);
    if !chunks.remainder().is_empty() {
        return Err(gdal_worker_error(format!(
            "unaligned raster sample byte buffer (len {} not divisible by {width})",
            raw.len()
        )));
    }
    let mut out = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        out.push(parse(chunk));
    }
    Ok(out)
}

/// Successful payload returned inside [`GdalWorkerResponse`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GdalWorkerPayload {
    Pong {
        worker_pid: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gdal_version: Option<String>,
        compiled_in: bool,
        uptime_secs: u64,
        cached_datasets: usize,
    },
    Ack,
    Drivers {
        drivers: Vec<GdalDriverInfo>,
    },
    ConnectionTest {
        result: ConnectionTestResult,
    },
    CoverageMetadata {
        metadata: CoverageMetadata,
    },
    RasterWindow {
        tile: WireRasterTileBuffer,
    },
    RasterPointSample {
        sample: Option<RasterPixelSample>,
    },
    VectorLayers {
        layers: Vec<NativeLayerMeta>,
    },
    VectorSchema {
        schema: FeatureSchema,
    },
    VectorFeatures {
        schema: FeatureSchema,
        features: Vec<Feature>,
        has_more: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next_offset: Option<u64>,
    },
    VectorCount {
        count: u64,
    },
    VectorBounds {
        bbox: Option<BBox2D>,
    },
}

/// Encode any serializable IPC message as a length-prefixed binary frame:
/// `[u32 big-endian byte length][UTF-8 JSON payload]`.
pub fn encode_frame<T: Serialize>(msg: &T, max_frame_bytes: usize) -> GsResult<Vec<u8>> {
    let payload = serde_json::to_vec(msg)
        .map_err(|e| gdal_worker_error(format!("failed to serialize IPC message: {e}")))?;
    if payload.len() > max_frame_bytes {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: max_frame_bytes as u64,
        });
    }
    let len = u32::try_from(payload.len()).map_err(|_| GsError::PayloadTooLarge {
        limit_bytes: u64::from(u32::MAX),
    })?;
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&len.to_be_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

/// Decode a length-prefixed binary IPC frame, enforcing `max_frame_bytes`.
pub fn decode_frame<T: for<'de> Deserialize<'de>>(
    frame: &[u8],
    max_frame_bytes: usize,
) -> GsResult<T> {
    if frame.len() < 4 {
        return Err(gdal_worker_error(
            "truncated IPC frame: missing 4-byte length header",
        ));
    }
    let declared_len = u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
    if declared_len == 0 {
        return Err(gdal_worker_error("invalid empty IPC frame payload"));
    }
    if declared_len > max_frame_bytes {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: max_frame_bytes as u64,
        });
    }
    let body = &frame[4..];
    if body.len() != declared_len {
        return Err(gdal_worker_error(format!(
            "IPC frame length mismatch: header declared {declared_len} bytes, got {}",
            body.len()
        )));
    }
    serde_json::from_slice(body)
        .map_err(|e| gdal_worker_error(format!("failed to deserialize IPC frame JSON: {e}")))
}

/// Encode an IPC message as a single newline-delimited JSON (NDJSON) line.
pub fn encode_ndjson_line<T: Serialize>(msg: &T, max_frame_bytes: usize) -> GsResult<String> {
    let mut json = serde_json::to_string(msg)
        .map_err(|e| gdal_worker_error(format!("failed to serialize NDJSON IPC message: {e}")))?;
    if json.len() + 1 > max_frame_bytes {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: max_frame_bytes as u64,
        });
    }
    json.push('\n');
    Ok(json)
}

/// Decode a single newline-delimited JSON (NDJSON) IPC line, enforcing `max_frame_bytes`.
pub fn decode_ndjson_line<T: for<'de> Deserialize<'de>>(
    line: &str,
    max_frame_bytes: usize,
) -> GsResult<T> {
    if line.len() > max_frame_bytes {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: max_frame_bytes as u64,
        });
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err(gdal_worker_error("empty NDJSON IPC line"));
    }
    serde_json::from_str(trimmed)
        .map_err(|e| gdal_worker_error(format!("failed to deserialize NDJSON IPC line: {e}")))
}

/// Abstract IPC transport between the GeoServer-RS engine and a GDAL worker subprocess (`GDAL-05`).
#[async_trait]
pub trait GdalWorkerTransport: Send + Sync + std::fmt::Debug + 'static {
    /// Send one [`GdalWorkerRequest`] and await the matching [`GdalWorkerResponse`].
    async fn send(&self, request: GdalWorkerRequest) -> GsResult<GdalWorkerResponse>;
}

/// Default worker transport used when `gdal-ext` is not compiled in.
#[derive(Debug, Default, Clone, Copy)]
pub struct DisabledWorkerTransport;

#[async_trait]
impl GdalWorkerTransport for DisabledWorkerTransport {
    async fn send(&self, request: GdalWorkerRequest) -> GsResult<GdalWorkerResponse> {
        let op_name = format!("{:?}", request.operation);
        Err(gdal_disabled_error(format!("worker_ipc({op_name})")))
    }
}

/// High-level async client wrapping a [`GdalWorkerTransport`] with timeout, cancellation,
/// protocol verification, and GDAL option propagation (`GDAL-05`, `GDAL-07`, `R12`).
#[derive(Debug, Clone)]
pub struct WorkerProcessClient {
    transport: Arc<dyn GdalWorkerTransport>,
    config: GdalRuntimeConfig,
}

impl WorkerProcessClient {
    /// Create a worker client using the supplied transport and validated runtime configuration.
    pub fn new(
        transport: Arc<dyn GdalWorkerTransport>,
        config: GdalRuntimeConfig,
    ) -> GsResult<Self> {
        config.validate()?;
        Ok(Self { transport, config })
    }

    /// Borrow the active runtime configuration.
    #[must_use]
    pub const fn config(&self) -> &GdalRuntimeConfig {
        &self.config
    }

    /// Dispatch a single operation to the isolated worker subprocess with cooperative
    /// cancellation (`RequestContext.cancel_token`) and deadline enforcement.
    pub async fn call(
        &self,
        ctx: &RequestContext,
        operation: GdalWorkerOp,
    ) -> GsResult<GdalWorkerPayload> {
        ctx.check_cancelled()?;
        let request = GdalWorkerRequest::new(operation)
            .with_timeout_ms(self.config.worker_request_timeout_ms)
            .with_gdal_options(self.config.effective_gdal_options());
        request.validate()?;
        let req_id = request.request_id;
        let timeout = Duration::from_millis(self.config.worker_request_timeout_ms);

        let response = tokio::select! {
            biased;
            () = ctx.cancel_token.cancelled() => {
                // Best-effort cancellation notice to the worker; ignore secondary transport errors.
                let cancel_req = GdalWorkerRequest::new(GdalWorkerOp::Cancel {
                    target_request_id: req_id,
                });
                let _ = tokio::time::timeout(
                    Duration::from_millis(250),
                    self.transport.send(cancel_req),
                ).await;
                return Err(GsError::Cancelled);
            }
            res = tokio::time::timeout(timeout, self.transport.send(request)) => {
                match res {
                    Ok(inner) => inner?,
                    Err(_) => {
                        return Err(GsError::Timeout {
                            message: format!(
                                "GDAL worker request {req_id} timed out after {} ms",
                                self.config.worker_request_timeout_ms
                            ),
                        });
                    }
                }
            }
        };

        ctx.check_cancelled()?;
        response.into_payload(req_id)
    }

    /// Perform a worker health check (`Ping`).
    pub async fn ping(&self, ctx: &RequestContext) -> GsResult<GdalWorkerPayload> {
        self.call(ctx, GdalWorkerOp::Ping).await
    }

    /// Probe available drivers inside the worker subprocess (`GDAL-06`).
    pub async fn probe_drivers(&self, ctx: &RequestContext) -> GsResult<Vec<GdalDriverInfo>> {
        match self.call(ctx, GdalWorkerOp::ProbeDrivers).await? {
            GdalWorkerPayload::Drivers { drivers } => Ok(drivers),
            other => Err(gdal_worker_error(format!(
                "unexpected worker response payload for ProbeDrivers: {other:?}"
            ))),
        }
    }

    /// Request cache eviction inside the worker subprocess (`POOL-10`).
    pub async fn evict_cache(&self, ctx: &RequestContext, uri: Option<String>) -> GsResult<()> {
        match self
            .call(ctx, GdalWorkerOp::EvictDatasetCache { uri })
            .await?
        {
            GdalWorkerPayload::Ack => Ok(()),
            other => Err(gdal_worker_error(format!(
                "unexpected worker response payload for EvictDatasetCache: {other:?}"
            ))),
        }
    }
}
