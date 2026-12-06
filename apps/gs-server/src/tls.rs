//! Built-in `rustls` (ring) HTTPS listener with PEM loading, ALPN (`h2`/`http/1.1`),
//! certificate file hot-reload, and native `axum::serve::Listener` integration (`CFG-12`, `CFG-14`).

use crate::config::TlsConfig;
use arc_swap::ArcSwap;
use axum::serve::Listener;
use gs_kernel::{GsError, GsResult, ShutdownCoordinator};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Semaphore};
use tokio_rustls::server::TlsStream;
use tokio_rustls::TlsAcceptor;

/// Load a [`rustls::ServerConfig`] from PEM certificate chain and private key files
/// using the pure-Rust/ring crypto provider (zero OpenSSL / CMake dependencies, `B2`).
pub fn load_tls_server_config(
    cert_path: &Path,
    key_path: &Path,
    enable_http2: bool,
) -> GsResult<Arc<rustls::ServerConfig>> {
    let cert_file = File::open(cert_path).map_err(|e| GsError::Config {
        message: format!(
            "failed opening TLS certificate file '{}': {e}",
            cert_path.display()
        ),
    })?;
    let mut cert_reader = BufReader::new(cert_file);
    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut cert_reader)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| GsError::Config {
            message: format!(
                "failed parsing PEM certificate chain '{}': {e}",
                cert_path.display()
            ),
        })?;
    if certs.is_empty() {
        return Err(GsError::Config {
            message: format!(
                "no PEM certificates found in '{}'",
                cert_path.display()
            ),
        });
    }

    let key_file = File::open(key_path).map_err(|e| GsError::Config {
        message: format!(
            "failed opening TLS private key file '{}': {e}",
            key_path.display()
        ),
    })?;
    let mut key_reader = BufReader::new(key_file);
    let key: PrivateKeyDer<'static> = rustls_pemfile::private_key(&mut key_reader)
        .map_err(|e| GsError::Config {
            message: format!(
                "failed parsing PEM private key '{}': {e}",
                key_path.display()
            ),
        })?
        .ok_or_else(|| GsError::Config {
            message: format!("no private key found in '{}'", key_path.display()),
        })?;

    // Intentionally pinned to the `ring` crypto provider per B2 (zero `aws-lc-rs`/CMake).
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls_cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| GsError::Crypto {
            message: format!("failed configuring TLS protocol versions: {e}"),
        })?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| GsError::Crypto {
            message: format!("failed building rustls ServerConfig from cert/key: {e}"),
        })?;

    tls_cfg.alpn_protocols = if enable_http2 {
        vec![b"h2".to_vec(), b"http/1.1".to_vec()]
    } else {
        vec![b"http/1.1".to_vec()]
    };

    Ok(Arc::new(tls_cfg))
}

/// Lock-free hot-reloadable [`TlsAcceptor`] backed by [`ArcSwap`] (`CFG-12`).
pub struct ReloadableTlsAcceptor {
    cert_path: PathBuf,
    key_path: PathBuf,
    enable_http2: bool,
    acceptor: ArcSwap<TlsAcceptor>,
}

impl fmt::Debug for ReloadableTlsAcceptor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReloadableTlsAcceptor")
            .field("cert_path", &self.cert_path)
            .field("key_path", &self.key_path)
            .field("enable_http2", &self.enable_http2)
            .finish()
    }
}

impl ReloadableTlsAcceptor {
    /// Load initial certificate/key files and create a reloadable acceptor.
    pub fn from_config(tls: &TlsConfig, enable_http2: bool) -> GsResult<Arc<Self>> {
        let cert_path = tls
            .cert_path
            .clone()
            .ok_or_else(|| GsError::Config {
                message: "tls.cert_path must be configured when TLS is enabled".to_owned(),
            })?;
        let key_path = tls
            .key_path
            .clone()
            .ok_or_else(|| GsError::Config {
                message: "tls.key_path must be configured when TLS is enabled".to_owned(),
            })?;
        let server_cfg = load_tls_server_config(&cert_path, &key_path, enable_http2)?;
        Ok(Arc::new(Self {
            cert_path,
            key_path,
            enable_http2,
            acceptor: ArcSwap::from_pointee(TlsAcceptor::from(server_cfg)),
        }))
    }

