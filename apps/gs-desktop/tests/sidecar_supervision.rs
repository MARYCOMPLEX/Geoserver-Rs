//! Real child-process supervision integration tests (`DSK-02`..`DSK-04`, `DSK-23`..`DSK-32`, `QA-19`).
//!
//! Compiles a tiny zero-dependency pure-`std` Rust mock `gs-server` sidecar executable once
//! into a temporary directory and exercises real OS processes end-to-end:
//! - Stdin 256-bit CSPRNG token delivery (verifying token NEVER appears in CLI args/env),
//! - Stdout single-line ready JSON handshake + real TCP listening socket,
//! - Shell/engine protocol & SemVer incompatibility rejection,
//! - Startup timeout detection and hung-process termination,
//! - Crash auto-restart with exponential backoff and fresh session token rotation,
//! - Rapid-crash circuit breaker (`EngineState::CircuitBroken`) and `restart_safe_mode()`,
//! - "Keep running on close" detach + `engine.lock` re-attachment on next shell launch,
//! - OS parent-child lifecycle binding (`ChildLifecycleGuard` kill-on-drop vs `detach()`),
//! - End-to-end `DesktopShellController` IPC command flow.

use gs_desktop::{
    is_pid_alive, read_engine_lock, terminate_pid, ChildLifecycleGuard, DataDirProfile,
    DesktopShellController, EngineEventKind, EngineState, EngineSupervisor, FileDialogFilter,
    LanSharingConfig, NativeDialogProvider, PickFilesRequest, RemoteAuthKind,
    RemoteInstanceProfile, SaveFileRequest, SidecarSupervisor, SupervisorConfig,
};
use gs_kernel::{GsError, GsResult};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Pure-`std` Rust mock `gs-server` sidecar compiled on demand for real child-process tests.
///
/// Controlled via behavior files inside `--data-dir` (so each test stays isolated and deterministic):
/// - `behavior.txt` first token:
///   - `normal` (default): bind `127.0.0.1:0`, read stdin token, emit ready JSON, sleep until killed or stdin EOF (unless `detached` marker).
///   - `hang`: read stdin token, emit diagnostic line, hang forever without ready JSON (tests startup timeout).
///   - `incompatible`: emit ready JSON with `protocol: 99`, `version: "9.9.9"`.
///   - `crash_once`: crash with exit code 42 on run #1 after emitting ready JSON, stay alive on run #2+.
///   - `crash_until_safe_mode`: crash immediately with exit code 77 whenever `--safe-mode` is NOT passed; stay alive when `--safe-mode` IS passed!
///   - `ignore_stdin_eof`: stay alive even after stdin closes (simulates `--detached` keep-running engine).
const MOCK_SIDECAR_SOURCE: &str = r##"
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

