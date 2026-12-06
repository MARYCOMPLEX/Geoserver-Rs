//! Desktop child-process sidecar lifecycle, stdin session token ingestion,
//! stdout single-line ready JSON handshake, data-dir lockfile exclusivity, and
//! parent-exit monitoring (`D-13`, `§2.3`, `SRV-16`, `DSK-23`..`DSK-27`).

use chrono::{DateTime, Utc};
use gs_kernel::{GsError, GsResult, SecretString, ShutdownCoordinator};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};

/// Current shell <-> engine child-process protocol version (`DSK-23`, `DSK-28`).
pub const CHILD_PROTOCOL_VERSION: u32 = 1;

/// Minimum allowed session token length in bytes to prevent trivially weak tokens (`B3`).
pub const MIN_SESSION_TOKEN_LEN: usize = 16;

/// Maximum allowed session token length in bytes.
pub const MAX_SESSION_TOKEN_LEN: usize = 4096;

const fn default_protocol_version() -> u32 {
    CHILD_PROTOCOL_VERSION
}

/// Single-line JSON handshake emitted to stdout by `geoserver-rs serve --child` (`DSK-23`, `SRV-16`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChildReadyHandshake {
    pub port: u16,
    pub bind_addr: String,
    pub version: String,
    pub pid: u32,
    #[serde(default = "default_protocol_version")]
    pub protocol: u32,
}

impl ChildReadyHandshake {
    /// Construct a ready handshake for the current process and bound socket address.
    ///
    /// Note: `bind_addr` carries the bound IP host (e.g. `"127.0.0.1"`, without `:port`)
    /// to match `gs-desktop`'s `EngineHandshake::local_base_url` contract (`DSK-23`).
    #[must_use]
    pub fn for_current_process(bound_addr: SocketAddr) -> Self {
        Self {
            port: bound_addr.port(),
            bind_addr: bound_addr.ip().to_string(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            protocol: CHILD_PROTOCOL_VERSION,
        }
    }

    /// Serialize to a compact single-line JSON string (guaranteed no internal newline).
    pub fn to_json_line(&self) -> GsResult<String> {
        serde_json::to_string(self).map_err(|e| GsError::Internal {
            message: format!("failed serializing child ready handshake: {e}"),
        })
    }

    /// Write the single-line ready JSON + `\n` to `writer` and flush immediately.
    pub fn write_to<W: Write>(&self, writer: &mut W) -> GsResult<()> {
        let line = self.to_json_line()?;
        writeln!(writer, "{line}").map_err(|e| GsError::Internal {
            message: format!("failed writing child ready handshake: {e}"),
        })?;
        writer.flush().map_err(|e| GsError::Internal {
            message: format!("failed flushing child ready handshake: {e}"),
        })?;
        Ok(())
    }

    /// Emit the single-line ready JSON to process `stdout` and flush immediately.
    pub fn emit_stdout(&self) -> GsResult<()> {
        let stdout = io::stdout();
        let mut handle = stdout.lock();
        self.write_to(&mut handle)
    }
}

/// Optional JSON wrapper format accepted on stdin for session token delivery.
#[derive(Debug, Deserialize)]
struct StdinTokenEnvelope {
    token: String,
}

/// Parse a raw stdin line into a validated [`SecretString`] session token.
///
/// Supports either a plain single-line token or a JSON object `{"token":"..."}`.
pub fn parse_session_token_line(line: &str) -> GsResult<SecretString> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err(GsError::Security {
            message: "empty session token received on stdin in --child mode".to_owned(),
        });
    }

    let token = if trimmed.starts_with('{') {
        let env: StdinTokenEnvelope =
            serde_json::from_str(trimmed).map_err(|e| GsError::Security {
                message: format!("invalid JSON session token envelope on stdin: {e}"),
            })?;
        env.token.trim().to_owned()
    } else {
        trimmed.to_owned()
    };

    if token.len() < MIN_SESSION_TOKEN_LEN {
        return Err(GsError::Security {
            message: format!(
                "session token from stdin is too short ({} bytes, minimum {MIN_SESSION_TOKEN_LEN})",
                token.len()
            ),
        });
    }
    if token.len() > MAX_SESSION_TOKEN_LEN {
        return Err(GsError::Security {
            message: format!(
                "session token from stdin exceeds maximum length ({MAX_SESSION_TOKEN_LEN} bytes)"
            ),
        });
    }
    if token.chars().any(char::is_control) {
        return Err(GsError::Security {
            message: "session token contains forbidden control characters".to_owned(),
        });
    }

    Ok(SecretString::new(token))
}

