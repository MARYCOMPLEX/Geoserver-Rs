//! Complete `clap` CLI definition for `geoserver-rs` (`SRV-01`, `SRV-16`).

use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

/// Root CLI entry point for GeoServer-RS (`geoserver-rs`).
#[derive(Debug, Parser)]
#[command(
    name = "geoserver-rs",
    version,
    about = "GeoServer-RS clean-room geospatial server, CLI, and desktop sidecar engine",
    long_about = "GeoServer-RS: Clean-room Rust geospatial server delivering OGC WMS/WFS/WCS/WMTS, \
                  OGC API suite, offline embedded Web Studio, and Tauri v2 desktop sidecar runtime."
)]
pub struct Cli {
    /// Path to `geoserver.toml` configuration file.
    #[arg(short, long, global = true, env = "GEOSERVER_RS_CONFIG")]
    pub config: Option<PathBuf>,

    /// Subcommand to execute.
    #[command(subcommand)]
    pub command: Commands,
}

/// Top-level CLI subcommands (`SRV-01`).
#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Run the HTTP/HTTPS OGC + Admin + Embedded Web UI server.
    Serve(ServeArgs),

    /// Manage native OS service registration (Windows Service / Linux systemd).
    Service {
        #[command(subcommand)]
        action: ServiceCommand,
    },

    /// Validate, export, or import server and catalog configuration snapshots.
    Config {
        #[command(subcommand)]
        action: ConfigCommand,
    },

    /// Migrate a legacy Java GeoServer `data_dir` into GeoServer-RS (`MIG-01`..`MIG-14`).
    MigrateGeoserver(MigrateGeoserverArgs),

    /// Manage catalog database migrations, integrity checks, backups, and PostgreSQL migration.
    Db {
        #[command(subcommand)]
        action: DbCommand,
    },

    /// Manage local security accounts.
    User {
        #[command(subcommand)]
        action: UserCommand,
    },

    /// Seed or truncate built-in tile cache pyramids.
    Cache {
        #[command(subcommand)]
        action: CacheCommand,
    },

    /// Query the embedded offline EPSG & user Coordinate Reference System registry.
    Crs {
        #[command(subcommand)]
        action: CrsCommand,
    },

    /// Print version, git SHA, build metadata, enabled features, and module registry.
    Version(VersionArgs),
}

/// Arguments for `geoserver-rs serve` (`SRV-01`, `SRV-16`, `CFG-02`, `DSK-11`, `DSK-31`).
#[derive(Debug, Clone, Args)]
pub struct ServeArgs {
    /// Override data directory path.
    #[arg(long, env = "GEOSERVER_RS_DATA_DIR")]
    pub data_dir: Option<PathBuf>,

    /// Override bind address (e.g. `127.0.0.1:8080`, `0.0.0.0:8080`, or `127.0.0.1:0`).
    #[arg(long, env = "GEOSERVER_RS_BIND")]
    pub bind: Option<String>,

    /// Override listen port (overrides port portion of `--bind` or config `bind_addr`).
    #[arg(long, env = "GEOSERVER_RS_PORT")]
    pub port: Option<u16>,

    /// Run in desktop child-process sidecar mode: read session token from stdin, bind ephemeral
    /// loopback port unless overridden, emit single-line ready JSON on stdout (`D-13`, `§2.3`).
    #[arg(long)]
    pub child: bool,

    /// Keep child engine running after parent stdin closes (`DSK-26`).
    #[arg(long)]
    pub detached: bool,

    /// Safe mode: disable optional extensions (e.g. `gdal-ext`) and open catalog read-only (`DSK-31`).
    #[arg(long)]
    pub safe_mode: bool,

    /// Path to PEM TLS certificate chain for built-in HTTPS listener (`CFG-12`).
    #[arg(long, env = "GEOSERVER_RS_TLS_CERT")]
    pub tls_cert: Option<PathBuf>,

