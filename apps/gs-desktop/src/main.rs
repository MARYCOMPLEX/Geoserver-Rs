//! Entry point for the GeoServer-RS Desktop Shell (`gs-desktop`).

#![cfg_attr(
    all(not(debug_assertions), target_os = "windows", feature = "tauri-app"),
    windows_subsystem = "windows"
)]

fn main() {
    #[cfg(feature = "tauri-app")]
    {
        use gs_desktop::tauri_shell::{resolve_default_sidecar_path, run_desktop_app};
        use gs_desktop::SupervisorConfig;
        use std::path::PathBuf;

        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
            )
            .try_init();

        let base_dir = std::env::var_os("GEOSERVER_RS_DESKTOP_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("LOCALAPPDATA")
                    .or_else(|| std::env::var_os("XDG_DATA_HOME"))
                    .or_else(|| std::env::var_os("HOME"))
                    .map(|p| PathBuf::from(p).join("geoserver-rs-studio"))
            })
            .unwrap_or_else(|| PathBuf::from("./.geoserver-rs-studio"));

        let data_dir = std::env::var_os("GEOSERVER_RS_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| base_dir.join("data_dir"));

        let config = SupervisorConfig::new(resolve_default_sidecar_path(), data_dir);
        if let Err(err) = run_desktop_app(base_dir, config) {
            // If another instance is already running (or minimized to tray), restore & focus it!
            if matches!(err, gs_kernel::GsError::Conflict { .. })
                && gs_desktop::focus_existing_window_by_title("GeoServer-RS Studio")
            {
                return;
            }
            eprintln!("GeoServer-RS Studio failed to start: {err}");
            std::process::exit(1);
        }
    }

    #[cfg(not(feature = "tauri-app"))]
    {
        println!(
            "gs-desktop {} (built without `tauri-app` GUI feature; enable `--features tauri-app` to launch Tauri v2 workstation shell)",
            env!("CARGO_PKG_VERSION")
        );
    }
}
