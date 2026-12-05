# Sidecar Binary Staging Directory (`DSK-03`)

Tauri v2 packages the `gs-server` engine binary via `bundle.externalBin = ["binaries/gs-server"]`.
Before running `cargo tauri build` or compiling with `--features tauri-app`, copy the compiled
`gs-server` binary for your target triple into this directory:

- Windows x86_64: `apps/gs-desktop/binaries/gs-server-x86_64-pc-windows-msvc.exe`
- Linux x86_64: `apps/gs-desktop/binaries/gs-server-x86_64-unknown-linux-gnu`
- macOS aarch64: `apps/gs-desktop/binaries/gs-server-aarch64-apple-darwin`
- macOS x86_64: `apps/gs-desktop/binaries/gs-server-x86_64-apple-darwin`

## Air-Gapped Windows WebView2 Packaging (`B4`, `DSK-18`)

The default `tauri.conf.json` configures:

```json
"webviewInstallMode": { "type": "offlineInstaller", "silent": true }
```

This avoids any internet download (`downloadBootstrapper` is explicitly never used).
For locked-down air-gapped workstations where system-wide WebView2 installation is disallowed
(e.g., Windows 10 LTSC without admin privileges), pass the `fixedRuntime` override config:

```sh
tauri build --config apps/gs-desktop/tauri.fixed-runtime.conf.json
```

after extracting the Microsoft Edge WebView2 Fixed Version `.cab` into
`apps/gs-desktop/webview2-fixed-runtime/`. Note that with `fixedRuntime` (~180 MB overhead),
security updates for WebView2 must be tracked and redistributed with application updates.