    /// Path to PEM TLS private key for built-in HTTPS listener (`CFG-12`).
    #[arg(long, env = "GEOSERVER_RS_TLS_KEY")]
    pub tls_key: Option<PathBuf>,

    /// Enable desktop LAN sharing (binds `0.0.0.0` and enforces authentication on all endpoints, `B3`, `DSK-11`).
    #[arg(long, env = "GEOSERVER_RS_LAN_SHARE")]
    pub lan_share: bool,

    /// Override tracing log filter level (e.g. `info`, `debug`, `gs_server=debug,warn`).
    #[arg(long, env = "GEOSERVER_RS_LOG_LEVEL")]
    pub log_level: Option<String>,

    /// Override log output format (`text` or `json`).
    #[arg(long, value_enum, env = "GEOSERVER_RS_LOG_FORMAT")]
    pub log_format: Option<CliLogFormat>,
}

/// CLI log format option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliLogFormat {
    Text,
    Json,
}

/// Subcommands for `geoserver-rs service` (`SRV-02`, `SRV-03`).
#[derive(Debug, Clone, Subcommand)]
pub enum ServiceCommand {
    /// Generate and optionally install the OS service definition (Windows Service / Linux systemd).
    Install {
        /// Service identifier.
        #[arg(long, default_value = "geoserver-rs")]
        name: String,
        /// Data directory passed to the service `serve` command.
        #[arg(long)]
        data_dir: Option<PathBuf>,
        /// Service account user (Linux systemd `User=`).
        #[arg(long, default_value = "geoserver")]
        user: String,
        /// Write generated unit file or Windows install script to this path instead of registering with OS.
        #[arg(long)]
        output: Option<PathBuf>,
        /// Print generated unit/script without modifying OS service manager.
        #[arg(long)]
        dry_run: bool,
        /// Include systemd sandboxing directives (`NoNewPrivileges`, `ProtectSystem=strict`, etc.).
        #[arg(long, default_value_t = true)]
        sandbox: bool,
    },
    /// Start the registered OS service.
    Start {
        #[arg(long, default_value = "geoserver-rs")]
        name: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Stop the registered OS service.
    Stop {
        #[arg(long, default_value = "geoserver-rs")]
        name: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Uninstall the registered OS service.
    Uninstall {
        #[arg(long, default_value = "geoserver-rs")]
        name: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Query status of the registered OS service.
    Status {
        #[arg(long, default_value = "geoserver-rs")]
        name: String,
    },
}

/// Snapshot serialization format for `config export` / `config import`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SnapshotFormat {
    Yaml,
    Json,
    Toml,
}

/// Conflict policy for `config import` (`PER-14`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ImportConflictPolicy {
    Skip,
    Overwrite,
    Fail,
}

/// Subcommands for `geoserver-rs config` (`CFG-16`, `PER-13`, `PER-14`).
#[derive(Debug, Clone, Subcommand)]
pub enum ConfigCommand {
    /// Validate `geoserver.toml`, environment variable expansion, paths, TLS files, and filesystem safety.
    Validate {
        /// Fail on warnings (e.g. non-existent optional paths or TLS checks).
        #[arg(long)]
        strict: bool,
        /// Output JSON Schema for `geoserver.toml` instead of validating a file.
        #[arg(long)]
        print_schema: bool,
    },
    /// Export server configuration & catalog snapshot with secret redaction placeholders (`${ENV_...}`).
    Export {
        /// Data directory to export from.
        #[arg(long, env = "GEOSERVER_RS_DATA_DIR")]
        data_dir: Option<PathBuf>,
        /// Output file path (writes to stdout if omitted).
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Export format (`yaml`, `json`, or `toml`).
        #[arg(long, value_enum, default_value_t = SnapshotFormat::Yaml)]
        format: SnapshotFormat,
        /// Optional workspace filter.
        #[arg(long)]
        workspace: Option<String>,
        /// Replace credential fields with `${ENV_...}` placeholders (default: true).
        #[arg(long, default_value_t = true)]
        redact_secrets: bool,
    },
    /// Import a YAML/JSON/TOML configuration or catalog snapshot (`PER-14`).
    Import {
        /// Data directory to import into.
        #[arg(long, env = "GEOSERVER_RS_DATA_DIR")]
        data_dir: Option<PathBuf>,
        /// Input snapshot file path.
        #[arg(short, long)]
        input: PathBuf,
        /// Preview changes without persisting to disk/database.
        #[arg(long)]
        dry_run: bool,
        /// Strategy when an imported entity already exists.
        #[arg(long, value_enum, default_value_t = ImportConflictPolicy::Skip)]
        conflict: ImportConflictPolicy,
    },
}

/// Arguments for `geoserver-rs migrate-geoserver` (`MIG-01`..`MIG-14`).
#[derive(Debug, Clone, Args)]
pub struct MigrateGeoserverArgs {
    /// Path to legacy Java GeoServer `data_dir`.
    #[arg(long)]
    pub from: PathBuf,

