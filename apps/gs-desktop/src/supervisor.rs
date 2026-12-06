//! Sidecar process supervisor (`EngineSupervisor` & [`SidecarSupervisor`]) managing
//! `gs-server serve --child` as an isolated child process (`D-13`, `B3`, `R12`,
//! `DSK-02`..`DSK-04`, `DSK-11`, `DSK-23`..`DSK-32`).

use crate::locks::{
    inspect_running_engine, remove_engine_lock, write_engine_lock_atomic, EngineLockProbe,
};
use crate::logs::{LogStream, RollingLogStore};
use crate::process_binding::{
    configure_command_lifecycle, is_pid_alive, terminate_pid, ChildLifecycleGuard,
};
use crate::protocol::{
    check_engine_compatibility, generate_session_token, token_fingerprint, EngineEventKind,
    EngineHandshake, EngineLifecycleEvent, EngineLockFile, EngineState, LanSharingConfig,
    LocalEngineConnectionInfo, LocalEngineSession, ENGINE_PROTOCOL_VERSION,
};
use chrono::Utc;
use gs_kernel::{GsError, GsResult, MasterKey, SecretString};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{broadcast, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;

const DETACHED_TOKEN_FILENAME: &str = ".detached-session.enc";

/// Desktop supervisor configuration (`DSK-02`, `DSK-11`, `DSK-24`, `DSK-25`, `DSK-26`, `DSK-31`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupervisorConfig {
    /// Path to the `gs-server` sidecar executable.
    pub engine_binary: PathBuf,
    /// Optional prefix arguments passed before `serve --child` (primarily for wrappers/testing).
    #[serde(default)]
    pub extra_args: Vec<String>,
    /// Whether to append standard `serve --child --data-dir <dir>` CLI arguments.
    #[serde(default = "default_true")]
    pub use_standard_serve_args: bool,
    /// Active GeoServer-RS data directory.
    pub data_dir: PathBuf,
    /// Optional directory for supervisor logs & crash dumps (defaults to `<data_dir>/logs`).
    #[serde(default)]
    pub log_dir: Option<PathBuf>,
    /// Bind address override (defaults to `127.0.0.1:0` for ephemeral loopback port).
    #[serde(default = "default_loopback_bind")]
    pub bind_addr: String,
    /// Keep the local engine running in background when the desktop window closes (`DSK-26`).
    pub keep_running_on_close: bool,
    /// Number of rapid crashes within `rapid_restart_window_secs` before tripping circuit breaker (`DSK-31`).
    pub max_rapid_restarts: u32,
    /// Sliding window duration (seconds) for rapid-crash detection (`DSK-31`).
    pub rapid_restart_window_secs: u64,
    /// Startup ready-handshake timeout in milliseconds (`DSK-24`).
    #[serde(default = "default_startup_timeout_ms")]
    pub startup_timeout_ms: u64,
    /// Initial exponential backoff delay in milliseconds before auto-restart (`DSK-02`).
    #[serde(default = "default_initial_backoff_ms")]
    pub initial_backoff_ms: u64,
    /// Maximum exponential backoff cap in milliseconds (`DSK-02`).
    #[serde(default = "default_max_backoff_ms")]
    pub max_backoff_ms: u64,
    /// Enable LAN sharing (`0.0.0.0` bind with mandatory auth per §8.1 / `DSK-11`).
    pub lan_sharing_enabled: bool,
    /// Explicit bind address when LAN sharing is enabled (defaults to `0.0.0.0:0`).
    #[serde(default)]
    pub lan_bind_address: Option<String>,
    /// Enable TLS when LAN sharing is active (`DSK-11`).
    #[serde(default)]
    pub lan_tls_enabled: bool,
    /// Optional TLS certificate path when TLS is enabled.
    #[serde(default)]
    pub tls_cert_path: Option<PathBuf>,
    /// Optional TLS private key path when TLS is enabled.
    #[serde(default)]
    pub tls_key_path: Option<PathBuf>,
    /// Expected desktop shell SemVer version for engine compatibility checks (`DSK-28`).
    #[serde(default = "default_shell_version")]
    pub shell_version: String,
    /// Expected sidecar handshake wire protocol version (`DSK-28`).
    #[serde(default = "default_protocol_version")]
    pub expected_protocol: u32,
    /// Maximum lines held in the in-memory rolling log ring buffer (`DSK-29`).
    #[serde(default = "default_max_log_lines")]
    pub max_log_lines: usize,
    /// Maximum bytes per `engine.log` file before rotation (`DSK-29`).
    #[serde(default = "default_max_log_file_bytes")]
    pub max_log_file_bytes: u64,
    /// Maximum rotated log files retained on disk (`DSK-29`).
    #[serde(default = "default_max_rotated_log_files")]
    pub max_rotated_log_files: usize,
    /// Enable automatic exponential-backoff restart on unexpected crashes (`DSK-02`).
    #[serde(default = "default_true")]
    pub auto_restart_enabled: bool,
    /// Probe loopback TCP port when attaching to an existing `engine.lock` (`DSK-27`).
    #[serde(default = "default_true")]
    pub verify_lock_tcp_port: bool,
}

const fn default_true() -> bool {
    true
}

fn default_loopback_bind() -> String {
    "127.0.0.1:0".to_owned()
}

const fn default_startup_timeout_ms() -> u64 {
    15_000
}

const fn default_initial_backoff_ms() -> u64 {
    500
}

const fn default_max_backoff_ms() -> u64 {
    16_000
}

fn default_shell_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

const fn default_protocol_version() -> u32 {
    ENGINE_PROTOCOL_VERSION
}

const fn default_max_log_lines() -> usize {
    2_000
}

