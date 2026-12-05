//! GeoServer-RS Headless Server & Sidecar Engine Library (`gs-server`).
//!
//! Shared by both standalone server deployments and the Tauri v2 desktop shell (`D-01`, `D-13`).

use clap::{Parser, Subcommand};
use gs_kernel::RuntimeMode;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Handshake line emitted on stdout when started with `gs-server serve --child` (`DSK-23`, `SRV-16`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChildReadyHandshake {
    pub port: u16,
    pub bind_addr: String,
    pub version: String,
    pub pid: u32,
}

/// Top-level `geoserver.toml` configuration contract (`CFG-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerConfig {
    pub mode: RuntimeMode,
    pub bind_addr: String,
    pub data_dir: PathBuf,
    pub database_url: Option<String>,
    pub proxy_base_url: Option<String>,
    pub max_memory_mb: usize,
    pub safe_mode: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            mode: RuntimeMode::ServerHeadless,
            bind_addr: "127.0.0.1:8080".to_owned(),
            data_dir: PathBuf::from("./data_dir"),
            database_url: None,
            proxy_base_url: None,
            max_memory_mb: 1024,
            safe_mode: false,
        }
    }
}

/// Root CLI specification for `gs-server` (`SRV-01`, `SRV-16`).
#[derive(Debug, Parser)]
#[command(name = "gs-server", version, about = "GeoServer-RS geospatial server and engine")]
pub struct Cli {
    /// Path to `geoserver.toml` configuration file.
    #[arg(short, long, global = true, env = "GEOSERVER_RS_CONFIG")]
    pub config: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Run the HTTP/OGC/Admin server.
    Serve {
        /// Run in desktop child-process mode (read session token from stdin, emit ready JSON on stdout).
        #[arg(long)]
        child: bool,
        /// Override bind address (e.g. `127.0.0.1:0` for ephemeral port).
        #[arg(long, env = "GEOSERVER_RS_BIND")]
        bind: Option<String>,
        /// Override data directory.
        #[arg(long, env = "GEOSERVER_RS_DATA_DIR")]
        data_dir: Option<PathBuf>,
        /// Safe mode: disable optional extensions and open catalog read-only (`DSK-31`).
        #[arg(long)]
        safe_mode: bool,
    },
    /// Validate `geoserver.toml` configuration without starting the server.
    ConfigValidate,
    /// Print build version, features, and module registry.
    Version,
}
