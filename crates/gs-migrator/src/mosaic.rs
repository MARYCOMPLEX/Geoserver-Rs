//! Clean-room parser for legacy ImageMosaic `.properties` configurations (`MIG-09`, `LIC-17`).
//!
//! Public format basis (`LIC-17`, Decision `D-11`, `Apache-2.0 OR MIT`):
//! - Documented ImageMosaic coverage store directory conventions:
//!   - `<mosaic_name>.properties` (Envelope2D, Levels, LevelsNum, LocationAttribute, AbsolutePath,
//!     Caching, Heterogeneous, HeterogeneousCRS, ExpandToRGB, FootprintBehavior, SortBy, TimeAttribute,
//!     ElevationAttribute, SuggestedSPI)
//!   - `indexer.properties` (Schema, PropertyCollectors, TimeAttribute, ElevationAttribute,
//!     AdditionalDomainAttributes, Wildcard, Recursive, CanBeEmpty, UseExistingSchema)
//!   - `timeregex.properties` / `elevationregex.properties` (`regex=...`, `format=...`)
//!   - `datastore.properties` (granule index PostGIS/Shapefile store connection properties)

use crate::crypto::{
    detect_password_scheme, is_secret_param_key, migrate_store_secret, MasterPasswordPromptContext,
    MasterPasswordProvider, SecretMigrationOutcome,
};
use crate::remap::{is_path_like_param, AppliedPathRemapping, PathRemapper};
use crate::security::parse_java_properties;
use crate::xml_util::{read_bounded_utf8, relative_display};
use crate::{MigrationFinding, MigrationSeverity};
use gs_kernel::{BBox2D, MasterKey, SecretString};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Parsed regex collector from `timeregex.properties` or `elevationregex.properties` (`MIG-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MosaicRegexCollector {
    pub collector_name: String,
    pub regex: String,
    pub format: Option<String>,
}

/// Structured ImageMosaic configuration converted for GeoServer-RS mosaic stores (`MIG-09`, `MOS-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MigratedMosaicConfig {
    pub workspace_name: String,
    pub store_name: String,
    pub mosaic_name: String,
    /// Remapped directory path containing mosaic granules/index.
    pub mosaic_dir: String,
    pub location_attribute: String,
    pub absolute_path: bool,
    pub caching: bool,
    pub heterogeneous: bool,
    pub heterogeneous_crs: bool,
    pub expand_to_rgb: bool,
    pub footprint_behavior: Option<String>,
    pub sort_by: Option<String>,
    pub levels_num: Option<u32>,
    pub levels: Vec<(f64, f64)>,
    pub envelope: Option<BBox2D>,
    pub time_attribute: Option<String>,
    pub elevation_attribute: Option<String>,
    pub additional_domain_attributes: Vec<String>,
    pub schema: Option<String>,
    pub wildcard: Option<String>,
    pub recursive: bool,
    pub property_collectors: Vec<String>,
    pub regex_collectors: Vec<MosaicRegexCollector>,
    pub index_datastore_params: BTreeMap<String, String>,
    pub extra_properties: BTreeMap<String, String>,
}

/// Inspect a mosaic directory referenced by a `coveragestore.xml` `<url>` and parse its `.properties` files.
#[allow(clippy::too_many_arguments)]
pub fn parse_mosaic_dir(
    data_dir: &Path,
    mosaic_dir: &Path,
    workspace_name: &str,
    store_name: &str,
    remapper: &PathRemapper,
    remapped_log: &mut Vec<AppliedPathRemapping>,
    legacy_master_password: &mut Option<SecretString>,
    master_password_provider: Option<&dyn MasterPasswordProvider>,
    keystore_path: Option<&Path>,
    target_master_key: Option<&MasterKey>,
    dry_run: bool,
    findings: &mut Vec<MigrationFinding>,
) -> Option<MigratedMosaicConfig> {
    if !mosaic_dir.is_dir() {
        return None;
    }

    let entity = format!("mosaic:{workspace_name}/{store_name}");
    let mut main_props: BTreeMap<String, String> = BTreeMap::new();
    let mut indexer_props: BTreeMap<String, String> = BTreeMap::new();
    let mut datastore_props: BTreeMap<String, String> = BTreeMap::new();
    let mut regex_collectors: Vec<MosaicRegexCollector> = Vec::new();
    let mut detected_mosaic_name = store_name.to_owned();

    let mut prop_files: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(mosaic_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("properties"))
            {
                prop_files.push(p);
            }
        }
    }
    prop_files.sort();

    if prop_files.is_empty() {
        findings.push(MigrationFinding {
            severity: MigrationSeverity::Warning,
            source_path: relative_display(data_dir, mosaic_dir),
            entity,
            message: "ImageMosaic directory contains no .properties configuration files".to_owned(),
        });
        return None;
    }

    for p in prop_files {
        let fname = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned();
        let lower = fname.to_ascii_lowercase();
        let rel = relative_display(data_dir, &p);
        let content = match read_bounded_utf8(&p) {
            Ok(c) => c,
            Err(err) => {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Warning,
                    source_path: rel,
                    entity: entity.clone(),
                    message: format!("failed to read mosaic properties '{fname}': {err}"),
                });
                continue;
            }
        };
        let pairs = parse_java_properties(&content);

        if lower == "indexer.properties" {
            for (k, v) in pairs {
                indexer_props.insert(k, v);
            }
        } else if lower == "datastore.properties" {
            for (k, v) in pairs {
                let mut val = v;
                if is_path_like_param(&k, &val) {
                    val = remapper.remap_and_record(
                        &entity,
                        &format!("datastore.{k}"),
                        &val,
                        remapped_log,
                    );
                }
                let scheme = detect_password_scheme(&val);
                if is_secret_param_key(&k) || scheme.is_encrypted_secret() {
                    if scheme.is_encrypted_secret() && legacy_master_password.is_none() {
                        if let Some(provider) = master_password_provider {
                            let ctx = MasterPasswordPromptContext {
                                source_data_dir: data_dir.to_path_buf(),
                                entity: entity.clone(),
                                param_key: format!("datastore.{k}"),
                                scheme,
                                keystore_path: keystore_path.map(Path::to_path_buf),
                            };
                            if let Ok(Some(pw)) = provider.provide_master_password(&ctx) {
                                *legacy_master_password = Some(pw);
                            }
                        }
                    }
                    match migrate_store_secret(
                        &val,
                        legacy_master_password.as_ref(),
                        target_master_key,
                        dry_run,
                    ) {
                        SecretMigrationOutcome::Migrated { stored_value, .. } => {
                            val = stored_value;
                        }
                        SecretMigrationOutcome::MissingMasterPassword { scheme } => {
                            findings.push(MigrationFinding {
                                severity: MigrationSeverity::Warning,
                                source_path: rel.clone(),
                                entity: entity.clone(),
                                message: format!(
                                    "ImageMosaic datastore.properties key '{k}' uses legacy '{}' encryption but no master password was provided (R7)",
                                    scheme.prefix()
                                ),
                            });
                            val = gs_kernel::REDACTED_MARKER.to_owned();
                        }
                        SecretMigrationOutcome::DecryptionUnavailable { reason, .. } => {
                            findings.push(MigrationFinding {
                                severity: MigrationSeverity::Warning,
                                source_path: rel.clone(),
                                entity: entity.clone(),
                                message: format!(
                                    "ImageMosaic datastore.properties key '{k}' could not be decrypted: {reason}"
                                ),
                            });
                            val = gs_kernel::REDACTED_MARKER.to_owned();
                        }
                    }
                }
                datastore_props.insert(k, val);
            }
        } else if lower.contains("regex") {
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("regex")
                .to_owned();
            let mut regex_val = None;
            let mut format_val = None;
            for (k, v) in pairs {
                if k.eq_ignore_ascii_case("regex") {
                    regex_val = Some(v);
                } else if k.eq_ignore_ascii_case("format") {
                    format_val = Some(v);
                }
            }
            if let Some(rx) = regex_val {
                // Validate regex syntax cleanly without panicking.
                let pattern = rx.split(',').next().unwrap_or(&rx).trim();
                if let Err(err) = regex::Regex::new(pattern) {
                    findings.push(MigrationFinding {
                        severity: MigrationSeverity::Warning,
                        source_path: rel,
                        entity: entity.clone(),
                        message: format!(
                            "ImageMosaic regex collector '{stem}' has invalid/Java-specific regex '{pattern}': {err}"
                        ),
                    });
                }
                regex_collectors.push(MosaicRegexCollector {
                    collector_name: stem,
                    regex: rx,
                    format: format_val,
                });
            }
        } else {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                detected_mosaic_name = stem.to_owned();
            }
            for (k, v) in pairs {
                main_props.insert(k, v);
            }
        }
    }

    let get_prop = |key: &str| -> Option<String> {
        main_props
            .get(key)
            .or_else(|| indexer_props.get(key))
            .cloned()
    };

    if let Some(name) = get_prop("Name") {
        detected_mosaic_name = name;
    }

    let levels = get_prop("Levels")
        .map(|raw| parse_mosaic_levels(&raw))
        .unwrap_or_default();
    let levels_num = get_prop("LevelsNum")
        .and_then(|v| v.parse::<u32>().ok())
        .or_else(|| u32::try_from(levels.len()).ok().filter(|&n| n > 0));
    let envelope = get_prop("Envelope2D").and_then(|raw| parse_mosaic_envelope(&raw));

    let additional_domain_attributes = get_prop("AdditionalDomainAttributes")
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let property_collectors = get_prop("PropertyCollectors")
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let mut extra_properties = BTreeMap::new();
    let known = [
        "Name",
        "LocationAttribute",
        "AbsolutePath",
        "Caching",
        "Heterogeneous",
        "HeterogeneousCRS",
        "ExpandToRGB",
        "FootprintBehavior",
        "SortBy",
        "Levels",
        "LevelsNum",
        "Envelope2D",
        "TimeAttribute",
        "ElevationAttribute",
        "AdditionalDomainAttributes",
        "Schema",
        "Wildcard",
        "Recursive",
        "PropertyCollectors",
    ];
    for (k, v) in main_props.iter().chain(indexer_props.iter()) {
        if !known.iter().any(|known_k| known_k == k) {
            extra_properties.insert(k.clone(), v.clone());
        }
    }

    let raw_dir = mosaic_dir.to_string_lossy().replace('\\', "/");
    let remapped_dir = remapper.remap_and_record(&entity, "mosaic_dir", &raw_dir, remapped_log);

    Some(MigratedMosaicConfig {
        workspace_name: workspace_name.to_owned(),
        store_name: store_name.to_owned(),
        mosaic_name: detected_mosaic_name,
        mosaic_dir: remapped_dir,
        location_attribute: get_prop("LocationAttribute").unwrap_or_else(|| "location".to_owned()),
        absolute_path: parse_prop_bool(get_prop("AbsolutePath").as_deref()).unwrap_or(false),
        caching: parse_prop_bool(get_prop("Caching").as_deref()).unwrap_or(false),
        heterogeneous: parse_prop_bool(get_prop("Heterogeneous").as_deref()).unwrap_or(false),
        heterogeneous_crs: parse_prop_bool(get_prop("HeterogeneousCRS").as_deref())
            .unwrap_or(false),
        expand_to_rgb: parse_prop_bool(get_prop("ExpandToRGB").as_deref()).unwrap_or(false),
        footprint_behavior: get_prop("FootprintBehavior"),
        sort_by: get_prop("SortBy"),
        levels_num,
        levels,
        envelope,
        time_attribute: get_prop("TimeAttribute"),
        elevation_attribute: get_prop("ElevationAttribute"),
        additional_domain_attributes,
        schema: get_prop("Schema"),
        wildcard: get_prop("Wildcard"),
        recursive: parse_prop_bool(get_prop("Recursive").as_deref()).unwrap_or(true),
        property_collectors,
        regex_collectors,
        index_datastore_params: datastore_props,
        extra_properties,
    })
}

