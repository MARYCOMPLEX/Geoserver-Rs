//! Comprehensive unit & contract tests for `gs-desktop` modules:
//! protocol DTOs, Tauri v2 offline/capability config validation, rolling logs,
//! lockfiles & single-instance lock, profiles/window state/QGIS export,
//! remote credential vault & failover, and Ed25519 offline signed update verification.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::Utc;
use gs_desktop::{
    check_engine_compatibility, engine_lock_path, format_windows_dialog_filter,
    generate_session_token, inspect_running_engine, parse_semver_triplet, read_engine_lock,
    remove_engine_lock, save_bytes_atomically, sha256_hex, sign_manifest_bytes, token_fingerprint,
    verify_offline_update_bundle, write_engine_lock_atomic, ChainedCredentialStore,
    CredentialBackend, DataDirProfile, DataDirProfileManager, DesktopSettings,
    EncryptedFileCredentialStore, EngineEventKind, EngineHandshake, EngineLifecycleEvent,
    EngineLifecycleState, EngineLockFile, EngineLockProbe, EngineState, ExternalGisEndpoints,
    FileDialogFilter, LanSharingConfig, LocalEngineSession, LogStream, ProtocolCompatibility,
    RemoteAuthKind, RemoteEnvironment, RemoteInstanceProfile, RemoteProfileStore, RollingLogStore,
    SingleInstanceGuard, TrustedSigningKey, UpdateArtifactEntry, UpdateBundleManifest,
    UpdateSignatureAlgorithm, UpdateVerificationPolicy, WindowState, ENGINE_PROTOCOL_VERSION,
    UPDATE_MANIFEST_SCHEMA_VERSION,
};
use gs_kernel::{GsError, GsResult, SecretString};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

/// Build standard RFC 8032 Test Vector #1 Ed25519 PKCS#8 private PEM and SPKI public PEM.
/// (Public standardized test vector from RFC 8032 §7.1 — zero secrets.)
fn rfc8032_ed25519_test_keypair_pem() -> (String, String) {
    // RFC 8032 §7.1 TEST 1 secret seed (32 bytes) & corresponding public key (32 bytes).
    let seed = hex::decode("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")
        .expect("valid hex seed");
    let pubkey = hex::decode("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")
        .expect("valid hex pubkey");

    // PKCS#8 v1 PrivateKeyInfo DER for Ed25519:
    // 30 2e 02 01 00 30 05 06 03 2b 65 70 04 22 04 20 || <32-byte seed>
    let mut pkcs8_der =
        hex::decode("302e020100300506032b657004220420").expect("valid pkcs8 header");
    pkcs8_der.extend_from_slice(&seed);
    let priv_pem = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        BASE64.encode(&pkcs8_der)
    );

    // SubjectPublicKeyInfo DER for Ed25519:
    // 30 2a 30 05 06 03 2b 65 70 03 21 00 || <32-byte pubkey>
    let mut spki_der = hex::decode("302a300506032b6570032100").expect("valid spki header");
    spki_der.extend_from_slice(&pubkey);
    let pub_pem = format!(
        "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n",
        BASE64.encode(&spki_der)
    );

    (priv_pem, pub_pem)
}

/// Alternate RFC 8032 Test Vector #2 Ed25519 SPKI public PEM (untrusted key for negative tests).
fn rfc8032_ed25519_other_pubkey_pem() -> String {
    let pubkey = hex::decode("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c")
        .expect("valid hex pubkey");
    let mut spki_der = hex::decode("302a300506032b6570032100").expect("valid spki header");
    spki_der.extend_from_slice(&pubkey);
    format!(
        "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n",
        BASE64.encode(&spki_der)
    )
}

