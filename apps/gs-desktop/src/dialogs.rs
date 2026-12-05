//! Native OS file/folder selection dialogs and atomic save-file helper (`DSK-05`, `DSK-06`).
//!
//! Avoids extra non-workspace Tauri plugin dependencies by providing a clean
//! [`NativeDialogProvider`] trait backed by native OS dialog helpers:
//! - **Windows**: PowerShell STA `OpenFileDialog` / `FolderBrowserDialog` / `SaveFileDialog`
//! - **macOS**: `osascript` native Cocoa file/folder chooser
//! - **Linux**: `zenity` / `kdialog` fallback

use crate::protocol::FileDialogFilter;
use gs_kernel::{GsError, GsResult};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

/// Options passed to [`NativeDialogProvider::pick_files`].
#[derive(Debug, Clone, Default)]
pub struct PickFilesRequest {
    pub title: Option<String>,
    pub multiple: bool,
    pub directory: bool,
    pub filters: Vec<FileDialogFilter>,
}

/// Options passed to [`NativeDialogProvider::pick_save_path`].
#[derive(Debug, Clone)]
pub struct SaveFileRequest {
    pub default_file_name: String,
    pub filters: Vec<FileDialogFilter>,
}

/// Platform abstraction for native file and folder dialogs (`DSK-06`).
pub trait NativeDialogProvider: Send + Sync + std::fmt::Debug {
    /// Prompt the user to select one or more files or a directory.
    /// Returns `Ok(None)` when the user cancels the dialog.
    fn pick_files(&self, request: &PickFilesRequest) -> GsResult<Option<Vec<PathBuf>>>;

    /// Prompt the user for a destination path to save a file.
    /// Returns `Ok(None)` when the user cancels the dialog.
    fn pick_save_path(&self, request: &SaveFileRequest) -> GsResult<Option<PathBuf>>;
}

/// Production native OS dialog provider.
#[derive(Debug, Default, Clone, Copy)]
pub struct OsNativeDialogProvider;

impl NativeDialogProvider for OsNativeDialogProvider {
    fn pick_files(&self, request: &PickFilesRequest) -> GsResult<Option<Vec<PathBuf>>> {
        #[cfg(target_os = "windows")]
        {
            pick_files_windows(request)
        }
        #[cfg(target_os = "macos")]
        {
            pick_files_macos(request)
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            pick_files_linux(request)
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = request;
            Ok(None)
        }
    }

    fn pick_save_path(&self, request: &SaveFileRequest) -> GsResult<Option<PathBuf>> {
        #[cfg(target_os = "windows")]
        {
            pick_save_windows(request)
        }
        #[cfg(target_os = "macos")]
        {
            pick_save_macos(request)
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            pick_save_linux(request)
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = request;
            Ok(None)
        }
    }
}

/// Write bytes atomically to `destination` via temp-file-and-rename (`DSK-06`).
pub fn save_bytes_atomically(destination: &Path, content: &[u8]) -> GsResult<()> {
    if destination.as_os_str().is_empty() {
        return Err(GsError::invalid_param(
            "destination",
            "save destination path must not be empty",
        ));
    }
    if let Some(parent) = destination.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| GsError::Config {
                message: format!(
                    "failed to create destination directory '{}': {e}",
                    parent.display()
                ),
            })?;
        }
    }
    let tmp = destination.with_extension(format!("gs-save-{}.tmp", Uuid::now_v7()));
    fs::write(&tmp, content).map_err(|e| GsError::Config {
        message: format!("failed to write temp save file '{}': {e}", tmp.display()),
    })?;
    if destination.exists() {
        let _ = fs::remove_file(destination);
    }
    fs::rename(&tmp, destination).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        GsError::Config {
            message: format!(
                "failed to finalize saved file '{}': {e}",
                destination.display()
            ),
        }
    })?;
    Ok(())
}

/// Format Windows WinForms dialog filter string (e.g., `"GeoTIFF (*.tif;*.tiff)|*.tif;*.tiff|All Files (*.*)|*.*"`).
#[must_use]
pub fn format_windows_dialog_filter(filters: &[FileDialogFilter]) -> String {
    if filters.is_empty() {
        return "All Files (*.*)|*.*".to_owned();
    }
    let mut parts = Vec::with_capacity(filters.len() + 1);
    for filter in filters {
        let exts: Vec<String> = filter
            .extensions
            .iter()
            .map(|e| {
                let clean = e.trim().trim_start_matches('.').trim_start_matches("*.");
                format!("*.{clean}")
            })
            .filter(|e| e.len() > 2)
            .collect();
        if exts.is_empty() {
            continue;
        }
        let pattern = exts.join(";");
        let safe_name = filter.name.replace('|', " ");
        parts.push(format!("{safe_name} ({pattern})|{pattern}"));
    }
    parts.push("All Files (*.*)|*.*".to_owned());
    parts.join("|")
}

