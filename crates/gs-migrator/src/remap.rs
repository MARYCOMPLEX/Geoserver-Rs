//! Data file path remapping engine (`MIG-12`).
//!
//! Clean-room implementation (`Apache-2.0 OR MIT`, Decision `D-11`) supporting
//! `--remap-path old=new` prefix rewriting across raw filesystem paths, `file:` / `file://`
//! URIs, and relative `data_dir` references, with longest-prefix precedence and full audit logging.

use gs_kernel::{GsError, GsResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One applied path rewrite recorded for transparency in [`crate::MigrationReport`] (`MIG-12`, `MIG-13`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedPathRemapping {
    /// Logical entity name (e.g. `store:topp/states_shapefile` or `logging`).
    pub entity: String,
    /// Parameter/field name whose value was rewritten (e.g. `url`, `database`, `location`).
    pub field: String,
    /// Original value as read from the legacy `data_dir`.
    pub original: String,
    /// Rewritten value after applying prefix remapping.
    pub remapped: String,
}

/// Parse a CLI-style `--remap-path old=new` specification into `(old_prefix, new_prefix)`.
pub fn parse_remap_spec(spec: &str) -> GsResult<(String, String)> {
    let Some((old, new)) = spec.split_once('=') else {
        return Err(GsError::invalid_param(
            "remap-path",
            format!("expected 'old=new' format, got '{spec}'"),
        ));
    };
    let old = old.trim();
    let new = new.trim();
    if old.is_empty() {
        return Err(GsError::invalid_param(
            "remap-path",
            "source path prefix in 'old=new' must not be empty",
        ));
    }
    if new.is_empty() {
        return Err(GsError::invalid_param(
            "remap-path",
            "target path prefix in 'old=new' must not be empty",
        ));
    }
    Ok((old.to_owned(), new.to_owned()))
}

/// Deterministic longest-prefix path remapper (`MIG-12`).
#[derive(Debug, Clone, Default)]
pub struct PathRemapper {
    /// Sorted descending by normalized source prefix length so more specific rules win.
    rules: Vec<(String, String)>,
}

impl PathRemapper {
    /// Build a [`PathRemapper`] from a `BTreeMap<old_prefix, new_prefix>`.
    #[must_use]
    pub fn from_map(map: &BTreeMap<String, String>) -> Self {
        let mut rules: Vec<(String, String)> = map
            .iter()
            .filter(|(k, _)| !k.trim().is_empty())
            .map(|(k, v)| (normalize_slashes(k.trim()), v.trim().to_owned()))
            .collect();
        // Longest source prefix first; lexicographical tie-breaker for determinism.
        rules.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        Self { rules }
    }

    /// Returns true if no remapping rules are configured.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Attempt to remap a path or `file:` / `file://` URL string.
    ///
    /// Returns `Some(remapped)` when a rule matched and changed the path, or `None` if unchanged.
    #[must_use]
    pub fn remap(&self, raw: &str) -> Option<String> {
        if self.rules.is_empty() {
            return None;
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }

        // Split off any `file:///` / `file://` / `file:` scheme so both URL-level and path-level
        // remapping rules work seamlessly.
        let (scheme_prefix, body) = split_file_scheme(trimmed);

        // First try matching directly against the full input (e.g. rule `file:data=file:/mnt/data`).
        if let Some(rewritten) = self.match_and_replace(trimmed) {
            if rewritten != trimmed {
                return Some(rewritten);
            }
        }

        // Next try matching against the path portion inside a `file:` URI.
        if !scheme_prefix.is_empty() {
            if let Some(rewritten_body) = self.match_and_replace(body) {
                let combined = format!("{scheme_prefix}{rewritten_body}");
                if combined != trimmed {
                    return Some(combined);
                }
            }
        }

        None
    }

    /// Remap `raw` in place and append an [`AppliedPathRemapping`] record when modified.
    pub fn remap_and_record(
        &self,
        entity: &str,
        field: &str,
        raw: &str,
        log: &mut Vec<AppliedPathRemapping>,
    ) -> String {
        if let Some(remapped) = self.remap(raw) {
            log.push(AppliedPathRemapping {
                entity: entity.to_owned(),
                field: field.to_owned(),
                original: raw.to_owned(),
                remapped: remapped.clone(),
            });
            remapped
        } else {
            raw.to_owned()
        }
    }

    fn match_and_replace(&self, candidate: &str) -> Option<String> {
        let norm_candidate = normalize_slashes(candidate);
        for (old_norm, new_target) in &self.rules {
            let old_trimmed = old_norm.trim_end_matches('/');
            if old_trimmed.is_empty() {
                continue;
            }
            if let Some(rest) = strip_path_prefix(&norm_candidate, old_trimmed) {
                let new_trimmed = new_target.trim_end_matches(['/', '\\']);
                let sep = if new_target.contains('\\') && !new_target.contains('/') {
                    '\\'
                } else {
                    '/'
                };
                if rest.is_empty() {
                    return Some(new_target.clone());
                }
                let rest_formatted = if sep == '\\' {
                    rest.replace('/', "\\")
                } else {
                    rest.to_owned()
                };
                let rest_clean = rest_formatted.trim_start_matches(['/', '\\']);
                return Some(format!("{new_trimmed}{sep}{rest_clean}"));
            }
        }
        None
    }
}

fn normalize_slashes(s: &str) -> String {
    s.replace('\\', "/")
}

/// Match `prefix` on a path boundary (`exact` or followed by `/`) to prevent `/data` matching `/database`.
fn strip_path_prefix<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if !path.starts_with(prefix) {
        return None;
    }
    let rest = &path[prefix.len()..];
    if rest.is_empty() || rest.starts_with('/') {
        Some(rest)
    } else {
        None
    }
}

fn split_file_scheme(s: &str) -> (&str, &str) {
    if let Some(rest) = s.strip_prefix("file:///") {
        // Keep leading slash for POSIX paths (e.g. `file:///var/gis` -> `file://` + `/var/gis`)
        // unless it looks like a Windows drive letter (`file:///C:/gis` -> `file:///` + `C:/gis`).
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            ("file:///", rest)
        } else {
            ("file://", &s["file://".len()..])
        }
    } else if let Some(rest) = s.strip_prefix("file://") {
        ("file://", rest)
    } else if let Some(rest) = s.strip_prefix("file:") {
        ("file:", rest)
    } else {
        ("", s)
    }
}

/// Heuristic check whether a store connection parameter key typically stores a filesystem path/URI.
#[must_use]
pub fn is_path_like_param(key: &str, value: &str) -> bool {
    let lower_key = key.to_ascii_lowercase();
    if matches!(
        lower_key.as_str(),
        "url" | "file" | "directory" | "path" | "location" | "shapefile" | "geopackage"
    ) {
        return !value.starts_with("http://")
            && !value.starts_with("https://")
            && !value.starts_with("jdbc:");
    }
    if lower_key == "database" {
        // GeoPackage/SQLite database parameters often contain file paths or `.gpkg`/`.sqlite` extensions.
        return value.contains('/')
            || value.contains('\\')
            || value.ends_with(".gpkg")
            || value.ends_with(".sqlite")
            || value.ends_with(".db")
            || value.starts_with("file:");
    }
    false
}