fn main() {
    let args: Vec<String> = env::args().collect();
    let mut data_dir = PathBuf::from(".");
    let mut safe_mode = false;
    let mut detached = false;
    let mut lan_share = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--data-dir" if i + 1 < args.len() => {
                data_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--safe-mode" => {
                safe_mode = true;
                i += 1;
            }
            "--detached" => {
                detached = true;
                i += 1;
            }
            "--lan-share" => {
                lan_share = true;
                i += 1;
            }
            _ => i += 1,
        }
    }

    let _ = fs::create_dir_all(&data_dir);

    // Increment run counter atomically inside data_dir
    let count_path = data_dir.join("run_count.txt");
    let run_num: u32 = fs::read_to_string(&count_path)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
        + 1;
    let _ = fs::write(&count_path, run_num.to_string());

    // Read session token from stdin (first line)
    let stdin = io::stdin();
    let mut stdin_lock = stdin.lock();
    let mut token_line = String::new();
    let _ = stdin_lock.read_line(&mut token_line);
    let token = token_line.trim().to_owned();

    // Record received token, argv, and flags for test assertions
    let audit_path = data_dir.join(format!("audit_run_{run_num}.txt"));
    if let Ok(mut f) = OpenOptions::new().create(true).write(true).truncate(true).open(&audit_path) {
        let _ = writeln!(f, "TOKEN={token}");
        let _ = writeln!(f, "SAFE_MODE={safe_mode}");
        let _ = writeln!(f, "DETACHED={detached}");
        let _ = writeln!(f, "LAN_SHARE={lan_share}");
        let _ = writeln!(f, "ARGV={}", args.join(" "));
    }

    // Echo a pre-ready diagnostic line and stderr message (including token once to test scrubber!)
    println!("mock-gs-server: booting run #{run_num} (token_echo_for_scrub_test={token})");
    let _ = io::stdout().flush();
    eprintln!("mock-gs-server stderr: ready-check run #{run_num}");

    let mode = fs::read_to_string(data_dir.join("behavior.txt"))
        .unwrap_or_else(|_| "normal".to_owned());
    let mode = mode.trim();

    if mode == "hang" {
        thread::sleep(Duration::from_secs(30));
        return;
    }

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().unwrap().port();
    let pid = std::process::id();

    if mode == "incompatible" {
        println!(r#"{{"port":{port},"bind_addr":"127.0.0.1","version":"9.9.9","pid":{pid},"protocol":99}}"#);
        let _ = io::stdout().flush();
        thread::sleep(Duration::from_secs(10));
        return;
    }

    if mode == "crash_until_safe_mode" && !safe_mode {
        println!(r#"{{"port":{port},"bind_addr":"127.0.0.1","version":"0.1.0","pid":{pid},"protocol":1}}"#);
        let _ = io::stdout().flush();
        thread::sleep(Duration::from_millis(60));
        eprintln!("mock-gs-server: fatal native extension crash on run #{run_num}");
        std::process::exit(77);
    }

    println!(r#"{{"port":{port},"bind_addr":"127.0.0.1","version":"0.1.0","pid":{pid},"protocol":1}}"#);
    let _ = io::stdout().flush();

    if mode == "crash_once" && run_num == 1 {
        thread::sleep(Duration::from_millis(80));
        eprintln!("mock-gs-server: simulated crash exit 42");
        std::process::exit(42);
    }

    // Spawn accept loop so TCP liveness probes succeed cleanly
    thread::spawn(move || {
        for _conn in listener.incoming().flatten() {}
    });

    if detached || mode == "ignore_stdin_eof" {
        // Stay alive until explicitly killed (matches `gs-server serve --child --detached`)
        loop {
            thread::sleep(Duration::from_millis(200));
        }
    } else {
        // Wait for stdin EOF (simulates `gs-server serve --child` parent-death stdin watcher)
        let mut buf = String::new();
        while stdin_lock.read_line(&mut buf).unwrap_or(0) > 0 {
            buf.clear();
        }
    }
}
"##;

struct CompiledMockSidecar {
    _dir: tempfile::TempDir,
    binary: PathBuf,
}

fn mock_sidecar_binary() -> &'static Path {
    static BIN: OnceLock<CompiledMockSidecar> = OnceLock::new();
    let compiled = BIN.get_or_init(|| {
        let dir = tempfile::tempdir().expect("create mock sidecar tempdir");
        let src = dir.path().join("mock_gs_server.rs");
        let exe_name = if cfg!(windows) {
            "mock_gs_server.exe"
        } else {
            "mock_gs_server"
        };
        let bin = dir.path().join(exe_name);
        fs::write(&src, MOCK_SIDECAR_SOURCE).expect("write mock sidecar source");

        let status = Command::new("rustc")
            .arg(&src)
            .arg("-C")
            .arg("opt-level=0")
            .arg("-o")
            .arg(&bin)
            .status()
            .expect("invoke rustc to compile mock sidecar");
        assert!(status.success(), "rustc failed compiling mock sidecar");
        CompiledMockSidecar {
            _dir: dir,
            binary: bin,
        }
    });
    &compiled.binary
}

fn wait_until_sync<F>(timeout: Duration, mut predicate: F) -> bool
where
    F: FnMut() -> bool,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    predicate()
}

