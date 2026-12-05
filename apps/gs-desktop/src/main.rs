//! Entry point for the GeoServer-RS Desktop Shell (`gs-desktop`).

fn main() {
    #[cfg(feature = "tauri-app")]
    {
        // Tauri v2 runtime entry point wired by the desktop shell implementation.
    }
    #[cfg(not(feature = "tauri-app"))]
    {
        println!(
            "gs-desktop {} (built without `tauri-app` GUI feature)",
            env!("CARGO_PKG_VERSION")
        );
    }
}
