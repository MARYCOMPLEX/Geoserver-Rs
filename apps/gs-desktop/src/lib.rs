//! GeoServer-RS Tauri v2 Desktop Workstation Shell (`gs-desktop`, Decision D-13).
//!
//! Supervises `gs-server` as an isolated sidecar child process so engine or native
//! crashes never terminate the desktop UI (`DSK-02`..`DSK-33`).

use chrono::{DateTime, Utc};
use gs_kernel::GsResult;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Handshake payload read from `gs-server serve --child` stdout (`DSK-23`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineHandshake {
    pub port: u16,
    pub bind_addr: String,
    pub version: String,
    pub pid: u32,
}

/// Lock file written inside a data directory to enforce single-engine attachment (`DSK-27`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineLockFile {
    pub pid: u32,
    pub port: u16,
    pub version: String,
    pub started_at: DateTime<Utc>,
    pub detached: bool,
}

/// Lifecycle state of the supervised local `gs-server` engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    Stopped,
    Starting,
    Running,
    Restarting,
    CircuitOpen,
    SafeMode,
}

/// Desktop supervisor configuration (`DSK-02`, `DSK-25`, `DSK-26`, `DSK-31`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupervisorConfig {
    pub engine_binary: PathBuf,
    pub data_dir: PathBuf,
    pub keep_running_on_close: bool,
    pub max_rapid_restarts: u32,
    pub rapid_restart_window_secs: u64,
    pub lan_sharing_enabled: bool,
}

/// Connection profile for a managed remote GeoServer-RS instance (`D-07`, `SYNC-01`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteInstanceProfile {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub auth_mode: String,
    pub allow_insecure_tls: bool,
}

/// Session credentials delivered from the Tauri shell to the WebView strictly via IPC (`B3`, `DSK-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalEngineConnectionInfo {
    pub base_url: String,
    pub session_token: String,
    pub version: String,
    pub state: EngineState,
}

/// Contract for supervising the `gs-server` child process.
pub trait SidecarSupervisor: Send + Sync {
    fn state(&self) -> EngineState;
    fn start(&self) -> GsResult<EngineHandshake>;
    fn restart_safe_mode(&self) -> GsResult<EngineHandshake>;
    fn stop(&self) -> GsResult<()>;
}