const fn default_max_log_file_bytes() -> u64 {
    5 * 1024 * 1024
}

const fn default_max_rotated_log_files() -> usize {
    5
}

impl SupervisorConfig {
    /// Construct a sensible default desktop supervisor configuration for a binary and data directory.
    #[must_use]
    pub fn new(engine_binary: impl Into<PathBuf>, data_dir: impl Into<PathBuf>) -> Self {
        Self {
            engine_binary: engine_binary.into(),
            extra_args: Vec::new(),
            use_standard_serve_args: true,
            data_dir: data_dir.into(),
            log_dir: None,
            bind_addr: default_loopback_bind(),
            keep_running_on_close: false,
            max_rapid_restarts: 3,
            rapid_restart_window_secs: 60,
            startup_timeout_ms: default_startup_timeout_ms(),
            initial_backoff_ms: default_initial_backoff_ms(),
            max_backoff_ms: default_max_backoff_ms(),
            lan_sharing_enabled: false,
            lan_bind_address: None,
            lan_tls_enabled: false,
            tls_cert_path: None,
            tls_key_path: None,
            shell_version: default_shell_version(),
            expected_protocol: ENGINE_PROTOCOL_VERSION,
            max_log_lines: default_max_log_lines(),
            max_log_file_bytes: default_max_log_file_bytes(),
            max_rotated_log_files: default_max_rotated_log_files(),
            auto_restart_enabled: true,
            verify_lock_tcp_port: true,
        }
    }

    /// Resolve effective log directory (`log_dir` or `<data_dir>/logs`).
    #[must_use]
    pub fn effective_log_dir(&self) -> PathBuf {
        self.log_dir
            .clone()
            .unwrap_or_else(|| self.data_dir.join("logs"))
    }

    /// Resolve effective bind address taking LAN sharing into account (`DSK-11`).
    #[must_use]
    pub fn effective_bind_addr(&self) -> String {
        if self.lan_sharing_enabled {
            self.lan_bind_address
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "0.0.0.0:0".to_owned())
        } else {
            self.bind_addr.clone()
        }
    }
}

/// High-level contract for supervising the `gs-server` sidecar process (`D-13`).
pub trait SidecarSupervisor: Send + Sync {
    fn state(&self) -> EngineState;
    fn start(&self) -> GsResult<EngineHandshake>;
    fn restart_safe_mode(&self) -> GsResult<EngineHandshake>;
    fn stop(&self) -> GsResult<()>;
}

/// Runtime metadata for the currently active (spawned or attached) sidecar process.
struct ActiveProcess {
    generation: u64,
    pid: u32,
    handshake: EngineHandshake,
    session_token: SecretString,
    safe_mode: bool,
    attached_external: bool,
    /// Kept alive while attached so abrupt parent termination delivers stdin EOF to child (`SRV-16`).
    stdin_keepalive: Option<ChildStdin>,
    lifecycle_guard: Option<ChildLifecycleGuard>,
    watchdog_cancel: CancellationToken,
}

impl std::fmt::Debug for ActiveProcess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActiveProcess")
            .field("generation", &self.generation)
            .field("pid", &self.pid)
            .field("handshake", &self.handshake)
            .field("session_token", &"[REDACTED]")
            .field("safe_mode", &self.safe_mode)
            .field("attached_external", &self.attached_external)
            .finish()
    }
}

#[derive(Debug)]
struct SupervisorState {
    config: SupervisorConfig,
    engine_state: EngineState,
    generation: u64,
    active: Option<ActiveProcess>,
    crash_timestamps: VecDeque<Instant>,
    total_restarts: u32,
    last_exit_code: Option<i32>,
    last_error: Option<String>,
}

/// Production sidecar process supervisor for `gs-server serve --child`.
///
/// Handles:
/// - CSPRNG 256-bit session token generation delivered strictly via **stdin** (`B3`, `DSK-04`),
/// - Stdout single-line ready JSON handshake parsing & startup timeout (`DSK-23`, `DSK-24`),
/// - Shell/engine protocol & SemVer compatibility checks (`DSK-28`),
/// - Data-directory `engine.lock` inspection & live-engine attachment (`DSK-26`, `DSK-27`),
/// - OS parent-child lifecycle binding (Windows Job Object / Linux `PR_SET_PDEATHSIG`) & optional detach (`DSK-25`, `DSK-26`),
/// - Rolling stdout/stderr log capture with secret redaction & crash dump persistence (`DSK-16`, `DSK-29`, `DSK-30`),
/// - Exponential-backoff auto-restart & rapid-crash **circuit breaker** with `restart_safe_mode()` (`DSK-02`, `DSK-31`, `DSK-32`).
#[derive(Debug)]
pub struct EngineSupervisor {
    inner: Arc<SupervisorCore>,
}

#[derive(Debug)]
struct SupervisorCore {
    /// Serializes start/stop/restart/detach operations to prevent concurrent spawn races.
    op_lock: AsyncMutex<()>,
    state: Mutex<SupervisorState>,
    logs: Arc<RollingLogStore>,
    events: broadcast::Sender<EngineLifecycleEvent>,
}

impl EngineSupervisor {
    /// Create a new [`EngineSupervisor`] in `EngineState::Stopped` state.
    pub fn new(config: SupervisorConfig) -> GsResult<Self> {
        fs::create_dir_all(&config.data_dir).map_err(|e| GsError::Config {
            message: format!(
                "failed to create data directory '{}': {e}",
                config.data_dir.display()
            ),
        })?;
        let logs = Arc::new(RollingLogStore::new(
            config.effective_log_dir(),
            config.max_log_lines,
            config.max_log_file_bytes,
            config.max_rotated_log_files,
        )?);
        let (events, _) = broadcast::channel(128);

        Ok(Self {
            inner: Arc::new(SupervisorCore {
                op_lock: AsyncMutex::new(()),
                state: Mutex::new(SupervisorState {
                    config,
                    engine_state: EngineState::Stopped,
                    generation: 0,
                    active: None,
                    crash_timestamps: VecDeque::new(),
                    total_restarts: 0,
                    last_exit_code: None,
                    last_error: None,
                }),
                logs,
                events,
            }),
        })
    }

