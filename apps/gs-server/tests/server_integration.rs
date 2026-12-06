//! Comprehensive unit & end-to-end integration tests for `gs-server`:
//! - Complete CLI argument parsing across all 9 subcommands (`SRV-01`, `SRV-16`)
//! - `${VAR:-default}` config resolution, priority order, validation, R10 network FS guard
//! - First-boot initialization (8-dir layout, WAL SQLite, random Argon2id admin password)
//! - Real child-process `serve --child` stdin token -> stdout ready JSON handshake (`D-13`, `§2.3`)
//! - Lockfile exclusivity (`engine.lock`) & stale lock recovery (`DSK-27`)
//! - Host/Origin DNS-rebinding & CSRF rejection, desktop bearer auth, LAN-share auth (`B3`)
//! - Offline embedded Web UI, ETag/304, SPA fallback, basemap, glyphs PBF, sprites, schemas (`OFF`)
//! - `DropGuard` cancellation, graceful shutdown draining, secret log redaction, systemd/Windows scripts

use argon2::{Argon2, PasswordHash, PasswordVerifier};
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::routing::get;
use axum::{Extension, Router};
use clap::Parser;
use gs_crs::CrsRegistry;
use gs_kernel::{RequestContext, RuntimeMode, SecretString, ShutdownCoordinator};
use gs_migrator::MigrationOptions;
use gs_server::{
    bootstrap_data_dir, build_app_router, execute_cli, expand_env_placeholders_with,
    export_config_snapshot, generate_systemd_unit, generate_windows_service_script,
    import_config_snapshot, inspect_active_lock, inspect_legacy_data_dir, parse_session_token_line,
    read_session_token_from_reader, redact_secrets, redact_uri, validate_admin_origin_header,
    validate_host_header, AppState, CacheCommand, ChildReadyHandshake, Cli, Commands,
    ConfigCommand, CrsCommand, DbCommand, EmbeddedCrsIndex, EngineLockFile, EngineLockGuard,
    ExtensionHooks, ImportConflictPolicy, ServerConfig, ServiceCommand, ServiceInstallSpec,
    SnapshotFormat, UserCommand, CHILD_PROTOCOL_VERSION,
};
use sqlx::Row;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Cursor, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use tempfile::tempdir;
use tower::ServiceExt;

/* -------------------------------------------------------------------------- */
/* 1. CLI Parsing Tests (`SRV-01`, `SRV-16`)                                  */
/* -------------------------------------------------------------------------- */