fn parse_prop_bool(raw: Option<&str>) -> Option<bool> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Some(true),
        "false" | "0" | "no" => Some(false),
        _ => None,
    }
}

/// Parse ImageMosaic `Levels=0.01,0.01 0.02,0.02 ...` into `(res_x, res_y)` pairs.
fn parse_mosaic_levels(raw: &str) -> Vec<(f64, f64)> {
    raw.split_whitespace()
        .filter_map(|pair| {
            let (x, y) = pair.split_once(',')?;
            let rx = x.trim().parse::<f64>().ok()?;
            let ry = y.trim().parse::<f64>().ok()?;
            Some((rx, ry))
        })
        .collect()
}

/// Parse ImageMosaic `Envelope2D=minx,miny maxx,maxy` into [`BBox2D`].
fn parse_mosaic_envelope(raw: &str) -> Option<BBox2D> {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() < 2 {
        return None;
    }
    let (minx_s, miny_s) = parts[0].split_once(',')?;
    let (maxx_s, maxy_s) = parts[1].split_once(',')?;
    let min_x = minx_s.trim().parse::<f64>().ok()?;
    let min_y = miny_s.trim().parse::<f64>().ok()?;
    let max_x = maxx_s.trim().parse::<f64>().ok()?;
    let max_y = maxy_s.trim().parse::<f64>().ok()?;
    BBox2D::new(min_x, min_y, max_x, max_y)
}