    /// Subscribe to real-time [`EngineLifecycleEvent`] updates (ready, restarted, crashed, safe_mode, stopped, incompatible).
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<EngineLifecycleEvent> {
        self.inner.events.subscribe()
    }

    /// Return the current supervisor lifecycle state.
    #[must_use]
    pub fn state(&self) -> EngineState {
        self.inner.state.lock().engine_state
    }

    /// Return a snapshot of the current supervisor configuration.
    #[must_use]
    pub fn config(&self) -> SupervisorConfig {
        self.inner.state.lock().config.clone()
    }

    /// Return the total number of automatic restarts performed during this supervisor's lifetime.
    #[must_use]
    pub fn total_restarts(&self) -> u32 {
        self.inner.state.lock().total_restarts
    }

    /// Return the last recorded unexpected child exit code, if any.
    #[must_use]
    pub fn last_exit_code(&self) -> Option<i32> {
        self.inner.state.lock().last_exit_code
    }

    /// Return the last error message recorded by the supervisor, if any.
    #[must_use]
    pub fn last_error(&self) -> Option<String> {
        self.inner.state.lock().last_error.clone()
    }

    /// Return `true` if the supervisor is currently attached to a pre-existing engine found via `engine.lock`.
    #[must_use]
    pub fn is_attached_to_existing(&self) -> bool {
        self.inner
            .state
            .lock()
            .active
            .as_ref()
            .is_some_and(|a| a.attached_external)
    }

    /// Return the most recent `tail` engine log lines (secrets redacted) (`DSK-29`).
    #[must_use]
    pub fn get_logs(&self, tail: usize) -> Vec<String> {
        self.inner.logs.tail(tail)
    }

    /// Return a shared handle to the underlying [`RollingLogStore`].
    #[must_use]
    pub fn log_store(&self) -> Arc<RollingLogStore> {
        Arc::clone(&self.inner.logs)
    }

    /// Return the active [`LocalEngineSession`] formatted for Tauri IPC (`adapter.ts`).
    #[must_use]
    pub fn current_session(&self) -> Option<LocalEngineSession> {
        let guard = self.inner.state.lock();
        build_session_from_state(&guard)
    }

    /// Return the active [`LocalEngineConnectionInfo`] contract struct.
    #[must_use]
    pub fn connection_info(&self) -> Option<LocalEngineConnectionInfo> {
        let guard = self.inner.state.lock();
        let active = guard.active.as_ref()?;
        Some(LocalEngineConnectionInfo {
            base_url: active
                .handshake
                .local_base_url(guard.config.lan_sharing_enabled && guard.config.lan_tls_enabled),
            session_token: active.session_token.expose_secret().clone(),
            version: active.handshake.version.clone(),
            state: guard.engine_state,
        })
    }

    /// Start the sidecar engine (or attach to an already-running compatible engine owning `engine.lock`).
    pub async fn start_async(&self) -> GsResult<EngineHandshake> {
        let _op = self.inner.op_lock.lock().await;
        start_or_attach_locked(Arc::clone(&self.inner), false, true, false).await
    }

    /// Restart the engine, optionally switching data directory or enabling safe mode (`DSK-09`, `DSK-31`).
    pub async fn restart_async(
        &self,
        safe_mode: bool,
        new_data_dir: Option<PathBuf>,
    ) -> GsResult<EngineHandshake> {
        let _op = self.inner.op_lock.lock().await;
        stop_locked(&self.inner, false).await?;

        if let Some(dir) = new_data_dir {
            fs::create_dir_all(&dir).map_err(|e| GsError::Config {
                message: format!("failed to prepare data directory '{}': {e}", dir.display()),
            })?;
            let mut guard = self.inner.state.lock();
            guard.config.data_dir = dir;
        }
        {
            let mut guard = self.inner.state.lock();
            guard.crash_timestamps.clear();
            guard.last_error = None;
        }

        start_or_attach_locked(Arc::clone(&self.inner), safe_mode, false, true).await
    }

    /// Reset the circuit breaker and launch the engine in safe mode (`--safe-mode`: optional
    /// extensions disabled, catalog read-only) (`DSK-31`).
    pub async fn restart_safe_mode_async(&self) -> GsResult<EngineHandshake> {
        self.restart_async(true, None).await
    }

    /// Stop the local sidecar engine cleanly and remove its `engine.lock`.
    pub async fn stop_async(&self) -> GsResult<()> {
        let _op = self.inner.op_lock.lock().await;
        stop_locked(&self.inner, false).await
    }

    /// Handle desktop window/app exit (`DSK-25`, `DSK-26`).
    ///
    /// - When `keep_running_on_close` is `true`, marks `engine.lock` as `detached: true`,
    ///   encrypts the active session token for seamless re-attachment on next launch, disarms
    ///   the OS Job Object kill-on-close guard, and leaves `gs-server` running!
    /// - When `keep_running_on_close` is `false`, shuts down the engine cleanly.
    pub async fn shutdown_for_app_close_async(&self) -> GsResult<()> {
        let _op = self.inner.op_lock.lock().await;
        let keep_running = self.inner.state.lock().config.keep_running_on_close;
        stop_locked(&self.inner, keep_running).await
    }

