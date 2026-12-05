//! Build script for `gs-desktop`.
//!
//! Only invokes `tauri_build::build()` when the `tauri-app` GUI feature is enabled,
//! keeping default headless workspace checks and unit tests free of WebView2/sidecar staging requirements.

fn main() {
    println!("cargo:rerun-if-changed=tauri.conf.json");
    println!("cargo:rerun-if-changed=capabilities/default.json");
    println!("cargo:rerun-if-changed=icons/icon.ico");

    #[cfg(feature = "tauri-app")]
    {
        tauri_build::build();
    }
}
