//! Concrete execution handlers for all `geoserver-rs` CLI subcommands (`SRV-01`, `SRV-04`, `SRV-16`).

use crate::assets::EmbeddedCrsIndex;
use crate::child::{
    async_stdin_reader, read_session_token_async, spawn_parent_death_watcher, ChildReadyHandshake,
    EngineLockGuard,
};
use crate::cli::{
    CacheCommand, Cli, Commands, ConfigCommand, CrsCommand, CrsOutputFormat, DbCommand,
    ImportConflictPolicy, MigrateGeoserverArgs, ServeArgs, SnapshotFormat, UserCommand,
    VersionArgs,
};
use crate::config::{
    bootstrap_data_dir, detect_network_filesystem, generate_random_password, open_sqlite_pool,
    parse_path_remappings, upsert_admin_user, ServerConfig,
};
use crate::logging::{init_tracing, redact_secrets};
use crate::router::{
    build_app_router, register_workspace_modules, AppState, BuildInfo, ExtensionHooks,
};
use crate::service_mgr::execute_service_command;
use crate::tls::{ReloadableTlsAcceptor, TlsTcpListener};
use anyhow::{Context, Result};
use axum::serve::ListenerExt;
use chrono::Utc;
use gs_crs::CrsRegistry;
use gs_kernel::{
    BBox2D, GsError, GsResult, LayerId, ModuleRegistry, SecretString, ShutdownCoordinator,
};
use gs_migrator::{MigrationFinding, MigrationOptions, MigrationReport, MigrationSeverity};
use gs_render::RenderFormat;
use gs_tilecache::TileJobRequest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;

/// Execute a parsed [`Cli`] command.
pub async fn execute_cli(cli: Cli) -> Result<()> {
    let config_path = cli.config.as_deref();
    match cli.command {
        Commands::Serve(args) => run_serve(config_path, args, ExtensionHooks::default()).await,
        Commands::Service { action } => {
            let msg = execute_service_command(&action, config_path)?;
            println!("{msg}");
            Ok(())
        }
        Commands::Config { action } => run_config_command(config_path, action).await,
        Commands::MigrateGeoserver(args) => run_migrate_geoserver(args).await,
        Commands::Db { action } => run_db_command(config_path, action).await,
        Commands::User { action } => run_user_command(config_path, action).await,
        Commands::Cache { action } => run_cache_command(config_path, action).await,
        Commands::Crs { action } => run_crs_command(action),
        Commands::Version(args) => run_version(args),
    }
}

