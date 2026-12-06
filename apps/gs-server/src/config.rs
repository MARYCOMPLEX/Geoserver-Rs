//! Server configuration model, `${VAR:-default}` resolution, priority merging,
//! validation (including R10 network-filesystem detection), data-dir layout, and
//! first-boot initialization (`CFG-01`..`CFG-16`, `PER-10`, `AUTH-03`).

use crate::cli::{CliLogFormat, ServeArgs};
use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHasher};
use chrono::Utc;
use gs_kernel::{GsError, GsResult, RuntimeMode, SecretString};
use ipnet::IpNet;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;
use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;
use url::Url;
use uuid::Uuid;

/// Structured log output format (`OBS-01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogFormat {
    #[default]
    Text,
    Json,
}

impl From<CliLogFormat> for LogFormat {
    fn from(value: CliLogFormat) -> Self {
        match value {
            CliLogFormat::Text => Self::Text,
            CliLogFormat::Json => Self::Json,
        }
    }
}

/// Built-in TLS listener configuration (`CFG-12`, `CFG-13`, `SEC-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TlsConfig {
    pub enabled: bool,
    pub cert_path: Option<PathBuf>,
    pub key_path: Option<PathBuf>,
    pub auto_reload: bool,
    pub reload_interval_secs: u64,
    pub hsts_enabled: bool,
    pub hsts_max_age_secs: u64,
}

impl Default for TlsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            cert_path: None,
            key_path: None,
            auto_reload: true,
            reload_interval_secs: 30,
            hsts_enabled: false,
            hsts_max_age_secs: 31_536_000,
        }
    }
}

/// HTTP transport, limits, timeout, and OGC CORS configuration (`CFG-14`, `CFG-15`, `SEC-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HttpConfig {
    /// Maximum incoming request body size in bytes (default: 64 MiB).
    pub max_body_bytes: usize,
    /// Maximum HTTP request header size hint in bytes (default: 64 KiB).
    pub max_header_bytes: usize,
    /// Read timeout in seconds.
    pub read_timeout_secs: u64,
    /// Write timeout in seconds.
    pub write_timeout_secs: u64,
    /// Overall request timeout in seconds.
    pub request_timeout_secs: u64,
    /// Graceful shutdown in-flight drain timeout in seconds (`KRN-21`, `SRV-04`).
    pub shutdown_drain_secs: u64,
    /// Advertise HTTP/2 ALPN when TLS is enabled (`CFG-14`).
    pub enable_http2: bool,
    /// Allowed CORS origins for OGC endpoints ONLY (management `/api/v1/*` NEVER allows CORS, `SEC-03`).
    pub ogc_cors_allowed_origins: Vec<String>,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            max_body_bytes: 64 * 1024 * 1024,
            max_header_bytes: 64 * 1024,
            read_timeout_secs: 30,
            write_timeout_secs: 120,
            request_timeout_secs: 120,
            shutdown_drain_secs: 15,
            enable_http2: true,
            ogc_cors_allowed_origins: vec!["*".to_owned()],
        }
    }
}

/// Security, Host/Origin validation, and path whitelist settings (`B3`, `SEC-01`..`SEC-08`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecurityConfig {
    /// Explicit allowed `Host` header values (host or host:port). Empty uses safe mode defaults.
    pub allowed_hosts: Vec<String>,
    /// Explicit allowed `Origin` header values for `/api/v1/*`. Empty allows same-origin + Tauri origins in desktop mode.
    pub allowed_origins: Vec<String>,
    /// Allow unauthenticated read-only OGC requests in loopback desktop mode (`B3`, `§8.1`).
    pub allow_anonymous_ogc_read: bool,
    /// Bootstrap clean-room sample workspace/metadata on first boot (`CFG-05`).
    pub bootstrap_sample_data: bool,
    /// Allowed local filesystem roots for zero-copy path registration (`IMP-01`, `SEC-08`).
    pub local_path_whitelist: Vec<PathBuf>,
    /// Allow legacy `authkey` URL query parameter for API keys (`R14`, disabled by default).
    pub enable_url_authkey: bool,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            allowed_hosts: Vec::new(),
            allowed_origins: Vec::new(),
            allow_anonymous_ogc_read: true,
            bootstrap_sample_data: true,
            local_path_whitelist: Vec::new(),
            enable_url_authkey: false,
        }
    }
}

/// Structured logging and redaction settings (`OBS-01`..`OBS-03`, `SEC-11`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoggingConfig {
    pub level: String,
    pub format: LogFormat,
    pub access_log: bool,
    pub redact_secrets: bool,
    pub log_to_file: bool,
    pub max_log_files: usize,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: "info".to_owned(),
            format: LogFormat::Text,
            access_log: true,
            redact_secrets: true,
            log_to_file: false,
            max_log_files: 7,
        }
    }
}

/// Graded concurrency pools and rate limiting (`QOS-01`..`QOS-05`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QosConfig {
    pub global_max_concurrency: usize,
    pub render_concurrency: usize,
    pub tile_concurrency: usize,
    pub wfs_export_concurrency: usize,
    pub wcs_concurrency: usize,
    pub admin_concurrency: usize,
}

impl Default for QosConfig {
    fn default() -> Self {
        Self {
            global_max_concurrency: 512,
            render_concurrency: 32,
            tile_concurrency: 128,
            wfs_export_concurrency: 16,
            wcs_concurrency: 8,
            admin_concurrency: 32,
        }
    }
}

/// Global OGC service metadata & formatting defaults (`CFG-10`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalSettings {
    pub contact_organization: String,
    pub contact_email: Option<String>,
    pub charset: String,
    pub coordinate_decimals: u8,
    pub verbose_exceptions: bool,
    pub cite_strict: bool,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            contact_organization: "GeoServer-RS".to_owned(),
            contact_email: None,
            charset: "UTF-8".to_owned(),
            coordinate_decimals: 8,
            verbose_exceptions: false,
            cite_strict: false,
        }
    }
}