#[test]
fn cli_parses_all_required_subcommands_and_flags() {
    // serve with full flags
    let cli = Cli::try_parse_from([
        "geoserver-rs",
        "serve",
        "--config",
        "custom.toml",
        "--data-dir",
        "/var/gs",
        "--bind",
        "0.0.0.0:9090",
        "--port",
        "9443",
        "--child",
        "--detached",
        "--safe-mode",
        "--tls-cert",
        "cert.pem",
        "--tls-key",
        "key.pem",
        "--lan-share",
        "--log-level",
        "debug",
        "--log-format",
        "json",
    ])
    .expect("serve CLI should parse");
    assert_eq!(cli.config, Some(PathBuf::from("custom.toml")));
    match cli.command {
        Commands::Serve(args) => {
            assert_eq!(args.data_dir, Some(PathBuf::from("/var/gs")));
            assert_eq!(args.bind.as_deref(), Some("0.0.0.0:9090"));
            assert_eq!(args.port, Some(9443));
            assert!(args.child);
            assert!(args.detached);
            assert!(args.safe_mode);
            assert_eq!(args.tls_cert, Some(PathBuf::from("cert.pem")));
            assert_eq!(args.tls_key, Some(PathBuf::from("key.pem")));
            assert!(args.lan_share);
            assert_eq!(args.log_level.as_deref(), Some("debug"));
        }
        other => panic!("expected Serve, got {other:?}"),
    }

    // service {install, start, stop, uninstall, status}
    for sub in ["install", "start", "stop", "uninstall", "status"] {
        let parsed = Cli::try_parse_from(["geoserver-rs", "service", sub, "--name", "gs-prod"])
            .unwrap_or_else(|e| panic!("service {sub} should parse: {e}"));
        assert!(matches!(parsed.command, Commands::Service { .. }));
    }
    let svc_install = Cli::try_parse_from([
        "geoserver-rs",
        "service",
        "install",
        "--name",
        "geoserver-rs",
        "--dry-run",
    ])
    .unwrap();
    assert!(matches!(
        svc_install.command,
        Commands::Service {
            action: ServiceCommand::Install { dry_run: true, .. }
        }
    ));

    // config {validate, export, import}
    assert!(matches!(
        Cli::try_parse_from(["geoserver-rs", "config", "validate", "--strict"])
            .unwrap()
            .command,
        Commands::Config {
            action: ConfigCommand::Validate { strict: true, .. }
        }
    ));
    assert!(matches!(
        Cli::try_parse_from([
            "geoserver-rs",
            "config",
            "export",
            "--format",
            "yaml",
            "--output",
            "snap.yaml"
        ])
        .unwrap()
        .command,
        Commands::Config {
            action: ConfigCommand::Export {
                format: SnapshotFormat::Yaml,
                ..
            }
        }
    ));
    assert!(matches!(
        Cli::try_parse_from([
            "geoserver-rs",
            "config",
            "import",
            "--input",
            "snap.yaml",
            "--dry-run",
            "--conflict",
            "overwrite"
        ])
        .unwrap()
        .command,
        Commands::Config {
            action: ConfigCommand::Import {
                dry_run: true,
                conflict: ImportConflictPolicy::Overwrite,
                ..
            }
        }
    ));

    // migrate-geoserver
    let mig = Cli::try_parse_from([
        "geoserver-rs",
        "migrate-geoserver",
        "--from",
        "/legacy/data_dir",
        "--dry-run",
        "--remap-path",
        "/old/gis=/new/gis",
        "--remap-path",
        "C:\\data=/data",
    ])
    .unwrap();
    match mig.command {
        Commands::MigrateGeoserver(args) => {
            assert_eq!(args.from, PathBuf::from("/legacy/data_dir"));
            assert!(args.dry_run);
            assert_eq!(args.remap_path.len(), 2);
        }
        other => panic!("expected MigrateGeoserver, got {other:?}"),
    }

    // db {migrate, check, backup, migrate-to-postgres}
    assert!(matches!(
        Cli::try_parse_from(["geoserver-rs", "db", "migrate"])
            .unwrap()
            .command,
        Commands::Db {
            action: DbCommand::Migrate { .. }
        }
    ));
    assert!(matches!(
        Cli::try_parse_from(["geoserver-rs", "db", "check"])
            .unwrap()
            .command,
        Commands::Db {
            action: DbCommand::Check { .. }
        }
    ));
    assert!(matches!(
        Cli::try_parse_from(["geoserver-rs", "db", "backup", "--output", "bak.db"])
            .unwrap()
            .command,
        Commands::Db {
            action: DbCommand::Backup { .. }
        }
    ));
    assert!(matches!(
        Cli::try_parse_from([
            "geoserver-rs",
            "db",
            "migrate-to-postgres",
            "--target-url",
            "postgres://u:p@localhost/gs",
            "--dry-run"
        ])
        .unwrap()
        .command,
        Commands::Db {
            action: DbCommand::MigrateToPostgres { dry_run: true, .. }
        }
    ));

    // user reset-admin
    assert!(matches!(
        Cli::try_parse_from(["geoserver-rs", "user", "reset-admin", "--username", "admin"])
            .unwrap()
            .command,
        Commands::User {
            action: UserCommand::ResetAdmin { .. }
        }
    ));

    // cache {seed, truncate}
    assert!(matches!(
        Cli::try_parse_from([
            "geoserver-rs",
            "cache",
            "seed",
            "--layer",
            "demo:cities",
            "--min-zoom",
            "0",
            "--max-zoom",
            "5"
        ])
        .unwrap()
        .command,
        Commands::Cache {
            action: CacheCommand::Seed { .. }
        }
    ));
    assert!(matches!(
        Cli::try_parse_from([
            "geoserver-rs",
            "cache",
            "truncate",
            "--layer",
            "demo:cities"
        ])
        .unwrap()
        .command,
        Commands::Cache {
            action: CacheCommand::Truncate { .. }
        }
    ));

    // crs lookup
    assert!(matches!(
        Cli::try_parse_from([
            "geoserver-rs",
            "crs",
            "lookup",
            "CGCS2000",
            "--format",
            "json"
        ])
        .unwrap()
        .command,
        Commands::Crs {
            action: CrsCommand::Lookup { .. }
        }
    ));

    // version
    assert!(matches!(
        Cli::try_parse_from(["geoserver-rs", "version", "--json"])
            .unwrap()
            .command,
        Commands::Version(v) if v.json
    ));
}

/* -------------------------------------------------------------------------- */
/* 2. Config `${VAR:-default}`, Priority & Validation Tests (`CFG-01`..`16`)  */
/* -------------------------------------------------------------------------- */