/// Run the unified HTTP/HTTPS GeoServer-RS engine (`serve`), supporting both standalone
/// headless mode and Tauri v2 desktop sidecar child-process mode (`D-01`, `D-13`, `§2.3`, `SRV-04`, `SRV-16`).
pub async fn run_serve(
    config_path: Option<&Path>,
    args: ServeArgs,
    hooks: ExtensionHooks,
) -> Result<()> {
    let config = ServerConfig::load(config_path, Some(&args))
        .context("failed loading GeoServer-RS configuration")?;

    // Initialize structured logging to stderr BEFORE any operational work so `--child` stdout stays pure.
    let log_reload = init_tracing(&config.logging).context("failed initializing tracing")?;

    let validation = config
        .validate(false)
        .context("server configuration validation failed")?;
    for warn in &validation.warnings {
        tracing::warn!(warning = %warn, "configuration warning");
    }

    // Child-process mode: read CSPRNG session token from stdin (NEVER CLI args! `B3`, `D-13`, `§2.3`).
    let (session_token, stdin_reader_opt) = if args.child {
        let reader = async_stdin_reader();
        let (token, remaining_reader) = read_session_token_async(reader, Duration::from_secs(15))
            .await
            .context("failed reading desktop session token from stdin")?;
        (Some(token), Some(remaining_reader))
    } else {
        (None, None)
    };

    // Acquire exclusive `<data_dir>/engine.lock` BEFORE mutating/opening catalog DB (`DSK-27`, `SRV-05`).
    let initial_bind_host = config
        .socket_addr()
        .map(|s| s.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_owned());
    let mut lock_guard = EngineLockGuard::acquire(
        &config.data_dir,
        config.effective_port().unwrap_or(0),
        initial_bind_host,
        args.detached,
        config.safe_mode,
    )
    .context("failed acquiring exclusive engine.lock for data_dir")?;

    // Initialize data directory layout, SQLite WAL DB, and first-boot admin password (`CFG-04`, `CFG-05`, `AUTH-03`).
    let boot = bootstrap_data_dir(&config)
        .await
        .context("failed bootstrapping data directory")?;

    if let Some(ref generated_pw) = boot.generated_admin_password {
        // One-time bootstrap notice on stderr (never written to stdout in case stdout is parsed)
        eprintln!("=========================================================================");
        eprintln!(" GeoServer-RS First-Boot Administrator Account Initialized");
        eprintln!("   Username : admin");
        eprintln!("   Password : {}", generated_pw.expose_secret());
        eprintln!("   Note     : Store this password securely; it is hashed with Argon2id");
        eprintln!("              and will NOT be displayed again. Use `geoserver-rs user");
        eprintln!("              reset-admin` to rotate it later.");
        eprintln!("=========================================================================");
    }

    let state = AppState::initialize(
        config.clone(),
        boot.sqlite_pool,
        session_token,
        Some(log_reload),
        true,
        hooks,
    )
    .await
    .context("failed initializing server application state")?;

    let app = build_app_router(Arc::clone(&state));
    let bind_sock = config.socket_addr()?;
    let tcp_listener = TcpListener::bind(bind_sock)
        .await
        .with_context(|| format!("failed binding TCP listener on {bind_sock}"))?;
    let local_addr = tcp_listener.local_addr()?;

    // Update `engine.lock` with actual OS-assigned bound port and optional session token fingerprint (`DSK-27`)
    lock_guard
        .update_bound_addr(local_addr)
        .context("failed updating engine.lock with bound address")?;
    if let Some(ref tok) = state.session_token {
        lock_guard
            .set_token_fingerprint(tok)
            .context("failed recording session token fingerprint in engine.lock")?;
    }

    // Wire OS termination signals (`Ctrl-C` / `SIGTERM`, `SRV-04`)
    let _signal_task = spawn_shutdown_signal_listener(Arc::clone(&state.shutdown));

    // Wire parent-process death watcher on stdin EOF in `--child` mode (`DSK-25`, `DSK-26`, `SRV-16`)
    let _parent_watcher = stdin_reader_opt.map(|reader| {
        spawn_parent_death_watcher(reader, Arc::clone(&state.shutdown), args.detached)
    });

    // Optional built-in `rustls` TLS listener + hot-reload watcher (`CFG-12`, `CFG-14`)
    let tls_acceptor = if config.tls.enabled {
        let acceptor = ReloadableTlsAcceptor::from_config(&config.tls, config.http.enable_http2)
            .context("failed initializing built-in rustls TLS acceptor")?;
        if config.tls.auto_reload {
            let interval = Duration::from_secs(config.tls.reload_interval_secs.max(1));
            let _reload_task = acceptor.spawn_reload_watcher(interval, Arc::clone(&state.shutdown));
        }
        Some(acceptor)
    } else {
        None
    };

    tracing::info!(
        version = %state.build_info.version,
        mode = ?config.mode,
        bind_addr = %local_addr,
        tls = config.tls.enabled,
        safe_mode = config.safe_mode,
        lan_share = config.lan_share,
        data_dir = %config.data_dir.display(),
        "GeoServer-RS server listening"
    );

    // Emit single-line ready JSON handshake to stdout and flush IMMEDIATELY (`D-13`, `DSK-23`, `SRV-16`)
    if args.child {
        let handshake = ChildReadyHandshake::for_current_process(local_addr);
        handshake
            .emit_stdout()
            .context("failed emitting child-mode ready JSON handshake on stdout")?;
    }

    let shutdown_for_axum = Arc::clone(&state.shutdown);
    let graceful = async move {
        shutdown_for_axum.token().cancelled().await;
    };

    if let Some(acceptor) = tls_acceptor {
        let tls_listener = TlsTcpListener::new(tcp_listener, acceptor)
            .context("failed initializing TLS TCP listener")?;
        axum::serve(
            tls_listener.tap_io(|_| {}),
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(graceful)
        .await
        .context("HTTPS server terminated with error")?;
    } else {
        axum::serve(
            tcp_listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(graceful)
        .await
        .context("HTTP server terminated with error")?;
    }

    // Wait for in-flight requests to drain cleanly before exiting (`KRN-21`, `SRV-04`)
    let drain_timeout = Duration::from_secs(config.http.shutdown_drain_secs);
    let drained = state.shutdown.wait_drained(drain_timeout).await;
    if !drained {
        tracing::warn!(
            remaining = state.shutdown.in_flight_count(),
            timeout_secs = config.http.shutdown_drain_secs,
            "graceful shutdown drain timed out; exiting with active requests"
        );
    } else {
        tracing::info!("all in-flight requests drained cleanly");
    }

    lock_guard.release();
    Ok(())
}

/// Spawn a task listening for Ctrl-C (and SIGTERM on Unix) that triggers [`ShutdownCoordinator`].
pub fn spawn_shutdown_signal_listener(
    shutdown: Arc<ShutdownCoordinator>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let ctrl_c = async {
            let _ = tokio::signal::ctrl_c().await;
        };

        #[cfg(unix)]
        let terminate = async {
            if let Ok(mut sig) =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            {
                sig.recv().await;
            } else {
                std::future::pending::<()>().await;
            }
        };

        #[cfg(not(unix))]
        let terminate = std::future::pending::<()>();

        let shutdown_token = shutdown.token();
        tokio::select! {
            () = shutdown_token.cancelled() => {}
            () = ctrl_c => {
                tracing::info!("received Ctrl-C signal; initiating graceful shutdown");
                shutdown.trigger_shutdown();
            }
            () = terminate => {
                tracing::info!("received SIGTERM signal; initiating graceful shutdown");
                shutdown.trigger_shutdown();
            }
        }
    })
}