    /// Toggle "keep local service running on close" (`DSK-26`).
    pub fn set_keep_running_on_close(&self, enabled: bool) {
        let mut guard = self.inner.state.lock();
        guard.config.keep_running_on_close = enabled;
        self.inner.logs.push(
            LogStream::Supervisor,
            &format!("keep_running_on_close set to {enabled}"),
        );
    }

    /// Update LAN sharing settings (`DSK-11`, §8.1) and restart the engine if currently running.
    ///
    /// Per §8.1, binding non-loopback addresses (`0.0.0.0` / LAN IP) enforces authenticated mode
    /// (`--lan-share`) and never falls back to anonymous admin access.
    pub async fn set_lan_sharing_async(&self, lan: LanSharingConfig) -> GsResult<()> {
        if lan.enabled {
            if let Some(ref addr) = lan.bind_address {
                let trimmed = addr.trim();
                if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
                    return Err(GsError::invalid_param(
                        "bindAddress",
                        "LAN bind address must be a valid host or host:port",
                    ));
                }
            }
        }

        let was_running = {
            let mut guard = self.inner.state.lock();
            guard.config.lan_sharing_enabled = lan.enabled;
            guard.config.lan_bind_address = lan.bind_address;
            if let Some(tls) = lan.enable_tls {
                guard.config.lan_tls_enabled = tls;
            }
            matches!(
                guard.engine_state,
                EngineState::Running | EngineState::SafeMode
            )
        };

        self.inner.logs.push(
            LogStream::Supervisor,
            &format!("LAN sharing updated: enabled={}", lan.enabled),
        );

        if was_running {
            let safe = self.state() == EngineState::SafeMode;
            self.restart_async(safe, None).await?;
        }
        Ok(())
    }

    /// Compute the exponential backoff duration for crash attempt `attempt` (1-indexed).
    #[must_use]
    pub fn compute_backoff(config: &SupervisorConfig, attempt: u32) -> Duration {
        let shift = attempt.saturating_sub(1).min(10);
        let factor = 1u64.checked_shl(shift).unwrap_or(u64::MAX);
        let ms = config
            .initial_backoff_ms
            .saturating_mul(factor)
            .min(config.max_backoff_ms.max(config.initial_backoff_ms));
        Duration::from_millis(ms)
    }
}

impl SidecarSupervisor for EngineSupervisor {
    fn state(&self) -> EngineState {
        Self::state(self)
    }

    fn start(&self) -> GsResult<EngineHandshake> {
        run_sync(self.start_async())
    }

    fn restart_safe_mode(&self) -> GsResult<EngineHandshake> {
        run_sync(self.restart_safe_mode_async())
    }

    fn stop(&self) -> GsResult<()> {
        run_sync(self.stop_async())
    }
}

fn run_sync<F, T>(fut: F) -> GsResult<T>
where
    F: std::future::Future<Output = GsResult<T>>,
{
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        tokio::task::block_in_place(|| handle.block_on(fut))
    } else {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .map_err(|e| GsError::internal(format!("failed to create Tokio runtime: {e}")))?;
        rt.block_on(fut)
    }
}

fn build_session_from_state(state: &SupervisorState) -> Option<LocalEngineSession> {
    let active = state.active.as_ref()?;
    let tls = state.config.lan_sharing_enabled && state.config.lan_tls_enabled;
    Some(LocalEngineSession {
        base_url: active.handshake.local_base_url(tls),
        token: active.session_token.expose_secret().clone(),
        port: active.handshake.port,
        version: active.handshake.version.clone(),
        pid: active.handshake.pid,
        data_dir: state.config.data_dir.to_string_lossy().into_owned(),
        safe_mode: active.safe_mode,
        state: state.engine_state.to_ui_state(),
        lan_sharing_enabled: Some(state.config.lan_sharing_enabled),
        keep_running_on_close: Some(state.config.keep_running_on_close),
    })
}