#[test]
fn handshake_parsing_and_protocol_compatibility() {
    assert_eq!(
        EngineHandshake::try_parse_stdout_line("INFO starting gs-server...").unwrap(),
        None
    );
    assert_eq!(
        EngineHandshake::try_parse_stdout_line(r#"{"level":"INFO","message":"booting"}"#).unwrap(),
        None
    );

    let minimal = r#"{"port":18422,"version":"0.1.0","pid":4242,"protocol":1}"#;
    let parsed = EngineHandshake::try_parse_stdout_line(minimal)
        .unwrap()
        .expect("handshake parsed");
    assert_eq!(parsed.port, 18422);
    assert_eq!(parsed.bind_addr, "127.0.0.1");
    assert_eq!(parsed.version, "0.1.0");
    assert_eq!(parsed.pid, 4242);
    assert_eq!(parsed.protocol, ENGINE_PROTOCOL_VERSION);
    assert_eq!(parsed.local_base_url(false), "http://127.0.0.1:18422");
    assert_eq!(parsed.local_base_url(true), "https://127.0.0.1:18422");

    // Port 0 and empty version must be rejected.
    assert!(
        EngineHandshake::try_parse_stdout_line(r#"{"port":0,"version":"0.1.0","pid":1}"#).is_err()
    );
    assert!(
        EngineHandshake::try_parse_stdout_line(r#"{"port":8080,"version":"","pid":1}"#).is_err()
    );

    // Compatibility rules (`DSK-28`).
    assert_eq!(parse_semver_triplet("0.1.3-rc1+build"), Some((0, 1, 3)));
    assert_eq!(
        check_engine_compatibility("0.1.0", "0.1.5", 1, 1),
        ProtocolCompatibility::Compatible
    );
    assert_eq!(
        check_engine_compatibility("1.2.0", "1.4.1", 1, 1),
        ProtocolCompatibility::Compatible
    );
    assert!(matches!(
        check_engine_compatibility("0.1.0", "0.1.0", 1, 2),
        ProtocolCompatibility::ProtocolMismatch {
            expected: 1,
            actual: 2
        }
    ));
    assert!(matches!(
        check_engine_compatibility("0.1.0", "0.2.0", 1, 1),
        ProtocolCompatibility::VersionMismatch { .. }
    ));
    assert!(matches!(
        check_engine_compatibility("1.0.0", "2.0.0", 1, 1),
        ProtocolCompatibility::VersionMismatch { .. }
    ));
}

#[test]
fn session_token_entropy_and_redaction() {
    let t1 = generate_session_token();
    let t2 = generate_session_token();
    assert_eq!(t1.expose_secret().len(), 64);
    assert!(t1.expose_secret().bytes().all(|b| b.is_ascii_hexdigit()));
    assert_ne!(t1, t2);
    assert_eq!(format!("{t1:?}"), "[REDACTED]");
    assert_eq!(token_fingerprint(t1.expose_secret()).len(), 16);
    assert_ne!(
        token_fingerprint(t1.expose_secret()),
        token_fingerprint(t2.expose_secret())
    );
}

#[test]
fn ipc_dtos_match_adapter_ts_camel_case_contract() {
    let session = LocalEngineSession {
        base_url: "http://127.0.0.1:19001".to_owned(),
        token: "secret-token".to_owned(),
        port: 19001,
        version: "0.1.0".to_owned(),
        pid: 999,
        data_dir: "C:/data".to_owned(),
        safe_mode: false,
        state: EngineLifecycleState::Ready,
        lan_sharing_enabled: Some(false),
        keep_running_on_close: Some(true),
    };
    assert!(!format!("{session:?}").contains("secret-token"));
    let json = serde_json::to_value(&session).unwrap();
    assert_eq!(json["baseUrl"], "http://127.0.0.1:19001");
    assert_eq!(json["dataDir"], "C:/data");
    assert_eq!(json["safeMode"], false);
    assert_eq!(json["state"], "ready");
    assert_eq!(json["lanSharingEnabled"], false);
    assert_eq!(json["keepRunningOnClose"], true);

    let mut ev = EngineLifecycleEvent::new(EngineEventKind::SafeMode);
    ev.exit_code = Some(139);
    ev.recent_logs = Some(vec!["line1".to_owned()]);
    assert_eq!(ev.kind.channel_name(), "engine:safe-mode");
    let ev_json = serde_json::to_value(&ev).unwrap();
    assert_eq!(ev_json["type"], "safe_mode");
    assert_eq!(ev_json["exitCode"], 139);
    assert_eq!(ev_json["recentLogs"][0], "line1");

    // Verify backwards-compatible serde alias `circuit_open` -> `CircuitBroken`.
    let state: EngineState = serde_json::from_str("\"circuit_open\"").unwrap();
    assert_eq!(state, EngineState::CircuitBroken);
    assert_eq!(state.to_ui_state(), EngineLifecycleState::Crashed);
}

#[test]
fn tauri_v2_config_and_capabilities_meet_offline_and_security_requirements() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    // 1. Verify tauri.conf.json
    let conf_raw = fs::read_to_string(manifest_dir.join("tauri.conf.json")).unwrap();
    let conf: serde_json::Value = serde_json::from_str(&conf_raw).unwrap();
    assert_eq!(conf["build"]["frontendDist"], "../../ui/dist");
    assert_eq!(conf["app"]["withGlobalTauri"], true);
    assert_eq!(conf["bundle"]["externalBin"][0], "binaries/gs-server");
    assert_eq!(
        conf["bundle"]["windows"]["webviewInstallMode"]["type"],
        "offlineInstaller"
    );
    let csp = conf["app"]["security"]["csp"].as_str().unwrap();
    assert!(csp.contains("object-src 'none'"));
    assert!(csp.contains("frame-ancestors 'none'"));
    assert!(!csp.contains("https://cdn"));
    assert!(manifest_dir.join("icons/icon.ico").exists());
    assert!(manifest_dir.join("icons/32x32.png").exists());
    assert!(manifest_dir.join("icons/128x128.png").exists());

    // 2. Verify documented fixedRuntime override config (B4 / DSK-18)
    let fixed_raw = fs::read_to_string(manifest_dir.join("tauri.fixed-runtime.conf.json")).unwrap();
    let fixed: serde_json::Value = serde_json::from_str(&fixed_raw).unwrap();
    assert_eq!(
        fixed["bundle"]["windows"]["webviewInstallMode"]["type"],
        "fixedRuntime"
    );

    // 3. Verify least-privilege capabilities/default.json (DSK-01)
    let cap_raw = fs::read_to_string(manifest_dir.join("capabilities/default.json")).unwrap();
    let cap: serde_json::Value = serde_json::from_str(&cap_raw).unwrap();
    assert_eq!(cap["identifier"], "default");
    let perms = cap["permissions"].as_array().unwrap();
    assert!(perms.iter().any(|p| p == "core:default"));
    assert!(perms.iter().any(|p| p == "core:event:default"));
    assert!(
        !perms
            .iter()
            .any(|p| p.as_str().unwrap_or("").contains("shell:")),
        "WebView capabilities must NOT expose arbitrary shell execution"
    );
}

#[test]
fn rolling_log_store_scrubs_secrets_rotates_and_writes_crash_dumps() {
    let dir = tempfile::tempdir().unwrap();
    let store = RollingLogStore::new(dir.path(), 20, 1024, 3).unwrap();
    let secret = "0123456789abcdef0123456789abcdef";
    store.register_secret(secret);

    for i in 0..45 {
        store.push(
            LogStream::Stderr,
            &format!("entry #{i} bearer={secret} payload_padding_for_rotation_test_xxxxxxxx"),
        );
    }

    // Ring buffer bounded to 20 lines and secret scrubbed everywhere.
    assert_eq!(store.len(), 20);
    let tail = store.tail(5);
    assert_eq!(tail.len(), 5);
    assert!(tail.iter().all(|l| !l.contains(secret)));
    assert!(tail.iter().all(|l| l.contains("[REDACTED]")));

    // Disk log rotated into multiple files and never contains plaintext secret.
    let files = store.list_log_files();
    assert!(files.len() >= 2, "expected log rotation, found {files:?}");
    for file in &files {
        let content = fs::read_to_string(file).unwrap();
        assert!(!content.contains(secret));
    }

    // Crash report JSON persists recent redacted logs.
    let crash_path = store
        .write_crash_report(
            Some(139),
            "segmentation fault in native extension",
            3,
            true,
            10,
        )
        .unwrap();
    assert!(crash_path.exists());
    let report: gs_desktop::CrashReport =
        serde_json::from_str(&fs::read_to_string(&crash_path).unwrap()).unwrap();
    assert_eq!(report.exit_code, Some(139));
    assert!(report.circuit_broken);
    assert_eq!(report.recent_logs.len(), 10);
}

#[test]
fn lockfile_probe_and_single_instance_guard_handle_live_and_stale_pids() {
    let dir = tempfile::tempdir().unwrap();

    // 1. No lock initially
    assert_eq!(
        inspect_running_engine(dir.path(), true).unwrap(),
        EngineLockProbe::NotLocked
    );

    // 2. Stale dead PID lockfile gets cleaned automatically
    let stale_lock = EngineLockFile {
        pid: 999_999,
        port: 19999,
        bind_addr: "127.0.0.1".to_owned(),
        version: "0.1.0".to_owned(),
        protocol: 1,
        started_at: Utc::now(),
        detached: true,
        token_fingerprint: None,
    };
    write_engine_lock_atomic(dir.path(), &stale_lock).unwrap();
    assert!(engine_lock_path(dir.path()).exists());
    assert!(matches!(
        inspect_running_engine(dir.path(), true).unwrap(),
        EngineLockProbe::StaleCleaned(_)
    ));
    assert!(!engine_lock_path(dir.path()).exists());

    // 3. Live PID + real TCP listener returns Alive
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let live_port = listener.local_addr().unwrap().port();
    let live_lock = EngineLockFile {
        pid: std::process::id(),
        port: live_port,
        bind_addr: "127.0.0.1".to_owned(),
        version: "0.1.0".to_owned(),
        protocol: 1,
        started_at: Utc::now(),
        detached: false,
        token_fingerprint: Some("abcd1234".to_owned()),
    };
    write_engine_lock_atomic(dir.path(), &live_lock).unwrap();
    assert_eq!(
        read_engine_lock(dir.path()).unwrap(),
        Some(live_lock.clone())
    );
    assert_eq!(
        inspect_running_engine(dir.path(), true).unwrap(),
        EngineLockProbe::Alive(live_lock)
    );
    remove_engine_lock(dir.path(), Some(std::process::id())).unwrap();
    assert!(!engine_lock_path(dir.path()).exists());
    drop(listener);

    // 4. SingleInstanceGuard mutual exclusion and stale-lock recovery
    let guard = SingleInstanceGuard::acquire(dir.path()).unwrap();
    assert!(guard.path().exists());
    assert!(matches!(
        SingleInstanceGuard::acquire(dir.path()),
        Err(GsError::Conflict { .. })
    ));
    let lock_path = guard.path().to_path_buf();
    drop(guard);
    assert!(!lock_path.exists());

    // Write a stale single-instance lock with a dead PID and verify recovery
    fs::write(
        &lock_path,
        r#"{"pid":999999,"started_at":"2025-01-01T00:00:00Z","version":"0.1.0"}"#,
    )
    .unwrap();
    let recovered = SingleInstanceGuard::acquire(dir.path()).unwrap();
    assert!(recovered.path().exists());
}

#[test]
fn profiles_window_state_settings_dialogs_and_qgis_helpers() {
    let dir = tempfile::tempdir().unwrap();
    let default_data = dir.path().join("data_default");
    let staging_data = dir.path().join("data_staging");

    let mut mgr = DataDirProfileManager::load_or_init(dir.path(), &default_data).unwrap();
    assert_eq!(mgr.list().len(), 1);
    assert_eq!(mgr.active().unwrap().id, "default");
    // Cannot delete the final remaining profile
    assert!(mgr.delete("default").is_err());

    let added = mgr
        .upsert(DataDirProfile {
            id: "staging".to_owned(),
            name: "Staging Workspace".to_owned(),
            path: staging_data.clone(),
            description: Some("Local mirror of staging catalog".to_owned()),
            created_at: Utc::now(),
            last_used_at: None,
            read_only: false,
        })
        .unwrap();
    assert_eq!(added.id, "staging");
    mgr.switch_active("staging").unwrap();

    // Reload from disk and verify persistence
    let reloaded = DataDirProfileManager::load_or_init(dir.path(), &default_data).unwrap();
    assert_eq!(reloaded.active_id(), Some("staging"));
    assert_eq!(reloaded.active().unwrap().path, staging_data);

    // Window state clamping & persistence
    let crazy = WindowState {
        x: 999_999,
        y: -999_999,
        width: 50,
        height: 999_999,
        maximized: true,
        fullscreen: false,
        monitor_name: Some("DP-1".to_owned()),
    };
    crazy.save(dir.path()).unwrap();
    let loaded_win = WindowState::load(dir.path());
    assert_eq!(loaded_win.width, WindowState::MIN_WIDTH);
    assert_eq!(loaded_win.height, WindowState::MAX_DIMENSION);
    assert_eq!(loaded_win.x, 16_384);
    assert_eq!(loaded_win.y, -16_384);
    assert!(loaded_win.maximized);

    // Desktop settings roundtrip
    let settings = DesktopSettings {
        close_to_tray: false,
        keep_running_on_close: true,
        auto_start_on_login: true,
        lan_sharing: LanSharingConfig {
            enabled: true,
            bind_address: Some("0.0.0.0:18080".to_owned()),
            enable_tls: Some(true),
        },
        service_installed: false,
    };
    settings.save(dir.path()).unwrap();
    assert_eq!(DesktopSettings::load(dir.path()), settings);

    // Dialog filter formatting & atomic save
    let filter = format_windows_dialog_filter(&[FileDialogFilter {
        name: "GeoTIFF".to_owned(),
        extensions: vec![".tif".to_owned(), "tiff".to_owned()],
    }]);
    assert_eq!(
        filter,
        "GeoTIFF (*.tif;*.tiff)|*.tif;*.tiff|All Files (*.*)|*.*"
    );
    let out_file = dir.path().join("exports").join("sample.qgs");
    let endpoints = ExternalGisEndpoints::from_base_url("http://127.0.0.1:18080/");
    let qgs = endpoints.render_qgis_project_xml("Demo <Proj>", "ws:roads", "EPSG:4326");
    assert!(qgs.contains("Demo &lt;Proj&gt;"));
    assert!(qgs.contains("http://127.0.0.1:18080/geoserver/wms"));
    save_bytes_atomically(&out_file, qgs.as_bytes()).unwrap();
    assert_eq!(fs::read_to_string(&out_file).unwrap(), qgs);
}

#[derive(Debug)]
struct FailingMockKeyring;

impl CredentialBackend for FailingMockKeyring {
    fn backend_name(&self) -> &'static str {
        "failing-mock-os-keyring"
    }
    fn set_secret(&self, _service: &str, _account: &str, _secret: &str) -> GsResult<()> {
        Err(GsError::Crypto {
            message: "headless CI: no OS keyring daemon".to_owned(),
        })
    }
    fn get_secret(&self, _service: &str, _account: &str) -> GsResult<Option<SecretString>> {
        Err(GsError::Crypto {
            message: "headless CI: no OS keyring daemon".to_owned(),
        })
    }
    fn delete_secret(&self, _service: &str, _account: &str) -> GsResult<()> {
        Ok(())
    }
}

#[derive(Debug, Default)]
struct InMemoryMockKeyring {
    data: parking_lot::Mutex<HashMap<(String, String), String>>,
}

impl CredentialBackend for InMemoryMockKeyring {
    fn backend_name(&self) -> &'static str {
        "in-memory-os-keyring"
    }
    fn set_secret(&self, service: &str, account: &str, secret: &str) -> GsResult<()> {
        self.data
            .lock()
            .insert((service.to_owned(), account.to_owned()), secret.to_owned());
        Ok(())
    }
    fn get_secret(&self, service: &str, account: &str) -> GsResult<Option<SecretString>> {
        Ok(self
            .data
            .lock()
            .get(&(service.to_owned(), account.to_owned()))
            .cloned()
            .map(SecretString::new))
    }
    fn delete_secret(&self, service: &str, account: &str) -> GsResult<()> {
        self.data
            .lock()
            .remove(&(service.to_owned(), account.to_owned()));
        Ok(())
    }
}