/* -------------------------------------------------------------------------- */
/* `config {validate, export, import}` (`CFG-16`, `PER-13`, `PER-14`)         */
/* -------------------------------------------------------------------------- */

/// Snapshot envelope exported/imported by `geoserver-rs config export/import`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigSnapshotBundle {
    pub schema_version: String,
    pub exported_at: String,
    pub server_config: Value,
    #[serde(default)]
    pub workspaces: Vec<SnapshotWorkspace>,
}

/// Workspace record inside a declarative YAML/JSON snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotWorkspace {
    pub id: String,
    pub name: String,
    pub namespace_uri: String,
    pub is_default: bool,
    pub isolated: bool,
}

async fn run_config_command(config_path: Option<&Path>, action: ConfigCommand) -> Result<()> {
    match action {
        ConfigCommand::Validate {
            strict,
            print_schema,
        } => {
            if print_schema {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&ServerConfig::json_schema())?
                );
                return Ok(());
            }
            let cfg = ServerConfig::load(config_path, None)?;
            let report = cfg.validate(strict)?;
            if strict && !report.warnings.is_empty() {
                anyhow::bail!(
                    "strict validation failed with {} warning(s): {}",
                    report.warnings.len(),
                    report.warnings.join("; ")
                );
            }
            println!(
                "Configuration valid (mode={:?}, bind={}, data_dir={})",
                cfg.mode,
                cfg.bind_addr,
                cfg.data_dir.display()
            );
            for warn in &report.warnings {
                eprintln!("warning: {warn}");
            }
            Ok(())
        }
        ConfigCommand::Export {
            data_dir,
            output,
            format,
            workspace,
            redact_secrets: redact,
        } => {
            let mut cfg = ServerConfig::load(config_path, None)?;
            if let Some(dir) = data_dir {
                cfg.data_dir = dir;
            }
            let exported =
                export_config_snapshot(&cfg, workspace.as_deref(), format, redact).await?;
            if let Some(out_path) = output {
                fs::write(&out_path, exported.as_bytes()).with_context(|| {
                    format!("failed writing snapshot to '{}'", out_path.display())
                })?;
                println!(
                    "Exported configuration snapshot to '{}'",
                    out_path.display()
                );
            } else {
                println!("{exported}");
            }
            Ok(())
        }
        ConfigCommand::Import {
            data_dir,
            input,
            dry_run,
            conflict,
        } => {
            let mut cfg = ServerConfig::load(config_path, None)?;
            if let Some(dir) = data_dir {
                cfg.data_dir = dir;
            }
            let summary = import_config_snapshot(&cfg, &input, dry_run, conflict).await?;
            println!("{}", serde_json::to_string_pretty(&summary)?);
            Ok(())
        }
    }
}