async fn start_or_attach_locked(
    core: Arc<SupervisorCore>,
    safe_mode: bool,
    allow_attach: bool,
    is_restart: bool,
) -> GsResult<EngineHandshake> {
    // If already running, return current handshake idempotently.
    {
        let guard = core.state.lock();
        if let Some(ref active) = guard.active {
            if is_pid_alive(active.pid)
                && matches!(
                    guard.engine_state,
                    EngineState::Running | EngineState::SafeMode
                )
            {
                return Ok(active.handshake.clone());
            }
        }
    }

    let cfg = core.state.lock().config.clone();

    // Step 1: Check data-directory lockfile (`engine.lock`) for an already-running engine (`DSK-26`, `DSK-27`).
    if allow_attach && !safe_mode {
        match inspect_running_engine(&cfg.data_dir, cfg.verify_lock_tcp_port)? {
            EngineLockProbe::Alive(lock) => {
                let compat = check_engine_compatibility(
                    &cfg.shell_version,
                    &lock.version,
                    cfg.expected_protocol,
                    lock.protocol,
                );
                if !compat.is_compatible() {
                    let msg = format!(
                        "existing engine in '{}' is incompatible with desktop shell: {compat:?}",
                        cfg.data_dir.display()
                    );
                    mark_incompatible(&core, msg.clone());
                    return Err(GsError::Config { message: msg });
                }

                let handshake = lock.to_handshake();
                let vault_key = derive_data_dir_vault_key(&cfg.data_dir);
                let restored_token = load_detached_session_token(
                    &cfg.data_dir,
                    &vault_key,
                    lock.token_fingerprint.as_deref(),
                )
                .unwrap_or_else(|| SecretString::new(String::new()));
                if !restored_token.expose_secret().is_empty() {
                    core.logs.register_secret(restored_token.expose_secret());
                }

                let watchdog_cancel = CancellationToken::new();
                let generation = {
                    let mut guard = core.state.lock();
                    guard.generation = guard.generation.wrapping_add(1);
                    let gen_id = guard.generation;
                    guard.engine_state = EngineState::Running;
                    guard.last_error = None;
                    guard.active = Some(ActiveProcess {
                        generation: gen_id,
                        pid: lock.pid,
                        handshake: handshake.clone(),
                        session_token: restored_token,
                        safe_mode: false,
                        attached_external: true,
                        stdin_keepalive: None,
                        lifecycle_guard: None,
                        watchdog_cancel: watchdog_cancel.clone(),
                    });
                    gen_id
                };

                core.logs.push(
                    LogStream::Supervisor,
                    &format!(
                        "attached to existing gs-server engine pid={} port={} version={}",
                        handshake.pid, handshake.port, handshake.version
                    ),
                );
                emit_state_event(
                    &core,
                    if is_restart {
                        EngineEventKind::Restarted
                    } else {
                        EngineEventKind::Ready
                    },
                    None,
                    Some(format!(
                        "Attached to running engine on port {}",
                        handshake.port
                    )),
                );

                spawn_attached_liveness_watchdog(
                    Arc::clone(&core),
                    generation,
                    lock.pid,
                    watchdog_cancel,
                );
                return Ok(handshake);
            }
            EngineLockProbe::StaleCleaned(stale) => {
                core.logs.push(
                    LogStream::Supervisor,
                    &format!(
                        "cleaned stale engine.lock (dead pid={}, port={})",
                        stale.pid, stale.port
                    ),
                );
            }
            EngineLockProbe::NotLocked => {}
        }
    }

    // Step 2: Spawn a fresh sidecar child process (`DSK-02`, `DSK-04`, `DSK-23`..`DSK-25`).
    spawn_fresh_child(core, safe_mode, is_restart).await
}