async fn wait_until_async<F>(timeout: Duration, mut predicate: F) -> bool
where
    F: FnMut() -> bool,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    predicate()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sidecar_stdin_token_handshake_secret_scrubbing_and_clean_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(data_dir.join("behavior.txt"), "normal").unwrap();

    let cfg = SupervisorConfig::new(mock_sidecar_binary(), &data_dir);
    let sup = EngineSupervisor::new(cfg).unwrap();
    let mut events = sup.subscribe();

    let hs = sup.start_async().await.unwrap();
    assert_eq!(sup.state(), EngineState::Running);
    assert!(hs.port > 0);
    assert_eq!(hs.version, "0.1.0");
    assert_eq!(hs.protocol, 1);
    assert!(is_pid_alive(hs.pid));

    // Verify ready event emitted
    let ev = tokio::time::timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ev.kind, EngineEventKind::Ready);
    let session = sup.current_session().expect("session present");
    assert_eq!(session.port, hs.port);
    assert_eq!(session.token.len(), 64);

    // Verify audit file written by mock child: token arrived via stdin, NEVER in argv!
    let audit = fs::read_to_string(data_dir.join("audit_run_1.txt")).unwrap();
    assert!(audit.contains(&format!("TOKEN={}", session.token)));
    let argv_line = audit
        .lines()
        .find(|l| l.starts_with("ARGV="))
        .expect("argv recorded");
    assert!(argv_line.contains("serve --child --data-dir"));
    assert!(
        !argv_line.contains(&session.token),
        "session token must NEVER appear in child CLI arguments!"
    );

    // Verify rolling logs captured stdout/stderr AND scrubbed the raw session token!
    let logs = sup.get_logs(100);
    assert!(!logs.is_empty());
    assert!(
        logs.iter().all(|l| !l.contains(&session.token)),
        "session token must be scrubbed from logs!"
    );
    assert!(logs.iter().any(|l| l.contains("[REDACTED]")));

    // Verify lockfile written
    let lock = read_engine_lock(&data_dir)
        .unwrap()
        .expect("engine.lock exists");
    assert_eq!(lock.pid, hs.pid);
    assert_eq!(lock.port, hs.port);

    // Clean shutdown kills child and removes engine.lock
    sup.stop_async().await.unwrap();
    assert_eq!(sup.state(), EngineState::Stopped);
    assert!(wait_until_async(Duration::from_secs(3), || !is_pid_alive(hs.pid)).await);
    assert_eq!(read_engine_lock(&data_dir).unwrap(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sidecar_startup_timeout_terminates_hung_child() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(data_dir.join("behavior.txt"), "hang").unwrap();

    let mut cfg = SupervisorConfig::new(mock_sidecar_binary(), &data_dir);
    cfg.startup_timeout_ms = 350;
    let sup = EngineSupervisor::new(cfg).unwrap();

    let err = sup.start_async().await.unwrap_err();
    assert!(
        matches!(err, GsError::Timeout { .. }),
        "expected Timeout, got {err:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sidecar_rejects_incompatible_protocol_and_version() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(data_dir.join("behavior.txt"), "incompatible").unwrap();

    let cfg = SupervisorConfig::new(mock_sidecar_binary(), &data_dir);
    let sup = EngineSupervisor::new(cfg).unwrap();
    let mut events = sup.subscribe();

    let err = sup.start_async().await.unwrap_err();
    assert!(matches!(err, GsError::Config { .. }));
    assert_eq!(sup.state(), EngineState::Incompatible);

    let ev = tokio::time::timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ev.kind, EngineEventKind::Incompatible);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sidecar_crash_auto_restart_rotates_token_and_records_crash_dump() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(data_dir.join("behavior.txt"), "crash_once").unwrap();

    let mut cfg = SupervisorConfig::new(mock_sidecar_binary(), &data_dir);
    cfg.initial_backoff_ms = 80;
    cfg.max_backoff_ms = 200;
    cfg.max_rapid_restarts = 3;
    let sup = EngineSupervisor::new(cfg).unwrap();
    let mut events = sup.subscribe();

    let first_hs = sup.start_async().await.unwrap();
    let first_token = sup.current_session().unwrap().token;

    // Wait for crash #1 and automatic restart #2
    let mut saw_crashed = false;
    let mut saw_restarted = false;
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline && !(saw_crashed && saw_restarted) {
        if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(500), events.recv()).await {
            if ev.kind == EngineEventKind::Crashed {
                saw_crashed = true;
                assert_eq!(ev.exit_code, Some(42));
            } else if ev.kind == EngineEventKind::Restarted {
                saw_restarted = true;
            }
        }
    }

    assert!(saw_crashed, "expected Crashed event");
    assert!(saw_restarted, "expected Restarted event");
    assert_eq!(sup.state(), EngineState::Running);
    assert!(sup.total_restarts() >= 1);
    assert_eq!(sup.last_exit_code(), Some(42));

    let second_session = sup.current_session().unwrap();
    assert_ne!(second_session.pid, first_hs.pid);
    assert_ne!(
        second_session.token, first_token,
        "auto-restart must mint a fresh 256-bit session token"
    );

    // Crash dump JSON saved in logs/crashes/
    let crashes_dir = data_dir.join("logs").join("crashes");
    let crash_files: Vec<_> = fs::read_dir(&crashes_dir).unwrap().flatten().collect();
    assert!(!crash_files.is_empty());

    sup.stop_async().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sidecar_circuit_breaker_trips_and_recovers_via_safe_mode() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(data_dir.join("behavior.txt"), "crash_until_safe_mode").unwrap();

    let mut cfg = SupervisorConfig::new(mock_sidecar_binary(), &data_dir);
    cfg.initial_backoff_ms = 50;
    cfg.max_backoff_ms = 100;
    cfg.max_rapid_restarts = 3;
    cfg.rapid_restart_window_secs = 30;
    let sup = EngineSupervisor::new(cfg).unwrap();

    let _ = sup.start_async().await.unwrap();

    // Wait for 3 rapid crashes to trip the circuit breaker
    let tripped = wait_until_async(Duration::from_secs(8), || {
        sup.state() == EngineState::CircuitBroken
    })
    .await;
    assert!(
        tripped,
        "expected CircuitBroken state, got {:?}",
        sup.state()
    );

    // Recover using `restart_safe_mode_async()` (`DSK-31`)
    let safe_hs = sup.restart_safe_mode_async().await.unwrap();
    assert_eq!(sup.state(), EngineState::SafeMode);
    assert!(is_pid_alive(safe_hs.pid));
    let session = sup.current_session().unwrap();
    assert!(session.safe_mode);

    // Confirm mock child actually received `--safe-mode` flag
    let run_count: u32 = fs::read_to_string(data_dir.join("run_count.txt"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let audit = fs::read_to_string(data_dir.join(format!("audit_run_{run_count}.txt"))).unwrap();
    assert!(audit.contains("SAFE_MODE=true"));

    sup.stop_async().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keep_running_on_close_detaches_and_next_shell_attaches_via_lockfile() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(data_dir.join("behavior.txt"), "normal").unwrap();

    // Shell #1 starts with keep_running_on_close = true -> must pass `--detached` flag (`gs-server` parity)
    let mut cfg1 = SupervisorConfig::new(mock_sidecar_binary(), &data_dir);
    cfg1.keep_running_on_close = true;
    let sup1 = EngineSupervisor::new(cfg1).unwrap();
    let hs1 = sup1.start_async().await.unwrap();
    let orig_token = sup1.current_session().unwrap().token;
    let audit = fs::read_to_string(data_dir.join("audit_run_1.txt")).unwrap();
    assert!(
        audit.contains("DETACHED=true"),
        "expected --detached flag in child argv"
    );

    // Close shell #1 -> engine detaches and remains alive (`DSK-26`)
    sup1.shutdown_for_app_close_async().await.unwrap();
    drop(sup1);
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        is_pid_alive(hs1.pid),
        "detached engine pid={} should stay alive after shell close",
        hs1.pid
    );
    let lock = read_engine_lock(&data_dir)
        .unwrap()
        .expect("engine.lock kept");
    assert!(lock.detached);
    assert_eq!(lock.pid, hs1.pid);

    // Shell #2 starts pointing at the same data_dir -> attaches to existing engine (`DSK-27`)
    let cfg2 = SupervisorConfig::new(mock_sidecar_binary(), &data_dir);
    let sup2 = EngineSupervisor::new(cfg2).unwrap();
    let hs2 = sup2.start_async().await.unwrap();
    assert!(sup2.is_attached_to_existing());
    assert_eq!(hs2.pid, hs1.pid);
    assert_eq!(hs2.port, hs1.port);

    // Encrypted detached session token was restored seamlessly for UI API auth!
    let restored_session = sup2.current_session().unwrap();
    assert_eq!(restored_session.token, orig_token);

    // Cleanly stop the attached engine
    sup2.stop_async().await.unwrap();
    assert!(wait_until_async(Duration::from_secs(3), || !is_pid_alive(hs1.pid)).await);
    assert_eq!(read_engine_lock(&data_dir).unwrap(), None);
}

#[test]
fn os_lifecycle_guard_kills_child_on_drop_and_preserves_child_on_detach() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("job_test");
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(data_dir.join("behavior.txt"), "ignore_stdin_eof").unwrap();

    // 1. Bound guard kills child automatically when dropped (`DSK-25` Job Object KILL_ON_JOB_CLOSE)
    let mut child1 = Command::new(mock_sidecar_binary())
        .args(["serve", "--child", "--data-dir"])
        .arg(&data_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pid1 = child1.id();
    let guard1 = ChildLifecycleGuard::attach(pid1, true).unwrap();
    assert!(is_pid_alive(pid1));
    drop(guard1);
    let _ = child1.wait();
    assert!(
        wait_until_sync(Duration::from_secs(3), || !is_pid_alive(pid1)),
        "dropping bound ChildLifecycleGuard must terminate child pid={pid1}"
    );

    // 2. Detaching guard disarms kill-on-close so child stays alive (`DSK-26`)
    let mut child2 = Command::new(mock_sidecar_binary())
        .args(["serve", "--child", "--data-dir"])
        .arg(&data_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    if let Some(mut stdin2) = child2.stdin.take() {
        let _ = writeln!(stdin2, "detach-test-token");
        let _ = stdin2.flush();
    }
    let pid2 = child2.id();
    let mut guard2 = ChildLifecycleGuard::attach(pid2, true).unwrap();
    guard2.detach().unwrap();
    assert!(guard2.is_detached());
    drop(guard2);
    std::thread::sleep(Duration::from_millis(150));
    assert!(
        is_pid_alive(pid2),
        "detached child pid={pid2} should remain alive after guard drop"
    );
    // Clean up test child
    terminate_pid(pid2).unwrap();
    let _ = child2.wait();
}

#[derive(Debug)]
struct MockDialogs {
    pick_result: Option<Vec<PathBuf>>,
    save_result: Option<PathBuf>,
}

impl NativeDialogProvider for MockDialogs {
    fn pick_files(&self, _request: &PickFilesRequest) -> GsResult<Option<Vec<PathBuf>>> {
        Ok(self.pick_result.clone())
    }
    fn pick_save_path(&self, _request: &SaveFileRequest) -> GsResult<Option<PathBuf>> {
        Ok(self.save_result.clone())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn desktop_shell_controller_end_to_end_ipc_surface() {
    let dir = tempfile::tempdir().unwrap();
    let state_dir = dir.path().join("shell_state");
    let data_dir_a = dir.path().join("data_a");
    let data_dir_b = dir.path().join("data_b");
    fs::create_dir_all(&data_dir_a).unwrap();
    fs::create_dir_all(&data_dir_b).unwrap();
    fs::write(data_dir_a.join("behavior.txt"), "normal").unwrap();
    fs::write(data_dir_b.join("behavior.txt"), "normal").unwrap();

    let save_dest = dir.path().join("saved_style.json");
    let cfg = SupervisorConfig::new(mock_sidecar_binary(), &data_dir_a);
    let ctrl = DesktopShellController::initialize(&state_dir, cfg, true, false)
        .unwrap()
        .with_dialog_provider(Box::new(MockDialogs {
            pick_result: Some(vec![PathBuf::from("C:/gis/roads.gpkg")]),
            save_result: Some(save_dest.clone()),
        }));

    // Single-instance lock prevents second controller on same state_dir (`DSK-12`)
    let dup_cfg = SupervisorConfig::new(mock_sidecar_binary(), &data_dir_a);
    assert!(matches!(
        DesktopShellController::initialize(&state_dir, dup_cfg, true, false),
        Err(GsError::Conflict { .. })
    ));

    // Start engine & query IPC session + tray status + QGIS XML
    let session = ctrl.start_engine().await.unwrap();
    assert_eq!(ctrl.get_engine_session().unwrap().port, session.port);
    let tray = ctrl.get_tray_status();
    assert!(tray.running);
    assert_eq!(tray.port, Some(session.port));
    let qgs = ctrl
        .export_qgis_project_xml("Studio Local", "topp:states", "EPSG:4326")
        .unwrap();
    assert!(qgs.contains(&format!(":{}/geoserver/wms", session.port)));

    // Native file picker & save dialog IPC
    let picked = ctrl
        .pick_files(
            Some("Add Data".to_owned()),
            Some(true),
            Some(false),
            Some(vec![FileDialogFilter {
                name: "GeoPackage".to_owned(),
                extensions: vec!["gpkg".to_owned()],
            }]),
        )
        .unwrap()
        .unwrap();
    assert_eq!(picked, vec!["C:/gis/roads.gpkg"]);
    assert!(ctrl
        .save_file("style.json".to_owned(), b"{\"version\":8}".to_vec(), None)
        .unwrap());
    assert_eq!(fs::read_to_string(&save_dest).unwrap(), "{\"version\":8}");

    // Remote profiles + keyring IPC
    ctrl.save_remote_profile(RemoteInstanceProfile {
        id: "staging".to_owned(),
        name: "Staging".to_owned(),
        base_url: "https://staging.gis.local".to_owned(),
        auth_kind: RemoteAuthKind::ApiKey,
        username: None,
        environment: None,
        tls_verify: true,
        created_at: chrono::Utc::now().to_rfc3339(),
        last_connected_at: None,
    })
    .unwrap();
    ctrl.keyring_set("geoserver-rs-studio", "staging", "api-key-987")
        .unwrap();
    assert_eq!(
        ctrl.keyring_get("geoserver-rs-studio", "staging").unwrap(),
        Some("api-key-987".to_owned())
    );
    assert_eq!(ctrl.list_remote_profiles().len(), 1);
    ctrl.delete_remote_profile("staging").unwrap();
    ctrl.keyring_delete("geoserver-rs-studio", "staging")
        .unwrap();
    assert_eq!(
        ctrl.keyring_get("geoserver-rs-studio", "staging").unwrap(),
        None
    );

    // LAN sharing IPC restarts engine with `--lan-share` (`DSK-11`)
    ctrl.set_lan_sharing(LanSharingConfig {
        enabled: true,
        bind_address: Some("0.0.0.0:0".to_owned()),
        enable_tls: Some(false),
    })
    .await
    .unwrap();
    assert!(ctrl.get_tray_status().lan_sharing_enabled);

    // Multi-data-directory profile switch restarts engine on new data directory (`DSK-09`)
    ctrl.save_data_dir_profile(DataDirProfile {
        id: "profile-b".to_owned(),
        name: "Profile B".to_owned(),
        path: data_dir_b.clone(),
        description: None,
        created_at: chrono::Utc::now(),
        last_used_at: None,
        read_only: false,
    })
    .unwrap();
    let switched = ctrl.switch_data_dir_profile("profile-b").await.unwrap();
    assert_eq!(PathBuf::from(&switched.data_dir), data_dir_b);

    // Sync trait `SidecarSupervisor::state()` works too
    let sup_trait: &dyn SidecarSupervisor = ctrl.supervisor().as_ref();
    assert_eq!(sup_trait.state(), EngineState::Running);

    ctrl.shutdown_on_app_exit().await.unwrap();
    assert_eq!(sup_trait.state(), EngineState::Stopped);
}
