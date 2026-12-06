//! Build script for `gs-server` (`REPO-11`, `REPO-17`, `OFF-01`).
//!
//! Detects embedded frontend (`ui/dist`) and offline cartographic assets (`assets/`),
//! registers custom `rustc-check-cfg` flags, and injects reproducible build metadata
//! (git SHA, build timestamp, target triple, profile).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(gs_has_ui_dist)");
    println!("cargo::rustc-check-cfg=cfg(gs_has_assets)");

    let manifest_dir = PathBuf::from(
        env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set by Cargo"),
    );
    let workspace_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .unwrap_or(&manifest_dir)
        .to_path_buf();

    // Detect prebuilt frontend bundle (`ui/dist/index.html`)
    let ui_dist = workspace_root.join("ui").join("dist");
    println!("cargo::rerun-if-changed={}", ui_dist.display());
    if ui_dist.join("index.html").is_file() {
        println!("cargo::rustc-cfg=gs_has_ui_dist");
    } else {
        println!(
            "cargo::warning=ui/dist/index.html not found at {}; compiling gs-server with graceful offline UI fallback page (run `pnpm --dir ui build` to embed Web UI)",
            ui_dist.display()
        );
    }

    // Detect offline cartographic assets (`assets/`)
    let assets_dir = workspace_root.join("assets");
    for sub in ["basemap", "crs", "fonts", "icons"] {
        let p = assets_dir.join(sub);
        println!("cargo::rerun-if-changed={}", p.display());
    }
    if assets_dir
        .join("basemap")
        .join("basemap_style.json")
        .is_file()
        && assets_dir.join("crs").join("epsg_registry.json").is_file()
        && assets_dir.join("icons").join("manifest.json").is_file()
    {
        println!("cargo::rustc-cfg=gs_has_assets");
    } else {
        println!(
            "cargo::warning=offline assets directory incomplete at {}; falling back to minimal built-in metadata",
            assets_dir.display()
        );
    }

    // Re-run when git HEAD changes
    let git_head = workspace_root.join(".git").join("HEAD");
    if git_head.is_file() {
        println!("cargo::rerun-if-changed={}", git_head.display());
        if let Ok(head_contents) = fs::read_to_string(&git_head) {
            if let Some(ref_path) = head_contents.trim().strip_prefix("ref: ") {
                let resolved_ref = workspace_root.join(".git").join(ref_path);
                if resolved_ref.is_file() {
                    println!("cargo::rerun-if-changed={}", resolved_ref.display());
                }
            }
        }
    }

    // Inject build metadata (`REPO-17`, `REPO-22`)
    let git_sha = detect_git_sha(&workspace_root).unwrap_or_else(|| "unknown".to_owned());
    println!("cargo::rustc-env=GS_BUILD_GIT_SHA={git_sha}");

    let build_timestamp = env::var("SOURCE_DATE_EPOCH")
        .ok()
        .map(|epoch| format!("epoch:{epoch}"))
        .unwrap_or_else(|| "reproducible-build".to_owned());
    println!("cargo::rustc-env=GS_BUILD_TIMESTAMP={build_timestamp}");

    let target = env::var("TARGET").unwrap_or_else(|_| "unknown".to_owned());
    let profile = env::var("PROFILE").unwrap_or_else(|_| "unknown".to_owned());
    println!("cargo::rustc-env=GS_BUILD_TARGET={target}");
    println!("cargo::rustc-env=GS_BUILD_PROFILE={profile}");
}

fn detect_git_sha(workspace_root: &Path) -> Option<String> {
    if let Ok(sha) = env::var("GEOSERVER_RS_GIT_SHA") {
        let trimmed = sha.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }

    // Fast path: inspect .git/HEAD directly without spawning subprocesses when possible
    let git_dir = workspace_root.join(".git");
    if let Ok(head) = fs::read_to_string(git_dir.join("HEAD")) {
        let head = head.trim();
        if let Some(ref_name) = head.strip_prefix("ref: ") {
            if let Ok(full_sha) = fs::read_to_string(git_dir.join(ref_name)) {
                let s = full_sha.trim();
                if s.len() >= 7 {
                    return Some(s[..7].to_owned());
                }
            }
        } else if head.len() >= 7 && head.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(head[..7].to_owned());
        }
    }

    // Fallback: invoke `git rev-parse --short HEAD`
    Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .current_dir(workspace_root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}
