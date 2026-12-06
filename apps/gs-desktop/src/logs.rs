//! Rolling stdout/stderr log ring buffer, disk rotation, secret redaction,
//! and local crash dump archival (`DSK-16`, `DSK-29`, `DSK-30`, `SEC-11`).

use chrono::{DateTime, Utc};
use gs_kernel::{GsError, GsResult, REDACTED_MARKER};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Origin stream of a captured engine log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogStream {
    Stdout,
    Stderr,
    Supervisor,
}

impl LogStream {
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Stdout => "STDOUT",
            Self::Stderr => "STDERR",
            Self::Supervisor => "SUPERVISOR",
        }
    }
}

/// Structured crash dump saved under `<log_dir>/crashes/` whenever the sidecar exits abnormally (`DSK-16`, `DSK-30`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashReport {
    pub timestamp: DateTime<Utc>,
    pub exit_code: Option<i32>,
    pub reason: String,
    pub consecutive_crashes: u32,
    pub circuit_broken: bool,
    pub recent_logs: Vec<String>,
}

/// Bounded in-memory log ring buffer with rolling on-disk persistence and token redaction.
#[derive(Debug)]
pub struct RollingLogStore {
    inner: Mutex<RollingLogInner>,
}

#[derive(Debug)]
struct RollingLogInner {
    ring: VecDeque<String>,
    max_ring_lines: usize,
    log_dir: PathBuf,
    base_filename: String,
    max_file_bytes: u64,
    max_rotated_files: usize,
    current_file: Option<File>,
    current_bytes: u64,
    redacted_tokens: Vec<String>,
}

impl RollingLogStore {
    /// Create or open a rolling log store persisting to `<log_dir>/engine.log`.
    pub fn new(
        log_dir: impl Into<PathBuf>,
        max_ring_lines: usize,
        max_file_bytes: u64,
        max_rotated_files: usize,
    ) -> GsResult<Self> {
        let log_dir = log_dir.into();
        fs::create_dir_all(&log_dir).map_err(|e| GsError::Config {
            message: format!(
                "failed to create desktop log directory '{}': {e}",
                log_dir.display()
            ),
        })?;
        let base_filename = "engine.log".to_owned();
        let active_path = log_dir.join(&base_filename);
        let existing_len = fs::metadata(&active_path).map(|m| m.len()).unwrap_or(0);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&active_path)
            .map_err(|e| GsError::Config {
                message: format!("failed to open log file '{}': {e}", active_path.display()),
            })?;

