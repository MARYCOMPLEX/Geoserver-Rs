//! Runtime configuration and GDAL CPL option pass-through (`GDAL-04`, `GDAL-05`, `GDAL-07`).
//!
//! Covers:
//! - Execution isolation topology (`InProcess` for desktop sidecar vs `WorkerProcess` for headless servers, `R12`).
//! - Per-thread dataset pool bounds and idle eviction (`R9`).
//! - Safe validation and pass-through of GDAL configuration keys (`GDAL_CACHEMAX`, `GDAL_NUM_THREADS`, `VSI_CACHE`, etc.).

use gs_kernel::{GsError, GsResult, RuntimeMode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Maximum permitted `GDAL_CACHEMAX` configuration in megabytes (64 GiB sanity bound).
pub const MAX_CACHE_MB: usize = 65_536;

/// Maximum cached datasets per worker thread in `ThreadLocalDatasetPool`.
pub const MAX_DATASETS_PER_THREAD: usize = 1024;

/// Maximum number of concurrent GDAL worker subprocesses.
pub const MAX_WORKER_POOL_SIZE: usize = 64;

/// Minimum worker IPC request timeout in milliseconds.
pub const MIN_WORKER_TIMEOUT_MS: u64 = 100;

/// Maximum worker IPC request timeout in milliseconds (10 minutes).
pub const MAX_WORKER_TIMEOUT_MS: u64 = 600_000;

/// Minimum allowed IPC frame limit in bytes (64 KiB).
pub const MIN_IPC_FRAME_BYTES: usize = 64 * 1024;

/// Maximum allowed IPC frame limit in bytes (512 MiB).
pub const MAX_IPC_FRAME_BYTES: usize = 512 * 1024 * 1024;

/// Default maximum IPC frame size (64 MiB).
pub const DEFAULT_IPC_FRAME_BYTES: usize = 64 * 1024 * 1024;

/// Maximum length of a GDAL configuration key.
const MAX_OPTION_KEY_LEN: usize = 128;

/// Maximum length of a GDAL configuration value.
const MAX_OPTION_VALUE_LEN: usize = 4096;

/// Legacy / compact configuration struct preserved for backward compatibility (`GDAL-07`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GdalExtensionConfig {
    pub enabled: bool,
    pub worker_isolation: bool,
    pub cache_max_mb: Option<usize>,
    pub options: BTreeMap<String, String>,
}

/// Process-isolation execution strategy for GDAL/OGR calls (`GDAL-05`, `R9`, `R12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GdalExecutionMode {
    /// Execute GDAL/OGR on a dedicated blocking thread pool using per-thread Dataset pools.
    /// Appropriate for `RuntimeMode::DesktopLocal`, where `gs-server` already runs as an
    /// isolated sidecar child process supervised by the desktop shell (`R12`).
    #[default]
    InProcess,
    /// Offload GDAL/OGR reads to isolated worker subprocess(es) communicating via
    /// [`crate::GdalWorkerRequest`] / [`crate::GdalWorkerResponse`] over framed JSON IPC.
    /// Recommended for `RuntimeMode::ServerHeadless` so native library crashes cannot
    /// bring down the main HTTP/OGC engine (`R12`, `GDAL-05`).
    WorkerProcess,
}

/// Threading policy mapped to `GDAL_NUM_THREADS` (`GDAL-07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(tag = "mode", content = "value", rename_all = "snake_case")]
pub enum GdalThreadSetting {
    /// Leave GDAL default threading unchanged.
    #[default]
    Default,
    /// Pass `GDAL_NUM_THREADS=ALL_CPUS`.
    AllCpus,
    /// Pass an explicit positive thread count (`GDAL_NUM_THREADS=<n>`).
    Count(usize),
}

impl GdalThreadSetting {
    /// Format as a `GDAL_NUM_THREADS` configuration string, or `None` if unspecified.
    #[must_use]
    pub fn to_gdal_value(self) -> Option<String> {
        match self {
            Self::Default => None,
            Self::AllCpus => Some("ALL_CPUS".to_owned()),
            Self::Count(n) => Some(n.to_string()),
        }
    }
}

