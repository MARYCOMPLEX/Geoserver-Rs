//! Data-directory engine lockfile (`engine.lock`) and desktop single-instance lock
//! (`DSK-12`, `DSK-26`, `DSK-27`).

use crate::process_binding::is_pid_alive;
use crate::protocol::EngineLockFile;
use chrono::{DateTime, Utc};
use gs_kernel::{GsError, GsResult};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Filename inside `<data_dir>` recording the active `gs-server` engine instance (`DSK-27`).
pub const ENGINE_LOCK_FILENAME: &str = "engine.lock";

/// Filename inside the desktop shell profile directory enforcing single GUI instance (`DSK-12`).
pub const SINGLE_INSTANCE_LOCK_FILENAME: &str = "desktop-shell.lock";

/// Outcome of inspecting `<data_dir>/engine.lock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineLockProbe {
    /// No lockfile present — safe to spawn a new engine.
    NotLocked,
    /// Valid lockfile pointing to an alive and reachable engine process (`DSK-26`, `DSK-27`).
    Alive(EngineLockFile),
    /// Lockfile existed, but its PID was dead or unreachable and has been cleaned up.
    StaleCleaned(EngineLockFile),
}

/// Return the canonical path to `<data_dir>/engine.lock`.
#[must_use]
pub fn engine_lock_path(data_dir: &Path) -> PathBuf {
    data_dir.join(ENGINE_LOCK_FILENAME)
}

/// Read and parse `<data_dir>/engine.lock` if present.
pub fn read_engine_lock(data_dir: &Path) -> GsResult<Option<EngineLockFile>> {
    let path = engine_lock_path(data_dir);
    if !path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&path).map_err(|e| GsError::Config {
        message: format!("failed to read engine lockfile '{}': {e}", path.display()),
    })?;
    let parsed: EngineLockFile = serde_json::from_str(&raw).map_err(|e| GsError::Config {
        message: format!("corrupt engine lockfile '{}': {e}", path.display()),
    })?;
    Ok(Some(parsed))
}

/// Atomically write `<data_dir>/engine.lock` via write-temp-and-rename.
pub fn write_engine_lock_atomic(data_dir: &Path, lock: &EngineLockFile) -> GsResult<PathBuf> {
    fs::create_dir_all(data_dir).map_err(|e| GsError::Config {
        message: format!(
            "failed to create data directory '{}': {e}",
            data_dir.display()
        ),
    })?;
    let target = engine_lock_path(data_dir);
    let tmp = data_dir.join(format!(
        "{ENGINE_LOCK_FILENAME}.{}.tmp",
        uuid::Uuid::now_v7()
    ));
    let json = serde_json::to_string_pretty(lock)
        .map_err(|e| GsError::internal(format!("failed to serialize engine lockfile: {e}")))?;

    {
        let mut f = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp)
            .map_err(|e| GsError::Config {
                message: format!("failed to create temp lockfile '{}': {e}", tmp.display()),
            })?;
        f.write_all(json.as_bytes()).map_err(|e| GsError::Config {
            message: format!("failed to write temp lockfile '{}': {e}", tmp.display()),
        })?;
        let _ = f.sync_all();
    }

    // On Windows `fs::rename` fails if destination exists; remove prior lock first when replacing.
    if target.exists() {
        let _ = fs::remove_file(&target);
    }
    fs::rename(&tmp, &target).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        GsError::Config {
            message: format!(
                "failed to install engine lockfile '{}': {e}",
                target.display()
            ),
        }
    })?;
    Ok(target)
}

/// Remove `<data_dir>/engine.lock` if owned by `expected_pid` (or unconditionally if `None`).
pub fn remove_engine_lock(data_dir: &Path, expected_pid: Option<u32>) -> GsResult<()> {
    let path = engine_lock_path(data_dir);
    if !path.exists() {
        return Ok(());
    }
    if let Some(pid) = expected_pid {
        if let Ok(Some(existing)) = read_engine_lock(data_dir) {
            if existing.pid != pid {
                return Ok(());
            }
        }
    }
    let _ = fs::remove_file(&path);
    Ok(())
}

