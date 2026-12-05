//! Strict identifier, entity name, and resource path validation (`KRN-08`, `PER-16`).

use crate::error::{GsError, GsResult};
use std::path::{Component, Path, PathBuf};

/// Maximum allowed length for catalog entity names (workspaces, stores, layers, styles).
pub const MAX_ENTITY_NAME_LEN: usize = 128;

/// Reserved names that cannot be used as workspace names because they collide with
/// global service paths or administrative routes.
pub const RESERVED_WORKSPACE_NAMES: &[&str] = &[
    "api",
    "ows",
    "wms",
    "wfs",
    "wcs",
    "wmts",
    "gwc",
    "ogc",
    "tiles",
    "tms",
    "schemas",
    "fonts",
    "sprites",
    "assets",
    "static",
    "metrics",
    "healthz",
    "readyz",
    "web",
    "rest",
    "geoserver",
    "default",
    "global",
    "system",
];

/// Validate a generic OGC/XML-safe catalog identifier (NCName-compatible ASCII subset).
///
/// Rules:
/// - Non-empty and at most [`MAX_ENTITY_NAME_LEN`] bytes
/// - Must start with an ASCII letter or underscore
/// - Subsequent characters must be ASCII alphanumeric, `_`, `-`, or `.`
/// - Must not contain `..` or colon `:`
pub fn validate_identifier(kind: &str, name: &str) -> GsResult<()> {
    if name.is_empty() {
        return Err(GsError::Validation {
            message: format!("{kind} name must not be empty"),
            locator: Some("name".to_owned()),
        });
    }
    if name.len() > MAX_ENTITY_NAME_LEN {
        return Err(GsError::Validation {
            message: format!(
                "{kind} name exceeds maximum length of {MAX_ENTITY_NAME_LEN} characters"
            ),
            locator: Some("name".to_owned()),
        });
    }
    let mut chars = name.chars();
    let first = chars.next().expect("checked non-empty");
    if !(first.is_ascii_alphabetic() || first == '_') {
        return Err(GsError::Validation {
            message: format!(
                "{kind} name '{name}' must start with an ASCII letter or underscore"
            ),
            locator: Some("name".to_owned()),
        });
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) {
        return Err(GsError::Validation {
            message: format!(
                "{kind} name '{name}' contains invalid characters (allowed: A-Z, a-z, 0-9, '_', '-', '.')"
            ),
            locator: Some("name".to_owned()),
        });
    }
    if name.contains("..") {
        return Err(GsError::Validation {
            message: format!("{kind} name '{name}' must not contain '..'"),
            locator: Some("name".to_owned()),
        });
    }
    Ok(())
}

/// Validate a Workspace name (identifier rules + reserved keyword check).
pub fn validate_workspace_name(name: &str) -> GsResult<()> {
    validate_identifier("workspace", name)?;
    let lower = name.to_ascii_lowercase();
    if RESERVED_WORKSPACE_NAMES.contains(&lower.as_str()) {
        return Err(GsError::Validation {
            message: format!("workspace name '{name}' is reserved"),
            locator: Some("name".to_owned()),
        });
    }
    Ok(())
}

/// Validate a Store name.
pub fn validate_store_name(name: &str) -> GsResult<()> {
    validate_identifier("store", name)
}

/// Validate a Layer or Resource name.
pub fn validate_layer_name(name: &str) -> GsResult<()> {
    validate_identifier("layer", name)
}

/// Validate a Style name.
pub fn validate_style_name(name: &str) -> GsResult<()> {
    validate_identifier("style", name)
}

/// Validate a LayerGroup name.
pub fn validate_layer_group_name(name: &str) -> GsResult<()> {
    validate_identifier("layer_group", name)
}

/// Validate and normalize a relative resource path ensuring it cannot escape a root directory.
///
/// Rejects absolute paths, Windows drive prefixes, NUL bytes, backslashes disguised as
/// traversal, and parent directory components (`..`).
pub fn validate_safe_relative_path(raw: &str) -> GsResult<PathBuf> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(GsError::Security {
            message: "resource path must be non-empty and contain no NUL bytes".to_owned(),
        });
    }
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') {
        return Err(GsError::Security {
            message: format!("absolute resource path is forbidden: '{raw}'"),
        });
    }
    let mut clean = PathBuf::new();
    for component in Path::new(&normalized).components() {
        match component {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.contains(':') {
                    return Err(GsError::Security {
                        message: format!("drive or stream specifier forbidden in path: '{raw}'"),
                    });
                }
                clean.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(GsError::Security {
                    message: format!("path traversal component forbidden: '{raw}'"),
                });
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(GsError::Security {
            message: "resource path resolves to empty path".to_owned(),
        });
    }
    Ok(clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_workspace_and_layer_names() {
        assert!(validate_workspace_name("natural_earth").is_ok());
        assert!(validate_workspace_name("cn-2026.v1").is_ok());
        assert!(validate_workspace_name("wms").is_err());
        assert!(validate_workspace_name("API").is_err());
        assert!(validate_workspace_name("123bad").is_err());
        assert!(validate_workspace_name("ws:layer").is_err());
        assert!(validate_layer_name("roads_v2").is_ok());
        assert!(validate_layer_name("a..b").is_err());
    }

    #[test]
    fn blocks_path_traversal() {
        assert_eq!(
            validate_safe_relative_path("icons/city.svg").unwrap(),
            PathBuf::from("icons/city.svg")
        );
        assert!(validate_safe_relative_path("../secret.key").is_err());
        assert!(validate_safe_relative_path("icons/../../etc/passwd").is_err());
        assert!(validate_safe_relative_path("/etc/passwd").is_err());
        assert!(validate_safe_relative_path("C:\\Windows\\win.ini").is_err());
        assert!(validate_safe_relative_path("a\\..\\b").is_err());
    }
}