/// Full runtime configuration for the optional GDAL/OGR extension (`GDAL-04`, `GDAL-05`, `GDAL-07`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GdalRuntimeConfig {
    /// Master runtime toggle. Can be set to `false` (e.g. desktop safe mode) even when
    /// `gdal-ext` is compiled into the binary.
    pub enabled: bool,
    /// Execution isolation strategy (`InProcess` vs `WorkerProcess`, per `R12`).
    pub execution_mode: GdalExecutionMode,
    /// Raster block cache ceiling passed through as `GDAL_CACHEMAX` (in megabytes).
    pub cache_max_mb: Option<usize>,
    /// Internal GDAL thread pool policy (`GDAL_NUM_THREADS`).
    pub num_threads: GdalThreadSetting,
    /// Maximum open GDAL/OGR Dataset handles retained per OS thread (`R9`, `GDAL-04`).
    pub max_datasets_per_thread: usize,
    /// Optional idle eviction TTL in seconds for thread-local Dataset cache entries.
    pub dataset_idle_ttl_secs: Option<u64>,
    /// Number of worker subprocesses when `execution_mode == WorkerProcess` (`GDAL-05`).
    pub worker_pool_size: usize,
    /// Per-request IPC timeout in milliseconds for worker subprocess calls.
    pub worker_request_timeout_ms: u64,
    /// Maximum serialized IPC frame size in bytes (guards against OOM on malformed frames).
    pub worker_max_frame_bytes: usize,
    /// Maximum automatic worker restarts before opening the circuit breaker.
    pub worker_max_restarts: u32,
    /// Optional explicit path to the isolated GDAL worker executable (`gs-gdal-worker` or `gs-server`).
    pub worker_binary: Option<PathBuf>,
    /// Enable GDAL virtual filesystem (`/vsicurl/`, `/vsis3/`) read cache (`VSI_CACHE`).
    pub vsi_cache: bool,
    /// Optional HTTP read timeout in seconds passed through as `GDAL_HTTP_TIMEOUT`.
    pub http_timeout_secs: Option<u32>,
    /// When `true`, sets `GDAL_DISABLE_READDIR_ON_OPEN=EMPTY_DIR` to avoid expensive directory scans.
    pub disable_readdir_on_open: bool,
    /// Optional allow-list of GDAL/OGR driver short names (case-insensitive). Empty means allow all.
    pub allowed_drivers: Vec<String>,
    /// Explicit deny-list of GDAL/OGR driver short names (always takes precedence over allow-list).
    pub denied_drivers: Vec<String>,
    /// Arbitrary additional GDAL CPL configuration key-value pairs (`GDAL-07`).
    pub config_options: BTreeMap<String, String>,
}

impl Default for GdalRuntimeConfig {
    fn default() -> Self {
        Self {
            enabled: cfg!(feature = "gdal-ext"),
            execution_mode: GdalExecutionMode::InProcess,
            cache_max_mb: Some(256),
            num_threads: GdalThreadSetting::Default,
            max_datasets_per_thread: 16,
            dataset_idle_ttl_secs: Some(300),
            worker_pool_size: 2,
            worker_request_timeout_ms: 30_000,
            worker_max_frame_bytes: DEFAULT_IPC_FRAME_BYTES,
            worker_max_restarts: 5,
            worker_binary: None,
            vsi_cache: true,
            http_timeout_secs: Some(30),
            disable_readdir_on_open: true,
            allowed_drivers: Vec::new(),
            denied_drivers: Vec::new(),
            config_options: BTreeMap::new(),
        }
    }
}

impl GdalRuntimeConfig {
    /// Build recommended defaults tailored to [`RuntimeMode`] per `R12` and `GDAL-05`:
    /// - `DesktopLocal`: `InProcess` (the desktop engine is already a supervised child process).
    /// - `ServerHeadless`: `WorkerProcess` (isolates GDAL C/C++ faults from the main server).
    #[must_use]
    pub fn recommended_for_mode(mode: RuntimeMode) -> Self {
        Self {
            execution_mode: match mode {
                RuntimeMode::DesktopLocal => GdalExecutionMode::InProcess,
                RuntimeMode::ServerHeadless => GdalExecutionMode::WorkerProcess,
            },
            ..Self::default()
        }
    }