async fn spawn_fresh_child(
    core: Arc<SupervisorCore>,
    safe_mode: bool,
    is_restart: bool,
) -> GsResult<EngineHandshake> {
    let cfg = {
        let mut guard = core.state.lock();
        if !is_restart {
            guard.engine_state = EngineState::Starting;
        }
        guard.config.clone()
    };

    let session_token = generate_session_token();
    core.logs.register_secret(session_token.expose_secret());
    let fingerprint = token_fingerprint(session_token.expose_secret());

    let mut cmd = Command::new(&cfg.engine_binary);
    cmd.args(&cfg.extra_args);
    if cfg.use_standard_serve_args {
        cmd.arg("serve")
            .arg("--child")
            .arg("--data-dir")
            .arg(&cfg.data_dir)
            .arg("--bind")
            .arg(cfg.effective_bind_addr());
        if safe_mode {
            cmd.arg("--safe-mode");
        }
        if cfg.keep_running_on_close {
            cmd.arg("--detached");
        }
        if cfg.lan_sharing_enabled {
            cmd.arg("--lan-share");
            if cfg.lan_tls_enabled {
                if let Some(ref cert) = cfg.tls_cert_path {
                    cmd.arg("--tls-cert").arg(cert);
                }
                if let Some(ref key) = cfg.tls_key_path {
                    cmd.arg("--tls-key").arg(key);
                }
            }
        }
    } else if safe_mode {
        // Still pass `--safe-mode` to mock/custom child binaries so safe mode can be tested end-to-end.
        cmd.arg("--safe-mode");
    }

    // Never place the session token in CLI arguments or environment variables (`B3`, `DSK-04`).
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(false);
    configure_command_lifecycle(&mut cmd, cfg.keep_running_on_close);

    core.logs.push(
        LogStream::Supervisor,
        &format!(
            "spawning sidecar '{}' (data_dir='{}', safe_mode={safe_mode}, token_fp={fingerprint})",
            cfg.engine_binary.display(),
            cfg.data_dir.display()
        ),
    );

    let mut child = cmd.spawn().map_err(|e| {
        let msg = format!(
            "failed to spawn sidecar binary '{}': {e}",
            cfg.engine_binary.display()
        );
        core.logs.push(LogStream::Supervisor, &msg);
        core.state.lock().last_error = Some(msg.clone());
        GsError::Config { message: msg }
    })?;

    let child_pid = child.id().unwrap_or(0);

    // Bind OS parent-child lifecycle (Windows Job Object with KILL_ON_JOB_CLOSE) immediately (`DSK-25`).
    let mut lifecycle_guard =
        match ChildLifecycleGuard::attach(child_pid, !cfg.keep_running_on_close) {
            Ok(g) => Some(g),
            Err(e) => {
                core.logs.push(
                    LogStream::Supervisor,
                    &format!("warning: OS lifecycle binding degraded for pid={child_pid}: {e}"),
                );
                None
            }
        };

    // Deliver the 256-bit CSPRNG session token strictly over stdin (`B3`, `DSK-04`).
    let mut stdin = child.stdin.take().ok_or_else(|| {
        if let Some(ref mut g) = lifecycle_guard {
            g.terminate_now();
        }
        GsError::internal("sidecar child stdin pipe unavailable")
    })?;
    let token_line = format!("{}\n", session_token.expose_secret());
    if let Err(e) = stdin.write_all(token_line.as_bytes()).await {
        if let Some(ref mut g) = lifecycle_guard {
            g.terminate_now();
        }
        let _ = child.kill().await;
        return Err(GsError::internal(format!(
            "failed writing session token to sidecar stdin: {e}"
        )));
    }
    if let Err(e) = stdin.flush().await {
        if let Some(ref mut g) = lifecycle_guard {
            g.terminate_now();
        }
        let _ = child.kill().await;
        return Err(GsError::internal(format!(
            "failed flushing session token to sidecar stdin: {e}"
        )));
    }

    // Drain stderr concurrently from the very beginning so the child can never block on stderr pipe.
    if let Some(stderr) = child.stderr.take() {
        let logs = Arc::clone(&core.logs);
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                logs.push(LogStream::Stderr, &line);
            }
        });
    }

    // Read stdout lines until single-line ready JSON arrives or startup timeout expires (`DSK-23`, `DSK-24`).
    let stdout = child.stdout.take().ok_or_else(|| {
        if let Some(ref mut g) = lifecycle_guard {
            g.terminate_now();
        }
        GsError::internal("sidecar child stdout pipe unavailable")
    })?;
    let mut stdout_lines = BufReader::new(stdout).lines();

    let timeout = Duration::from_millis(cfg.startup_timeout_ms.max(100));
    let handshake_res = tokio::time::timeout(timeout, async {
        while let Some(line) = stdout_lines
            .next_line()
            .await
            .map_err(|e| GsError::internal(format!("error reading sidecar stdout: {e}")))?
        {
            core.logs.push(LogStream::Stdout, &line);
            if let Some(hs) = EngineHandshake::try_parse_stdout_line(&line)? {
                return Ok(hs);
            }
        }
        let exit_code = child.wait().await.ok().and_then(|s| s.code());
        Err(GsError::internal(format!(
            "sidecar exited before emitting ready handshake (exit_code={exit_code:?})"
        )))
    })
    .await;

    let handshake = match handshake_res {
        Ok(Ok(hs)) => hs,
        Ok(Err(err)) => {
            if let Some(ref mut g) = lifecycle_guard {
                g.terminate_now();
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            core.logs
                .push(LogStream::Supervisor, &format!("startup failed: {err}"));
            core.state.lock().last_error = Some(err.to_string());
            return Err(err);
        }
        Err(_) => {
            if let Some(ref mut g) = lifecycle_guard {
                g.terminate_now();
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            let msg = format!(
                "sidecar startup timed out after {} ms waiting for ready JSON handshake",
                cfg.startup_timeout_ms
            );
            core.logs.push(LogStream::Supervisor, &msg);
            core.state.lock().last_error = Some(msg.clone());
            return Err(GsError::Timeout { message: msg });
        }
    };

    // Continue draining stdout in background so long-running engine stdout never stalls.
    {
        let logs = Arc::clone(&core.logs);
        tokio::spawn(async move {
            while let Ok(Some(line)) = stdout_lines.next_line().await {
                logs.push(LogStream::Stdout, &line);
            }
        });
    }

    // Verify shell <-> engine protocol and SemVer compatibility (`DSK-28`).
    let compat = check_engine_compatibility(
        &cfg.shell_version,
        &handshake.version,
        cfg.expected_protocol,
        handshake.protocol,
    );
    if !compat.is_compatible() {
        if let Some(ref mut g) = lifecycle_guard {
            g.terminate_now();
        }
        let _ = child.kill().await;
        let _ = child.wait().await;
        let msg = format!(
            "sidecar version/protocol incompatible (shell={} protocol={}, engine={} protocol={}): {:?}",
            cfg.shell_version, cfg.expected_protocol, handshake.version, handshake.protocol, compat
        );
        mark_incompatible(&core, msg.clone());
        return Err(GsError::Config { message: msg });
    }

    // Record data-dir engine.lock (respecting actual child pid & port) (`DSK-27`).
    let effective_pid = if handshake.pid > 0 {
        handshake.pid
    } else {
        child_pid
    };
    let lock = EngineLockFile {
        pid: effective_pid,
        port: handshake.port,
        bind_addr: handshake.bind_addr.clone(),
        version: handshake.version.clone(),
        protocol: handshake.protocol,
        started_at: Utc::now(),
        detached: false,
        token_fingerprint: Some(fingerprint),
    };
    let _ = write_engine_lock_atomic(&cfg.data_dir, &lock);

    let watchdog_cancel = CancellationToken::new();
    let generation = {
        let mut guard = core.state.lock();
        guard.generation = guard.generation.wrapping_add(1);
        let gen_id = guard.generation;
        guard.engine_state = if safe_mode {
            EngineState::SafeMode
        } else {
            EngineState::Running
        };
        guard.last_error = None;
        guard.active = Some(ActiveProcess {
            generation: gen_id,
            pid: effective_pid,
            handshake: handshake.clone(),
            session_token,
            safe_mode,
            attached_external: false,
            stdin_keepalive: Some(stdin),
            lifecycle_guard,
            watchdog_cancel: watchdog_cancel.clone(),
        });
        gen_id
    };

    core.logs.push(
        LogStream::Supervisor,
        &format!(
            "sidecar ready pid={} port={} version={} protocol={} safe_mode={safe_mode}",
            effective_pid, handshake.port, handshake.version, handshake.protocol
        ),
    );

    let event_kind = if safe_mode {
        EngineEventKind::SafeMode
    } else if is_restart {
        EngineEventKind::Restarted
    } else {
        EngineEventKind::Ready
    };
    emit_state_event(
        &core,
        event_kind,
        None,
        Some(format!(
            "Engine listening on {}",
            handshake.local_base_url(cfg.lan_sharing_enabled && cfg.lan_tls_enabled)
        )),
    );

    spawn_child_watchdog(Arc::clone(&core), generation, child, watchdog_cancel);
    Ok(handshake)
}

async fn stop_locked(core: &Arc<SupervisorCore>, detach_instead: bool) -> GsResult<()> {
    let taken = {
        let mut guard = core.state.lock();
        guard.generation = guard.generation.wrapping_add(1);
        let active = guard.active.take();
        let data_dir = guard.config.data_dir.clone();
        if !detach_instead {
            guard.engine_state = EngineState::Stopped;
        }
        (active, data_dir)
    };

    let (Some(mut active), data_dir) = taken else {
        if !detach_instead {
            emit_state_event(
                core,
                EngineEventKind::Stopped,
                None,
                Some("Engine stopped".to_owned()),
            );
        }
        return Ok(());
    };

    // Cancel watchdog BEFORE terminating/detaching so it never treats shutdown as a crash.
    active.watchdog_cancel.cancel();

    if detach_instead {
        // Persist encrypted session token so the next shell launch can seamlessly re-attach (`DSK-26`).
        let vault_key = derive_data_dir_vault_key(&data_dir);
        let _ = save_detached_session_token(
            &data_dir,
            &vault_key,
            active.session_token.expose_secret(),
        );
        let lock = EngineLockFile {
            pid: active.pid,
            port: active.handshake.port,
            bind_addr: active.handshake.bind_addr.clone(),
            version: active.handshake.version.clone(),
            protocol: active.handshake.protocol,
            started_at: Utc::now(),
            detached: true,
            token_fingerprint: Some(token_fingerprint(active.session_token.expose_secret())),
        };
        let _ = write_engine_lock_atomic(&data_dir, &lock);
        if let Some(ref mut guard) = active.lifecycle_guard {
            guard.detach()?;
        }
        // Drop stdin keepalive only after detaching; child running with keep_running_on_close stays alive.
        drop(active.stdin_keepalive);
        core.logs.push(
            LogStream::Supervisor,
            &format!(
                "detached sidecar pid={} port={} for background operation (keep_running_on_close=true)",
                active.pid, active.handshake.port
            ),
        );
        return Ok(());
    }

    // Graceful shutdown: close stdin first (signals stdin EOF to `gs-server`), wait briefly, then enforce kill.
    drop(active.stdin_keepalive);
    let _ = remove_detached_session_token(&data_dir);

    let pid = active.pid;
    if is_pid_alive(pid) {
        let deadline = Instant::now() + Duration::from_millis(500);
        while is_pid_alive(pid) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    if let Some(ref mut guard) = active.lifecycle_guard {
        guard.terminate_now();
    } else if is_pid_alive(pid) {
        let _ = terminate_pid(pid);
    }

    let _ = remove_engine_lock(&data_dir, Some(pid));
    core.logs
        .push(LogStream::Supervisor, &format!("stopped sidecar pid={pid}"));
    emit_state_event(
        core,
        EngineEventKind::Stopped,
        None,
        Some("Local engine stopped cleanly".to_owned()),
    );
    Ok(())
}

fn spawn_child_watchdog(
    core: Arc<SupervisorCore>,
    generation: u64,
    mut child: Child,
    cancel: CancellationToken,
) {
    tokio::spawn(async move {
        let exit_status = tokio::select! {
            _ = cancel.cancelled() => {
                // Intentional stop/restart/detach; reap if already exited without triggering crash recovery.
                let _ = child.try_wait();
                return;
            }
            res = child.wait() => res,
        };

        let exit_code = exit_status.ok().and_then(|s| s.code());
        handle_unexpected_exit(core, generation, exit_code, cancel).await;
    });
}

fn spawn_attached_liveness_watchdog(
    core: Arc<SupervisorCore>,
    generation: u64,
    pid: u32,
    cancel: CancellationToken,
) {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(Duration::from_millis(250)) => {
                    if !is_pid_alive(pid) {
                        handle_unexpected_exit(core, generation, None, cancel).await;
                        return;
                    }
                }
            }
        }
    });
}