/// Read the session token synchronously from any [`BufRead`] stream (`DSK-04`, `B3`).
pub fn read_session_token_from_reader<R: BufRead>(mut reader: R) -> GsResult<SecretString> {
    let mut line = String::new();
    let n = reader.read_line(&mut line).map_err(|e| GsError::Security {
        message: format!("failed reading session token from stdin: {e}"),
    })?;
    if n == 0 {
        return Err(GsError::Security {
            message: "stdin closed before session token was delivered in --child mode".to_owned(),
        });
    }
    parse_session_token_line(&line)
}

/// Async read of the first session token line from a [`tokio::io::AsyncBufRead`] stream,
/// returning both the parsed token and the remaining reader so parent EOF watching can continue.
pub async fn read_session_token_async<R>(
    mut reader: R,
    timeout: Duration,
) -> GsResult<(SecretString, R)>
where
    R: AsyncBufReadExt + Unpin,
{
    let mut line = String::new();
    let read_res = tokio::time::timeout(timeout, reader.read_line(&mut line))
        .await
        .map_err(|_| GsError::Timeout {
            message: format!(
                "timed out after {}s waiting for session token on stdin in --child mode",
                timeout.as_secs()
            ),
        })?
        .map_err(|e| GsError::Security {
            message: format!("failed reading session token from stdin: {e}"),
        })?;

    if read_res == 0 {
        return Err(GsError::Security {
            message: "stdin reached EOF before session token was delivered in --child mode"
                .to_owned(),
        });
    }

    let token = parse_session_token_line(&line)?;
    Ok((token, reader))
}

/// Spawn a background task watching `reader` (normally `tokio::io::stdin()`) for EOF or
/// an explicit `"shutdown"` control line, triggering [`ShutdownCoordinator::trigger_shutdown`]
/// when the parent desktop shell exits (`DSK-25`, `SRV-16`).
///
/// When `detached` is `true`, stdin EOF does NOT shut down the engine (`DSK-26`).
pub fn spawn_parent_death_watcher<R>(
    mut reader: R,
    shutdown: Arc<ShutdownCoordinator>,
    detached: bool,
) -> tokio::task::JoinHandle<()>
where
    R: AsyncBufReadExt + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let shutdown_token = shutdown.token();
        let mut line = String::new();
        loop {
            line.clear();
            tokio::select! {
                () = shutdown_token.cancelled() => {
                    break;
                }
                res = reader.read_line(&mut line) => {
                    match res {
                        Ok(0) => {
                            if detached {
                                tracing::info!(
                                    "parent stdin closed while --detached is active; continuing background execution"
                                );
                            } else {
                                tracing::info!(
                                    "parent stdin closed (parent process exited); triggering graceful engine shutdown"
                                );
                                shutdown.trigger_shutdown();
                            }
                            break;
                        }
                        Ok(_) => {
                            let cmd = line.trim();
                            if cmd.eq_ignore_ascii_case("shutdown")
                                || cmd == r#"{"command":"shutdown"}"#
                            {
                                tracing::info!("received graceful shutdown command on stdin");
                                shutdown.trigger_shutdown();
                                break;
                            }
                        }
                        Err(err) => {
                            if !detached {
                                tracing::warn!(
                                    error = %err,
                                    "stdin watcher read error; triggering graceful engine shutdown"
                                );
                                shutdown.trigger_shutdown();
                            }
                            break;
                        }
                    }
                }
            }
        }
    })
}

/// Convenience helper creating a buffered async `tokio::io::stdin()` reader.
#[must_use]
pub fn async_stdin_reader() -> BufReader<tokio::io::Stdin> {
    BufReader::new(tokio::io::stdin())
}

/// Metadata stored inside `<data_dir>/engine.lock` (`DSK-27`, `SRV-05`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineLockFile {
    pub pid: u32,
    pub port: u16,
    #[serde(default)]
    pub bind_addr: String,
    pub version: String,
    #[serde(default = "default_protocol_version")]
    pub protocol: u32,
    pub started_at: DateTime<Utc>,
    #[serde(default)]
    pub detached: bool,
    #[serde(default)]
    pub safe_mode: bool,
    /// Non-reversible SHA-256 hex prefix of the session token for desktop attachment correlation (`SEC-11`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_fingerprint: Option<String>,
}