    /// Validate all configuration bounds, driver lists, and GDAL option keys/values.
    pub fn validate(&self) -> GsResult<()> {
        if let Some(cache_mb) = self.cache_max_mb.filter(|&m| m == 0 || m > MAX_CACHE_MB) {
            return Err(GsError::Validation {
                message: format!(
                    "cache_max_mb must be between 1 and {MAX_CACHE_MB} MiB (got {cache_mb})"
                ),
                locator: Some("cache_max_mb".to_owned()),
            });
        }

        match self.num_threads {
            GdalThreadSetting::Count(n) if n == 0 || n > 256 => {
                return Err(GsError::Validation {
                    message: format!("num_threads count must be between 1 and 256 (got {n})"),
                    locator: Some("num_threads".to_owned()),
                });
            }
            _ => {}
        }

        if self.max_datasets_per_thread == 0
            || self.max_datasets_per_thread > MAX_DATASETS_PER_THREAD
        {
            return Err(GsError::Validation {
                message: format!(
                    "max_datasets_per_thread must be between 1 and {MAX_DATASETS_PER_THREAD} (got {})",
                    self.max_datasets_per_thread
                ),
                locator: Some("max_datasets_per_thread".to_owned()),
            });
        }

        if self.dataset_idle_ttl_secs == Some(0) {
            return Err(GsError::Validation {
                message: "dataset_idle_ttl_secs must be >= 1 when specified (use None to disable TTL eviction)".to_owned(),
                locator: Some("dataset_idle_ttl_secs".to_owned()),
            });
        }

        if self.execution_mode == GdalExecutionMode::WorkerProcess
            && (self.worker_pool_size == 0 || self.worker_pool_size > MAX_WORKER_POOL_SIZE)
        {
            return Err(GsError::Validation {
                message: format!(
                    "worker_pool_size must be between 1 and {MAX_WORKER_POOL_SIZE} in worker_process mode (got {})",
                    self.worker_pool_size
                ),
                locator: Some("worker_pool_size".to_owned()),
            });
        }

        if self.worker_request_timeout_ms < MIN_WORKER_TIMEOUT_MS
            || self.worker_request_timeout_ms > MAX_WORKER_TIMEOUT_MS
        {
            return Err(GsError::Validation {
                message: format!(
                    "worker_request_timeout_ms must be between {MIN_WORKER_TIMEOUT_MS} and {MAX_WORKER_TIMEOUT_MS} (got {})",
                    self.worker_request_timeout_ms
                ),
                locator: Some("worker_request_timeout_ms".to_owned()),
            });
        }

        if self.worker_max_frame_bytes < MIN_IPC_FRAME_BYTES
            || self.worker_max_frame_bytes > MAX_IPC_FRAME_BYTES
        {
            return Err(GsError::Validation {
                message: format!(
                    "worker_max_frame_bytes must be between {MIN_IPC_FRAME_BYTES} and {MAX_IPC_FRAME_BYTES} (got {})",
                    self.worker_max_frame_bytes
                ),
                locator: Some("worker_max_frame_bytes".to_owned()),
            });
        }

        if let Some(http_timeout) = self.http_timeout_secs.filter(|&t| t == 0 || t > 3600) {
            return Err(GsError::Validation {
                message: format!(
                    "http_timeout_secs must be between 1 and 3600 (got {http_timeout})"
                ),
                locator: Some("http_timeout_secs".to_owned()),
            });
        }

        if let Some(bin) = &self.worker_binary {
            let s = bin.to_string_lossy();
            if s.trim().is_empty() || s.contains('\0') {
                return Err(GsError::Validation {
                    message: "worker_binary path must be non-empty and contain no NUL bytes"
                        .to_owned(),
                    locator: Some("worker_binary".to_owned()),
                });
            }
        }

        let mut allowed_norm = BTreeSet::new();
        for drv in &self.allowed_drivers {
            validate_driver_name(drv, "allowed_drivers")?;
            allowed_norm.insert(drv.trim().to_ascii_uppercase());
        }
        for drv in &self.denied_drivers {
            validate_driver_name(drv, "denied_drivers")?;
            let upper = drv.trim().to_ascii_uppercase();
            if allowed_norm.contains(&upper) {
                return Err(GsError::Validation {
                    message: format!(
                        "driver '{drv}' cannot appear in both allowed_drivers and denied_drivers"
                    ),
                    locator: Some("denied_drivers".to_owned()),
                });
            }
        }

        for (k, v) in &self.config_options {
            validate_gdal_option_pair(k, v)?;
        }

        Ok(())
    }

