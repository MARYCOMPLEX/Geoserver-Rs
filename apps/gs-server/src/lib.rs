//! GeoServer-RS Headless Server, CLI & Desktop Sidecar Engine Library (`gs-server`).
//!
//! Shared by both standalone headless server deployments and the Tauri v2 desktop shell
//! (`D-01`, `D-13`, `§2.2`, `§2.3`, `§4`, `§8`).
//!
//! Clean-room implementation licensed under `Apache-2.0 OR MIT` (`D-11`).

pub mod assets;
pub mod child;
pub mod cli;
pub mod commands;
pub mod config;
pub mod logging;
pub mod router;
pub mod security;
pub mod service_mgr;
pub mod tls;
pub mod wiring;

pub use assets::{
    compute_etag, fallback_ui_html, has_embedded_assets, has_embedded_ui, EmbeddedCrsIndex,
    OfflineAssetStore,
};
pub use child::{
    compute_token_fingerprint, inspect_active_lock, is_lock_owner_alive, parse_session_token_line,
    read_session_token_async, read_session_token_from_reader, spawn_parent_death_watcher,
    ChildReadyHandshake, EngineLockFile, EngineLockGuard, LockConflict, CHILD_PROTOCOL_VERSION,
};
pub use cli::{
    CacheCommand, Cli, CliLogFormat, Commands, ConfigCommand, CrsCommand, CrsOutputFormat,
    DbCommand, ImportConflictPolicy, MigrateGeoserverArgs, ServeArgs, ServiceCommand,
    SnapshotFormat, UserCommand, VersionArgs,
};
pub use commands::{
    execute_cli, export_config_snapshot, import_config_snapshot, inspect_legacy_data_dir,
    run_serve, spawn_shutdown_signal_listener, ConfigSnapshotBundle, SnapshotWorkspace,
};
pub use config::{
    apply_sqlite_schema, bootstrap_data_dir, detect_network_filesystem, expand_env_placeholders,
    expand_env_placeholders_with, generate_random_password, hash_password_argon2id,
    open_sqlite_pool, parse_path_remappings, replace_bind_port, upsert_admin_user, DataDirLayout,
    FirstBootResult, GlobalSettings, HttpConfig, LogFormat, LoggingConfig, QosConfig,
    SecurityConfig, ServerConfig, TlsConfig, ValidationReport,
};
pub use logging::{init_tracing, redact_secrets, redact_uri, LogReloadHandle};
pub use router::{
    build_app_router, register_workspace_modules, AppState, BuildInfo, ExtensionHooks, QosLimiters,
};
pub use security::{
    extract_forwarded_client_ip, extract_hostname, is_loopback_hostname, is_tauri_origin,
    problem_json_response, resolve_base_url, validate_admin_origin_header, validate_host_header,
    verify_bearer_token, SecurityMiddlewareState,
};
pub use service_mgr::{
    execute_service_command, generate_systemd_unit, generate_windows_service_script,
    validate_service_name, ServiceInstallSpec, ServicePlatform,
};
pub use tls::{load_tls_server_config, ReloadableTlsAcceptor, TlsTcpListener};