        Ok(Self {
            inner: Mutex::new(RollingLogInner {
                ring: VecDeque::with_capacity(max_ring_lines.min(4096)),
                max_ring_lines: max_ring_lines.max(16),
                log_dir,
                base_filename,
                max_file_bytes: max_file_bytes.max(1024),
                max_rotated_files: max_rotated_files.max(1),
                current_file: Some(file),
                current_bytes: existing_len,
                redacted_tokens: Vec::new(),
            }),
        })
    }

    /// Register a sensitive token so it is scrubbed from every stored log line (`SEC-11`).
    pub fn register_secret(&self, secret: &str) {
        if secret.len() < 8 {
            return;
        }
        let mut guard = self.inner.lock();
        if !guard.redacted_tokens.iter().any(|s| s == secret) {
            if guard.redacted_tokens.len() >= 16 {
                guard.redacted_tokens.remove(0);
            }
            guard.redacted_tokens.push(secret.to_owned());
        }
    }

    /// Append a line from stdout, stderr, or the supervisor into both ring buffer and rolling disk file.
    pub fn push(&self, stream: LogStream, raw_line: &str) {
        let mut guard = self.inner.lock();
        let mut scrubbed = raw_line.trim_end_matches(['\r', '\n']).to_owned();
        for secret in &guard.redacted_tokens {
            if scrubbed.contains(secret.as_str()) {
                scrubbed = scrubbed.replace(secret.as_str(), REDACTED_MARKER);
            }
        }
        let formatted = format!(
            "{} [{}] {}",
            Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            stream.tag(),
            scrubbed
        );

        if guard.ring.len() >= guard.max_ring_lines {
            guard.ring.pop_front();
        }
        guard.ring.push_back(formatted.clone());

        let write_len = (formatted.len() + 1) as u64;
        if guard.current_bytes + write_len > guard.max_file_bytes {
            let _ = rotate_files(&mut guard);
        }
        if let Some(file) = guard.current_file.as_mut() {
            if writeln!(file, "{formatted}").is_ok() {
                let _ = file.flush();
                guard.current_bytes += write_len;
            }
        }
    }

    /// Return the most recent `tail` log lines in chronological order.
    #[must_use]
    pub fn tail(&self, tail: usize) -> Vec<String> {
        let guard = self.inner.lock();
        if tail == 0 || guard.ring.is_empty() {
            return Vec::new();
        }
        let skip = guard.ring.len().saturating_sub(tail);
        guard.ring.iter().skip(skip).cloned().collect()
    }

    /// Return the total count of lines currently held in the in-memory ring buffer.
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.lock().ring.len()
    }

    /// Return `true` when the ring buffer has no lines yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.lock().ring.is_empty()
    }

    /// Return the active log directory path.
    #[must_use]
    pub fn log_dir(&self) -> PathBuf {
        self.inner.lock().log_dir.clone()
    }

    /// Persist a structured crash report JSON file under `<log_dir>/crashes/` (`DSK-16`, `DSK-30`).
    pub fn write_crash_report(
        &self,
        exit_code: Option<i32>,
        reason: impl Into<String>,
        consecutive_crashes: u32,
        circuit_broken: bool,
        tail_lines: usize,
    ) -> GsResult<PathBuf> {
        let recent_logs = self.tail(tail_lines);
        let log_dir = self.log_dir();
        let crash_dir = log_dir.join("crashes");
        fs::create_dir_all(&crash_dir).map_err(|e| {
            GsError::internal(format!(
                "failed to create crash report directory '{}': {e}",
                crash_dir.display()
            ))
        })?;

        let now = Utc::now();
        let filename = format!(
            "crash-{}-{}.json",
            now.format("%Y%m%dT%H%M%S%.3fZ"),
            uuid::Uuid::now_v7()
        );
        let path = crash_dir.join(filename);
        let report = CrashReport {
            timestamp: now,
            exit_code,
            reason: reason.into(),
            consecutive_crashes,
            circuit_broken,
            recent_logs,
        };
        let json = serde_json::to_string_pretty(&report)
            .map_err(|e| GsError::internal(format!("failed to serialize crash report: {e}")))?;
        fs::write(&path, json).map_err(|e| {
            GsError::internal(format!(
                "failed to write crash report '{}': {e}",
                path.display()
            ))
        })?;
        Ok(path)
    }

    /// List rotated and active engine log files currently on disk.
    #[must_use]
    pub fn list_log_files(&self) -> Vec<PathBuf> {
        let guard = self.inner.lock();
        let mut files = Vec::new();
        let base = guard.log_dir.join(&guard.base_filename);
        if base.exists() {
            files.push(base);
        }
        for i in 1..=guard.max_rotated_files {
            let rotated = rotated_path(&guard.log_dir, &guard.base_filename, i);
            if rotated.exists() {
                files.push(rotated);
            }
        }
        files
    }
}

fn rotated_path(dir: &Path, base: &str, index: usize) -> PathBuf {
    dir.join(format!("{base}.{index}"))
}

fn rotate_files(inner: &mut RollingLogInner) -> std::io::Result<()> {
    // Drop open handle before renaming (required on Windows).
    inner.current_file = None;

    let oldest = rotated_path(
        &inner.log_dir,
        &inner.base_filename,
        inner.max_rotated_files,
    );
    if oldest.exists() {
        let _ = fs::remove_file(&oldest);
    }

    for idx in (1..inner.max_rotated_files).rev() {
        let src = rotated_path(&inner.log_dir, &inner.base_filename, idx);
        let dst = rotated_path(&inner.log_dir, &inner.base_filename, idx + 1);
        if src.exists() {
            let _ = fs::rename(&src, &dst);
        }
    }

    let active = inner.log_dir.join(&inner.base_filename);
    if active.exists() {
        let first_rotated = rotated_path(&inner.log_dir, &inner.base_filename, 1);
        let _ = fs::rename(&active, &first_rotated);
    }

    let fresh = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&active)?;
    inner.current_file = Some(fresh);
    inner.current_bytes = 0;
    Ok(())
}