/// Export server config and SQLite catalog workspaces to YAML, JSON, or TOML (`PER-13`).
pub async fn export_config_snapshot(
    cfg: &ServerConfig,
    workspace_filter: Option<&str>,
    format: SnapshotFormat,
    redact: bool,
) -> GsResult<String> {
    let mut workspaces = Vec::new();
    if let Some(db_path) = cfg.sqlite_db_path() {
        if db_path.is_file() {
            let pool = open_sqlite_pool(&db_path, true).await?;
            let rows = sqlx::query(
                "SELECT id, name, namespace_uri, is_default, isolated FROM workspaces ORDER BY name ASC",
            )
            .fetch_all(&pool)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed exporting workspaces: {e}"),
            })?;
            for row in rows {
                let name: String = row.get("name");
                if let Some(filter) = workspace_filter {
                    if name != filter {
                        continue;
                    }
                }
                workspaces.push(SnapshotWorkspace {
                    id: row.get("id"),
                    name,
                    namespace_uri: row.get("namespace_uri"),
                    is_default: row.get::<i64, _>("is_default") != 0,
                    isolated: row.get::<i64, _>("isolated") != 0,
                });
            }
        }
    }

    let server_config = if redact {
        cfg.to_redacted_export_value()
    } else {
        serde_json::to_value(cfg).unwrap_or_else(|_| json!({}))
    };

    let bundle = ConfigSnapshotBundle {
        schema_version: "1.0".to_owned(),
        exported_at: Utc::now().to_rfc3339(),
        server_config,
        workspaces,
    };

    match format {
        SnapshotFormat::Yaml => serde_yaml::to_string(&bundle).map_err(|e| GsError::Config {
            message: format!("failed serializing YAML snapshot: {e}"),
        }),
        SnapshotFormat::Json => {
            serde_json::to_string_pretty(&bundle).map_err(|e| GsError::Config {
                message: format!("failed serializing JSON snapshot: {e}"),
            })
        }
        SnapshotFormat::Toml => toml::to_string_pretty(&bundle).map_err(|e| GsError::Config {
            message: format!("failed serializing TOML snapshot: {e}"),
        }),
    }
}

/// Import a YAML/JSON/TOML configuration snapshot into `cfg.data_dir` (`PER-14`).
pub async fn import_config_snapshot(
    cfg: &ServerConfig,
    input: &Path,
    dry_run: bool,
    conflict: ImportConflictPolicy,
) -> GsResult<Value> {
    let raw = fs::read_to_string(input).map_err(|e| GsError::Config {
        message: format!("failed reading snapshot '{}': {e}", input.display()),
    })?;
    let ext = input
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    let bundle: ConfigSnapshotBundle = match ext.as_str() {
        "json" => serde_json::from_str(&raw).map_err(|e| GsError::Config {
            message: format!("failed parsing JSON snapshot: {e}"),
        })?,
        "toml" => toml::from_str(&raw).map_err(|e| GsError::Config {
            message: format!("failed parsing TOML snapshot: {e}"),
        })?,
        _ => serde_yaml::from_str(&raw).map_err(|e| GsError::Config {
            message: format!("failed parsing YAML snapshot: {e}"),
        })?,
    };

    let mut inserted = 0usize;
    let mut updated = 0usize;
    let mut skipped = 0usize;

    if !dry_run {
        cfg.layout().ensure_directories()?;
        if let Some(db_path) = cfg.sqlite_db_path() {
            let pool = open_sqlite_pool(&db_path, false).await?;
            let now = Utc::now().to_rfc3339();
            for ws in &bundle.workspaces {
                let exists: i64 =
                    sqlx::query("SELECT COUNT(*) AS cnt FROM workspaces WHERE name = ?1")
                        .bind(&ws.name)
                        .fetch_one(&pool)
                        .await
                        .map_err(|e| GsError::Store {
                            message: format!("failed checking existing workspace: {e}"),
                        })?
                        .get("cnt");

                if exists > 0 {
                    match conflict {
                        ImportConflictPolicy::Skip => {
                            skipped += 1;
                            continue;
                        }
                        ImportConflictPolicy::Fail => {
                            return Err(GsError::Conflict {
                                message: format!("workspace '{}' already exists", ws.name),
                            });
                        }
                        ImportConflictPolicy::Overwrite => {
                            sqlx::query(
                                "UPDATE workspaces SET namespace_uri = ?1, is_default = ?2, isolated = ?3, version = version + 1, updated_at = ?4 WHERE name = ?5",
                            )
                            .bind(&ws.namespace_uri)
                            .bind(i64::from(ws.is_default))
                            .bind(i64::from(ws.isolated))
                            .bind(&now)
                            .bind(&ws.name)
                            .execute(&pool)
                            .await
                            .map_err(|e| GsError::Store {
                                message: format!("failed updating workspace '{}': {e}", ws.name),
                            })?;
                            updated += 1;
                        }
                    }
                } else {
                    sqlx::query(
                        "INSERT INTO workspaces (id, name, namespace_uri, is_default, isolated, settings_json, version, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, '{}', 1, ?6)",
                    )
                    .bind(&ws.id)
                    .bind(&ws.name)
                    .bind(&ws.namespace_uri)
                    .bind(i64::from(ws.is_default))
                    .bind(i64::from(ws.isolated))
                    .bind(&now)
                    .execute(&pool)
                    .await
                    .map_err(|e| GsError::Store {
                        message: format!("failed inserting workspace '{}': {e}", ws.name),
                    })?;
                    inserted += 1;
                }
            }
        }
    } else {
        inserted = bundle.workspaces.len();
    }

    Ok(json!({
        "dry_run": dry_run,
        "schema_version": bundle.schema_version,
        "workspaces_total": bundle.workspaces.len(),
        "inserted": inserted,
        "updated": updated,
        "skipped": skipped
    }))
}