    /// Return the currently active [`TlsAcceptor`].
    #[must_use]
    pub fn current(&self) -> Arc<TlsAcceptor> {
        self.acceptor.load_full()
    }

    /// Re-read cert/key PEM files and atomically swap the active acceptor.
    pub fn reload(&self) -> GsResult<()> {
        let server_cfg =
            load_tls_server_config(&self.cert_path, &self.key_path, self.enable_http2)?;
        self.acceptor
            .store(Arc::new(TlsAcceptor::from(server_cfg)));
        tracing::info!(
            cert = %self.cert_path.display(),
            "reloaded TLS certificate and private key"
        );
        Ok(())
    }

    /// Spawn a background mtime polling task that hot-reloads TLS cert/key files on change (`CFG-12`).
    pub fn spawn_reload_watcher(
        self: &Arc<Self>,
        interval: Duration,
        shutdown: Arc<ShutdownCoordinator>,
    ) -> tokio::task::JoinHandle<()> {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let shutdown_token = shutdown.token();
            let mut last_cert_mtime = file_mtime(&this.cert_path);
            let mut last_key_mtime = file_mtime(&this.key_path);
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            loop {
                tokio::select! {
                    () = shutdown_token.cancelled() => break,
                    _ = ticker.tick() => {
                        let cert_mtime = file_mtime(&this.cert_path);
                        let key_mtime = file_mtime(&this.key_path);
                        if cert_mtime != last_cert_mtime || key_mtime != last_key_mtime {
                            match this.reload() {
                                Ok(()) => {
                                    last_cert_mtime = cert_mtime;
                                    last_key_mtime = key_mtime;
                                }
                                Err(err) => {
                                    tracing::error!(
                                        error = %err,
                                        "failed reloading TLS certificate; keeping previous valid certificate active"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        })
    }
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

/// Native [`axum::serve::Listener`] wrapping [`TcpListener`] + [`ReloadableTlsAcceptor`].
///
/// Spawns TLS handshakes concurrently onto bounded Tokio tasks so a slow or stalled TLS peer
/// cannot head-of-line block other incoming connections.
pub struct TlsTcpListener {
    local_addr: SocketAddr,
    rx: mpsc::Receiver<(TlsStream<TcpStream>, SocketAddr)>,
    accept_task: tokio::task::JoinHandle<()>,
}

impl fmt::Debug for TlsTcpListener {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TlsTcpListener")
            .field("local_addr", &self.local_addr)
            .finish()
    }
}

impl Drop for TlsTcpListener {
    fn drop(&mut self) {
        self.accept_task.abort();
    }
}

impl TlsTcpListener {
    /// Wrap a bound [`TcpListener`] with concurrent non-blocking TLS termination.
    pub fn new(inner: TcpListener, acceptor: Arc<ReloadableTlsAcceptor>) -> io::Result<Self> {
        let local_addr = inner.local_addr()?;
        let (tx, rx) = mpsc::channel::<(TlsStream<TcpStream>, SocketAddr)>(256);
        let handshake_limit = Arc::new(Semaphore::new(256));
        let handshake_timeout = Duration::from_secs(10);

        let accept_task = tokio::spawn(async move {
            loop {
                match inner.accept().await {
                    Ok((tcp, peer_addr)) => {
                        let Ok(permit) = Arc::clone(&handshake_limit).try_acquire_owned() else {
                            tracing::warn!(
                                peer = %peer_addr,
                                "TLS handshake concurrency limit reached; dropping connection"
                            );
                            continue;
                        };
                        let tls = acceptor.current();
                        let tx_conn = tx.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            match tokio::time::timeout(handshake_timeout, tls.accept(tcp)).await {
                                Ok(Ok(stream)) => {
                                    let _ = tx_conn.send((stream, peer_addr)).await;
                                }
                                Ok(Err(err)) => {
                                    tracing::debug!(
                                        peer = %peer_addr,
                                        error = %err,
                                        "TLS handshake failed"
                                    );
                                }
                                Err(_) => {
                                    tracing::debug!(
                                        peer = %peer_addr,
                                        "TLS handshake timed out"
                                    );
                                }
                            }
                        });
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "TCP accept error on TLS listener");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        });

        Ok(Self {
            local_addr,
            rx,
            accept_task,
        })
    }
}

impl Listener for TlsTcpListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.rx.recv().await {
            Some(pair) => pair,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        Ok(self.local_addr)
    }
}