#[test]
fn remote_profiles_and_encrypted_credential_vault_failover() {
    let dir = tempfile::tempdir().unwrap();
    let store = RemoteProfileStore::load_or_init(dir.path()).unwrap();

    // Reject credentials embedded in URL (`SEC-12`)
    let bad = RemoteInstanceProfile {
        id: "bad".to_owned(),
        name: "Bad".to_owned(),
        base_url: "https://admin:hunter2@prod.example.com".to_owned(),
        auth_kind: RemoteAuthKind::Basic,
        username: Some("admin".to_owned()),
        environment: Some(RemoteEnvironment::Production),
        tls_verify: true,
        created_at: Utc::now().to_rfc3339(),
        last_connected_at: None,
    };
    assert!(store.save(bad).is_err());

    let prod = RemoteInstanceProfile {
        id: "prod-1".to_owned(),
        name: "Production GIS".to_owned(),
        base_url: "https://gis.internal.corp".to_owned(),
        auth_kind: RemoteAuthKind::Bearer,
        username: None,
        environment: Some(RemoteEnvironment::Production),
        tls_verify: true,
        created_at: Utc::now().to_rfc3339(),
        last_connected_at: None,
    };
    store.save(prod.clone()).unwrap();
    assert_eq!(store.list().len(), 1);
    assert_eq!(store.list()[0].id, "prod-1");

    // Failing OS keyring falls back seamlessly to AES-256-GCM encrypted file vault
    let fallback = EncryptedFileCredentialStore::open(dir.path()).unwrap();
    let chained =
        ChainedCredentialStore::new(Some(Box::new(FailingMockKeyring)), Box::new(fallback));
    chained
        .set_secret("geoserver-rs-studio", "prod-1", "jwt-super-secret-value")
        .unwrap();

    // Verify ciphertext on disk never leaks plaintext
    let vault_raw = fs::read_to_string(dir.path().join("credentials.vault.json")).unwrap();
    assert!(!vault_raw.contains("jwt-super-secret-value"));
    assert!(vault_raw.contains("enc:v1:"));

    let retrieved = chained
        .get_secret("geoserver-rs-studio", "prod-1")
        .unwrap()
        .expect("secret retrieved from encrypted fallback");
    assert_eq!(retrieved.expose_secret(), "jwt-super-secret-value");

    chained
        .delete_secret("geoserver-rs-studio", "prod-1")
        .unwrap();
    assert_eq!(
        chained.get_secret("geoserver-rs-studio", "prod-1").unwrap(),
        None
    );

    // Working primary OS keyring takes precedence over fallback
    let fallback2 = EncryptedFileCredentialStore::open(dir.path()).unwrap();
    let chained2 = ChainedCredentialStore::new(
        Some(Box::new(InMemoryMockKeyring::default())),
        Box::new(fallback2),
    );
    chained2
        .set_secret("geoserver-rs-studio", "prod-1", "os-keyring-secret")
        .unwrap();
    assert_eq!(
        chained2
            .get_secret("geoserver-rs-studio", "prod-1")
            .unwrap()
            .unwrap()
            .expose_secret(),
        "os-keyring-secret"
    );
}