/// Top-level `geoserver.toml` configuration contract (`CFG-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub mode: RuntimeMode,
    pub bind_addr: String,
    pub extra_bind_addrs: Vec<String>,
    pub data_dir: PathBuf,
    pub database_url: Option<String>,
    pub proxy_base_url: Option<String>,
    pub trusted_proxies: Vec<String>,
    pub max_memory_mb: usize,
    pub safe_mode: bool,
    pub lan_share: bool,
    pub tls: TlsConfig,
    pub http: HttpConfig,
    pub security: SecurityConfig,
    pub logging: LoggingConfig,
    pub qos: QosConfig,
    pub global: GlobalSettings,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self::default_for_mode(RuntimeMode::ServerHeadless)
    }
}

impl ServerConfig {
    /// Mode-specific default configuration (`CFG-06`).
    #[must_use]
    pub fn default_for_mode(mode: RuntimeMode) -> Self {
        match mode {
            RuntimeMode::DesktopLocal => Self {
                mode: RuntimeMode::DesktopLocal,
                bind_addr: "127.0.0.1:0".to_owned(),
                extra_bind_addrs: Vec::new(),
                data_dir: PathBuf::from("./data_dir"),
                database_url: None,
                proxy_base_url: None,
                trusted_proxies: Vec::new(),
                max_memory_mb: 1024,
                safe_mode: false,
                lan_share: false,
                tls: TlsConfig::default(),
                http: HttpConfig::default(),
                security: SecurityConfig {
                    allow_anonymous_ogc_read: true,
                    ..SecurityConfig::default()
                },
                logging: LoggingConfig::default(),
                qos: QosConfig::default(),
                global: GlobalSettings::default(),
            },
            RuntimeMode::ServerHeadless => Self {
                mode: RuntimeMode::ServerHeadless,
                bind_addr: "127.0.0.1:8080".to_owned(),
                extra_bind_addrs: Vec::new(),
                data_dir: PathBuf::from("./data_dir"),
                database_url: None,
                proxy_base_url: None,
                trusted_proxies: Vec::new(),
                max_memory_mb: 1024,
                safe_mode: false,
                lan_share: false,
                tls: TlsConfig::default(),
                http: HttpConfig::default(),
                security: SecurityConfig {
                    allow_anonymous_ogc_read: true,
                    ..SecurityConfig::default()
                },
                logging: LoggingConfig::default(),
                qos: QosConfig::default(),
                global: GlobalSettings::default(),
            },
        }
    }

    /// Parse a `ServerConfig` from a TOML string after expanding `${VAR:-default}` placeholders (`CFG-03`).
    pub fn from_toml_str_with_env<F>(raw: &str, env_lookup: F) -> GsResult<Self>
    where
        F: Fn(&str) -> Option<String>,
    {
        let expanded = expand_env_placeholders_with(raw, env_lookup)?;
        toml::from_str::<Self>(&expanded).map_err(|e| GsError::Config {
            message: format!("failed to parse geoserver.toml: {e}"),
        })
    }

    /// Load configuration from an optional TOML file, applying env overrides and CLI overrides
    /// according to priority: `CLI > ENV > file > mode defaults` (`CFG-02`).
    pub fn load(config_path: Option<&Path>, serve_args: Option<&ServeArgs>) -> GsResult<Self> {
        Self::load_with_env(config_path, serve_args, |k| std::env::var(k).ok())
    }

    /// Deterministic loader accepting a custom environment variable lookup closure (ideal for tests).
    pub fn load_with_env<F>(
        config_path: Option<&Path>,
        serve_args: Option<&ServeArgs>,
        env_lookup: F,
    ) -> GsResult<Self>
    where
        F: Fn(&str) -> Option<String>,
    {
        let is_child = serve_args.is_some_and(|a| a.child);
        let default_mode = if is_child {
            RuntimeMode::DesktopLocal
        } else {
            RuntimeMode::ServerHeadless
        };

        let mut cfg = if let Some(path) = config_path {
            let raw = fs::read_to_string(path).map_err(|e| GsError::Config {
                message: format!("failed to read config file '{}': {e}", path.display()),
            })?;
            Self::from_toml_str_with_env(&raw, &env_lookup)?
        } else {
            Self::default_for_mode(default_mode)
        };

        if is_child {
            cfg.mode = RuntimeMode::DesktopLocal;
            if config_path.is_none() {
                cfg.bind_addr = "127.0.0.1:0".to_owned();
            }
        }

        // Layer 2: Environment variable overrides (`GEOSERVER_RS_*`, `SRV-06`)
        cfg.apply_env_overrides(&env_lookup)?;

        // Layer 3: Explicit CLI overrides (highest priority)
        if let Some(args) = serve_args {
            cfg.apply_cli_overrides(args)?;
        }

        Ok(cfg)
    }

