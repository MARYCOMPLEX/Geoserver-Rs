//! Structured `tracing` logging initialization, runtime log-level hot reload,
//! and credential/token redaction utilities (`OBS-01`..`OBS-03`, `SEC-11`, `R14`, `CFG-09`).

use crate::config::{LogFormat, LoggingConfig};
use gs_kernel::{GsError, GsResult, REDACTED_MARKER};
use http::Uri;
use regex::Regex;
use std::fmt;
use std::sync::{Arc, OnceLock};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{reload, EnvFilter, Registry};

type ReloadFn = Arc<dyn Fn(&str) -> GsResult<()> + Send + Sync>;

/// Handle allowing runtime hot-reload of the active `tracing` log filter (`CFG-09`, `API-17`).
#[derive(Clone)]
pub struct LogReloadHandle {
    reloader: ReloadFn,
    current_level: Arc<parking_lot_compat::LevelCell>,
}

/// Minimal std-based synchronized string cell (no extra crate required).
mod parking_lot_compat {
    use std::sync::RwLock;

    #[derive(Debug)]
    pub struct LevelCell(RwLock<String>);

    impl LevelCell {
        pub fn new(initial: String) -> Self {
            Self(RwLock::new(initial))
        }

        pub fn get(&self) -> String {
            self.0.read().map(|g| g.clone()).unwrap_or_default()
        }

        pub fn set(&self, next: String) {
            if let Ok(mut g) = self.0.write() {
                *g = next;
            }
        }
    }
}

impl fmt::Debug for LogReloadHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LogReloadHandle")
            .field("current_level", &self.current_level.get())
            .finish()
    }
}

impl LogReloadHandle {
    /// Update the active `EnvFilter` directive at runtime without restarting the server.
    pub fn set_level(&self, directive: &str) -> GsResult<()> {
        (self.reloader)(directive)?;
        self.current_level.set(directive.to_owned());
        Ok(())
    }

    /// Return the currently active filter directive string.
    #[must_use]
    pub fn current_level(&self) -> String {
        self.current_level.get()
    }
}

/// Initialize global `tracing` subscriber writing strictly to `stderr`.
///
/// Writing to `stderr` ensures `--child` mode NEVER contaminates `stdout` (which is reserved
/// for the single-line ready JSON handshake, `DSK-23`).
pub fn init_tracing(config: &LoggingConfig) -> GsResult<LogReloadHandle> {
    let filter = EnvFilter::try_new(&config.level).map_err(|e| GsError::Config {
        message: format!("invalid logging.level '{}': {e}", config.level),
    })?;

    let (reload_layer, handle) = reload::Layer::new(filter);
    let current = Arc::new(parking_lot_compat::LevelCell::new(config.level.clone()));

    let init_res = match config.format {
        LogFormat::Text => {
            let fmt_layer = tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_target(true)
                .with_thread_ids(false)
                .with_ansi(false);
            Registry::default()
                .with(reload_layer)
                .with(fmt_layer)
                .try_init()
        }
        LogFormat::Json => {
            let fmt_layer = tracing_subscriber::fmt::layer()
                .json()
                .with_writer(std::io::stderr)
                .with_current_span(true)
                .with_span_list(false);
            Registry::default()
                .with(reload_layer)
                .with(fmt_layer)
                .try_init()
        }
    };

    if let Err(err) = init_res {
        // Already initialized (e.g. multiple calls in a test harness); keep a no-op reloader.
        tracing::debug!(error = %err, "tracing subscriber already initialized");
    }

    let reloader: ReloadFn = Arc::new(move |directive: &str| {
        let next = EnvFilter::try_new(directive).map_err(|e| GsError::InvalidParameter {
            locator: "log_level".to_owned(),
            message: format!("invalid log filter directive '{directive}': {e}"),
        })?;
        handle.reload(next).map_err(|e| GsError::Internal {
            message: format!("failed reloading tracing filter: {e}"),
        })
    });

    Ok(LogReloadHandle {
        reloader,
        current_level: current,
    })
}

/// Redact sensitive secrets (passwords, bearer tokens, API keys, `authkey` query params,
/// and URL embedded credentials) from log lines and error messages (`SEC-11`, `R14`).
#[must_use]
pub fn redact_secrets(input: &str) -> String {
    static QUERY_SECRET_RE: OnceLock<Regex> = OnceLock::new();
    static AUTH_HEADER_RE: OnceLock<Regex> = OnceLock::new();
    static API_KEY_HEADER_RE: OnceLock<Regex> = OnceLock::new();
    static URL_CREDS_RE: OnceLock<Regex> = OnceLock::new();

    let query_re = QUERY_SECRET_RE.get_or_init(|| {
        Regex::new(
            r"(?i)([?&](?:authkey|api[_-]?key|token|access[_-]?token|refresh[_-]?token|password|passwd|secret|client[_-]?secret)=)([^&\s]+)",
        )
        .expect("valid query secret regex")
    });
    let auth_re = AUTH_HEADER_RE.get_or_init(|| {
        Regex::new(r"(?i)((?:authorization\s*[:=]\s*)(?:bearer|basic)\s+)([^\s,;]+)")
            .expect("valid auth header regex")
    });
    let apikey_re = API_KEY_HEADER_RE.get_or_init(|| {
        Regex::new(r"(?i)(x-api-key\s*[:=]\s*)([^\s,;]+)").expect("valid api-key header regex")
    });
    let url_creds_re = URL_CREDS_RE.get_or_init(|| {
        Regex::new(r"(?i)([a-z][a-z0-9+.-]*://[^:/@\s]+:)([^@\s]+)(@)")
            .expect("valid URL credentials regex")
    });

    let step1 = query_re.replace_all(input, format!("$1{REDACTED_MARKER}"));
    let step2 = auth_re.replace_all(&step1, format!("$1{REDACTED_MARKER}"));
    let step3 = apikey_re.replace_all(&step2, format!("$1{REDACTED_MARKER}"));
    url_creds_re
        .replace_all(&step3, format!("$1{REDACTED_MARKER}$3"))
        .into_owned()
}

/// Redact sensitive query parameters from a request [`Uri`] before access logging (`OBS-03`, `SEC-11`).
#[must_use]
pub fn redact_uri(uri: &Uri) -> String {
    let raw = uri.to_string();
    if raw.contains('?') {
        redact_secrets(&raw)
    } else {
        raw
    }
}