    /// Render the effective GDAL CPL configuration option map (`GDAL-07`).
    ///
    /// Typed settings populate well-known GDAL keys first; explicit entries in
    /// `config_options` are merged on top so administrators can override fine-grained
    /// CPL knobs (e.g. `CPL_VSIL_CURL_CHUNK_SIZE`, `AWS_NO_SIGN_REQUEST`).
    #[must_use]
    pub fn effective_gdal_options(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        if let Some(cache_mb) = self.cache_max_mb {
            out.insert("GDAL_CACHEMAX".to_owned(), cache_mb.to_string());
        }
        if let Some(threads) = self.num_threads.to_gdal_value() {
            out.insert("GDAL_NUM_THREADS".to_owned(), threads);
        }
        out.insert(
            "VSI_CACHE".to_owned(),
            if self.vsi_cache { "TRUE" } else { "FALSE" }.to_owned(),
        );
        if let Some(timeout) = self.http_timeout_secs {
            out.insert("GDAL_HTTP_TIMEOUT".to_owned(), timeout.to_string());
        }
        if self.disable_readdir_on_open {
            out.insert(
                "GDAL_DISABLE_READDIR_ON_OPEN".to_owned(),
                "EMPTY_DIR".to_owned(),
            );
        }
        for (k, v) in &self.config_options {
            out.insert(k.clone(), v.clone());
        }
        out
    }

    /// Return `true` if a driver short name is permitted by `allowed_drivers` / `denied_drivers`.
    #[must_use]
    pub fn is_driver_permitted(&self, driver_short_name: &str) -> bool {
        let target = driver_short_name.trim();
        if target.is_empty() {
            return false;
        }
        if self
            .denied_drivers
            .iter()
            .any(|d| d.trim().eq_ignore_ascii_case(target))
        {
            return false;
        }
        if self.allowed_drivers.is_empty() {
            return true;
        }
        self.allowed_drivers
            .iter()
            .any(|a| a.trim().eq_ignore_ascii_case(target))
    }

    /// Returns `true` when worker subprocess isolation is configured.
    #[must_use]
    pub const fn uses_worker_isolation(&self) -> bool {
        matches!(self.execution_mode, GdalExecutionMode::WorkerProcess)
    }
}

impl From<GdalExtensionConfig> for GdalRuntimeConfig {
    fn from(legacy: GdalExtensionConfig) -> Self {
        Self {
            enabled: legacy.enabled,
            execution_mode: if legacy.worker_isolation {
                GdalExecutionMode::WorkerProcess
            } else {
                GdalExecutionMode::InProcess
            },
            cache_max_mb: legacy.cache_max_mb,
            config_options: legacy.options,
            ..Self::default()
        }
    }
}

impl From<&GdalExtensionConfig> for GdalRuntimeConfig {
    fn from(legacy: &GdalExtensionConfig) -> Self {
        Self::from(legacy.clone())
    }
}

impl From<&GdalRuntimeConfig> for GdalExtensionConfig {
    fn from(cfg: &GdalRuntimeConfig) -> Self {
        Self {
            enabled: cfg.enabled,
            worker_isolation: cfg.uses_worker_isolation(),
            cache_max_mb: cfg.cache_max_mb,
            options: cfg.config_options.clone(),
        }
    }
}

/// Validate a GDAL/OGR driver short name token.
pub(crate) fn validate_driver_name(name: &str, locator: &str) -> GsResult<()> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(GsError::Validation {
            message: format!("driver name '{name}' must be 1..=64 characters"),
            locator: Some(locator.to_owned()),
        });
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' ' | '.'))
    {
        return Err(GsError::Validation {
            message: format!(
                "driver name '{name}' contains invalid characters (allowed: ASCII alphanumeric, space, '_', '-', '.')"
            ),
            locator: Some(locator.to_owned()),
        });
    }
    Ok(())
}

/// Validate a GDAL CPL configuration option key-value pair against injection/control chars.
pub(crate) fn validate_gdal_option_pair(key: &str, value: &str) -> GsResult<()> {
    if key.is_empty() || key.len() > MAX_OPTION_KEY_LEN {
        return Err(GsError::Validation {
            message: format!(
                "GDAL config option key '{key}' must be 1..={MAX_OPTION_KEY_LEN} characters"
            ),
            locator: Some("config_options".to_owned()),
        });
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err(GsError::Validation {
            message: format!(
                "GDAL config option key '{key}' contains invalid characters (only ASCII alphanumeric, '_', '-', '.' allowed)"
            ),
            locator: Some("config_options".to_owned()),
        });
    }
    if value.len() > MAX_OPTION_VALUE_LEN {
        return Err(GsError::Validation {
            message: format!(
                "GDAL config option '{key}' value exceeds maximum length ({MAX_OPTION_VALUE_LEN})"
            ),
            locator: Some("config_options".to_owned()),
        });
    }
    if value.chars().any(|c| matches!(c, '\0' | '\r' | '\n')) {
        return Err(GsError::Validation {
            message: format!(
                "GDAL config option '{key}' value must not contain NUL, CR, or LF characters"
            ),
            locator: Some("config_options".to_owned()),
        });
    }
    Ok(())
}
