//! Wire protocol contracts, IPC DTOs, session token generation, and version
//! compatibility checks between the desktop shell (`gs-desktop`) and sidecar
//! engine (`gs-server`) (`D-13`, `B3`, `DSK-04`, `DSK-23`, `DSK-27`, `DSK-28`).

use chrono::{DateTime, Utc};
use gs_kernel::{GsError, GsResult, SecretString};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Current shell <-> sidecar engine wire handshake protocol version.
pub const ENGINE_PROTOCOL_VERSION: u32 = 1;

/// Length in bytes of CSPRNG desktop session tokens (256-bit entropy).
pub const SESSION_TOKEN_BYTES: usize = 32;

/// Unified Tauri event channel emitted on every engine lifecycle transition.
pub const ENGINE_STATUS_EVENT: &str = "engine://status";

fn default_bind_addr() -> String {
    "127.0.0.1".to_owned()
}

const fn default_protocol_version() -> u32 {
    ENGINE_PROTOCOL_VERSION
}

fn default_now_utc() -> DateTime<Utc> {
    Utc::now()
}

fn default_now_iso() -> String {
    Utc::now().to_rfc3339()
}

const fn default_true() -> bool {
    true
}

/// Handshake JSON line emitted on stdout when `gs-server serve --child` finishes booting (`DSK-23`).
///
/// Accepts both the minimal `{"port":N,"version":"...","pid":P,"protocol":1}` format
/// and extended payloads that include `"bind_addr"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineHandshake {
    pub port: u16,
    #[serde(default = "default_bind_addr")]
    pub bind_addr: String,
    pub version: String,
    pub pid: u32,
    #[serde(default = "default_protocol_version")]
    pub protocol: u32,
}

impl EngineHandshake {
    /// Construct the HTTP base URL for local engine access (using loopback when bound to `0.0.0.0`).
    #[must_use]
    pub fn local_base_url(&self, tls_enabled: bool) -> String {
        let scheme = if tls_enabled { "https" } else { "http" };
        let host = match self.bind_addr.as_str() {
            "" | "0.0.0.0" => "127.0.0.1",
            "::" | "[::]" => "[::1]",
            other => other,
        };
        format!("{scheme}://{host}:{}", self.port)
    }

    /// Parse a single stdout line into an [`EngineHandshake`].
    ///
    /// Returns `Ok(Some(handshake))` when the line is valid ready JSON containing a non-zero port
    /// and non-empty version, `Ok(None)` when the line is non-JSON diagnostic log output, and
    /// `Err` if the line looks like a JSON object claiming readiness but is malformed.
    pub fn try_parse_stdout_line(line: &str) -> GsResult<Option<Self>> {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
            return Ok(None);
        }
        let value: serde_json::Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => return Ok(None),
        };
        let Some(obj) = value.as_object() else {
            return Ok(None);
        };
        // Distinguish ordinary JSON log lines (e.g., tracing JSON with "level"/"fields")
        // from the sidecar ready handshake containing "port" and "pid".
        if !obj.contains_key("port") || !obj.contains_key("pid") {
            return Ok(None);
        }
        let handshake: Self = serde_json::from_value(value).map_err(|e| GsError::Config {
            message: format!("malformed sidecar ready handshake JSON: {e}"),
        })?;
        if handshake.port == 0 {
            return Err(GsError::Config {
                message: "sidecar ready handshake reported port 0".to_owned(),
            });
        }
        if handshake.version.trim().is_empty() {
            return Err(GsError::Config {
                message: "sidecar ready handshake reported empty version".to_owned(),
            });
        }
        Ok(Some(handshake))
    }
}

/// Lock file written inside `<data_dir>/engine.lock` to enforce single-engine
/// ownership and enable attaching to detached background engines (`DSK-26`, `DSK-27`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineLockFile {
    pub pid: u32,
    pub port: u16,
    #[serde(default = "default_bind_addr")]
    pub bind_addr: String,
    pub version: String,
    #[serde(default = "default_protocol_version")]
    pub protocol: u32,
    #[serde(default = "default_now_utc")]
    pub started_at: DateTime<Utc>,
    #[serde(default)]
    pub detached: bool,
    /// Optional non-secret SHA-256 hex prefix of the session token for diagnostics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_fingerprint: Option<String>,
}

impl EngineLockFile {
    /// Convert a lockfile record into an [`EngineHandshake`].
    #[must_use]
    pub fn to_handshake(&self) -> EngineHandshake {
        EngineHandshake {
            port: self.port,
            bind_addr: self.bind_addr.clone(),
            version: self.version.clone(),
            pid: self.pid,
            protocol: self.protocol,
        }
    }
}