    /// Apply `GEOSERVER_RS_*` environment variable overrides (`CFG-02`, `SRV-06`).
    pub fn apply_env_overrides<F>(&mut self, env_lookup: &F) -> GsResult<()>
    where
        F: Fn(&str) -> Option<String>,
    {
        if let Some(val) = env_lookup("GEOSERVER_RS_MODE") {
            match val.trim().to_ascii_lowercase().as_str() {
                "desktop" | "desktop_local" => self.mode = RuntimeMode::DesktopLocal,
                "server" | "server_headless" => self.mode = RuntimeMode::ServerHeadless,
                other => {
                    return Err(GsError::Config {
                        message: format!(
                            "invalid GEOSERVER_RS_MODE '{other}' (expected desktop_local or server_headless)"
                        ),
                    });
                }
            }
        }
        if let Some(val) = env_lookup("GEOSERVER_RS_BIND") {
            if !val.trim().is_empty() {
                self.bind_addr = val.trim().to_owned();
            }
        }
        if let Some(val) = env_lookup("GEOSERVER_RS_PORT") {
            let port: u16 = val.trim().parse().map_err(|e| GsError::Config {
                message: format!("invalid GEOSERVER_RS_PORT '{val}': {e}"),
            })?;
            self.bind_addr = replace_bind_port(&self.bind_addr, port)?;
        }
        if let Some(val) = env_lookup("GEOSERVER_RS_DATA_DIR") {
            if !val.trim().is_empty() {
                self.data_dir = PathBuf::from(val.trim());
            }
        }
        if let Some(val) = env_lookup("GEOSERVER_RS_DATABASE_URL") {
            if !val.trim().is_empty() {
                self.database_url = Some(val.trim().to_owned());
            }
        }
        if let Some(val) = env_lookup("GEOSERVER_RS_PROXY_BASE_URL") {
            if !val.trim().is_empty() {
                self.proxy_base_url = Some(val.trim().to_owned());
            }
        }
        if let Some(val) = env_lookup("GEOSERVER_RS_MAX_MEMORY_MB") {
            let mb: usize = val.trim().parse().map_err(|e| GsError::Config {
                message: format!("invalid GEOSERVER_RS_MAX_MEMORY_MB '{val}': {e}"),
            })?;
            self.max_memory_mb = mb;
        }
        if let Some(val) = env_lookup("GEOSERVER_RS_SAFE_MODE") {
            self.safe_mode = parse_env_bool("GEOSERVER_RS_SAFE_MODE", &val)?;
        }
        if let Some(val) = env_lookup("GEOSERVER_RS_LAN_SHARE") {
            self.lan_share = parse_env_bool("GEOSERVER_RS_LAN_SHARE", &val)?;
        }
        if let Some(val) = env_lookup("GEOSERVER_RS_TLS_CERT") {
            if !val.trim().is_empty() {
                self.tls.cert_path = Some(PathBuf::from(val.trim()));
                self.tls.enabled = true;
            }
        }
        if let Some(val) = env_lookup("GEOSERVER_RS_TLS_KEY") {
            if !val.trim().is_empty() {
                self.tls.key_path = Some(PathBuf::from(val.trim()));
                self.tls.enabled = true;
            }
        }
        if let Some(val) = env_lookup("GEOSERVER_RS_LOG_LEVEL") {
            if !val.trim().is_empty() {
                self.logging.level = val.trim().to_owned();
            }
        }
        if let Some(val) = env_lookup("GEOSERVER_RS_LOG_FORMAT") {
            match val.trim().to_ascii_lowercase().as_str() {
                "text" => self.logging.format = LogFormat::Text,
                "json" => self.logging.format = LogFormat::Json,
                other => {
                    return Err(GsError::Config {
                        message: format!(
                            "invalid GEOSERVER_RS_LOG_FORMAT '{other}' (expected text or json)"
                        ),
                    });
                }
            }
        }
        Ok(())
    }

    /// Apply CLI overrides from [`ServeArgs`] (`CFG-02`).
    pub fn apply_cli_overrides(&mut self, args: &ServeArgs) -> GsResult<()> {
        if args.child {
            self.mode = RuntimeMode::DesktopLocal;
        }
        if let Some(ref dir) = args.data_dir {
            self.data_dir = dir.clone();
        }
        if args.lan_share {
            self.lan_share = true;
            // Per §8.1 & DSK-11: LAN sharing requires authentication and binds 0.0.0.0 unless explicit bind passed
            self.security.allow_anonymous_ogc_read = false;
            if args.bind.is_none() {
                let port = self.effective_port().unwrap_or(8080);
                self.bind_addr = format!("0.0.0.0:{port}");
            }
        }
        if let Some(ref bind) = args.bind {
            self.bind_addr = bind.clone();
        }
        if let Some(port) = args.port {
            self.bind_addr = replace_bind_port(&self.bind_addr, port)?;
        }
        if args.safe_mode {
            self.safe_mode = true;
        }
        if let Some(ref cert) = args.tls_cert {
            self.tls.cert_path = Some(cert.clone());
            self.tls.enabled = true;
        }
        if let Some(ref key) = args.tls_key {
            self.tls.key_path = Some(key.clone());
            self.tls.enabled = true;
        }
        if let Some(ref level) = args.log_level {
            self.logging.level = level.clone();
        }
        if let Some(fmt) = args.log_format {
            self.logging.format = fmt.into();
        }
        Ok(())
    }

    /// Parse the primary bind address as a [`SocketAddr`].
    pub fn socket_addr(&self) -> GsResult<SocketAddr> {
        self.bind_addr
            .parse::<SocketAddr>()
            .map_err(|e| GsError::Config {
                message: format!("invalid bind_addr '{}': {e}", self.bind_addr),
            })
    }

    /// Return the configured port from `bind_addr`, if parseable.
    #[must_use]
    pub fn effective_port(&self) -> Option<u16> {
        self.bind_addr.parse::<SocketAddr>().ok().map(|s| s.port())
    }

    /// Parse trusted reverse-proxy CIDRs (`CFG-08`).
    pub fn parsed_trusted_proxies(&self) -> GsResult<Vec<IpNet>> {
        let mut nets = Vec::with_capacity(self.trusted_proxies.len());
        for raw in &self.trusted_proxies {
            if let Ok(net) = raw.parse::<IpNet>() {
                nets.push(net);
            } else if let Ok(ip) = raw.parse::<IpAddr>() {
                nets.push(IpNet::from(ip));
            } else {
                return Err(GsError::Config {
                    message: format!("invalid trusted_proxies entry '{raw}' (expected IP or CIDR)"),
                });
            }
        }
        Ok(nets)
    }