    /// Target GeoServer-RS data directory.
    #[arg(long, env = "GEOSERVER_RS_DATA_DIR")]
    pub data_dir: Option<PathBuf>,

    /// Inspect legacy data_dir and emit migration report without mutating target data_dir.
    #[arg(long)]
    pub dry_run: bool,

    /// Path prefix remapping entries in `OLD_PREFIX=NEW_PREFIX` form (repeatable, `MIG-12`).
    #[arg(long = "remap-path", value_name = "OLD=NEW")]
    pub remap_path: Vec<String>,

    /// Environment variable name containing the legacy keystore master password (never pass raw password on CLI).
    #[arg(long)]
    pub master_password_env: Option<String>,

    /// Skip migrating legacy security users/roles/ACL rules.
    #[arg(long)]
    pub no_security: bool,

    /// Skip migrating legacy GeoWebCache configuration.
    #[arg(long)]
    pub no_gwc: bool,
}

/// Subcommands for `geoserver-rs db` (`PER-04`, `PER-09`, `PER-11`, `PER-17`).
#[derive(Debug, Clone, Subcommand)]
pub enum DbCommand {
    /// Apply embedded SQLite/PostgreSQL schema migrations.
    Migrate {
        #[arg(long, env = "GEOSERVER_RS_DATA_DIR")]
        data_dir: Option<PathBuf>,
        #[arg(long, env = "GEOSERVER_RS_DATABASE_URL")]
        database_url: Option<String>,
    },
    /// Run database integrity check (`PRAGMA integrity_check` + foreign keys + R10 network-drive check).
    Check {
        #[arg(long, env = "GEOSERVER_RS_DATA_DIR")]
        data_dir: Option<PathBuf>,
        #[arg(long, env = "GEOSERVER_RS_DATABASE_URL")]
        database_url: Option<String>,
    },
    /// Perform an online SQLite database backup (`VACUUM INTO`).
    Backup {
        #[arg(long, env = "GEOSERVER_RS_DATA_DIR")]
        data_dir: Option<PathBuf>,
        /// Destination backup file path.
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Migrate catalog metadata from local SQLite database to PostgreSQL cluster database (`PER-17`).
    MigrateToPostgres {
        #[arg(long, env = "GEOSERVER_RS_DATA_DIR")]
        data_dir: Option<PathBuf>,
        /// Target PostgreSQL connection URI (e.g. `postgres://user:pass@host:5432/geoserver`).
        #[arg(long, env = "GEOSERVER_RS_TARGET_DATABASE_URL")]
        target_url: String,
        /// Inspect source tables and print migration plan without writing to PostgreSQL.
        #[arg(long)]
        dry_run: bool,
    },
}

/// Subcommands for `geoserver-rs user` (`AUTH-02`, `AUTH-03`).
#[derive(Debug, Clone, Subcommand)]
pub enum UserCommand {
    /// Reset (or create) the local administrator password with Argon2id hashing.
    ResetAdmin {
        #[arg(long, env = "GEOSERVER_RS_DATA_DIR")]
        data_dir: Option<PathBuf>,
        /// Administrator username.
        #[arg(long, default_value = "admin")]
        username: String,
        /// Environment variable containing the new password; if omitted, generates a random strong password.
        #[arg(long)]
        password_env: Option<String>,
    },
}

/// Subcommands for `geoserver-rs cache` (`TILE-09`, `TILE-10`).
#[derive(Debug, Clone, Subcommand)]
pub enum CacheCommand {
    /// Pre-seed tile cache pyramids for a layer.
    Seed {
        #[arg(long, env = "GEOSERVER_RS_DATA_DIR")]
        data_dir: Option<PathBuf>,
        /// Qualified layer name (`workspace:layer`).
        #[arg(long)]
        layer: String,
        /// GridSet name (`WebMercatorQuad`, `WorldCRS84Quad`, `CGCS2000`, etc.).
        #[arg(long, default_value = "WebMercatorQuad")]
        gridset: String,
        /// Optional style name override.
        #[arg(long)]
        style: Option<String>,
        /// Tile format (`png`, `png8`, `jpeg`, `jpeg-png`, `webp`, `mvt`).
        #[arg(long, default_value = "png")]
        format: String,
        /// Minimum zoom level (inclusive).
        #[arg(long, default_value_t = 0)]
        min_zoom: u8,
        /// Maximum zoom level (inclusive).
        #[arg(long, default_value_t = 4)]
        max_zoom: u8,
        /// Optional bounding box (`minx,miny,maxx,maxy`).
        #[arg(long)]
        bbox: Option<String>,
        /// Worker concurrency.
        #[arg(long, default_value_t = 4)]
        concurrency: usize,
    },
    /// Truncate cached tiles for a layer and zoom range.
    Truncate {
        #[arg(long, env = "GEOSERVER_RS_DATA_DIR")]
        data_dir: Option<PathBuf>,
        /// Qualified layer name (`workspace:layer`).
        #[arg(long)]
        layer: String,
        /// GridSet name.
        #[arg(long, default_value = "WebMercatorQuad")]
        gridset: String,
        /// Optional style name override.
        #[arg(long)]
        style: Option<String>,
        /// Tile format (`png`, `mvt`, etc.).
        #[arg(long, default_value = "png")]
        format: String,
        /// Minimum zoom level (inclusive).
        #[arg(long, default_value_t = 0)]
        min_zoom: u8,
        /// Maximum zoom level (inclusive).
        #[arg(long, default_value_t = 18)]
        max_zoom: u8,
        /// Optional bounding box (`minx,miny,maxx,maxy`).
        #[arg(long)]
        bbox: Option<String>,
    },
}

/// Output format for `crs lookup`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CrsOutputFormat {
    Table,
    Json,
}

/// Subcommands for `geoserver-rs crs` (`CRS-19`).
#[derive(Debug, Clone, Subcommand)]
pub enum CrsCommand {
    /// Look up CRS definitions by EPSG code, authority string, or name substring.
    Lookup {
        /// Search query (e.g. `4326`, `EPSG:4490`, `CGCS2000`, `Mercator`).
        query: String,
        /// Maximum number of matches to return.
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Output format (`table` or `json`).
        #[arg(long, value_enum, default_value_t = CrsOutputFormat::Table)]
        format: CrsOutputFormat,
        /// Optional data directory to also search `user_projections/epsg.wkt`.
        #[arg(long, env = "GEOSERVER_RS_DATA_DIR")]
        data_dir: Option<PathBuf>,
    },
}

/// Arguments for `geoserver-rs version`.
#[derive(Debug, Clone, Args)]
pub struct VersionArgs {
    /// Emit version, features, and module statuses as JSON.
    #[arg(long)]
    pub json: bool,
}