async fn handle_unexpected_exit(
    core: Arc<SupervisorCore>,
    generation: u64,
    exit_code: Option<i32>,
    cancel: CancellationToken,
) {
    let (cfg, was_safe_mode, consecutive_crashes, circuit_broken) = {
        let _op = core.op_lock.lock().await;
        if cancel.is_cancelled() {
            return;
        }

        let mut guard = core.state.lock();
        if guard.generation != generation {
            return;
        }
        let was_safe = guard.active.as_ref().is_some_and(|a| a.safe_mode);
        let dead_pid = guard.active.as_ref().map(|a| a.pid);
        let data_dir = guard.config.data_dir.clone();
        guard.active = None;
        guard.last_exit_code = exit_code;
        if let Some(pid) = dead_pid {
            let _ = remove_engine_lock(&data_dir, Some(pid));
        }

        let window = Duration::from_secs(guard.config.rapid_restart_window_secs.max(1));
        let now = Instant::now();
        while guard
            .crash_timestamps
            .front()
            .is_some_and(|ts| now.duration_since(*ts) > window)
        {
            guard.crash_timestamps.pop_front();
        }
        guard.crash_timestamps.push_back(now);
        let crashes = u32::try_from(guard.crash_timestamps.len()).unwrap_or(u32::MAX);
        let tripped = crashes >= guard.config.max_rapid_restarts.max(1);

        if tripped {
            guard.engine_state = EngineState::CircuitBroken;
            guard.last_error = Some(format!(
                "Circuit breaker open after {crashes} rapid crashes within {}s; use restart_safe_mode()",
                guard.config.rapid_restart_window_secs
            ));
        } else if guard.config.auto_restart_enabled {
            guard.engine_state = EngineState::Restarting;
        } else {
            guard.engine_state = EngineState::Stopped;
        }

        (guard.config.clone(), was_safe, crashes, tripped)
    };

    let reason = if circuit_broken {
        format!(
            "Engine crashed (exit_code={exit_code:?}); circuit breaker tripped after {consecutive_crashes} rapid crashes — safe mode recommended"
        )
    } else {
        format!(
            "Engine exited unexpectedly (exit_code={exit_code:?}, crash #{consecutive_crashes} in {}s window)",
            cfg.rapid_restart_window_secs
        )
    };

    core.logs.push(LogStream::Supervisor, &reason);
    let _ = core.logs.write_crash_report(
        exit_code,
        reason.clone(),
        consecutive_crashes,
        circuit_broken,
        100,
    );

    emit_state_event(&core, EngineEventKind::Crashed, exit_code, Some(reason));

    if circuit_broken || !cfg.auto_restart_enabled {
        return;
    }

    // Exponential backoff auto-restart loop (`DSK-02`, `DSK-31`, `DSK-32`).
    let mut attempt = consecutive_crashes;
    loop {
        let backoff = EngineSupervisor::compute_backoff(&cfg, attempt);
        core.logs.push(
            LogStream::Supervisor,
            &format!(
                "scheduling automatic sidecar restart in {} ms (attempt #{attempt})",
                backoff.as_millis()
            ),
        );

        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(backoff) => {}
        }

        let _op_retry = core.op_lock.lock().await;
        if cancel.is_cancelled() || core.state.lock().generation != generation {
            return;
        }

        {
            let mut guard = core.state.lock();
            guard.total_restarts = guard.total_restarts.saturating_add(1);
        }
        match spawn_fresh_child(Arc::clone(&core), was_safe_mode, true).await {
            Ok(_) => return,
            Err(err) => {
                // Failed restart counts toward the sliding crash window until circuit breaker trips.
                let (crashes, tripped) = {
                    let mut guard = core.state.lock();
                    let window = Duration::from_secs(guard.config.rapid_restart_window_secs.max(1));
                    let now = Instant::now();
                    while guard
                        .crash_timestamps
                        .front()
                        .is_some_and(|ts| now.duration_since(*ts) > window)
                    {
                        guard.crash_timestamps.pop_front();
                    }
                    guard.crash_timestamps.push_back(now);
                    let c = u32::try_from(guard.crash_timestamps.len()).unwrap_or(u32::MAX);
                    let t = c >= guard.config.max_rapid_restarts.max(1);
                    if t {
                        guard.engine_state = EngineState::CircuitBroken;
                        guard.last_error = Some(format!(
                            "Circuit breaker open after {c} rapid crashes; last error: {err}"
                        ));
                    } else {
                        guard.engine_state = EngineState::Restarting;
                    }
                    (c, t)
                };

                let crash_msg = format!(
                    "Sidecar restart attempt failed ({err}); crash count={crashes}, circuit_broken={tripped}"
                );
                core.logs.push(LogStream::Supervisor, &crash_msg);
                let _ =
                    core.logs
                        .write_crash_report(None, crash_msg.clone(), crashes, tripped, 100);
                emit_state_event(&core, EngineEventKind::Crashed, None, Some(crash_msg));

                if tripped {
                    return;
                }
                attempt = crashes;
            }
        }
    }
}