    /// Compute the [`DataDirLayout`] rooted at `self.data_dir`.
    #[must_use]
    pub fn layout(&self) -> DataDirLayout {
        DataDirLayout::new(&self.data_dir)
    }

    /// Resolve effective SQLite file path when using SQLite persistence.
    #[must_use]
    pub fn sqlite_db_path(&self) -> Option<PathBuf> {
        match self.database_url.as_deref() {
            None => Some(self.layout().sqlite_db_path()),
            Some(url) if url.starts_with("sqlite://") => {
                let raw = url.trim_start_matches("sqlite://");
                if raw == ":memory:" || raw.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(raw))
                }
            }
            Some(url) if url.starts_with("sqlite:") => {
                let raw = url.trim_start_matches("sqlite:");
                if raw == ":memory:" || raw.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(raw))
                }
            }
            Some(_) => None,
        }
    }

    /// Validate configuration consistency, network addresses, TLS files, security invariants,
    /// and SQLite network-filesystem safety (`CFG-16`, `B3`, `R10`).
    pub fn validate(&self, strict: bool) -> GsResult<ValidationReport> {
        let mut report = ValidationReport::default();

        // 1. Bind addresses
        let primary = self.socket_addr()?;
        for extra in &self.extra_bind_addrs {
            extra.parse::<SocketAddr>().map_err(|e| GsError::Config {
                message: format!("invalid extra_bind_addrs entry '{extra}': {e}"),
            })?;
        }

        // 2. Memory and QoS sanity
        if self.max_memory_mb < 32 {
            return Err(GsError::Config {
                message: format!(
                    "max_memory_mb ({}) must be at least 32 MiB",
                    self.max_memory_mb
                ),
            });
        }
        if self.http.max_body_bytes == 0 {
            return Err(GsError::Config {
                message: "http.max_body_bytes must be greater than 0".to_owned(),
            });
        }
        if self.http.request_timeout_secs == 0 || self.http.shutdown_drain_secs == 0 {
            return Err(GsError::Config {
                message: "http timeouts must be greater than 0 seconds".to_owned(),
            });
        }
        if self.qos.global_max_concurrency == 0 || self.qos.render_concurrency == 0 {
            return Err(GsError::Config {
                message: "qos concurrency limits must be greater than 0".to_owned(),
            });
        }

        // 3. Proxy base URL & trusted proxies
        if let Some(ref base) = self.proxy_base_url {
            let parsed = Url::parse(base).map_err(|e| GsError::Config {
                message: format!("invalid proxy_base_url '{base}': {e}"),
            })?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(GsError::Config {
                    message: format!("proxy_base_url '{base}' must use http or https scheme"),
                });
            }
        }
        let _ = self.parsed_trusted_proxies()?;

        // 4. TLS validation (`CFG-12`)
        if self.tls.enabled {
            let cert = self.tls.cert_path.as_ref().ok_or_else(|| GsError::Config {
                message: "tls.enabled is true, but tls.cert_path is not set".to_owned(),
            })?;
            let key = self.tls.key_path.as_ref().ok_or_else(|| GsError::Config {
                message: "tls.enabled is true, but tls.key_path is not set".to_owned(),
            })?;
            if strict || cert.exists() || key.exists() {
                if !cert.is_file() {
                    return Err(GsError::Config {
                        message: format!("TLS certificate file not found: '{}'", cert.display()),
                    });
                }
                if !key.is_file() {
                    return Err(GsError::Config {
                        message: format!("TLS private key file not found: '{}'", key.display()),
                    });
                }
            } else {
                report.warnings.push(format!(
                    "TLS files '{}' / '{}' do not exist yet",
                    cert.display(),
                    key.display()
                ));
            }
        }

        // 5. Security invariants (`B3`, `DSK-11`, `§8.1`)
        if self.mode == RuntimeMode::DesktopLocal
            && !primary.ip().is_loopback()
            && self.security.allow_anonymous_ogc_read
        {
            return Err(GsError::Config {
                message: "DesktopLocal mode bound to a non-loopback address requires authentication (disable security.allow_anonymous_ogc_read or enable --lan-share)".to_owned(),
            });
        }
        if self.lan_share && self.security.allow_anonymous_ogc_read {
            return Err(GsError::Config {
                message:
                    "lan_share cannot be combined with anonymous OGC read access (B3 / DSK-11)"
                        .to_owned(),
            });
        }

        // 6. SQLite network filesystem check (`R10`, `PER-10`)
        if let Some(db_path) = self.sqlite_db_path() {
            if let Some(net_fs_reason) = detect_network_filesystem(&db_path) {
                return Err(GsError::Config {
                    message: format!(
                        "SQLite WAL database '{}' appears to reside on a network filesystem ({net_fs_reason}); \
                         SQLite WAL over SMB/NFS risks database corruption (R10). Use a local disk or PostgreSQL instead.",
                        db_path.display()
                    ),
                });
            }
        }

        // 7. Advisory warnings
        if self.security.enable_url_authkey {
            report.warnings.push(
                "security.enable_url_authkey is enabled; prefer X-API-Key header to prevent proxy URL leakage (R14)"
                    .to_owned(),
            );
        }

        Ok(report)
    }

    /// Generate a redacted configuration snapshot suitable for GitOps export (`PER-13`).
    #[must_use]
    pub fn to_redacted_export_value(&self) -> Value {
        let mut val = serde_json::to_value(self).unwrap_or_else(|_| json!({}));
        if let Some(obj) = val.as_object_mut() {
            if let Some(Value::String(dsn)) = obj.get_mut("database_url") {
                if dsn.contains("://") && dsn.contains('@') {
                    *dsn = "${GEOSERVER_RS_DATABASE_URL}".to_owned();
                }
            }
        }
        val
    }

    /// Emit JSON Schema describing `geoserver.toml` (`CFG-01`).
    #[must_use]
    pub fn json_schema() -> Value {
        json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "$id": "urn:geoserver-rs:schema:geoserver-toml:v1",
            "title": "GeoServer-RS ServerConfig (geoserver.toml)",
            "type": "object",
            "properties": {
                "mode": { "type": "string", "enum": ["desktop_local", "server_headless"] },
                "bind_addr": { "type": "string", "default": "127.0.0.1:8080" },
                "extra_bind_addrs": { "type": "array", "items": { "type": "string" } },
                "data_dir": { "type": "string", "default": "./data_dir" },
                "database_url": { "type": ["string", "null"] },
                "proxy_base_url": { "type": ["string", "null"] },
                "trusted_proxies": { "type": "array", "items": { "type": "string" } },
                "max_memory_mb": { "type": "integer", "minimum": 32, "default": 1024 },
                "safe_mode": { "type": "boolean", "default": false },
                "lan_share": { "type": "boolean", "default": false },
                "tls": {
                    "type": "object",
                    "properties": {
                        "enabled": { "type": "boolean" },
                        "cert_path": { "type": ["string", "null"] },
                        "key_path": { "type": ["string", "null"] },
                        "auto_reload": { "type": "boolean" },
                        "reload_interval_secs": { "type": "integer", "minimum": 1 },
                        "hsts_enabled": { "type": "boolean" },
                        "hsts_max_age_secs": { "type": "integer" }
                    }
                },
                "http": {
                    "type": "object",
                    "properties": {
                        "max_body_bytes": { "type": "integer", "minimum": 1 },
                        "max_header_bytes": { "type": "integer", "minimum": 1024 },
                        "read_timeout_secs": { "type": "integer", "minimum": 1 },
                        "write_timeout_secs": { "type": "integer", "minimum": 1 },
                        "request_timeout_secs": { "type": "integer", "minimum": 1 },
                        "shutdown_drain_secs": { "type": "integer", "minimum": 1 },
                        "enable_http2": { "type": "boolean" },
                        "ogc_cors_allowed_origins": { "type": "array", "items": { "type": "string" } }
                    }
                },
                "security": {
                    "type": "object",
                    "properties": {
                        "allowed_hosts": { "type": "array", "items": { "type": "string" } },
                        "allowed_origins": { "type": "array", "items": { "type": "string" } },
                        "allow_anonymous_ogc_read": { "type": "boolean" },
                        "bootstrap_sample_data": { "type": "boolean" },
                        "local_path_whitelist": { "type": "array", "items": { "type": "string" } },
                        "enable_url_authkey": { "type": "boolean" }
                    }
                },
                "logging": {
                    "type": "object",
                    "properties": {
                        "level": { "type": "string" },
                        "format": { "type": "string", "enum": ["text", "json"] },
                        "access_log": { "type": "boolean" },
                        "redact_secrets": { "type": "boolean" },
                        "log_to_file": { "type": "boolean" },
                        "max_log_files": { "type": "integer", "minimum": 1 }
                    }
                }
            }
        })
    }
}