/// Compute a non-reversible 16-hex-char SHA-256 fingerprint of a session token (`SEC-11`).
#[must_use]
pub fn compute_token_fingerprint(token: &SecretString) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"geoserver-rs:session-fingerprint:v1:");
    hasher.update(token.expose_secret().as_bytes());
    let digest = hasher.finalize();
    hex::encode(&digest[..8])
}

impl EngineLockFile {
    /// Read and parse an existing `engine.lock` file.
    pub fn read_from(path: &Path) -> GsResult<Self> {
        let raw = fs::read_to_string(path).map_err(|e| GsError::Config {
            message: format!("failed reading lockfile '{}': {e}", path.display()),
        })?;
        serde_json::from_str::<Self>(&raw).map_err(|e| GsError::Config {
            message: format!("corrupt engine.lock '{}': {e}", path.display()),
        })
    }
}

/// Error detail when another live engine already owns the target data directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockConflict {
    pub lockfile_path: PathBuf,
    pub existing: EngineLockFile,
}

/// RAII guard holding exclusive ownership of `<data_dir>/engine.lock` (`DSK-27`, `SRV-05`).
///
/// Automatically removes `engine.lock` on drop (only if the lock still records our PID).
#[derive(Debug)]
pub struct EngineLockGuard {
    path: PathBuf,
    lock: EngineLockFile,
    released: bool,
}

impl EngineLockGuard {
    /// Atomically acquire `<data_dir>/engine.lock`.
    ///
    /// - Uses `OpenOptions::create_new(true)` so concurrent startups cannot race.
    /// - If an existing `engine.lock` belongs to a live process, returns `Err(GsError::Conflict)`
    ///   with the existing `{pid, port, version}` details so desktop shell can attach (`DSK-27`).
    /// - If an existing `engine.lock` is stale (dead PID & closed port), cleans it up and acquires.
    pub fn acquire(
        data_dir: &Path,
        port: u16,
        bind_addr: impl Into<String>,
        detached: bool,
        safe_mode: bool,
    ) -> GsResult<Self> {
        fs::create_dir_all(data_dir).map_err(|e| GsError::Config {
            message: format!(
                "failed ensuring data_dir '{}' before acquiring engine.lock: {e}",
                data_dir.display()
            ),
        })?;

        let raw_bind = bind_addr.into();
        let normalized_bind = raw_bind
            .parse::<SocketAddr>()
            .map(|sock| sock.ip().to_string())
            .unwrap_or(raw_bind);

        let path = data_dir.join("engine.lock");
        let lock = EngineLockFile {
            pid: std::process::id(),
            port,
            bind_addr: normalized_bind,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            protocol: CHILD_PROTOCOL_VERSION,
            started_at: Utc::now(),
            detached,
            safe_mode,
            token_fingerprint: None,
        };

        for attempt in 0..2 {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let payload =
                        serde_json::to_string_pretty(&lock).map_err(|e| GsError::Internal {
                            message: format!("failed serializing engine.lock: {e}"),
                        })?;
                    file.write_all(payload.as_bytes()).map_err(|e| {
                        let _ = fs::remove_file(&path);
                        GsError::Config {
                            message: format!(
                                "failed writing engine.lock '{}': {e}",
                                path.display()
                            ),
                        }
                    })?;
                    let _ = file.sync_all();
                    return Ok(Self {
                        path,
                        lock,
                        released: false,
                    });
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    if let Ok(existing) = EngineLockFile::read_from(&path) {
                        if is_lock_owner_alive(&existing) {
                            return Err(GsError::Conflict {
                                message: format!(
                                    "data_dir '{}' is already locked by running gs-server (pid={}, port={}, version={})",
                                    data_dir.display(),
                                    existing.pid,
                                    existing.port,
                                    existing.version
                                ),
                            });
                        }
                    }
                    // Stale or corrupt lockfile: remove and retry once
                    if attempt == 0 {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    return Err(GsError::Conflict {
                        message: format!(
                            "data_dir '{}' lockfile '{}' could not be acquired after stale recovery",
                            data_dir.display(),
                            path.display()
                        ),
                    });
                }
                Err(err) => {
                    return Err(GsError::Config {
                        message: format!("failed creating engine.lock '{}': {err}", path.display()),
                    });
                }
            }
        }