#[test]
fn env_placeholder_expansion_handles_defaults_nested_escaping_and_errors() {
    let mut vars = HashMap::new();
    vars.insert("GS_HOST".to_owned(), "127.0.0.1".to_owned());
    vars.insert("EMPTY_VAR".to_owned(), String::new());
    vars.insert("FALLBACK_PORT".to_owned(), "18080".to_owned());

    let lookup = |k: &str| vars.get(k).cloned();

    // Standard var + default fallback + empty default + nested default + $$ escape
    let input = r#"
bind_addr = "${GS_HOST}:${GS_PORT:-${FALLBACK_PORT:-8080}}"
data_dir = "${EMPTY_VAR:-/var/lib/geoserver}"
keep_empty = "${EMPTY_VAR-fallback}"
literal_dollar = "$$100"
"#;
    let expanded = expand_env_placeholders_with(input, lookup).unwrap();
    assert!(expanded.contains(r#"bind_addr = "127.0.0.1:18080""#));
    assert!(expanded.contains(r#"data_dir = "/var/lib/geoserver""#));
    assert!(expanded.contains(r#"keep_empty = """#));
    assert!(expanded.contains(r#"literal_dollar = "$100""#));

    // Unset required variable fails clearly
    let err = expand_env_placeholders_with("database_url = \"${MISSING_REQUIRED_DSN}\"", lookup)
        .unwrap_err();
    assert!(err.to_string().contains("MISSING_REQUIRED_DSN"));

    // Unclosed placeholder fails clearly
    assert!(expand_env_placeholders_with("a = \"${UNCLOSED\"", lookup).is_err());
}

#[test]
fn config_priority_cli_gt_env_gt_file_gt_defaults_and_r10_network_guard() {
    let tmp = tempdir().unwrap();
    let cfg_path = tmp.path().join("geoserver.toml");
    fs::write(
        &cfg_path,
        r#"
mode = "server_headless"
bind_addr = "${CFG_HOST:-127.0.0.1}:8181"
data_dir = "./from_file"
max_memory_mb = 512
proxy_base_url = "https://maps.example.org/geoserver"
trusted_proxies = ["127.0.0.1/32", "10.0.0.0/8"]
"#,
    )
    .unwrap();

    // File + ENV override
    let mut env_map = HashMap::new();
    env_map.insert("GEOSERVER_RS_PORT".to_owned(), "8282".to_owned());
    env_map.insert("GEOSERVER_RS_MAX_MEMORY_MB".to_owned(), "768".to_owned());

    let parsed = Cli::try_parse_from([
        "geoserver-rs",
        "serve",
        "--port",
        "8383",
        "--data-dir",
        tmp.path().to_str().unwrap(),
    ])
    .unwrap();
    let Commands::Serve(serve_args) = parsed.command else {
        unreachable!()
    };

    let cfg = ServerConfig::load_with_env(Some(&cfg_path), Some(&serve_args), |k| {
        env_map.get(k).cloned()
    })
    .unwrap();

    // CLI port (8383) wins over ENV port (8282) which wins over file port (8181)
    assert_eq!(cfg.bind_addr, "127.0.0.1:8383");
    assert_eq!(cfg.data_dir, tmp.path());
    // ENV max_memory_mb (768) wins over file (512)
    assert_eq!(cfg.max_memory_mb, 768);
    assert_eq!(
        cfg.proxy_base_url.as_deref(),
        Some("https://maps.example.org/geoserver")
    );
    assert!(cfg.validate(false).is_ok());

    // R10 check: UNC network share for SQLite data_dir MUST be rejected!
    let unc_cfg = ServerConfig {
        data_dir: PathBuf::from(r"\\fileserver\gis_share\data_dir"),
        ..ServerConfig::default()
    };
    let err = unc_cfg.validate(false).unwrap_err();
    assert!(
        err.to_string().contains("network filesystem"),
        "expected R10 network filesystem rejection, got: {err}"
    );

    // B3 / DSK-11 invariant: DesktopLocal bound to 0.0.0.0 with anonymous OGC read MUST fail
    let mut unsafe_desktop = ServerConfig::default_for_mode(RuntimeMode::DesktopLocal);
    unsafe_desktop.bind_addr = "0.0.0.0:8080".to_owned();
    unsafe_desktop.security.allow_anonymous_ogc_read = true;
    assert!(unsafe_desktop.validate(false).is_err());
}

/* -------------------------------------------------------------------------- */
/* 3. First-Boot Init, Snapshot Export/Import & DB Backup/Check               */
/* -------------------------------------------------------------------------- */

#[tokio::test]
async fn first_boot_initializes_layout_random_argon2_admin_and_snapshots() {
    let tmp = tempdir().unwrap();
    let mut cfg = ServerConfig::default_for_mode(RuntimeMode::ServerHeadless);
    cfg.data_dir = tmp.path().to_path_buf();

    // First boot creates all 8 dirs, demo workspace, and random admin password
    let boot1 = bootstrap_data_dir(&cfg).await.unwrap();
    let pw = boot1
        .generated_admin_password
        .expect("first boot in ServerHeadless mode must generate random admin password");
    assert!(pw.expose_secret().len() >= 20);
    assert_ne!(pw.expose_secret(), "geoserver");
    assert!(boot1.sample_workspace_created);

    let layout = cfg.layout();
    for dir in [
        &layout.db,
        &layout.resources,
        &layout.cache,
        &layout.logs,
        &layout.tmp,
        &layout.fonts,
        &layout.user_projections,
        &layout.staging,
    ] {
        assert!(dir.is_dir(), "missing layout dir {}", dir.display());
    }

    // Verify stored hash in SQLite is a valid Argon2id hash matching the generated password
    let pool = boot1.sqlite_pool.unwrap();
    let hash_str: String =
        sqlx::query("SELECT password_hash FROM security_users WHERE username = 'admin'")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get("password_hash");
    assert!(hash_str.starts_with("$argon2id$"));
    let parsed_hash = PasswordHash::new(&hash_str).unwrap();
    assert!(Argon2::default()
        .verify_password(pw.expose_secret().as_bytes(), &parsed_hash)
        .is_ok());

    // Second boot does NOT regenerate admin password or duplicate demo workspace
    let boot2 = bootstrap_data_dir(&cfg).await.unwrap();
    assert!(boot2.generated_admin_password.is_none());
    assert!(!boot2.sample_workspace_created);

    // Export YAML snapshot with redacted secret placeholder & re-import into fresh dir
    let mut export_cfg = cfg.clone();
    export_cfg.database_url = Some("postgres://admin:super_secret@pg.internal/gis".to_owned());
    let yaml_redacted = export_config_snapshot(&export_cfg, None, SnapshotFormat::Yaml, true)
        .await
        .unwrap();
    assert!(yaml_redacted.contains("${GEOSERVER_RS_DATABASE_URL}"));
    assert!(!yaml_redacted.contains("super_secret"));

    let snap_yaml = export_config_snapshot(&cfg, None, SnapshotFormat::Yaml, true)
        .await
        .unwrap();
    assert!(snap_yaml.contains("demo"));
    let snap_file = tmp.path().join("snapshot.yaml");
    fs::write(&snap_file, &snap_yaml).unwrap();

    let target_tmp = tempdir().unwrap();
    let mut target_cfg = ServerConfig::default_for_mode(RuntimeMode::ServerHeadless);
    target_cfg.data_dir = target_tmp.path().to_path_buf();
    let import_summary =
        import_config_snapshot(&target_cfg, &snap_file, false, ImportConflictPolicy::Skip)
            .await
            .unwrap();
    assert_eq!(import_summary["inserted"], 1);

    // DB check and online backup via execute_cli
    let backup_file = tmp.path().join("backup.sqlite");
    execute_cli(
        Cli::try_parse_from([
            "geoserver-rs",
            "db",
            "check",
            "--data-dir",
            tmp.path().to_str().unwrap(),
        ])
        .unwrap(),
    )
    .await
    .unwrap();
    execute_cli(
        Cli::try_parse_from([
            "geoserver-rs",
            "db",
            "backup",
            "--data-dir",
            tmp.path().to_str().unwrap(),
            "--output",
            backup_file.to_str().unwrap(),
        ])
        .unwrap(),
    )
    .await
    .unwrap();
    assert!(backup_file.is_file());
    assert!(fs::metadata(&backup_file).unwrap().len() > 0);
}

/* -------------------------------------------------------------------------- */
/* 4. Lockfile Exclusivity & Stale Lock Recovery (`DSK-27`, `SRV-05`)         */
/* -------------------------------------------------------------------------- */

#[test]
fn lockfile_enforces_exclusivity_and_recovers_stale_lock() {
    let tmp = tempdir().unwrap();
    let mut guard = EngineLockGuard::acquire(tmp.path(), 0, "127.0.0.1:0", false, false).unwrap();
    guard
        .update_bound_addr("127.0.0.1:41234".parse().unwrap())
        .unwrap();

    // Inspect active lock reports live PID & updated port
    let active = inspect_active_lock(tmp.path()).expect("active lock should be readable");
    assert_eq!(active.pid, std::process::id());
    assert_eq!(active.port, 41234);
    assert_eq!(active.protocol, CHILD_PROTOCOL_VERSION);

    // Second acquire on same data_dir MUST fail with Conflict
    let conflict = EngineLockGuard::acquire(tmp.path(), 0, "127.0.0.1:0", false, false)
        .expect_err("second lock acquire on active data_dir must fail");
    assert!(conflict.to_string().contains("already locked"));

    // Drop releases lockfile
    drop(guard);
    assert!(!tmp.path().join("engine.lock").exists());

    // Write a stale lockfile with dead PID (u32::MAX - 1) and closed port
    let stale = EngineLockFile {
        pid: 4_000_000_000,
        port: 0,
        bind_addr: "127.0.0.1".to_owned(),
        version: "0.0.1".to_owned(),
        protocol: 1,
        started_at: chrono::Utc::now(),
        detached: false,
        safe_mode: false,
        token_fingerprint: None,
    };
    fs::write(
        tmp.path().join("engine.lock"),
        serde_json::to_string(&stale).unwrap(),
    )
    .unwrap();

    // Stale lock is automatically recovered
    let recovered = EngineLockGuard::acquire(tmp.path(), 5050, "127.0.0.1:5050", false, true)
        .expect("stale lockfile should be recovered");
    assert_eq!(recovered.metadata().pid, std::process::id());
    assert!(recovered.metadata().safe_mode);
}

#[test]
fn stdin_token_parser_supports_plain_and_json_and_rejects_weak_tokens() {
    let plain =
        read_session_token_from_reader(Cursor::new("0123456789abcdef0123456789abcdef\n")).unwrap();
    assert_eq!(plain.expose_secret(), "0123456789abcdef0123456789abcdef");

    let json_tok =
        parse_session_token_line(r#"{"token":"fedcba9876543210fedcba9876543210"}"#).unwrap();
    assert_eq!(json_tok.expose_secret(), "fedcba9876543210fedcba9876543210");

    assert!(parse_session_token_line("").is_err());
    assert!(parse_session_token_line("short").is_err());
    assert!(read_session_token_from_reader(Cursor::new("")).is_err());
}

/* -------------------------------------------------------------------------- */
/* 5. Real Child-Process `serve --child` Handshake, Security & EOF Shutdown   */
/* -------------------------------------------------------------------------- */

#[tokio::test]
async fn child_mode_stdin_token_stdout_handshake_security_and_parent_eof_shutdown() {
    let tmp = tempdir().unwrap();
    let bin = env!("CARGO_BIN_EXE_gs-server");
    let token = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

    let mut child = Command::new(bin)
        .args([
            "serve",
            "--child",
            "--data-dir",
            tmp.path().to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed spawning gs-server serve --child");

    let mut child_stdin = child.stdin.take().expect("child stdin piped");
    writeln!(child_stdin, "{token}").expect("write session token to stdin");
    child_stdin.flush().expect("flush stdin");

    // Read single-line ready JSON handshake from child stdout
    let child_stdout = child.stdout.take().expect("child stdout piped");
    let mut reader = BufReader::new(child_stdout);
    let mut ready_line = String::new();
    let n = reader
        .read_line(&mut ready_line)
        .expect("read ready JSON line from stdout");
    assert!(n > 0, "expected non-empty ready JSON line on stdout");

    let handshake: ChildReadyHandshake = serde_json::from_str(ready_line.trim())
        .unwrap_or_else(|e| panic!("invalid ready JSON '{ready_line}': {e}"));
    assert!(handshake.port > 0);
    assert_eq!(handshake.pid, child.id());
    assert_eq!(handshake.protocol, CHILD_PROTOCOL_VERSION);
    assert_eq!(handshake.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(handshake.bind_addr, "127.0.0.1");

    // Verify engine.lock exists and records the live port, host IP, pid, and token fingerprint
    let lock = EngineLockFile::read_from(&tmp.path().join("engine.lock"))
        .expect("engine.lock should exist while child is running");
    assert_eq!(lock.pid, handshake.pid);
    assert_eq!(lock.port, handshake.port);
    assert_eq!(lock.bind_addr, "127.0.0.1");
    assert!(lock.token_fingerprint.is_some());

    // Verify lockfile exclusivity: a second child targeting the same data_dir MUST exit non-zero
    let mut rival = Command::new(bin)
        .args([
            "serve",
            "--child",
            "--data-dir",
            tmp.path().to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn rival child");
    {
        let mut r_in = rival.stdin.take().unwrap();
        let _ = writeln!(r_in, "{token}");
        let _ = r_in.flush();
    }
    let rival_out = rival.wait_with_output().expect("wait rival");
    assert!(
        !rival_out.status.success(),
        "rival engine on same data_dir must fail due to engine.lock exclusivity"
    );

    let base = format!("http://127.0.0.1:{}", handshake.port);
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();

    // 1. Health & readiness probes
    let health = client.get(format!("{base}/healthz")).send().await.unwrap();
    assert_eq!(health.status(), StatusCode::OK);
    assert!(health.headers().contains_key("x-request-id"));
    assert_eq!(
        health.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );

    let ready = client.get(format!("{base}/readyz")).send().await.unwrap();
    assert_eq!(ready.status(), StatusCode::OK);

    // 2. Management API MUST reject missing token, URL query token, and hostile Origin (`B3`)
    let no_auth = client
        .get(format!("{base}/api/v1/system/status"))
        .send()
        .await
        .unwrap();
    assert_eq!(no_auth.status(), StatusCode::UNAUTHORIZED);

    let query_tok = client
        .get(format!("{base}/api/v1/system/status?token={token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(query_tok.status(), StatusCode::UNAUTHORIZED);

    let bad_origin = client
        .get(format!("{base}/api/v1/system/status"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::ORIGIN, "https://evil-csrf.example")
        .send()
        .await
        .unwrap();
    assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);

    // 3. Management API accepts valid Bearer token + Tauri origin (`B3`)
    let ok_admin = client
        .get(format!("{base}/api/v1/system/status"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::ORIGIN, "https://tauri.localhost")
        .send()
        .await
        .unwrap();
    assert_eq!(ok_admin.status(), StatusCode::OK);
    let status_json: serde_json::Value = ok_admin.json().await.unwrap();
    assert_eq!(status_json["mode"], "desktop_local");
    assert_eq!(status_json["principal"], "desktop-local");

    // 4. OGC read-only endpoint works on loopback without token, but rejects rebinding Host (`B3`)
    let wms_ok = client
        .get(format!(
            "{base}/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(wms_ok.status(), StatusCode::OK);
    let wms_xml = wms_ok.text().await.unwrap();
    assert!(
        wms_xml.contains("<WMS_Capabilities") || wms_xml.contains("<Capabilities"),
        "expected WMS Capabilities XML, got: {wms_xml}"
    );

    let rebind = client
        .get(format!(
            "{base}/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities"
        ))
        .header(header::HOST, "attacker.rebind.example:8080")
        .send()
        .await
        .unwrap();
    assert_eq!(rebind.status(), StatusCode::FORBIDDEN);

    // 5. Embedded offline assets & ETag / 304 validation (`OFF-01`..`OFF-08`)
    let basemap = client
        .get(format!("{base}/assets/basemap/basemap_style.json"))
        .send()
        .await
        .unwrap();
    assert_eq!(basemap.status(), StatusCode::OK);
    let etag = basemap
        .headers()
        .get(header::ETAG)
        .expect("basemap must include ETag")
        .to_str()
        .unwrap()
        .to_owned();
    let basemap_304 = client
        .get(format!("{base}/assets/basemap/basemap_style.json"))
        .header(header::IF_NONE_MATCH, &etag)
        .send()
        .await
        .unwrap();
    assert_eq!(basemap_304.status(), StatusCode::NOT_MODIFIED);

    let glyphs = client
        .get(format!("{base}/fonts/Noto%20Sans%20Regular/0-255.pbf"))
        .send()
        .await
        .unwrap();
    assert_eq!(glyphs.status(), StatusCode::OK);
    assert_eq!(
        glyphs.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/x-protobuf"
    );
    assert!(!glyphs.bytes().await.unwrap().is_empty());

    let sprite_json = client
        .get(format!("{base}/sprites/default.json"))
        .send()
        .await
        .unwrap();
    assert_eq!(sprite_json.status(), StatusCode::OK);

    let schema = client
        .get(format!("{base}/schemas/ows/2.0/owsExceptionReport.xsd"))
        .send()
        .await
        .unwrap();
    assert_eq!(schema.status(), StatusCode::OK);

    let ui_spa = client
        .get(format!("{base}/workspaces/demo"))
        .send()
        .await
        .unwrap();
    assert_eq!(ui_spa.status(), StatusCode::OK);
    assert!(ui_spa
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .contains("text/html"));

    // 6. Drop parent stdin -> child detects parent exit (EOF), shuts down gracefully, removes engine.lock!
    drop(child_stdin);
    let exit_status = tokio::task::spawn_blocking(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait().expect("try_wait child") {
                return status;
            }
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                panic!("child process did not shut down gracefully after stdin EOF");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    })
    .await
    .unwrap();

    assert!(
        exit_status.success(),
        "child should exit cleanly with code 0 on stdin EOF, got {exit_status}"
    );
    assert!(
        !tmp.path().join("engine.lock").exists(),
        "engine.lock must be cleaned up after graceful shutdown"
    );
}

/* -------------------------------------------------------------------------- */
/* 6. Host/Origin Guard, LAN Share Auth, DropGuard Cancellation & Shutdown    */
/* -------------------------------------------------------------------------- */

#[test]
fn host_and_origin_validators_enforce_b3_rules() {
    let desktop = ServerConfig::default_for_mode(RuntimeMode::DesktopLocal);

    // Host checks
    assert!(validate_host_header(Some("127.0.0.1:18080"), &desktop).is_ok());
    assert!(validate_host_header(Some("localhost:18080"), &desktop).is_ok());
    assert!(validate_host_header(Some("[::1]:18080"), &desktop).is_ok());
    assert!(validate_host_header(Some("evil.rebind.test:18080"), &desktop).is_err());
    assert!(validate_host_header(None, &desktop).is_err());

    // Origin checks on management API
    assert!(validate_admin_origin_header(None, Some("127.0.0.1:8080"), &desktop).is_ok());
    assert!(validate_admin_origin_header(
        Some("http://127.0.0.1:8080"),
        Some("127.0.0.1:8080"),
        &desktop
    )
    .is_ok());
    assert!(validate_admin_origin_header(
        Some("tauri://localhost"),
        Some("127.0.0.1:8080"),
        &desktop
    )
    .is_ok());
    assert!(validate_admin_origin_header(
        Some("https://tauri.localhost"),
        Some("127.0.0.1:8080"),
        &desktop
    )
    .is_ok());
    assert!(validate_admin_origin_header(
        Some("https://attacker.org"),
        Some("127.0.0.1:8080"),
        &desktop
    )
    .is_err());
    assert!(validate_admin_origin_header(Some("null"), Some("127.0.0.1:8080"), &desktop).is_err());
}

#[tokio::test]
async fn router_enforces_cors_split_lan_share_auth_dropguard_and_graceful_shutdown() {
    let tmp = tempdir().unwrap();
    let mut cfg = ServerConfig::default_for_mode(RuntimeMode::DesktopLocal);
    cfg.data_dir = tmp.path().to_path_buf();
    cfg.lan_share = true;
    cfg.bind_addr = "0.0.0.0:8080".to_owned();
    cfg.security.allow_anonymous_ogc_read = false;

    let token = SecretString::from("9f8e7d6c5b4a32109f8e7d6c5b4a3210");
    let cancel_probe = Arc::new(tokio::sync::Notify::new());
    let cancel_observed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let probe_clone = Arc::clone(&cancel_probe);
    let observed_clone = Arc::clone(&cancel_observed);

    // Inject a slow test endpoint via ExtensionHooks to verify DropGuard cancels RequestContext!
    let custom_admin = Router::new().route(
        "/slow-cancel-test",
        get(move |Extension(ctx): Extension<Arc<RequestContext>>| {
            let probe = Arc::clone(&probe_clone);
            let observed = Arc::clone(&observed_clone);
            async move {
                let token = ctx.cancel_token.clone();
                tokio::spawn(async move {
                    token.cancelled().await;
                    observed.store(true, std::sync::atomic::Ordering::SeqCst);
                    probe.notify_waiters();
                });
                // Simulate long-running operation waiting to be cancelled by client disconnect
                tokio::time::sleep(Duration::from_secs(30)).await;
                StatusCode::OK
            }
        }),
    );

    let state = AppState::initialize(
        cfg,
        None,
        Some(token.clone()),
        None,
        false,
        ExtensionHooks {
            admin_router: Some(custom_admin),
            ..ExtensionHooks::default()
        },
    )
    .await
    .unwrap();
    let app = build_app_router(Arc::clone(&state));

    // 1. LAN share requires authentication on OGC endpoints too (`DSK-11`, `§8.1`)
    let ogc_unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities")
                .header(header::HOST, "192.168.1.20:8080")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ogc_unauth.status(), StatusCode::UNAUTHORIZED);

    let ogc_auth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/geoserver/wms?SERVICE=WMS&REQUEST=GetCapabilities")
                .header(header::HOST, "192.168.1.20:8080")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", token.expose_secret()),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ogc_auth.status(), StatusCode::OK);

    // 2. OPTIONS CORS preflight on `/api/v1/*` MUST be rejected (`SEC-03`)
    let preflight = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/api/v1/slow-cancel-test")
                .header(header::HOST, "192.168.1.20:8080")
                .header(header::ORIGIN, "http://192.168.1.20:8080")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(preflight.status(), StatusCode::FORBIDDEN);

    // 3. Dropping the request future cancels RequestContext.cancel_token via DropGuard (`B7`, `KRN-05`)
    let slow_req = Request::builder()
        .uri("/api/v1/slow-cancel-test")
        .header(header::HOST, "192.168.1.20:8080")
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", token.expose_secret()),
        )
        .body(Body::empty())
        .unwrap();
    let handle = tokio::spawn(app.clone().oneshot(slow_req));
    tokio::time::sleep(Duration::from_millis(40)).await;
    handle.abort(); // Simulate client disconnect dropping response future
    tokio::time::timeout(Duration::from_secs(2), cancel_probe.notified())
        .await
        .expect("DropGuard should cancel RequestContext token when response future is dropped");
    assert!(cancel_observed.load(std::sync::atomic::Ordering::SeqCst));

    // 4. Graceful shutdown rejects new requests with 503 and reports draining on /readyz (`SRV-04`)
    state.shutdown.trigger_shutdown();
    let draining_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/readyz")
                .header(header::HOST, "192.168.1.20:8080")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(draining_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(state.shutdown.wait_drained(Duration::from_secs(1)).await);
}

/* -------------------------------------------------------------------------- */
/* 7. Secret Redaction, Service Units, CRS Registry, Legacy Migration & User  */
/* -------------------------------------------------------------------------- */

#[test]
fn secret_redaction_masks_urls_headers_and_query_params() {
    let raw = "GET /geoserver/wms?authkey=topsecret123&layers=roads&api_key=ak_live_999 \
               Authorization: Bearer jwt.payload.sig X-API-Key: key_42 \
               postgres://geo_admin:myPass!23@db.internal:5432/gis";
    let clean = redact_secrets(raw);
    assert!(!clean.contains("topsecret123"));
    assert!(!clean.contains("ak_live_999"));
    assert!(!clean.contains("jwt.payload.sig"));
    assert!(!clean.contains("key_42"));
    assert!(!clean.contains("myPass!23"));
    assert!(clean.contains("layers=roads"));
    assert!(clean.contains("[REDACTED]"));

    let uri: http::Uri = "/geoserver/wms?SERVICE=WMS&authkey=leakme&token=abc"
        .parse()
        .unwrap();
    let redacted_uri = redact_uri(&uri);
    assert!(!redacted_uri.contains("leakme"));
    assert!(!redacted_uri.contains("abc"));
    assert!(redacted_uri.contains("SERVICE=WMS"));
}

#[test]
fn service_unit_generators_produce_hardened_systemd_and_windows_sc_scripts() {
    let spec = ServiceInstallSpec {
        name: "geoserver-rs".to_owned(),
        binary_path: PathBuf::from("/usr/local/bin/gs-server"),
        config_path: Some(PathBuf::from("/etc/geoserver-rs/geoserver.toml")),
        data_dir: PathBuf::from("/var/lib/geoserver-rs"),
        user: "geoserver".to_owned(),
        sandbox: true,
    };

    let systemd = generate_systemd_unit(&spec).unwrap();
    assert!(systemd.contains("[Unit]"));
    assert!(systemd.contains("NoNewPrivileges=true"));
    assert!(systemd.contains("ProtectSystem=strict"));
    assert!(systemd.contains("KillSignal=SIGTERM"));
    assert!(systemd.contains("ReadWritePaths=\"/var/lib/geoserver-rs\""));

    let win = generate_windows_service_script(&spec).unwrap();
    assert!(win.contains("sc.exe create \"geoserver-rs\""));
    assert!(win.contains("sc.exe failure \"geoserver-rs\""));

    // Reject shell-injection service names
    let bad = ServiceInstallSpec {
        name: "gs; rm -rf /".to_owned(),
        ..spec
    };
    assert!(generate_systemd_unit(&bad).is_err());
}

#[test]
fn embedded_crs_registry_and_legacy_data_dir_inspection_work() {
    let tmp = tempdir().unwrap();
    let user_proj_dir = tmp.path().join("user_projections");
    fs::create_dir_all(&user_proj_dir).unwrap();
    fs::write(
        user_proj_dir.join("epsg.wkt"),
        "990001=+proj=tmerc +lat_0=0 +lon_0=114 +k=1 +x_0=500000 +y_0=0 +ellps=GRS80 +units=m +no_defs\n",
    )
    .unwrap();

    let crs_idx = EmbeddedCrsIndex::load(Some(tmp.path()));
    assert!(crs_idx.len() >= 4);
    let cgcs = crs_idx.search("4490", 5);
    assert!(cgcs.iter().any(|c| c.crs.as_auth_code() == "EPSG:4490"));
    let custom = crs_idx.search("990001", 5);
    assert_eq!(custom.len(), 1);

    // Legacy data_dir structural inspection
    let legacy = tempdir().unwrap();
    fs::create_dir_all(legacy.path().join("workspaces").join("topp")).unwrap();
    fs::create_dir_all(legacy.path().join("styles")).unwrap();
    fs::write(
        legacy.path().join("styles").join("roads.sld"),
        "<StyledLayerDescriptor/>",
    )
    .unwrap();
    fs::create_dir_all(legacy.path().join("security")).unwrap();
    fs::write(
        legacy.path().join("security").join("layers.properties"),
        "*.*.r=*\ntopp.*.w=ROLE_EDITOR\nmode=HIDE\n",
    )
    .unwrap();

    let report = inspect_legacy_data_dir(&MigrationOptions {
        source_data_dir: legacy.path().to_path_buf(),
        dry_run: true,
        legacy_master_password: None,
        path_remappings: BTreeMap::from([("/old".to_owned(), "/new".to_owned())]),
        include_security: true,
        include_gwc: true,
    })
    .unwrap();
    assert!(report.dry_run);
    assert_eq!(report.workspaces_imported, 1);
    assert_eq!(report.styles_imported, 1);
    assert_eq!(report.acl_rules_imported, 2);
}

#[tokio::test]
async fn shutdown_coordinator_drains_inflight_and_cli_user_reset_admin_works() {
    let coord = ShutdownCoordinator::new();
    let guard = coord.track_request().unwrap();
    coord.trigger_shutdown();
    assert!(coord.track_request().is_none());
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        drop(guard);
    });
    assert!(coord.wait_drained(Duration::from_secs(1)).await);

    let tmp = tempdir().unwrap();
    execute_cli(
        Cli::try_parse_from([
            "geoserver-rs",
            "user",
            "reset-admin",
            "--data-dir",
            tmp.path().to_str().unwrap(),
            "--username",
            "admin",
        ])
        .unwrap(),
    )
    .await
    .unwrap();
    assert!(tmp.path().join("db").join("geoserver.db").is_file());
}