/// Resolve an ImageMosaic store `<url>` relative to `data_dir` (stripping `file:` schemes).
///
/// Legacy GeoServer ImageMosaic `coveragestore.xml` `<url>` values may point either directly to
/// the mosaic directory (e.g. `file:data/mosaics/sentinel`) OR to an index shapefile / file inside
/// that directory (e.g. `file:coverages/mosaic_sample/mosaic.shp`). When the resolved path refers
/// to an index file rather than a directory, its parent directory is returned so
/// [`parse_mosaic_dir`] discovers the mosaic's `.properties` and raster granules.
#[must_use]
pub fn resolve_mosaic_path(data_dir: &Path, raw_url: &str) -> Option<PathBuf> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("s3://")
        || trimmed.starts_with("gs://")
    {
        return None;
    }
    let stripped = strip_file_scheme(trimmed);
    let candidate = Path::new(&stripped);
    let resolved =
        if candidate.is_absolute() || stripped.starts_with('/') || stripped.starts_with('\\') {
            candidate.to_path_buf()
        } else {
            data_dir.join(candidate)
        };

    if resolved.is_dir() {
        return Some(resolved);
    }
    let looks_like_index_file = resolved.is_file()
        || resolved
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "shp" | "properties" | "tif" | "tiff" | "xml" | "json"
                )
            });
    if looks_like_index_file {
        if let Some(parent) = resolved.parent() {
            if !parent.as_os_str().is_empty() {
                return Some(parent.to_path_buf());
            }
        }
    }
    Some(resolved)
}

fn strip_file_scheme(trimmed: &str) -> String {
    let (had_scheme, body) = if let Some(rest) = trimmed.strip_prefix("file:///") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            (true, rest)
        } else {
            (true, &trimmed["file://".len()..])
        }
    } else if let Some(rest) = trimmed.strip_prefix("file://localhost/") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            (true, rest)
        } else {
            (true, &trimmed["file://localhost".len()..])
        }
    } else if let Some(rest) = trimmed.strip_prefix("file://") {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix("file:") {
        (true, rest)
    } else {
        (false, trimmed)
    };
    if had_scheme {
        percent_decode_uri_path(body)
    } else {
        body.to_owned()
    }
}

fn percent_decode_uri_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}