/// Supervisor-side lifecycle state of the local `gs-server` sidecar process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    Stopped,
    Starting,
    Running,
    Restarting,
    /// Circuit breaker tripped after repeated rapid crashes; awaits `restart_safe_mode()` (`DSK-31`).
    #[serde(alias = "circuit_open")]
    CircuitBroken,
    /// Running with optional extensions disabled and catalog opened read-only (`DSK-31`).
    SafeMode,
    /// Engine protocol or version incompatible with desktop shell (`DSK-28`).
    Incompatible,
}

impl EngineState {
    /// Map supervisor state onto the frontend `EngineLifecycleState` string contract (`adapter.ts`).
    #[must_use]
    pub const fn to_ui_state(self) -> EngineLifecycleState {
        match self {
            Self::Stopped => EngineLifecycleState::Stopped,
            Self::Starting => EngineLifecycleState::Starting,
            Self::Running => EngineLifecycleState::Ready,
            Self::Restarting => EngineLifecycleState::Restarting,
            Self::CircuitBroken => EngineLifecycleState::Crashed,
            Self::SafeMode => EngineLifecycleState::SafeMode,
            Self::Incompatible => EngineLifecycleState::Incompatible,
        }
    }
}

/// Frontend `EngineLifecycleState` contract matching `ui/src/platform/adapter.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineLifecycleState {
    Starting,
    Ready,
    Restarting,
    Crashed,
    SafeMode,
    Stopped,
    Incompatible,
}

/// Session credentials delivered strictly via Tauri IPC to the WebView (`B3`, `DSK-04`, `AUTH-13`).
///
/// Field names match `LocalEngineSession` in `ui/src/platform/adapter.ts` 1:1.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalEngineSession {
    pub base_url: String,
    pub token: String,
    pub port: u16,
    pub version: String,
    pub pid: u32,
    pub data_dir: String,
    pub safe_mode: bool,
    pub state: EngineLifecycleState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lan_sharing_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_running_on_close: Option<bool>,
}

impl std::fmt::Debug for LocalEngineSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalEngineSession")
            .field("base_url", &self.base_url)
            .field("token", &"[REDACTED]")
            .field("port", &self.port)
            .field("version", &self.version)
            .field("pid", &self.pid)
            .field("data_dir", &self.data_dir)
            .field("safe_mode", &self.safe_mode)
            .field("state", &self.state)
            .field("lan_sharing_enabled", &self.lan_sharing_enabled)
            .field("keep_running_on_close", &self.keep_running_on_close)
            .finish()
    }
}

/// Preserved high-level connection info struct exported from `gs-desktop` (`B3`, `DSK-04`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalEngineConnectionInfo {
    pub base_url: String,
    pub session_token: String,
    pub version: String,
    pub state: EngineState,
}

impl std::fmt::Debug for LocalEngineConnectionInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalEngineConnectionInfo")
            .field("base_url", &self.base_url)
            .field("session_token", &"[REDACTED]")
            .field("version", &self.version)
            .field("state", &self.state)
            .finish()
    }
}

/// Lifecycle event kind matching `EngineLifecycleEvent['type']` in `ui/src/platform/adapter.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineEventKind {
    Ready,
    Restarted,
    Crashed,
    SafeMode,
    Stopped,
    Incompatible,
    Log,
}

impl EngineEventKind {
    /// Tauri event channel name consumed by `TauriPlatformAdapter.onEngineEvent` (`adapter.ts`).
    #[must_use]
    pub const fn channel_name(self) -> &'static str {
        match self {
            Self::Ready => "engine:ready",
            Self::Restarted => "engine:restarted",
            Self::Crashed => "engine:crashed",
            Self::SafeMode => "engine:safe-mode",
            Self::Stopped => "engine:stopped",
            Self::Incompatible => "engine:incompatible",
            Self::Log => "engine:log",
        }
    }
}

/// Lifecycle event payload broadcast from `EngineSupervisor` and forwarded via Tauri IPC
/// on both `kind.channel_name()` and `engine://status` (`DSK-30`, `DSK-31`, `DSK-32`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineLifecycleEvent {
    #[serde(rename = "type")]
    pub kind: EngineEventKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<LocalEngineSession>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recent_logs: Option<Vec<String>>,
    pub timestamp: String,
}

impl EngineLifecycleEvent {
    /// Create a timestamped lifecycle event.
    #[must_use]
    pub fn new(kind: EngineEventKind) -> Self {
        Self {
            kind,
            session: None,
            exit_code: None,
            message: None,
            recent_logs: None,
            timestamp: Utc::now().to_rfc3339(),
        }
    }
}

/// Authentication mechanism for a managed remote GeoServer-RS instance (`adapter.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteAuthKind {
    Bearer,
    ApiKey,
    Basic,
    Oidc,
}

/// Environment tag for visual distinction in the Studio instance switcher (`adapter.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteEnvironment {
    Production,
    Staging,
    Development,
    Custom,
}

