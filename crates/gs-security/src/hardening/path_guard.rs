//! Local filesystem path allowlist guard preventing traversal and symlink escape (`SEC-08`, `IMP-01`).

use gs_kernel::{GsError, GsResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

/// Configuration for [`LocalPathGuard`] (`SEC-08`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalPathGuardConfig {
    /// Allowed root directories under which zero-copy local paths may reside.
    /// Empty list denies ALL local paths (fail-closed).
    pub allowed_roots: Vec<PathBuf>,
    /// Whether symlinks along the path are permitted (default: `false`).
    pub allow_symlinks: bool,
    /// Optional lowercase file extension whitelist (without leading dot, e.g. `"gpkg"`, `"tif"`, `"shp"`).
    pub allowed_extensions: Option<BTreeSet<String>>,
}

/// Validates local filesystem paths against canonicalized allowed root directories (`SEC-08`, `IMP-01`).
#[derive(Debug, Clone)]
pub struct LocalPathGuard {
    canonical_roots: Vec<PathBuf>,
    configured_roots: Vec<PathBuf>,
    allow_symlinks: bool,
    allowed_extensions: Option<BTreeSet<String>>,
}

impl LocalPathGuard {
    /// Construct a [`LocalPathGuard`], canonicalizing all configured existing root directories.
    pub fn new(config: LocalPathGuardConfig) -> GsResult<Self> {
        let mut canonical_roots = Vec::with_capacity(config.allowed_roots.len());
        let mut configured_roots = Vec::with_capacity(config.allowed_roots.len());
        for root in &config.allowed_roots {
            let canon = std::fs::canonicalize(root).map_err(|e| GsError::Config {
                message: format!(
                    "failed to canonicalize allowed_local_path root '{}': {e}",
                    root.display()
                ),
            })?;
            if !canon.is_dir() {
                return Err(GsError::Config {
                    message: format!(
                        "allowed_local_path root '{}' must be a directory",
                        root.display()
                    ),
                });
            }
            canonical_roots.push(canon);
            configured_roots.push(root.clone());
        }
        let allowed_extensions = config.allowed_extensions.map(|exts| {
            exts.into_iter()
                .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|e| !e.is_empty())
                .collect()
        });
        Ok(Self {
            canonical_roots,
            configured_roots,
            allow_symlinks: config.allow_symlinks,
            allowed_extensions,
        })
    }

    #[must_use]
    pub fn allowed_roots(&self) -> &[PathBuf] {
        &self.canonical_roots
    }

    /// Validate an existing local file or directory path against the allowlist and symlink policy.
    pub fn validate_existing_path(&self, candidate: &Path) -> GsResult<PathBuf> {
        self.check_basic_syntax(candidate)?;
        if self.canonical_roots.is_empty() {
            return Err(GsError::Security {
                message: "local path access is disabled (no allowed_local_paths configured)"
                    .to_owned(),
            });
        }

        if !self.allow_symlinks {
            self.reject_if_symlink_below_root(candidate)?;
        }

        let canonical = std::fs::canonicalize(candidate).map_err(|e| GsError::Security {
            message: format!(
                "local path '{}' cannot be resolved safely: {e}",
                candidate.display()
            ),
        })?;

        self.ensure_within_roots(&canonical)?;
        self.check_extension(&canonical)?;
        Ok(canonical)
    }

    /// Validate a not-yet-existing target path by canonicalizing its deepest existing ancestor.
    pub fn validate_target_path(&self, candidate: &Path) -> GsResult<PathBuf> {
        self.check_basic_syntax(candidate)?;
        if self.canonical_roots.is_empty() {
            return Err(GsError::Security {
                message: "local path access is disabled (no allowed_local_paths configured)"
                    .to_owned(),
            });
        }

        let mut existing = candidate.to_path_buf();
        let mut tail = Vec::new();
        while !existing.exists() {
            let Some(name) = existing.file_name().map(ToOwned::to_owned) else {
                return Err(GsError::Security {
                    message: format!(
                        "local path '{}' has no existing ancestor directory",
                        candidate.display()
                    ),
                });
            };
            tail.push(name);
            if !existing.pop() {
                return Err(GsError::Security {
                    message: format!(
                        "local path '{}' cannot be anchored to an allowed root",
                        candidate.display()
                    ),
                });
            }
        }

        if !self.allow_symlinks {
            self.reject_if_symlink_below_root(&existing)?;
        }

        let mut resolved = std::fs::canonicalize(&existing).map_err(|e| GsError::Security {
            message: format!(
                "failed to canonicalize ancestor directory '{}': {e}",
                existing.display()
            ),
        })?;
        for seg in tail.into_iter().rev() {
            resolved.push(seg);
        }

        self.ensure_within_roots(&resolved)?;
        self.check_extension(&resolved)?;
        Ok(resolved)
    }

    /// Check symlink components strictly below the matching allowed root so OS-level
    /// symlink prefixes above a configured root (such as macOS `/var -> /private/var`
    /// or `/tmp -> /private/tmp`) do not cause false positives while every symlink inside
    /// an allowed root (or outside any allowed root) remains strictly blocked.
    fn reject_if_symlink_below_root(&self, candidate: &Path) -> GsResult<()> {
        let matched_root = self
            .canonical_roots
            .iter()
            .chain(self.configured_roots.iter())
            .filter(|root| candidate.starts_with(root))
            .max_by_key(|root| root.components().count());

        if let Some(root) = matched_root {
            let rel = candidate.strip_prefix(root).unwrap_or(Path::new(""));
            let mut prefix = root.to_path_buf();
            for comp in rel.components() {
                prefix.push(comp);
                if std::fs::symlink_metadata(&prefix)
                    .is_ok_and(|meta| meta.file_type().is_symlink())
                {
                    return Err(GsError::Security {
                        message: format!(
                            "symlink component '{}' is forbidden by local path policy",
                            prefix.display()
                        ),
                    });
                }
            }
            Ok(())
        } else {
            reject_if_symlink_component(candidate)
        }
    }

    fn check_basic_syntax(&self, candidate: &Path) -> GsResult<()> {
        let raw = candidate.to_string_lossy();
        if raw.trim().is_empty() || raw.contains('\0') {
            return Err(GsError::Security {
                message: "local path must be non-empty and contain no NUL bytes".to_owned(),
            });
        }
        for comp in candidate.components() {
            if matches!(comp, Component::ParentDir) {
                return Err(GsError::Security {
                    message: format!(
                        "parent directory traversal ('..') is forbidden in local path '{}'",
                        candidate.display()
                    ),
                });
            }
        }
        Ok(())
    }

    fn ensure_within_roots(&self, canonical: &Path) -> GsResult<()> {
        if self
            .canonical_roots
            .iter()
            .any(|root| canonical.starts_with(root))
        {
            Ok(())
        } else {
            Err(GsError::Security {
                message: format!(
                    "local path '{}' is outside configured allowed_local_paths",
                    canonical.display()
                ),
            })
        }
    }

    fn check_extension(&self, path: &Path) -> GsResult<()> {
        let Some(ref allowed) = self.allowed_extensions else {
            return Ok(());
        };
        if path.is_dir() {
            return Ok(());
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if allowed.contains(&ext) {
            Ok(())
        } else {
            Err(GsError::Security {
                message: format!(
                    "file extension '.{ext}' is not permitted by local path allowlist"
                ),
            })
        }
    }
}

fn reject_if_symlink_component(path: &Path) -> GsResult<()> {
    let mut prefix = PathBuf::new();
    for comp in path.components() {
        prefix.push(comp);
        if std::fs::symlink_metadata(&prefix).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(GsError::Security {
                message: format!(
                    "symlink component '{}' is forbidden by local path policy",
                    prefix.display()
                ),
            });
        }
    }
    Ok(())
}