        Err(GsError::Conflict {
            message: format!("failed to acquire lockfile '{}'", path.display()),
        })
    }

    /// Update the persisted port, host bind address, and optional session token fingerprint
    /// in `engine.lock` once the TCP listener binds.
    pub fn update_bound_addr(&mut self, addr: SocketAddr) -> GsResult<()> {
        self.lock.port = addr.port();
        self.lock.bind_addr = addr.ip().to_string();
        self.persist_lock()
    }

    /// Record a non-secret session token fingerprint in `engine.lock` for desktop attachment checks.
    pub fn set_token_fingerprint(&mut self, token: &SecretString) -> GsResult<()> {
        self.lock.token_fingerprint = Some(compute_token_fingerprint(token));
        self.persist_lock()
    }

    fn persist_lock(&self) -> GsResult<()> {
        let payload = serde_json::to_string_pretty(&self.lock).map_err(|e| GsError::Internal {
            message: format!("failed serializing updated engine.lock: {e}"),
        })?;

        // Atomic write via sibling temp file + rename where possible
        let tmp_path = self.path.with_extension("lock.tmp");
        fs::write(&tmp_path, payload.as_bytes()).map_err(|e| GsError::Config {
            message: format!("failed writing temp lockfile '{}': {e}", tmp_path.display()),
        })?;
        if fs::rename(&tmp_path, &self.path).is_err() {
            // Fallback overwrite on platforms where rename over existing file can fail
            fs::write(&self.path, payload.as_bytes()).map_err(|e| GsError::Config {
                message: format!("failed updating engine.lock '{}': {e}", self.path.display()),
            })?;
            let _ = fs::remove_file(&tmp_path);
        }
        Ok(())
    }

    /// Borrow the active lockfile metadata.
    #[must_use]
    pub const fn metadata(&self) -> &EngineLockFile {
        &self.lock
    }

    /// Borrow the lockfile path on disk.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Explicitly release and remove the lockfile.
    pub fn release(mut self) {
        self.cleanup();
        self.released = true;
    }

    fn cleanup(&self) {
        if let Ok(current) = EngineLockFile::read_from(&self.path) {
            if current.pid != self.lock.pid {
                return;
            }
        }
        let _ = fs::remove_file(&self.path);
    }
}

impl Drop for EngineLockGuard {
    fn drop(&mut self) {
        if !self.released {
            self.cleanup();
        }
    }
}

/// Inspect an existing `<data_dir>/engine.lock` and return its metadata only if the owner is alive.
#[must_use]
pub fn inspect_active_lock(data_dir: &Path) -> Option<EngineLockFile> {
    let path = data_dir.join("engine.lock");
    let lock = EngineLockFile::read_from(&path).ok()?;
    if is_lock_owner_alive(&lock) {
        Some(lock)
    } else {
        None
    }
}

/// Check whether the process recorded in `engine.lock` is still alive using safe cross-platform checks.
#[must_use]
pub fn is_lock_owner_alive(lock: &EngineLockFile) -> bool {
    if lock.pid == 0 {
        return false;
    }
    if lock.pid == std::process::id() {
        return true;
    }

    // Fast probe: if the recorded local port is actively accepting TCP connections, owner is alive.
    if lock.port > 0 {
        let probe_addr = SocketAddr::from(([127, 0, 0, 1], lock.port));
        if TcpStream::connect_timeout(&probe_addr, Duration::from_millis(80)).is_ok() {
            return true;
        }
    }

    is_pid_running(lock.pid)
}

#[cfg(target_os = "linux")]
fn is_pid_running(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(target_os = "windows")]
fn is_pid_running(pid: u32) -> bool {
    use std::process::Command;
    // Pure-safe Windows PID liveness check without `unsafe` FFI
    let filter = format!("PID eq {pid}");
    let Ok(output) = Command::new("tasklist")
        .args(["/FI", &filter, "/FO", "CSV", "/NH"])
        .output()
    else {
        // Conservative fallback: assume alive if tasklist is unavailable
        return true;
    };
    if !output.status.success() {
        return false;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let pid_csv = format!("\"{pid}\"");
    stdout.contains(&pid_csv)
}

#[cfg(all(not(target_os = "linux"), not(target_os = "windows")))]
fn is_pid_running(pid: u32) -> bool {
    use std::process::Command;
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}