/// Non-fatal validation report returned by [`ServerConfig::validate`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationReport {
    pub warnings: Vec<String>,
}

/// Standard GeoServer-RS data directory layout (`CFG-04`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDirLayout {
    pub root: PathBuf,
    pub db: PathBuf,
    pub resources: PathBuf,
    pub cache: PathBuf,
    pub logs: PathBuf,
    pub tmp: PathBuf,
    pub fonts: PathBuf,
    pub user_projections: PathBuf,
    pub staging: PathBuf,
}

impl DataDirLayout {
    /// Construct the standard 8-folder layout under `root` (`CFG-04`).
    #[must_use]
    pub fn new(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref().to_path_buf();
        Self {
            db: root.join("db"),
            resources: root.join("resources"),
            cache: root.join("cache"),
            logs: root.join("logs"),
            tmp: root.join("tmp"),
            fonts: root.join("fonts"),
            user_projections: root.join("user_projections"),
            staging: root.join("staging"),
            root,
        }
    }

    /// Canonical SQLite catalog file path (`<root>/db/geoserver.db`).
    #[must_use]
    pub fn sqlite_db_path(&self) -> PathBuf {
        self.db.join("geoserver.db")
    }

    /// Engine lockfile path (`<root>/engine.lock`, `DSK-27`).
    #[must_use]
    pub fn lockfile_path(&self) -> PathBuf {
        self.root.join("engine.lock")
    }

    /// Default configuration file path inside data_dir (`<root>/geoserver.toml`).
    #[must_use]
    pub fn config_file_path(&self) -> PathBuf {
        self.root.join("geoserver.toml")
    }

    /// Create all 8 standard subdirectories.
    pub fn ensure_directories(&self) -> GsResult<()> {
        for dir in [
            &self.root,
            &self.db,
            &self.resources,
            &self.cache,
            &self.logs,
            &self.tmp,
            &self.fonts,
            &self.user_projections,
            &self.staging,
        ] {
            fs::create_dir_all(dir).map_err(|e| GsError::Config {
                message: format!("failed to create data directory '{}': {e}", dir.display()),
            })?;
        }
        Ok(())
    }
}

/// Summary returned by [`bootstrap_data_dir`] on startup (`CFG-05`, `AUTH-03`).
#[derive(Debug)]
pub struct FirstBootResult {
    pub sqlite_pool: Option<SqlitePool>,
    /// Populated ONLY on true first boot when a fresh random admin password is generated.
    pub generated_admin_password: Option<SecretString>,
    pub sample_workspace_created: bool,
    pub read_only: bool,
}