/* -------------------------------------------------------------------------- */
/* `migrate-geoserver` (`MIG-01`..`MIG-14`)                                   */
/* -------------------------------------------------------------------------- */

async fn run_migrate_geoserver(args: MigrateGeoserverArgs) -> Result<()> {
    let remappings = parse_path_remappings(&args.remap_path)?;
    let legacy_master_password = match args.master_password_env {
        Some(ref var) => {
            let val = std::env::var(var).with_context(|| {
                format!("environment variable '{var}' for legacy master password is not set")
            })?;
            Some(SecretString::new(val))
        }
        None => None,
    };

    let options = MigrationOptions {
        source_data_dir: args.from.clone(),
        dry_run: args.dry_run,
        legacy_master_password,
        path_remappings: remappings,
        include_security: !args.no_security,
        include_gwc: !args.no_gwc,
    };

    use gs_migrator::{DataDirMigrator, LegacyMigrator};
    let report = if args.dry_run {
        DataDirMigrator::new().migrate(&options).await?
    } else {
        let mut cfg = ServerConfig::default();
        if let Some(ref target) = args.data_dir {
            cfg.data_dir = target.clone();
        }
        cfg.layout().ensure_directories()?;
        let master_key = crate::wiring::load_or_create_master_key(&cfg)?;
        let db_path = cfg.sqlite_db_path().ok_or_else(|| {
            anyhow::anyhow!("SQLite target database path is required for non-dry-run migration")
        })?;
        let sqlite_repo = gs_catalog::SqliteCatalogRepo::open(
            gs_catalog::SqliteRepoConfig::file(&db_path),
            gs_kernel::KeyRing::new(master_key.clone()),
        )
        .await?;
        let migrator = DataDirMigrator::new()
            .with_target_repository(
                Arc::new(sqlite_repo),
                gs_kernel::RequestContext::system(cfg.mode),
            )
            .with_target_data_dir(cfg.data_dir.clone())
            .with_target_master_key(master_key);
        migrator.migrate(&options).await?
    };
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

/// Clean-room structural inspection & dry-run/staging report for legacy GeoServer `data_dir` layout.
pub fn inspect_legacy_data_dir(options: &MigrationOptions) -> GsResult<MigrationReport> {
    if !options.source_data_dir.is_dir() {
        return Err(GsError::NotFound {
            entity: "legacy_data_dir".to_owned(),
            identifier: options.source_data_dir.display().to_string(),
        });
    }

    let mut report = MigrationReport {
        dry_run: options.dry_run,
        ..MigrationReport::default()
    };

    // Inspect workspaces/
    let workspaces_dir = options.source_data_dir.join("workspaces");
    if workspaces_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&workspaces_dir) {
            for entry in entries.flatten() {
                if entry.path().is_dir() {
                    let ws_name = entry.file_name().to_string_lossy().to_string();
                    report.workspaces_imported += 1;
                    report.findings.push(MigrationFinding {
                        severity: MigrationSeverity::Info,
                        source_path: entry.path().display().to_string(),
                        entity: format!("workspace:{ws_name}"),
                        message: "Discovered workspace directory".to_owned(),
                    });
                }
            }
        }
    }

    // Inspect styles/
    let styles_dir = options.source_data_dir.join("styles");
    if styles_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&styles_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("sld"))
                {
                    report.styles_imported += 1;
                }
            }
        }
    }

    // Inspect security/layers.properties
    if options.include_security {
        let layers_props = options
            .source_data_dir
            .join("security")
            .join("layers.properties");
        if layers_props.is_file() {
            if let Ok(content) = fs::read_to_string(&layers_props) {
                let rules = content
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("mode="))
                    .count();
                report.acl_rules_imported += rules;
            }
        }
    }

    if !options.path_remappings.is_empty() {
        report.findings.push(MigrationFinding {
            severity: MigrationSeverity::Info,
            source_path: options.source_data_dir.display().to_string(),
            entity: "path_remappings".to_owned(),
            message: format!(
                "Configured {} data path prefix remapping rule(s)",
                options.path_remappings.len()
            ),
        });
    }

    Ok(report)
}

/* -------------------------------------------------------------------------- */
/* `db {migrate, check, backup, migrate-to-postgres}` (`PER-04`, `PER-09`, `PER-11`, `PER-17`) */
/* -------------------------------------------------------------------------- */

