//! Full Tauri v2 Desktop Workstation Shell (`#[cfg(feature = "tauri-app")]`)
//! (`DSK-01`..`DSK-33`, `B3`, `B4`, `D-13`).
//!
//! Wires:
//! - All IPC `#[tauri::command]` handlers expected by `ui/src/platform/adapter.ts`,
//! - System tray menu (Open Studio, Start/Stop/Restart/Safe Mode, Copy OGC URL, Keep Running, Quit),
//! - Native drag-and-drop path forwarding (`WindowEvent::DragDrop`),
//! - Window geometry persistence & close-to-tray interception (`DSK-08`, `DSK-14`),
//! - Real-time `engine:*` and `engine://status` lifecycle event broadcasting (`DSK-30`..`DSK-32`).

#![cfg(feature = "tauri-app")]

use crate::app_state::DesktopShellController;
use crate::profiles::{DataDirProfile, ExternalGisEndpoints};
use crate::protocol::{
    DropPosition, FileDialogFilter, LanSharingConfig, LocalEngineSession, NativeFileDropPayload,
    RemoteInstanceProfile, TrayEngineStatus, ENGINE_STATUS_EVENT,
};
use crate::supervisor::SupervisorConfig;
use crate::updater::VerifiedUpdateReport;
use gs_kernel::{GsError, GsResult};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::menu::MenuBuilder;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, DragDropEvent, Emitter, Manager, PhysicalPosition, PhysicalSize, RunEvent, State,
    WindowEvent,
};

const TRAY_ID: &str = "geoserver-rs-tray";
const MENU_OPEN_STUDIO: &str = "tray_open_studio";
const MENU_START_ENGINE: &str = "tray_start_engine";
const MENU_STOP_ENGINE: &str = "tray_stop_engine";
const MENU_RESTART_ENGINE: &str = "tray_restart_engine";
const MENU_RESTART_SAFE_MODE: &str = "tray_restart_safe_mode";
const MENU_COPY_OGC_URL: &str = "tray_copy_ogc_url";
const MENU_TOGGLE_KEEP_RUNNING: &str = "tray_toggle_keep_running";
const MENU_QUIT: &str = "tray_quit";

type SharedController = Arc<DesktopShellController>;

#[tauri::command]
async fn get_engine_session(
    controller: State<'_, SharedController>,
) -> Result<Option<LocalEngineSession>, String> {
    Ok(controller.get_engine_session())
}