/// SQL schema for core catalog & security bootstrap tables (idempotent SQLite WAL DDL).
pub const CORE_SQLITE_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS workspaces (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE,
    namespace_uri TEXT NOT NULL,
    is_default INTEGER NOT NULL DEFAULT 0,
    isolated INTEGER NOT NULL DEFAULT 0,
    settings_json TEXT NOT NULL DEFAULT '{}',
    version INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS stores (
    id TEXT PRIMARY KEY NOT NULL,
    workspace_id TEXT NOT NULL,
    name TEXT NOT NULL,
    store_type TEXT NOT NULL,
    kind TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    conn_encrypted TEXT NOT NULL,
    description TEXT,
    version INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL,
    UNIQUE(workspace_id, name),
    FOREIGN KEY(workspace_id) REFERENCES workspaces(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS resources (
    id TEXT PRIMARY KEY NOT NULL,
    workspace_id TEXT NOT NULL,
    store_id TEXT NOT NULL,
    name TEXT NOT NULL,
    native_name TEXT NOT NULL,
    kind TEXT NOT NULL,
    native_srs TEXT,
    declared_srs TEXT NOT NULL,
    projection_policy TEXT NOT NULL DEFAULT 'FORCE_DECLARED',
    native_bbox_json TEXT,
    latlon_bbox_json TEXT,
    schema_override_json TEXT,
    dimensions_json TEXT NOT NULL DEFAULT '[]',
    sql_view_json TEXT,
    version INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL,
    UNIQUE(store_id, name),
    FOREIGN KEY(store_id) REFERENCES stores(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS layers (
    id TEXT PRIMARY KEY NOT NULL,
    workspace_id TEXT NOT NULL,
    resource_id TEXT NOT NULL,
    name TEXT NOT NULL,
    title TEXT,
    abstract_text TEXT,
    default_style_id TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    advertised INTEGER NOT NULL DEFAULT 1,
    queryable INTEGER NOT NULL DEFAULT 1,
    opaque INTEGER NOT NULL DEFAULT 0,
    tile_cache_config_json TEXT,
    attribution_json TEXT,
    version INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL,
    UNIQUE(workspace_id, name),
    FOREIGN KEY(resource_id) REFERENCES resources(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS styles (
    id TEXT PRIMARY KEY NOT NULL,
    workspace_id TEXT,
    name TEXT NOT NULL,
    source_format TEXT NOT NULL,
    raw_content TEXT NOT NULL,
    compiled_ir_json TEXT,
    legend_config_json TEXT,
    version INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL,
    UNIQUE(workspace_id, name)
);

CREATE TABLE IF NOT EXISTS security_users (
    id TEXT PRIMARY KEY NOT NULL,
    username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    roles_json TEXT NOT NULL DEFAULT '[]',
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS catalog_changelog (
    revision INTEGER PRIMARY KEY AUTOINCREMENT,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    op TEXT NOT NULL,
    actor TEXT NOT NULL,
    changed_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY NOT NULL,
    value_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
"#;

/// Open the SQLite catalog database (respecting `safe_mode` read-only flag) and apply migrations.
pub async fn open_sqlite_pool(db_path: &Path, read_only: bool) -> GsResult<SqlitePool> {
    if !read_only {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent).map_err(|e| GsError::Config {
                message: format!("failed to create db directory '{}': {e}", parent.display()),
            })?;
        }
    } else if !db_path.is_file() {
        return Err(GsError::Config {
            message: format!(
                "safe_mode cannot open missing SQLite catalog database '{}'",
                db_path.display()
            ),
        });
    }

    let mut opts = SqliteConnectOptions::new()
        .filename(db_path)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));

    if read_only {
        opts = opts.read_only(true).create_if_missing(false);
    } else {
        opts = opts
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal);
    }

    let pool = SqlitePoolOptions::new()
        .max_connections(if read_only { 4 } else { 8 })
        .connect_with(opts)
        .await
        .map_err(|e| GsError::Store {
            message: format!(
                "failed to connect SQLite database '{}': {e}",
                db_path.display()
            ),
        })?;

    if !read_only {
        apply_sqlite_schema(&pool).await?;
    }

    Ok(pool)
}

/// Apply full 25-table SQLite schema migrations idempotently (`PER-04`, `PER-05`).
pub async fn apply_sqlite_schema(pool: &SqlitePool) -> GsResult<()> {
    gs_catalog::run_sqlite_migrations(pool).await.map(|_| ())
}

/// Initialize the data directory layout, SQLite database, random initial admin password
/// (in `ServerHeadless` mode if no admin user exists), and optional clean-room sample workspace (`CFG-04`, `CFG-05`, `AUTH-03`).
pub async fn bootstrap_data_dir(config: &ServerConfig) -> GsResult<FirstBootResult> {
    let layout = config.layout();

    // Safe mode opens catalog read-only and never mutates disk or creates accounts (`DSK-31`).
    if config.safe_mode {
        let pool = match config.sqlite_db_path() {
            Some(path) if path.is_file() => Some(open_sqlite_pool(&path, true).await?),
            _ => None,
        };
        return Ok(FirstBootResult {
            sqlite_pool: pool,
            generated_admin_password: None,
            sample_workspace_created: false,
            read_only: true,
        });
    }

    layout.ensure_directories()?;

    let Some(db_path) = config.sqlite_db_path() else {
        return Ok(FirstBootResult {
            sqlite_pool: None,
            generated_admin_password: None,
            sample_workspace_created: false,
            read_only: false,
        });
    };

    let pool = open_sqlite_pool(&db_path, false).await?;

    // Check if an admin user already exists; if not (or if only legacy-hashed migrated users exist
    // and GS_ADMIN_PASSWORD is explicitly configured), initialize/upgrade the Argon2id admin account (`AUTH-03`, `§8.1`).
    let user_count: i64 = sqlx::query("SELECT COUNT(*) as cnt FROM security_users")
        .fetch_one(&pool)
        .await
        .map_err(|e| GsError::Store {
            message: format!("failed querying security_users: {e}"),
        })?
        .get("cnt");
    let argon2_count: i64 = sqlx::query(
        "SELECT COUNT(*) as cnt FROM security_users WHERE password_hash LIKE '$argon2%'",
    )
    .fetch_one(&pool)
    .await
    .map_err(|e| GsError::Store {
        message: format!("failed querying Argon2id security_users: {e}"),
    })?
    .get("cnt");

    let generated_admin_password =
        if argon2_count == 0 && config.mode == RuntimeMode::ServerHeadless {
            let env_pw = std::env::var("GS_ADMIN_PASSWORD")
                .ok()
                .or_else(|| std::env::var("GEOSERVER_RS_ADMIN_PASSWORD").ok())
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            if let Some(configured_pw) = env_pw {
                upsert_admin_user(&pool, "admin", &configured_pw).await?;
                None
            } else if user_count == 0 {
                let password = generate_random_password(24);
                upsert_admin_user(&pool, "admin", password.expose_secret()).await?;
                Some(password)
            } else {
                None
            }
        } else {
            None
        };

    // Bootstrap clean-room demo sample workspace if catalog is empty and enabled (`CFG-05`).
    let mut sample_workspace_created = false;
    if config.security.bootstrap_sample_data {
        let ws_count: i64 = sqlx::query("SELECT COUNT(*) as cnt FROM workspaces")
            .fetch_one(&pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed querying workspaces: {e}"),
            })?
            .get("cnt");
        if ws_count == 0 {
            let ws_id = Uuid::now_v7().to_string();
            let now = Utc::now().to_rfc3339();
            sqlx::query(
                "INSERT INTO workspaces (id, name, namespace_uri, is_default, isolated, settings_json, version, updated_at) \
                 VALUES (?1, ?2, ?3, 1, 0, '{}', 1, ?4)",
            )
            .bind(&ws_id)
            .bind("demo")
            .bind("urn:geoserver-rs:demo")
            .bind(&now)
            .execute(&pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed bootstrapping demo workspace: {e}"),
            })?;

            sqlx::query(
                "INSERT INTO catalog_changelog (entity_type, entity_id, op, actor, changed_at) \
                 VALUES ('workspace', ?1, 'added', 'system-bootstrap', ?2)",
            )
            .bind(&ws_id)
            .bind(&now)
            .execute(&pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed recording bootstrap changelog: {e}"),
            })?;

            sample_workspace_created = true;
        }
    }

    Ok(FirstBootResult {
        sqlite_pool: Some(pool),
        generated_admin_password,
        sample_workspace_created,
        read_only: false,
    })
}

/// Hash a password with Argon2id using CSPRNG salt (`AUTH-02`).
pub fn hash_password_argon2id(plaintext: &str) -> GsResult<String> {
    let mut salt_bytes = [0u8; 16];
    OsRng.fill_bytes(&mut salt_bytes);
    let salt = SaltString::encode_b64(&salt_bytes).map_err(|e| GsError::Crypto {
        message: format!("failed generating Argon2 salt: {e}"),
    })?;
    let argon2 = Argon2::default();
    let hash = argon2
        .hash_password(plaintext.as_bytes(), &salt)
        .map_err(|e| GsError::Crypto {
            message: format!("Argon2id password hashing failed: {e}"),
        })?;
    Ok(hash.to_string())
}

/// Upsert a local administrator account in `security_users` with an Argon2id hash.
pub async fn upsert_admin_user(
    pool: &SqlitePool,
    username: &str,
    plaintext_password: &str,
) -> GsResult<()> {
    let hash = hash_password_argon2id(plaintext_password)?;
    let id = Uuid::now_v7().to_string();
    let now = Utc::now().to_rfc3339();
    let attributes_json =
        r#"{"roles":["ROLE_ADMINISTRATOR","ROLE_AUTHENTICATED"],"groups":["administrators"]}"#;

    sqlx::query(
        "INSERT INTO security_users (id, username, password_hash, legacy_hash_format, enabled, attributes_json, created_at, updated_at) \
         VALUES (?1, ?2, ?3, NULL, 1, ?4, ?5, ?5) \
         ON CONFLICT(username) DO UPDATE SET password_hash = excluded.password_hash, legacy_hash_format = NULL, attributes_json = excluded.attributes_json, enabled = 1, updated_at = excluded.updated_at",
    )
    .bind(&id)
    .bind(username)
    .bind(&hash)
    .bind(attributes_json)
    .bind(&now)
    .execute(pool)
    .await
    .map_err(|e| GsError::Store {
        message: format!("failed upserting admin user '{username}': {e}"),
    })?;
    Ok(())
}

/// Generate a cryptographically secure random alphanumeric/symbol password (`AUTH-03`).
#[must_use]
pub fn generate_random_password(len: usize) -> SecretString {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#%^*_-";
    let mut raw = vec![0u8; len];
    OsRng.fill_bytes(&mut raw);
    let out: String = raw
        .into_iter()
        .map(|b| ALPHABET[(b as usize) % ALPHABET.len()] as char)
        .collect();
    SecretString::new(out)
}

/// Expand `${VAR}` and `${VAR:-default}` (plus `${VAR-default}` and `$$` escape) placeholders
/// using the current process environment (`CFG-03`).
pub fn expand_env_placeholders(input: &str) -> GsResult<String> {
    expand_env_placeholders_with(input, |key| std::env::var(key).ok())
}

/// Expand `${VAR}` and `${VAR:-default}` placeholders using a caller-supplied lookup function.
///
/// Semantics:
/// - `$$` -> literal `$`
/// - `${VAR}` -> value of `VAR`, or `GsError::Config` if unset
/// - `${VAR:-default}` -> value of `VAR` if set and non-empty, otherwise `default`
/// - `${VAR-default}` -> value of `VAR` if set (even if empty), otherwise `default`
pub fn expand_env_placeholders_with<F>(input: &str, lookup: F) -> GsResult<String>
where
    F: Fn(&str) -> Option<String>,
{
    expand_env_placeholders_dyn(input, &lookup)
}

fn expand_env_placeholders_dyn(
    input: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> GsResult<String> {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'$' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'$' {
                out.push('$');
                i += 2;
                continue;
            }
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                // Find matching '}' supporting nested placeholders inside default values
                let start = i + 2;
                let mut depth = 1usize;
                let mut j = start;
                while j < bytes.len() && depth > 0 {
                    if bytes[j] == b'$' && j + 1 < bytes.len() && bytes[j + 1] == b'{' {
                        depth += 1;
                        j += 2;
                        continue;
                    }
                    if bytes[j] == b'}' {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    j += 1;
                }
                if depth != 0 {
                    return Err(GsError::Config {
                        message: "unclosed '${...}' environment variable placeholder in config"
                            .to_owned(),
                    });
                }

                let expr = &input[start..j];
                let resolved = resolve_placeholder_expr(expr, lookup)?;
                out.push_str(&resolved);
                i = j + 1;
                continue;
            }
        }

        // Advance one UTF-8 char
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }

    Ok(out)
}