fn mark_incompatible(core: &Arc<SupervisorCore>, message: String) {
    {
        let mut guard = core.state.lock();
        guard.engine_state = EngineState::Incompatible;
        guard.last_error = Some(message.clone());
    }
    core.logs.push(LogStream::Supervisor, &message);
    emit_state_event(core, EngineEventKind::Incompatible, None, Some(message));
}

fn emit_state_event(
    core: &Arc<SupervisorCore>,
    kind: EngineEventKind,
    exit_code: Option<i32>,
    message: Option<String>,
) {
    let session = {
        let guard = core.state.lock();
        build_session_from_state(&guard)
    };
    let mut ev = EngineLifecycleEvent::new(kind);
    ev.session = session;
    ev.exit_code = exit_code;
    ev.message = message;
    if matches!(
        kind,
        EngineEventKind::Crashed | EngineEventKind::Incompatible
    ) {
        ev.recent_logs = Some(core.logs.tail(50));
    }
    let _ = core.events.send(ev);
}

fn derive_data_dir_vault_key(data_dir: &Path) -> MasterKey {
    let canonical = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let material = format!(
        "geoserver-rs-desktop-detached-vault:{}",
        canonical.to_string_lossy()
    );
    MasterKey::derive_from_passphrase("detached-v1", &material)
}

fn save_detached_session_token(data_dir: &Path, key: &MasterKey, token: &str) -> GsResult<()> {
    if token.is_empty() {
        return Ok(());
    }
    let enc = key.encrypt_str(token)?;
    let path = data_dir.join(DETACHED_TOKEN_FILENAME);
    fs::write(&path, enc).map_err(|e| GsError::Config {
        message: format!(
            "failed to persist detached session token '{}': {e}",
            path.display()
        ),
    })
}

fn load_detached_session_token(
    data_dir: &Path,
    key: &MasterKey,
    expected_fingerprint: Option<&str>,
) -> Option<SecretString> {
    let path = data_dir.join(DETACHED_TOKEN_FILENAME);
    let enc = fs::read_to_string(&path).ok()?;
    let secret = key.decrypt_str(enc.trim()).ok()?;
    if let Some(fp) = expected_fingerprint {
        if token_fingerprint(secret.expose_secret()) != fp {
            return None;
        }
    }
    Some(secret)
}

fn remove_detached_session_token(data_dir: &Path) -> GsResult<()> {
    let path = data_dir.join(DETACHED_TOKEN_FILENAME);
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    Ok(())
}