async fn run_db_command(config_path: Option<&Path>, action: DbCommand) -> Result<()> {
    let mut cfg = ServerConfig::load(config_path, None)?;

    match action {
        DbCommand::Migrate {
            data_dir,
            database_url,
        } => {
            if let Some(d) = data_dir {
                cfg.data_dir = d;
            }
            if let Some(u) = database_url {
                cfg.database_url = Some(u);
            }
            let db_path = cfg.sqlite_db_path().ok_or_else(|| {
                anyhow::anyhow!("non-SQLite database_url migrations require PostgreSQL driver pool")
            })?;
            if let Some(reason) = detect_network_filesystem(&db_path) {
                anyhow::bail!("refusing SQLite WAL migration on network filesystem ({reason})");
            }
            let _pool = open_sqlite_pool(&db_path, false).await?;
            println!("Applied SQLite WAL migrations at '{}'", db_path.display());
            Ok(())
        }
        DbCommand::Check {
            data_dir,
            database_url,
        } => {
            if let Some(d) = data_dir {
                cfg.data_dir = d;
            }
            if let Some(u) = database_url {
                cfg.database_url = Some(u);
            }
            let db_path = cfg.sqlite_db_path().ok_or_else(|| {
                anyhow::anyhow!("db check currently checks SQLite database paths")
            })?;
            if let Some(reason) = detect_network_filesystem(&db_path) {
                anyhow::bail!(
                    "R10 check failed: SQLite path '{}' is on network filesystem ({reason})",
                    db_path.display()
                );
            }
            let pool = open_sqlite_pool(&db_path, true).await?;
            let integrity: String = sqlx::query("PRAGMA integrity_check")
                .fetch_one(&pool)
                .await?
                .get(0);
            let fk_issues = sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&pool)
                .await?;
            if integrity != "ok" || !fk_issues.is_empty() {
                anyhow::bail!(
                    "database integrity check failed: integrity='{integrity}', fk_violations={}",
                    fk_issues.len()
                );
            }
            println!(
                "Database check OK: '{}' (integrity=ok, foreign_key_violations=0)",
                db_path.display()
            );
            Ok(())
        }
        DbCommand::Backup { data_dir, output } => {
            if let Some(d) = data_dir {
                cfg.data_dir = d;
            }
            let db_path = cfg
                .sqlite_db_path()
                .ok_or_else(|| anyhow::anyhow!("db backup requires SQLite database"))?;
            if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(parent)?;
            }
            if output.exists() {
                fs::remove_file(&output)?;
            }
            let pool = open_sqlite_pool(&db_path, false).await?;
            let dest_str = output.to_string_lossy().to_string();
            sqlx::query("VACUUM INTO ?1")
                .bind(&dest_str)
                .execute(&pool)
                .await
                .with_context(|| {
                    format!("SQLite online backup (VACUUM INTO) to '{dest_str}' failed")
                })?;
            println!("Backed up SQLite catalog to '{}'", output.display());
            Ok(())
        }
        DbCommand::MigrateToPostgres {
            data_dir,
            target_url,
            dry_run,
        } => {
            if let Some(d) = data_dir {
                cfg.data_dir = d;
            }
            if !target_url.starts_with("postgres://") && !target_url.starts_with("postgresql://") {
                anyhow::bail!("--target-url must start with postgres:// or postgresql://");
            }
            let db_path = cfg
                .sqlite_db_path()
                .ok_or_else(|| anyhow::anyhow!("source SQLite database not configured"))?;
            let pool = open_sqlite_pool(&db_path, true).await?;
            let ws_cnt: i64 = sqlx::query("SELECT COUNT(*) FROM workspaces")
                .fetch_one(&pool)
                .await?
                .get(0);
            let store_cnt: i64 = sqlx::query("SELECT COUNT(*) FROM stores")
                .fetch_one(&pool)
                .await?
                .get(0);
            let layer_cnt: i64 = sqlx::query("SELECT COUNT(*) FROM layers")
                .fetch_one(&pool)
                .await?
                .get(0);
            let style_cnt: i64 = sqlx::query("SELECT COUNT(*) FROM styles")
                .fetch_one(&pool)
                .await?
                .get(0);
            let user_cnt: i64 = sqlx::query("SELECT COUNT(*) FROM security_users")
                .fetch_one(&pool)
                .await?
                .get(0);

            let redacted_target = redact_secrets(&target_url);
            let plan = json!({
                "dry_run": dry_run,
                "source_sqlite": db_path.display().to_string(),
                "target_postgres": redacted_target,
                "row_counts": {
                    "workspaces": ws_cnt,
                    "stores": store_cnt,
                    "layers": layer_cnt,
                    "styles": style_cnt,
                    "security_users": user_cnt
                }
            });
            println!("{}", serde_json::to_string_pretty(&plan)?);

            if !dry_run {
                let pg_pool = sqlx::PgPool::connect(&target_url).await.with_context(|| {
                    format!("failed connecting to PostgreSQL target '{redacted_target}'")
                })?;
                sqlx::query("SELECT 1").execute(&pg_pool).await?;
                println!("Verified PostgreSQL connectivity for '{redacted_target}'.");
            }
            Ok(())
        }
    }
}