fn resolve_placeholder_expr(
    expr: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> GsResult<String> {
    if let Some(pos) = expr.find(":-") {
        let var = expr[..pos].trim();
        let default_raw = &expr[pos + 2..];
        validate_env_var_name(var)?;
        match lookup(var) {
            Some(val) if !val.is_empty() => Ok(val),
            _ => expand_env_placeholders_dyn(default_raw, lookup),
        }
    } else if let Some(pos) = expr.find('-') {
        let var = expr[..pos].trim();
        let default_raw = &expr[pos + 1..];
        validate_env_var_name(var)?;
        match lookup(var) {
            Some(val) => Ok(val),
            None => expand_env_placeholders_dyn(default_raw, lookup),
        }
    } else {
        let var = expr.trim();
        validate_env_var_name(var)?;
        lookup(var).ok_or_else(|| GsError::Config {
            message: format!(
                "required environment variable '{var}' referenced by '${{{var}}}' is not set"
            ),
        })
    }
}

fn validate_env_var_name(name: &str) -> GsResult<()> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(GsError::Config {
            message: format!("invalid environment variable name '{name}' in placeholder"),
        });
    }
    Ok(())
}

/// Replace the port portion of a `SocketAddr` bind string while preserving IPv4/IPv6 host.
pub fn replace_bind_port(bind_addr: &str, port: u16) -> GsResult<String> {
    if let Ok(mut sock) = bind_addr.parse::<SocketAddr>() {
        sock.set_port(port);
        return Ok(sock.to_string());
    }
    if let Ok(ip) = bind_addr.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, port).to_string());
    }
    Err(GsError::Config {
        message: format!("cannot apply port override to invalid bind address '{bind_addr}'"),
    })
}