/// Connection profile for a managed remote GeoServer-RS instance (`D-07`, `DSK-10`, `SYNC-01`).
///
/// Matches `RemoteInstanceProfile` in `ui/src/platform/adapter.ts`. Secrets are NEVER stored
/// in this struct — they live exclusively in [`crate::credentials`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteInstanceProfile {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub auth_kind: RemoteAuthKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<RemoteEnvironment>,
    #[serde(default = "default_true")]
    pub tls_verify: bool,
    #[serde(default = "default_now_iso")]
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_connected_at: Option<String>,
}

/// System tray status payload matching `TrayEngineStatus` in `ui/src/platform/adapter.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayEngineStatus {
    pub supported: bool,
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    pub keep_running_on_close: bool,
    pub lan_sharing_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lan_bind_address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_installed: Option<bool>,
}

/// LAN sharing configuration matching `LanSharingConfig` in `ui/src/platform/adapter.ts` (`DSK-11`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanSharingConfig {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enable_tls: Option<bool>,
}

impl Default for LanSharingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_address: None,
            enable_tls: Some(false),
        }
    }
}

/// File filter descriptor passed from `openFileDialog` / `saveFileDialog` (`adapter.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDialogFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

/// Position coordinates for native drag-and-drop events.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DropPosition {
    pub x: f64,
    pub y: f64,
}

/// Native drag-and-drop payload forwarded to WebView (`DSK-05`, `adapter.ts`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeFileDropPayload {
    pub paths: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<DropPosition>,
}

/// Outcome of shell/engine compatibility verification (`DSK-28`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolCompatibility {
    Compatible,
    ProtocolMismatch { expected: u32, actual: u32 },
    VersionMismatch { shell: String, engine: String },
}

impl ProtocolCompatibility {
    /// Returns `true` when the engine handshake is compatible with the desktop shell.
    #[must_use]
    pub const fn is_compatible(&self) -> bool {
        matches!(self, Self::Compatible)
    }
}

/// Parse `(major, minor, patch)` from a SemVer string (ignoring pre-release/build suffixes).
#[must_use]
pub fn parse_semver_triplet(version: &str) -> Option<(u64, u64, u64)> {
    let core = version
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Verify shell and sidecar engine wire protocol + SemVer compatibility (`DSK-28`).
///
/// Rules:
/// - `engine_protocol` MUST exactly match `expected_protocol`.
/// - For `0.x.y` pre-1.0 versions, both `major` and `minor` MUST match (`0.1.x` <-> `0.1.y`).
/// - For `>= 1.0.0` versions, `major` MUST match and `engine.minor >= shell.minor` (or equal minor).
#[must_use]
pub fn check_engine_compatibility(
    shell_version: &str,
    engine_version: &str,
    expected_protocol: u32,
    engine_protocol: u32,
) -> ProtocolCompatibility {
    if engine_protocol != expected_protocol {
        return ProtocolCompatibility::ProtocolMismatch {
            expected: expected_protocol,
            actual: engine_protocol,
        };
    }
    let Some((s_maj, s_min, _)) = parse_semver_triplet(shell_version) else {
        return ProtocolCompatibility::VersionMismatch {
            shell: shell_version.to_owned(),
            engine: engine_version.to_owned(),
        };
    };
    let Some((e_maj, e_min, _)) = parse_semver_triplet(engine_version) else {
        return ProtocolCompatibility::VersionMismatch {
            shell: shell_version.to_owned(),
            engine: engine_version.to_owned(),
        };
    };

    let compatible = if s_maj == 0 {
        e_maj == 0 && e_min == s_min
    } else {
        e_maj == s_maj && e_min >= s_min
    };

    if compatible {
        ProtocolCompatibility::Compatible
    } else {
        ProtocolCompatibility::VersionMismatch {
            shell: shell_version.to_owned(),
            engine: engine_version.to_owned(),
        }
    }
}

/// Generate a fresh 256-bit cryptographically secure random session token (`B3`, `DSK-04`).
///
/// Encoded as 64 lowercase hex characters wrapped in [`SecretString`] so it is automatically
/// redacted from logs and zeroized on drop.
#[must_use]
pub fn generate_session_token() -> SecretString {
    let mut bytes = [0u8; SESSION_TOKEN_BYTES];
    OsRng.fill_bytes(&mut bytes);
    let encoded = hex::encode(bytes);
    // Zeroize stack buffer explicitly.
    zeroize::Zeroize::zeroize(&mut bytes);
    SecretString::new(encoded)
}

/// Compute a non-reversible 16-hex-character SHA-256 fingerprint of a session token for
/// lockfile correlation without leaking the secret itself (`SEC-11`).
#[must_use]
pub fn token_fingerprint(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"geoserver-rs:session-fingerprint:v1:");
    hasher.update(token.as_bytes());
    let digest = hasher.finalize();
    hex::encode(&digest[..8])
}