#[cfg(target_os = "windows")]
fn pick_files_windows(request: &PickFilesRequest) -> GsResult<Option<Vec<PathBuf>>> {
    let title = request
        .title
        .as_deref()
        .unwrap_or(if request.directory {
            "Select Folder"
        } else {
            "Select Files"
        });
    let filter_str = format_windows_dialog_filter(&request.filters);
    let script = if request.directory {
        r#"
Add-Type -AssemblyName System.Windows.Forms
$dlg = New-Object System.Windows.Forms.FolderBrowserDialog
$dlg.Description = $env:GS_DLG_TITLE
if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
    [Console]::Out.WriteLine($dlg.SelectedPath)
}
"#
    } else {
        r#"
Add-Type -AssemblyName System.Windows.Forms
$dlg = New-Object System.Windows.Forms.OpenFileDialog
$dlg.Title = $env:GS_DLG_TITLE
$dlg.Filter = $env:GS_DLG_FILTER
$dlg.Multiselect = ($env:GS_DLG_MULTI -eq '1')
if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
    foreach ($p in $dlg.FileNames) { [Console]::Out.WriteLine($p) }
}
"#
    };

    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", script])
        .env("GS_DLG_TITLE", title)
        .env("GS_DLG_FILTER", filter_str)
        .env("GS_DLG_MULTI", if request.multiple { "1" } else { "0" })
        .output()
        .map_err(|e| GsError::internal(format!("failed to invoke Windows file dialog: {e}")))?;

    if !output.status.success() {
        return Ok(None);
    }
    let paths: Vec<PathBuf> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect();
    if paths.is_empty() {
        Ok(None)
    } else {
        Ok(Some(paths))
    }
}

#[cfg(target_os = "windows")]
fn pick_save_windows(request: &SaveFileRequest) -> GsResult<Option<PathBuf>> {
    let filter_str = format_windows_dialog_filter(&request.filters);
    let script = r#"
Add-Type -AssemblyName System.Windows.Forms
$dlg = New-Object System.Windows.Forms.SaveFileDialog
$dlg.FileName = $env:GS_DLG_DEFAULT
$dlg.Filter = $env:GS_DLG_FILTER
if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
    [Console]::Out.WriteLine($dlg.FileName)
}
"#;
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", script])
        .env("GS_DLG_DEFAULT", &request.default_file_name)
        .env("GS_DLG_FILTER", filter_str)
        .output()
        .map_err(|e| GsError::internal(format!("failed to invoke Windows save dialog: {e}")))?;

    if !output.status.success() {
        return Ok(None);
    }
    let selected = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if selected.is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(selected)))
    }
}

#[cfg(target_os = "macos")]
fn pick_files_macos(request: &PickFilesRequest) -> GsResult<Option<Vec<PathBuf>>> {
    let script = if request.directory {
        "POSIX path of (choose folder)"
    } else if request.multiple {
        "set fs to (choose file with multiple selections allowed)\nset out to \"\"\nrepeat with f in fs\nset out to out & (POSIX path of f) & linefeed\nend repeat\nreturn out"
    } else {
        "POSIX path of (choose file)"
    };
    let output = Command::new("osascript")
        .args(["-e", script])
        .output()
        .map_err(|e| GsError::internal(format!("failed to invoke macOS dialog: {e}")))?;
    if !output.status.success() {
        return Ok(None);
    }
    let paths: Vec<PathBuf> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect();
    if paths.is_empty() {
        Ok(None)
    } else {
        Ok(Some(paths))
    }
}

#[cfg(target_os = "macos")]
fn pick_save_macos(request: &SaveFileRequest) -> GsResult<Option<PathBuf>> {
    let safe_name = request.default_file_name.replace('"', "");
    let script = format!("POSIX path of (choose file name default name \"{safe_name}\")");
    let output = Command::new("osascript")
        .args(["-e", &script])
        .output()
        .map_err(|e| GsError::internal(format!("failed to invoke macOS save dialog: {e}")))?;
    if !output.status.success() {
        return Ok(None);
    }
    let selected = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if selected.is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(selected)))
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn pick_files_linux(request: &PickFilesRequest) -> GsResult<Option<Vec<PathBuf>>> {
    let mut cmd = Command::new("zenity");
    cmd.arg("--file-selection");
    if let Some(ref title) = request.title {
        cmd.arg("--title").arg(title);
    }
    if request.directory {
        cmd.arg("--directory");
    }
    if request.multiple {
        cmd.arg("--multiple").arg("--separator=\n");
    }
    let output = cmd
        .output()
        .map_err(|e| GsError::internal(format!("failed to invoke zenity dialog: {e}")))?;
    if !output.status.success() {
        return Ok(None);
    }
    let paths: Vec<PathBuf> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect();
    if paths.is_empty() {
        Ok(None)
    } else {
        Ok(Some(paths))
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn pick_save_linux(request: &SaveFileRequest) -> GsResult<Option<PathBuf>> {
    let output = Command::new("zenity")
        .args([
            "--file-selection",
            "--save",
            "--confirm-overwrite",
            "--filename",
            &request.default_file_name,
        ])
        .output()
        .map_err(|e| GsError::internal(format!("failed to invoke zenity save dialog: {e}")))?;
    if !output.status.success() {
        return Ok(None);
    }
    let selected = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if selected.is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(selected)))
    }
}