fn parse_env_bool(var_name: &str, raw: &str) -> GsResult<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        other => Err(GsError::Config {
            message: format!("invalid boolean for {var_name}: '{other}'"),
        }),
    }
}

/// Detect whether `path` resides on an SMB/CIFS/NFS/network filesystem where SQLite WAL is unsafe (`R10`, `PER-10`).
#[must_use]
pub fn detect_network_filesystem(path: &Path) -> Option<String> {
    let raw = path.to_string_lossy();

    // Windows UNC share paths (`\\server\share` or `\\?\UNC\server\share` or `//server/share`)
    if raw.starts_with(r"\\?\UNC\")
        || (raw.starts_with(r"\\") && !raw.starts_with(r"\\?\"))
        || raw.starts_with("//")
    {
        return Some("UNC network share".to_owned());
    }

    // Linux `/proc/mounts` check for NFS/CIFS/SMB/SSHFS/GlusterFS/CephFS
    #[cfg(target_os = "linux")]
    {
        if let Ok(mounts) = fs::read_to_string("/proc/mounts") {
            let probe = path
                .canonicalize()
                .ok()
                .or_else(|| path.parent().and_then(|p| p.canonicalize().ok()))
                .unwrap_or_else(|| path.to_path_buf());
            let probe_str = probe.to_string_lossy();
            let mut best_match: Option<(usize, String)> = None;
            for line in mounts.lines() {
                let mut parts = line.split_whitespace();
                let _dev = parts.next();
                let Some(mount_point) = parts.next() else {
                    continue;
                };
                let Some(fs_type) = parts.next() else {
                    continue;
                };
                if probe_str.starts_with(mount_point)
                    && best_match
                        .as_ref()
                        .is_none_or(|(len, _)| mount_point.len() > *len)
                {
                    best_match = Some((mount_point.len(), fs_type.to_owned()));
                }
            }
            if let Some((_, fs_type)) = best_match {
                let lower = fs_type.to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    "nfs"
                        | "nfs4"
                        | "cifs"
                        | "smb"
                        | "smb3"
                        | "smbfs"
                        | "fuse.sshfs"
                        | "glusterfs"
                        | "ceph"
                ) {
                    return Some(format!("mounted filesystem type '{fs_type}'"));
                }
            }
        }
    }

    None
}

/// Parse repeatable `OLD=NEW` path remapping flags into a [`BTreeMap`].
pub fn parse_path_remappings(entries: &[String]) -> GsResult<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for entry in entries {
        let (from, to) = entry
            .split_once('=')
            .ok_or_else(|| GsError::InvalidParameter {
                locator: "remap-path".to_owned(),
                message: format!("invalid --remap-path '{entry}', expected OLD_PREFIX=NEW_PREFIX"),
            })?;
        if from.is_empty() || to.is_empty() {
            return Err(GsError::InvalidParameter {
                locator: "remap-path".to_owned(),
                message: format!("--remap-path '{entry}' must have non-empty source and target"),
            });
        }
        map.insert(from.to_owned(), to.to_owned());
    }
    Ok(map)
}