/* -------------------------------------------------------------------------- */
/* `user reset-admin` (`AUTH-02`, `AUTH-03`)                                  */
/* -------------------------------------------------------------------------- */

async fn run_user_command(config_path: Option<&Path>, action: UserCommand) -> Result<()> {
    let mut cfg = ServerConfig::load(config_path, None)?;
    match action {
        UserCommand::ResetAdmin {
            data_dir,
            username,
            password_env,
        } => {
            if let Some(d) = data_dir {
                cfg.data_dir = d;
            }
            let db_path = cfg.sqlite_db_path().ok_or_else(|| {
                anyhow::anyhow!("user reset-admin requires SQLite catalog database")
            })?;
            let pool = open_sqlite_pool(&db_path, false).await?;

            let (password, generated) = match password_env {
                Some(var) => {
                    let raw = std::env::var(&var).with_context(|| {
                        format!("password environment variable '{var}' is not set")
                    })?;
                    if raw.len() < 12 {
                        anyhow::bail!("administrator password must be at least 12 characters long");
                    }
                    (SecretString::new(raw), false)
                }
                None => (generate_random_password(24), true),
            };

            upsert_admin_user(&pool, &username, password.expose_secret()).await?;
            if generated {
                println!(
                    "Reset administrator account '{username}' (Argon2id).\nNew generated password: {}",
                    password.expose_secret()
                );
            } else {
                println!("Reset administrator account '{username}' using password from environment (Argon2id).");
            }
            Ok(())
        }
    }
}

/* -------------------------------------------------------------------------- */
/* `cache {seed, truncate}` (`TILE-09`, `TILE-10`)                            */
/* -------------------------------------------------------------------------- */

async fn run_cache_command(config_path: Option<&Path>, action: CacheCommand) -> Result<()> {
    let mut cfg = ServerConfig::load(config_path, None)?;
    match action {
        CacheCommand::Seed {
            data_dir,
            layer,
            gridset,
            style,
            format,
            min_zoom,
            max_zoom,
            bbox,
            concurrency,
        } => {
            if let Some(d) = data_dir {
                cfg.data_dir = d;
            }
            if min_zoom > max_zoom {
                anyhow::bail!("--min-zoom ({min_zoom}) must be <= --max-zoom ({max_zoom})");
            }
            let parsed_format = parse_tile_render_format(&format)?;
            let parsed_bbox = bbox.as_deref().map(parse_bbox_csv).transpose()?;
            let job = TileJobRequest {
                layer_id: LayerId::new(),
                gridset_name: gridset,
                style_name: style,
                format: parsed_format,
                min_zoom,
                max_zoom,
                bbox: parsed_bbox,
                concurrency: concurrency.max(1),
            };
            let cache_dir = cfg.layout().cache;
            fs::create_dir_all(&cache_dir)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "operation": "seed",
                    "layer": layer,
                    "cache_dir": cache_dir.display().to_string(),
                    "job": job
                }))?
            );
            Ok(())
        }
        CacheCommand::Truncate {
            data_dir,
            layer,
            gridset,
            style,
            format,
            min_zoom,
            max_zoom,
            bbox,
        } => {
            if let Some(d) = data_dir {
                cfg.data_dir = d;
            }
            if min_zoom > max_zoom {
                anyhow::bail!("--min-zoom ({min_zoom}) must be <= --max-zoom ({max_zoom})");
            }
            let parsed_format = parse_tile_render_format(&format)?;
            let parsed_bbox = bbox.as_deref().map(parse_bbox_csv).transpose()?;
            let job = TileJobRequest {
                layer_id: LayerId::new(),
                gridset_name: gridset.clone(),
                style_name: style,
                format: parsed_format,
                min_zoom,
                max_zoom,
                bbox: parsed_bbox,
                concurrency: 1,
            };

            // Remove any on-disk zoom directories matching `<data_dir>/cache/<safe_layer>/<gridset>/<z>`
            let safe_layer = layer.replace(':', "_");
            let layer_cache_dir = cfg.layout().cache.join(&safe_layer).join(&gridset);
            let mut removed_dirs = 0usize;
            if layer_cache_dir.is_dir() {
                for z in min_zoom..=max_zoom {
                    let z_dir = layer_cache_dir.join(z.to_string());
                    if z_dir.is_dir() {
                        fs::remove_dir_all(&z_dir)?;
                        removed_dirs += 1;
                    }
                }
            }

            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "operation": "truncate",
                    "layer": layer,
                    "removed_zoom_dirs": removed_dirs,
                    "job": job
                }))?
            );
            Ok(())
        }
    }
}