#[tauri::command]
async fn start_engine(
    controller: State<'_, SharedController>,
) -> Result<LocalEngineSession, String> {
    controller.start_engine().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn stop_engine(controller: State<'_, SharedController>) -> Result<(), String> {
    controller.stop_engine().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn restart_engine(
    controller: State<'_, SharedController>,
    safe_mode: Option<bool>,
    data_dir: Option<String>,
) -> Result<LocalEngineSession, String> {
    controller
        .restart_engine(safe_mode.unwrap_or(false), data_dir)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_engine_logs(
    controller: State<'_, SharedController>,
    tail: Option<usize>,
) -> Result<Vec<String>, String> {
    Ok(controller.get_engine_logs(tail))
}

#[tauri::command]
async fn pick_files(
    controller: State<'_, SharedController>,
    title: Option<String>,
    multiple: Option<bool>,
    directory: Option<bool>,
    filters: Option<Vec<FileDialogFilter>>,
) -> Result<Option<Vec<String>>, String> {
    let ctrl = Arc::clone(&controller);
    tokio::task::spawn_blocking(move || ctrl.pick_files(title, multiple, directory, filters))
        .await
        .map_err(|e| format!("dialog task failed: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_file(
    controller: State<'_, SharedController>,
    default_file_name: String,
    content: Vec<u8>,
    filters: Option<Vec<FileDialogFilter>>,
) -> Result<bool, String> {
    let ctrl = Arc::clone(&controller);
    tokio::task::spawn_blocking(move || ctrl.save_file(default_file_name, content, filters))
        .await
        .map_err(|e| format!("save dialog task failed: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_remote_profiles(
    controller: State<'_, SharedController>,
) -> Result<Vec<RemoteInstanceProfile>, String> {
    Ok(controller.list_remote_profiles())
}

#[tauri::command]
async fn save_remote_profile(
    controller: State<'_, SharedController>,
    profile: RemoteInstanceProfile,
) -> Result<(), String> {
    controller
        .save_remote_profile(profile)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn delete_remote_profile(
    controller: State<'_, SharedController>,
    id: String,
) -> Result<(), String> {
    controller
        .delete_remote_profile(&id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn keyring_set(
    controller: State<'_, SharedController>,
    service: String,
    account: String,
    secret: String,
) -> Result<(), String> {
    let ctrl = Arc::clone(&controller);
    tokio::task::spawn_blocking(move || ctrl.keyring_set(&service, &account, &secret))
        .await
        .map_err(|e| format!("keyring task failed: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn keyring_get(
    controller: State<'_, SharedController>,
    service: String,
    account: String,
) -> Result<Option<String>, String> {
    let ctrl = Arc::clone(&controller);
    tokio::task::spawn_blocking(move || ctrl.keyring_get(&service, &account))
        .await
        .map_err(|e| format!("keyring task failed: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn keyring_delete(
    controller: State<'_, SharedController>,
    service: String,
    account: String,
) -> Result<(), String> {
    let ctrl = Arc::clone(&controller);
    tokio::task::spawn_blocking(move || ctrl.keyring_delete(&service, &account))
        .await
        .map_err(|e| format!("keyring task failed: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_tray_status(
    controller: State<'_, SharedController>,
) -> Result<TrayEngineStatus, String> {
    Ok(controller.get_tray_status())
}

#[tauri::command]
async fn set_keep_running_on_close(
    controller: State<'_, SharedController>,
    enabled: bool,
) -> Result<(), String> {
    controller
        .set_keep_running_on_close(enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_lan_sharing(
    controller: State<'_, SharedController>,
    enabled: bool,
    bind_address: Option<String>,
    enable_tls: Option<bool>,
) -> Result<(), String> {
    controller
        .set_lan_sharing(LanSharingConfig {
            enabled,
            bind_address,
            enable_tls,
        })
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_data_dir_profiles(
    controller: State<'_, SharedController>,
) -> Result<Vec<DataDirProfile>, String> {
    Ok(controller.list_data_dir_profiles())
}

#[tauri::command]
async fn save_data_dir_profile(
    controller: State<'_, SharedController>,
    profile: DataDirProfile,
) -> Result<DataDirProfile, String> {
    controller
        .save_data_dir_profile(profile)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn switch_data_dir_profile(
    controller: State<'_, SharedController>,
    id: String,
) -> Result<LocalEngineSession, String> {
    controller
        .switch_data_dir_profile(&id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_local_ogc_endpoints(
    controller: State<'_, SharedController>,
) -> Result<Option<ExternalGisEndpoints>, String> {
    Ok(controller.local_ogc_endpoints())
}

#[tauri::command]
async fn export_qgis_project(
    controller: State<'_, SharedController>,
    project_title: String,
    layer_name: String,
    crs: String,
) -> Result<String, String> {
    controller
        .export_qgis_project_xml(&project_title, &layer_name, &crs)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn verify_offline_update_bundle(
    controller: State<'_, SharedController>,
    bundle_path: String,
    key_id: String,
    public_key_pem: String,
    target_triple: String,
) -> Result<VerifiedUpdateReport, String> {
    let ctrl = Arc::clone(&controller);
    tokio::task::spawn_blocking(move || {
        ctrl.verify_offline_update(
            Path::new(&bundle_path),
            &key_id,
            &public_key_pem,
            &target_triple,
        )
    })
    .await
    .map_err(|e| format!("update verifier task failed: {e}"))?
    .map_err(|e| e.to_string())
}

/// Resolve the default sidecar executable path adjacent to the desktop shell binary (`DSK-03`).
#[must_use]
pub fn resolve_default_sidecar_path() -> PathBuf {
    if let Ok(explicit) = std::env::var("GEOSERVER_RS_SIDECAR_BIN") {
        if !explicit.trim().is_empty() {
            return PathBuf::from(explicit);
        }
    }
    let exe_name = if cfg!(windows) {
        "gs-server.exe"
    } else {
        "gs-server"
    };
    if let Ok(current_exe) = std::env::current_exe() {
        if let Some(dir) = current_exe.parent() {
            let sibling = dir.join(exe_name);
            if sibling.exists() {
                return sibling;
            }
        }
    }
    PathBuf::from(exe_name)
}

/// Launch the full Tauri v2 GeoServer-RS Studio desktop application (`DSK-01`..`DSK-33`).
pub fn run_desktop_app(state_dir: PathBuf, supervisor_config: SupervisorConfig) -> GsResult<()> {
    let controller = Arc::new(DesktopShellController::initialize(
        state_dir,
        supervisor_config,
        true,
        true,
    )?);
    let controller_for_setup = Arc::clone(&controller);
    let controller_for_events = Arc::clone(&controller);
    let controller_for_exit = Arc::clone(&controller);

    let app = tauri::Builder::default()
        .manage(Arc::clone(&controller))
        .invoke_handler(tauri::generate_handler![
            get_engine_session,
            start_engine,
            stop_engine,
            restart_engine,
            get_engine_logs,
            pick_files,
            save_file,
            list_remote_profiles,
            save_remote_profile,
            delete_remote_profile,
            keyring_set,
            keyring_get,
            keyring_delete,
            get_tray_status,
            set_keep_running_on_close,
            set_lan_sharing,
            list_data_dir_profiles,
            save_data_dir_profile,
            switch_data_dir_profile,
            get_local_ogc_endpoints,
            export_qgis_project,
            verify_offline_update_bundle,
        ])
        .setup(move |app| {
            setup_window_state(app.handle(), &controller_for_setup);
            setup_system_tray(app.handle(), Arc::clone(&controller_for_setup))?;
            spawn_event_bridge(app.handle().clone(), Arc::clone(&controller_for_setup));

            // Launch local `gs-server` sidecar asynchronously right after shell startup (`DSK-02`).
            let boot_ctrl = Arc::clone(&controller_for_setup);
            tauri::async_runtime::spawn(async move {
                if let Err(err) = boot_ctrl.start_engine().await {
                    tracing::error!(error = %err, "initial sidecar engine launch failed");
                }
            });
            Ok(())
        })
        .on_window_event(move |window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                persist_window_geometry(window, &controller_for_events);
                if controller_for_events.settings().close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, position }) => {
                let payload = NativeFileDropPayload {
                    paths: paths
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect(),
                    position: Some(DropPosition {
                        x: position.x,
                        y: position.y,
                    }),
                };
                let _ = window.emit("geoserver-rs:drag-drop", &payload);
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .map_err(|e| GsError::internal(format!("failed to build Tauri v2 application: {e}")))?;

    app.run(move |_app_handle, run_event| {
        if let RunEvent::Exit = run_event {
            let ctrl = Arc::clone(&controller_for_exit);
            tauri::async_runtime::block_on(async move {
                if let Err(err) = ctrl.shutdown_on_app_exit().await {
                    tracing::warn!(error = %err, "error during sidecar exit cleanup");
                }
            });
        }
    });

    Ok(())
}

fn setup_window_state(app: &AppHandle, controller: &DesktopShellController) {
    let saved = controller.window_state();
    if let Some(win) = app.get_webview_window("main") {
        let w = saved.width.clamp(1024, 3840);
        let h = saved.height.clamp(680, 2160);
        let _ = win.set_size(PhysicalSize::new(w, h));
        if saved.x >= 0 && saved.y >= 0 && saved.x < 3000 && saved.y < 2000 {
            let _ = win.set_position(PhysicalPosition::new(saved.x, saved.y));
        } else {
            let _ = win.center();
        }
        if saved.maximized {
            let _ = win.maximize();
        }
        // Explicitly show & focus even if launched by a parent shell with SW_HIDE
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn persist_window_geometry(window: &tauri::Window, controller: &DesktopShellController) {
    let mut state = controller.window_state();
    if let Ok(pos) = window.outer_position() {
        state.x = pos.x;
        state.y = pos.y;
    }
    if let Ok(size) = window.inner_size() {
        state.width = size.width;
        state.height = size.height;
    }
    if let Ok(max) = window.is_maximized() {
        state.maximized = max;
    }
    if let Ok(fs) = window.is_fullscreen() {
        state.fullscreen = fs;
    }
    let _ = controller.save_window_state(state);
}

fn setup_system_tray(app: &AppHandle, controller: SharedController) -> tauri::Result<()> {
    let keep_label = if controller.settings().keep_running_on_close {
        "Keep Engine Running on Close: ON"
    } else {
        "Keep Engine Running on Close: OFF"
    };

    let menu = MenuBuilder::new(app)
        .text(MENU_OPEN_STUDIO, "Open GeoServer-RS Studio")
        .separator()
        .text(MENU_START_ENGINE, "Start Local Engine")
        .text(MENU_STOP_ENGINE, "Stop Local Engine")
        .text(MENU_RESTART_ENGINE, "Restart Local Engine")
        .text(MENU_RESTART_SAFE_MODE, "Restart in Safe Mode")
        .separator()
        .text(MENU_COPY_OGC_URL, "Copy Local OGC WMS URL")
        .text(MENU_TOGGLE_KEEP_RUNNING, keep_label)
        .separator()
        .text(MENU_QUIT, "Quit GeoServer-RS Studio")
        .build()?;

    let menu_ctrl = Arc::clone(&controller);
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("GeoServer-RS Studio — Local Engine")
        .on_menu_event(move |app_handle, event| {
            let ctrl = Arc::clone(&menu_ctrl);
            let app_clone = app_handle.clone();
            match event.id().as_ref() {
                MENU_OPEN_STUDIO => show_main_window(&app_clone),
                MENU_START_ENGINE => {
                    tauri::async_runtime::spawn(async move {
                        let _ = ctrl.start_engine().await;
                    });
                }
                MENU_STOP_ENGINE => {
                    tauri::async_runtime::spawn(async move {
                        let _ = ctrl.stop_engine().await;
                    });
                }
                MENU_RESTART_ENGINE => {
                    tauri::async_runtime::spawn(async move {
                        let _ = ctrl.restart_engine(false, None).await;
                    });
                }
                MENU_RESTART_SAFE_MODE => {
                    tauri::async_runtime::spawn(async move {
                        let _ = ctrl.restart_engine(true, None).await;
                    });
                }
                MENU_COPY_OGC_URL => {
                    if let Some(endpoints) = ctrl.local_ogc_endpoints() {
                        let _ = copy_text_to_os_clipboard(&endpoints.wms_url);
                    }
                }
                MENU_TOGGLE_KEEP_RUNNING => {
                    let next = !ctrl.settings().keep_running_on_close;
                    let _ = ctrl.set_keep_running_on_close(next);
                }
                MENU_QUIT => {
                    tauri::async_runtime::spawn(async move {
                        let _ = ctrl.shutdown_on_app_exit().await;
                        app_clone.exit(0);
                    });
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    let _tray = builder.build(app)?;
    Ok(())
}

fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn spawn_event_bridge(app: AppHandle, controller: SharedController) {
    let mut rx = controller.subscribe_engine_events();
    tauri::async_runtime::spawn(async move {
        while let Ok(event) = rx.recv().await {
            let channel = event.kind.channel_name();
            let _ = app.emit(channel, &event);
            let _ = app.emit(ENGINE_STATUS_EVENT, &event);
            if let Some(tray) = app.tray_by_id(TRAY_ID) {
                let tip = match &event.session {
                    Some(s) => format!("GeoServer-RS Studio — {} (:{})", channel, s.port),
                    None => format!("GeoServer-RS Studio — {channel}"),
                };
                let _ = tray.set_tooltip(Some(&tip));
            }
        }
    });
}

fn copy_text_to_os_clipboard(text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    #[cfg(target_os = "windows")]
    let mut child = Command::new("cmd")
        .args(["/C", "clip"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    #[cfg(target_os = "macos")]
    let mut child = Command::new("pbcopy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    #[cfg(all(unix, not(target_os = "macos")))]
    let mut child = Command::new("xclip")
        .args(["-selection", "clipboard"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes())?;
    }
    let _ = child.wait();
    Ok(())
}
