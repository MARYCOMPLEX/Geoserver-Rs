//! Parser DoS & upload guardrail helpers (`SEC-06`, `SEC-07`, `SEC-09`).

use gs_kernel::{GsError, GsResult};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

/// Centralized payload parsing and upload size/depth limits (`SEC-06`, `SEC-07`, `SEC-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParserLimitsConfig {
    pub max_xml_bytes: usize,
    pub max_xml_depth: usize,
    pub max_json_bytes: usize,
    pub max_json_depth: usize,
    pub max_upload_bytes: u64,
    pub allowed_upload_extensions: BTreeSet<String>,
}

impl Default for ParserLimitsConfig {
    fn default() -> Self {
        let exts = [
            "gpkg", "geojson", "json", "fgb", "parquet", "tif", "tiff", "pmtiles", "mbtiles",
            "zip", "csv", "sld", "svg", "png", "jpg", "jpeg",
        ]
        .into_iter()
        .map(ToOwned::to_owned)
        .collect();
        Self {
            max_xml_bytes: 10 * 1024 * 1024,
            max_xml_depth: 64,
            max_json_bytes: 10 * 1024 * 1024,
            max_json_depth: 64,
            max_upload_bytes: 512 * 1024 * 1024,
            allowed_upload_extensions: exts,
        }
    }
}

/// Reject oversized XML documents or XML containing `<!DOCTYPE` / `<!ENTITY` declarations (`SEC-06`).
pub fn validate_xml_payload_safe(payload: &[u8], max_bytes: usize) -> GsResult<()> {
    if payload.len() > max_bytes {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: max_bytes as u64,
        });
    }
    let upper = String::from_utf8_lossy(payload).to_ascii_uppercase();
    if upper.contains("<!DOCTYPE") || upper.contains("<!ENTITY") {
        return Err(GsError::Security {
            message: "XML DOCTYPE and external ENTITY declarations are forbidden (XXE protection)"
                .to_owned(),
        });
    }
    Ok(())
}

/// Validate that a parsed JSON value does not exceed `max_depth` nesting levels (`SEC-07`).
pub fn validate_json_depth(value: &Value, max_depth: usize) -> GsResult<()> {
    fn check(v: &Value, depth: usize, max_depth: usize) -> GsResult<()> {
        if depth > max_depth {
            return Err(GsError::Validation {
                message: format!("JSON payload exceeds maximum nesting depth ({max_depth})"),
                locator: None,
            });
        }
        match v {
            Value::Array(items) => {
                for item in items {
                    check(item, depth + 1, max_depth)?;
                }
            }
            Value::Object(map) => {
                for val in map.values() {
                    check(val, depth + 1, max_depth)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    check(value, 0, max_depth)
}

/// Validate upload filename extension and byte size against [`ParserLimitsConfig`] (`SEC-09`).
pub fn validate_upload_metadata(
    filename: &str,
    size_bytes: u64,
    limits: &ParserLimitsConfig,
) -> GsResult<()> {
    if size_bytes > limits.max_upload_bytes {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: limits.max_upload_bytes,
        });
    }
    if filename.trim().is_empty()
        || filename.contains('\0')
        || filename.contains("..")
        || filename.contains('/')
        || filename.contains('\\')
    {
        return Err(GsError::Security {
            message: "invalid upload filename".to_owned(),
        });
    }
    let ext = filename
        .rsplit('.')
        .next()
        .filter(|_| filename.contains('.'))
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !limits.allowed_upload_extensions.contains(&ext) {
        return Err(GsError::Security {
            message: format!("upload file extension '.{ext}' is not allowed"),
        });
    }
    Ok(())
}