fn parse_tile_render_format(raw: &str) -> GsResult<RenderFormat> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "png" | "image/png" => Ok(RenderFormat::Png),
        "png8" => Ok(RenderFormat::Png8),
        "jpeg" | "jpg" | "image/jpeg" => Ok(RenderFormat::Jpeg { quality: 85 }),
        "jpeg-png" | "image/vnd.jpeg-png" => Ok(RenderFormat::JpegPng { quality: 85 }),
        "webp" | "image/webp" => Ok(RenderFormat::WebpLossless),
        "mvt" | "pbf" | "application/vnd.mapbox-vector-tile" => Ok(RenderFormat::Mvt),
        other => Err(GsError::UnsupportedFormat {
            format: other.to_owned(),
            message: "supported tile formats: png, png8, jpeg, jpeg-png, webp, mvt".to_owned(),
        }),
    }
}

fn parse_bbox_csv(raw: &str) -> GsResult<BBox2D> {
    let parts: Vec<f64> = raw
        .split(',')
        .map(|s| s.trim().parse::<f64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| {
            GsError::invalid_param("bbox", format!("invalid float in bbox '{raw}': {e}"))
        })?;
    if parts.len() != 4 {
        return Err(GsError::invalid_param(
            "bbox",
            format!(
                "expected 4 comma-separated numbers (minx,miny,maxx,maxy), got {}",
                parts.len()
            ),
        ));
    }
    BBox2D::new(parts[0], parts[1], parts[2], parts[3]).ok_or_else(|| {
        GsError::invalid_param("bbox", format!("invalid bounding box coordinates '{raw}'"))
    })
}

/* -------------------------------------------------------------------------- */
/* `crs lookup <query>` (`CRS-19`)                                            */
/* -------------------------------------------------------------------------- */

fn run_crs_command(action: CrsCommand) -> Result<()> {
    match action {
        CrsCommand::Lookup {
            query,
            limit,
            format,
            data_dir,
        } => {
            let index = EmbeddedCrsIndex::load(data_dir.as_deref());
            let matches = index.search(&query, limit);
            match format {
                CrsOutputFormat::Json => {
                    println!("{}", serde_json::to_string_pretty(&matches)?);
                }
                CrsOutputFormat::Table => {
                    if matches.is_empty() {
                        println!(
                            "No CRS definitions matching '{query}' (searched {} entries).",
                            index.len()
                        );
                    } else {
                        println!(
                            "{:<14} {:<6} {:<8} {:<36} PROJ4",
                            "CODE", "AXIS", "UNIT", "NAME"
                        );
                        println!("{}", "-".repeat(100));
                        for def in &matches {
                            println!(
                                "{:<14} {:<6?} {:<8?} {:<36} {}",
                                def.crs.as_auth_code(),
                                def.axis_order,
                                def.unit,
                                truncate_str(&def.name, 35),
                                def.proj4
                            );
                        }
                    }
                }
            }
            Ok(())
        }
    }
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}

/* -------------------------------------------------------------------------- */
/* `version` (`REPO-17`, `SRV-01`)                                            */
/* -------------------------------------------------------------------------- */

fn run_version(args: VersionArgs) -> Result<()> {
    let build = BuildInfo::current();
    let modules = ModuleRegistry::new();
    register_workspace_modules(&modules, false);

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "build": build,
                "modules": modules.list()
            }))?
        );
    } else {
        println!("{} {} (git: {})", build.name, build.version, build.git_sha);
        println!("  target          : {}", build.target);
        println!("  profile         : {}", build.profile);
        println!("  build_timestamp : {}", build.build_timestamp);
        println!("  features        : {}", build.features.join(", "));
        println!("  embedded_ui     : {}", build.embedded_ui);
        println!("  embedded_assets : {}", build.embedded_assets);
        println!("  modules         : {} registered", modules.list().len());
    }
    Ok(())
}

/// Resolve a default data directory path helper used by CLI utilities.
#[must_use]
pub fn default_data_dir() -> PathBuf {
    PathBuf::from("./data_dir")
}