fn build_signed_update_zip(
    zip_path: &Path,
    manifest: &UpdateBundleManifest,
    artifacts: &[(&str, &[u8])],
    priv_pem: &str,
    key_id: &str,
    tamper_manifest_after_sign: bool,
) {
    let manifest_bytes = serde_json::to_vec_pretty(manifest).unwrap();
    let sig = sign_manifest_bytes(
        &manifest_bytes,
        manifest,
        key_id,
        UpdateSignatureAlgorithm::Ed25519,
        priv_pem.as_bytes(),
    )
    .unwrap();

    let file = File::create(zip_path).unwrap();
    let mut writer = ZipWriter::new(file);
    let opts = SimpleFileOptions::default();

    writer.start_file("manifest.json", opts).unwrap();
    if tamper_manifest_after_sign {
        let mut tampered = manifest_bytes;
        tampered.extend_from_slice(b" ");
        writer.write_all(&tampered).unwrap();
    } else {
        writer.write_all(&manifest_bytes).unwrap();
    }

    writer.start_file("manifest.sig", opts).unwrap();
    writer.write_all(sig.as_bytes()).unwrap();

    for (name, bytes) in artifacts {
        writer.start_file(*name, opts).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn offline_ed25519_signed_update_bundle_verification_and_tamper_rejection() {
    let dir = tempfile::tempdir().unwrap();
    let (priv_pem, pub_pem) = rfc8032_ed25519_test_keypair_pem();

    let server_bin = b"fake-gs-server-binary-payload-v0.2.0";
    let ui_bundle = b"fake-offline-ui-bundle-v0.2.0";
    let manifest = UpdateBundleManifest {
        schema_version: UPDATE_MANIFEST_SCHEMA_VERSION,
        product: "geoserver-rs-studio".to_owned(),
        version: "0.2.0".to_owned(),
        target: "x86_64-pc-windows-msvc".to_owned(),
        released_at: Utc::now(),
        min_compatible_version: Some("0.1.0".to_owned()),
        artifacts: vec![
            UpdateArtifactEntry {
                path: "binaries/gs-server.exe".to_owned(),
                size_bytes: server_bin.len() as u64,
                sha256: sha256_hex(server_bin),
            },
            UpdateArtifactEntry {
                path: "ui/index.html".to_owned(),
                size_bytes: ui_bundle.len() as u64,
                sha256: sha256_hex(ui_bundle),
            },
        ],
        release_notes: Some("Air-gapped security & rendering update".to_owned()),
    };

    let policy = UpdateVerificationPolicy {
        expected_product: "geoserver-rs-studio".to_owned(),
        expected_target: "x86_64-pc-windows-msvc".to_owned(),
        current_version: "0.1.0".to_owned(),
        allow_downgrade: false,
        trusted_keys: vec![TrustedSigningKey {
            key_id: "release-ed25519-2026".to_owned(),
            algorithm: UpdateSignatureAlgorithm::Ed25519,
            public_key_pem: pub_pem.clone(),
        }],
    };

    // 1. Valid Ed25519-signed bundle succeeds
    let valid_zip = dir.path().join("valid-update.zip");
    build_signed_update_zip(
        &valid_zip,
        &manifest,
        &[
            ("binaries/gs-server.exe", server_bin),
            ("ui/index.html", ui_bundle),
        ],
        &priv_pem,
        "release-ed25519-2026",
        false,
    );
    let report = verify_offline_update_bundle(&valid_zip, &policy).unwrap();
    assert_eq!(report.version, "0.2.0");
    assert_eq!(report.signed_by_key_id, "release-ed25519-2026");
    assert_eq!(report.verified_artifacts, 2);
    assert_eq!(
        report.total_verified_bytes,
        (server_bin.len() + ui_bundle.len()) as u64
    );

    // 2. Tampered artifact bytes rejected (SHA-256 mismatch)
    let tampered_artifact_zip = dir.path().join("tampered-artifact.zip");
    build_signed_update_zip(
        &tampered_artifact_zip,
        &manifest,
        &[
            (
                "binaries/gs-server.exe",
                b"EVIL-gs-server-binary-payload-v0.2.0",
            ),
            ("ui/index.html", ui_bundle),
        ],
        &priv_pem,
        "release-ed25519-2026",
        false,
    );
    assert!(matches!(
        verify_offline_update_bundle(&tampered_artifact_zip, &policy),
        Err(GsError::Security { .. })
    ));

    // 3. Tampered manifest after signing rejected
    let tampered_manifest_zip = dir.path().join("tampered-manifest.zip");
    build_signed_update_zip(
        &tampered_manifest_zip,
        &manifest,
        &[
            ("binaries/gs-server.exe", server_bin),
            ("ui/index.html", ui_bundle),
        ],
        &priv_pem,
        "release-ed25519-2026",
        true,
    );
    assert!(matches!(
        verify_offline_update_bundle(&tampered_manifest_zip, &policy),
        Err(GsError::Security { .. })
    ));

    // 4. Untrusted public key rejected
    let mut wrong_key_policy = policy.clone();
    wrong_key_policy.trusted_keys[0].public_key_pem = rfc8032_ed25519_other_pubkey_pem();
    assert!(matches!(
        verify_offline_update_bundle(&valid_zip, &wrong_key_policy),
        Err(GsError::Security { .. })
    ));

    // 5. Downgrade attack rejected
    let mut downgrade_policy = policy.clone();
    downgrade_policy.current_version = "0.2.0".to_owned();
    assert!(matches!(
        verify_offline_update_bundle(&valid_zip, &downgrade_policy),
        Err(GsError::Security { .. })
    ));

    // 6. Path traversal inside manifest rejected
    let mut traversal_manifest = manifest;
    traversal_manifest.artifacts[0].path = "../escape.exe".to_owned();
    let traversal_zip = dir.path().join("traversal.zip");
    build_signed_update_zip(
        &traversal_zip,
        &traversal_manifest,
        &[("../escape.exe", server_bin), ("ui/index.html", ui_bundle)],
        &priv_pem,
        "release-ed25519-2026",
        false,
    );
    assert!(verify_offline_update_bundle(&traversal_zip, &policy).is_err());
}