/// Probe whether `<data_dir>/engine.lock` references a live, reachable engine instance (`DSK-27`).
///
/// When `verify_tcp_port` is `true`, in addition to OS PID liveness checking, a short loopback
/// TCP connect probe verifies that `127.0.0.1:<port>` is actually accepting connections so
/// OS-recycled PIDs cannot cause false attachment.
pub fn inspect_running_engine(data_dir: &Path, verify_tcp_port: bool) -> GsResult<EngineLockProbe> {
    let path = engine_lock_path(data_dir);
    if !path.exists() {
        return Ok(EngineLockProbe::NotLocked);
    }
    let lock = match read_engine_lock(data_dir) {
        Ok(Some(l)) => l,
        Ok(None) => return Ok(EngineLockProbe::NotLocked),
        Err(_) => {
            // Corrupt/truncated lockfile from an unclean power loss — clean it safely.
            let _ = fs::remove_file(&path);
            return Ok(EngineLockProbe::NotLocked);
        }
    };

    let pid_alive = is_pid_alive(lock.pid);
    let port_reachable = if verify_tcp_port && pid_alive && lock.port > 0 {
        probe_local_port(lock.port, Duration::from_millis(250))
    } else {
        pid_alive && lock.port > 0
    };

    if pid_alive && port_reachable {
        Ok(EngineLockProbe::Alive(lock))
    } else {
        let _ = fs::remove_file(&path);
        Ok(EngineLockProbe::StaleCleaned(lock))
    }
}

/// Short non-blocking loopback TCP connect probe used to confirm an engine port is live.
#[must_use]
pub fn probe_local_port(port: u16, timeout: Duration) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, timeout).is_ok()
}

/// Metadata recorded inside the desktop shell single-instance lockfile (`DSK-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SingleInstanceLockRecord {
    pub pid: u32,
    pub started_at: DateTime<Utc>,
    pub version: String,
}

/// RAII single-instance lock preventing duplicate desktop shell windows from colliding (`DSK-12`).
#[derive(Debug)]
pub struct SingleInstanceGuard {
    lock_path: PathBuf,
    pid: u32,
}

impl SingleInstanceGuard {
    /// Acquire the exclusive single-instance lock in `state_dir`.
    ///
    /// Automatically recovers stale lockfiles left behind by a previously killed shell process.
    /// Returns `Err(GsError::Conflict)` if another live desktop shell already holds the lock.
    pub fn acquire(state_dir: &Path) -> GsResult<Self> {
        fs::create_dir_all(state_dir).map_err(|e| GsError::Config {
            message: format!(
                "failed to create desktop state directory '{}': {e}",
                state_dir.display()
            ),
        })?;
        let lock_path = state_dir.join(SINGLE_INSTANCE_LOCK_FILENAME);
        let my_pid = std::process::id();

        for attempt in 0..2 {
            match OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&lock_path)
            {
                Ok(mut file) => {
                    let record = SingleInstanceLockRecord {
                        pid: my_pid,
                        started_at: Utc::now(),
                        version: env!("CARGO_PKG_VERSION").to_owned(),
                    };
                    let body = serde_json::to_string_pretty(&record).map_err(|e| {
                        GsError::internal(format!("failed to serialize instance lock: {e}"))
                    })?;
                    file.write_all(body.as_bytes())
                        .map_err(|e| GsError::Config {
                            message: format!(
                                "failed to write single-instance lock '{}': {e}",
                                lock_path.display()
                            ),
                        })?;
                    let _ = file.sync_all();
                    return Ok(Self {
                        lock_path,
                        pid: my_pid,
                    });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Ok(raw) = fs::read_to_string(&lock_path) {
                        if let Ok(existing) = serde_json::from_str::<SingleInstanceLockRecord>(&raw)
                        {
                            if existing.pid != my_pid && is_pid_alive(existing.pid) {
                                return Err(GsError::Conflict {
                                    message: format!(
                                        "GeoServer-RS Studio is already running (pid {})",
                                        existing.pid
                                    ),
                                });
                            }
                            if existing.pid == my_pid {
                                return Err(GsError::Conflict {
                                    message: format!(
                                        "single-instance lock '{}' is already held by current process (pid {my_pid})",
                                        lock_path.display()
                                    ),
                                });
                            }
                        }
                    }
                    // Stale or corrupted lockfile — remove once and retry acquisition.
                    if attempt == 0 {
                        let _ = fs::remove_file(&lock_path);
                        continue;
                    }
                    return Err(GsError::Conflict {
                        message: format!(
                            "unable to acquire single-instance lock '{}'",
                            lock_path.display()
                        ),
                    });
                }
                Err(err) => {
                    return Err(GsError::Config {
                        message: format!(
                            "failed to create single-instance lock '{}': {err}",
                            lock_path.display()
                        ),
                    });
                }
            }
        }

        Err(GsError::Conflict {
            message: format!(
                "unable to acquire single-instance lock '{}'",
                lock_path.display()
            ),
        })
    }

    /// Path to the active single-instance lockfile.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.lock_path
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if let Ok(raw) = fs::read_to_string(&self.lock_path) {
            if let Ok(record) = serde_json::from_str::<SingleInstanceLockRecord>(&raw) {
                if record.pid != self.pid {
                    return;
                }
            }
        }
        let _ = fs::remove_file(&self.lock_path);
    }
}
