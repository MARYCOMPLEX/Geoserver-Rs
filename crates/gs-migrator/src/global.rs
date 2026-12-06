//! Clean-room parser for legacy global, logging, and OWS service configuration XML files (`MIG-01`, `LIC-17`).
//!
//! Public format basis (`LIC-17`, Decision `D-11`, `Apache-2.0 OR MIT`):
//! - Documented legacy GeoServer `data_dir` root XML files:
//!   - `global.xml` (`<global>` with `<settings>`, `<contact>`, `<jai>`, `<coverageAccess>`)
//!   - `logging.xml` (`<logging>` with `<level>`, `<location>`, `<stdOutLogging>`)
//!   - `wms.xml` (`<wms>`), `wfs.xml` (`<wfs>`), `wcs.xml` (`<wcs>`), `wmts.xml` (`<wmts>`)
//!   - Workspace-level overrides `workspaces/<ws>/{settings,wms,wfs,wcs,wmts}.xml`
//! - Unsupported legacy services (`csw.xml`, `wps.xml`, WCS 1.x versions) are reported explicitly
//!   per Decision `D-14` (`LIC-11`).

use crate::remap::{AppliedPathRemapping, PathRemapper};
use crate::xml_util::{parse_xml_file, relative_display, XmlNode};
use crate::{MigrationFinding, MigrationSeverity};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// Parsed contact metadata from `global.xml` `<settings><contact>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactSettings {
    pub organization: Option<String>,
    pub person: Option<String>,
    pub position: Option<String>,
    pub email: Option<String>,
    pub voice: Option<String>,
    pub facsimile: Option<String>,
    pub address: Option<String>,
    pub address_type: Option<String>,
    pub city: Option<String>,
    pub state: Option<String>,
    pub postal_code: Option<String>,
    pub country: Option<String>,
}

/// Parsed global server settings from `global.xml` (`CFG-10`, `MIG-01`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalSettings {
    pub title: Option<String>,
    pub charset: String,
    pub num_decimals: u32,
    pub online_resource: Option<String>,
    pub proxy_base_url: Option<String>,
    pub use_headers_proxy_url: bool,
    pub verbose: bool,
    pub verbose_exceptions: bool,
    pub global_services: bool,
    pub update_sequence: u64,
    pub feature_type_cache_size: Option<u64>,
    pub xml_external_entities_enabled: bool,
    pub contact: ContactSettings,
}

/// Parsed logging configuration from `logging.xml` (`MIG-01`, `OBS-01`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoggingConfig {
    /// Original legacy logging profile name (e.g. `DEFAULT_LOGGING.properties`).
    pub legacy_profile: String,
    /// Mapped GeoServer-RS `tracing` filter level (`error`, `warn`, `info`, `debug`, `trace`).
    pub mapped_level: String,
    /// Log file location (with path remapping applied if applicable).
    pub location: Option<String>,
    /// Whether stdout logging is enabled.
    pub stdout_logging: bool,
}

/// Supported OGC service configuration kinds (`MIG-01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ServiceKind {
    Wms,
    Wfs,
    Wcs,
    Wmts,
}

impl ServiceKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Wms => "WMS",
            Self::Wfs => "WFS",
            Self::Wcs => "WCS",
            Self::Wmts => "WMTS",
        }
    }
}

/// Migrated OWS service configuration (global or workspace-scoped override, `CAT-15`, `MIG-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MigratedServiceConfig {
    /// `None` for global service config; `Some(workspace_name)` for workspace-level override.
    pub workspace_name: Option<String>,
    pub service: ServiceKind,
    pub enabled: bool,
    pub name: Option<String>,
    pub title: Option<String>,
    pub abstract_text: Option<String>,
    pub maintainer: Option<String>,
    pub fees: Option<String>,
    pub access_constraints: Option<String>,
    pub online_resource: Option<String>,
    pub cite_compliant: bool,
    pub versions: Vec<String>,
    pub keywords: Vec<String>,
    /// Service-specific settings preserved as structured JSON (e.g. WMS limits, WFS `serviceLevel`, WCS `overviewPolicy`).
    pub settings: BTreeMap<String, Value>,
}

/// Parse `global.xml` at the root of `data_dir` if present (`MIG-01`).
pub fn parse_global_xml(
    data_dir: &Path,
    findings: &mut Vec<MigrationFinding>,
) -> Option<GlobalSettings> {
    let path = data_dir.join("global.xml");
    if !path.is_file() {
        return None;
    }
    let rel = relative_display(data_dir, &path);
    let root = match parse_xml_file(&path) {
        Ok(n) => n,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel,
                entity: "global".to_owned(),
                message: format!("failed to parse global.xml: {err}"),
            });
            return None;
        }
    };

    let settings_node = root.child("settings").unwrap_or(&root);
    let contact_node = settings_node.child("contact");

    let contact = contact_node
        .map(|c| ContactSettings {
            organization: c.child_text("contactOrganization"),
            person: c.child_text("contactPerson"),
            position: c.child_text("contactPosition"),
            email: c.child_text("contactEmail"),
            voice: c.child_text("contactVoice"),
            facsimile: c.child_text("contactFacsimile"),
            address: c.child_text("address"),
            address_type: c.child_text("addressType"),
            city: c.child_text("addressCity"),
            state: c.child_text("addressState"),
            postal_code: c.child_text("addressPostalCode"),
            country: c.child_text("addressCountry"),
        })
        .unwrap_or_default();

    let xxe_enabled = root
        .child_bool("xmlExternalEntitiesEnabled")
        .unwrap_or(false);
    if xxe_enabled {
        findings.push(MigrationFinding {
            severity: MigrationSeverity::Warning,
            source_path: rel.clone(),
            entity: "global".to_owned(),
            message: "xmlExternalEntitiesEnabled=true in global.xml is ignored; GeoServer-RS enforces XXE-disabled XML parsing (SEC-06)".to_owned(),
        });
    }

    if root.child("jai").is_some() {
        findings.push(MigrationFinding {
            severity: MigrationSeverity::Info,
            source_path: rel,
            entity: "global.jai".to_owned(),
            message: "JVM/JAI imaging parameters in global.xml are ignored; GeoServer-RS uses native Rust rendering & memory budgets".to_owned(),
        });
    }

    let charset = settings_node
        .child_text("charset")
        .unwrap_or_else(|| "UTF-8".to_owned());
    let num_decimals = settings_node
        .child_u64("numDecimals")
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(8);

    Some(GlobalSettings {
        title: settings_node.child_text("title"),
        charset,
        num_decimals,
        online_resource: settings_node.child_text("onlineResource"),
        proxy_base_url: settings_node.child_text("proxyBaseUrl"),
        use_headers_proxy_url: settings_node
            .child_bool("useHeadersProxyURL")
            .unwrap_or(false),
        verbose: settings_node.child_bool("verbose").unwrap_or(false),
        verbose_exceptions: settings_node
            .child_bool("verboseExceptions")
            .unwrap_or(false),
        global_services: root.child_bool("globalServices").unwrap_or(true),
        update_sequence: root.child_u64("updateSequence").unwrap_or(0),
        feature_type_cache_size: root.child_u64("featureTypeCacheSize"),
        xml_external_entities_enabled: xxe_enabled,
        contact,
    })
}

/// Parse `logging.xml` at the root of `data_dir` if present (`MIG-01`).
pub fn parse_logging_xml(
    data_dir: &Path,
    remapper: &PathRemapper,
    remapped_log: &mut Vec<AppliedPathRemapping>,
    findings: &mut Vec<MigrationFinding>,
) -> Option<LoggingConfig> {
    let path = data_dir.join("logging.xml");
    if !path.is_file() {
        return None;
    }
    let rel = relative_display(data_dir, &path);
    let root = match parse_xml_file(&path) {
        Ok(n) => n,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel,
                entity: "logging".to_owned(),
                message: format!("failed to parse logging.xml: {err}"),
            });
            return None;
        }
    };

    let legacy_profile = root
        .child_text("level")
        .unwrap_or_else(|| "DEFAULT_LOGGING".to_owned());
    let mapped_level = map_legacy_logging_profile(&legacy_profile).to_owned();
    let location = root
        .child_text("location")
        .map(|loc| remapper.remap_and_record("logging", "location", &loc, remapped_log));
    let stdout_logging = root.child_bool("stdOutLogging").unwrap_or(true);

    Some(LoggingConfig {
        legacy_profile,
        mapped_level,
        location,
        stdout_logging,
    })
}

/// Map documented legacy GeoServer logging profile names to standard Rust `tracing` levels.
#[must_use]
pub fn map_legacy_logging_profile(profile: &str) -> &'static str {
    let upper = profile.to_ascii_uppercase();
    if upper.contains("QUIET") {
        "error"
    } else if upper.contains("PRODUCTION") {
        "warn"
    } else if upper.contains("VERBOSE") || upper.contains("DEVELOPER") || upper.contains("TRACE") {
        "debug"
    } else {
        "info"
    }
}

/// Parse all OWS service XML files (`wms.xml`, `wfs.xml`, `wcs.xml`, `wmts.xml`) in `dir`,
/// and flag unsupported legacy `csw.xml` / `wps.xml` files (`MIG-01`, `LIC-11`, `D-14`).
pub fn parse_service_configs_in_dir(
    data_dir: &Path,
    dir: &Path,
    workspace_name: Option<&str>,
    remapper: &PathRemapper,
    remapped_log: &mut Vec<AppliedPathRemapping>,
    findings: &mut Vec<MigrationFinding>,
) -> Vec<MigratedServiceConfig> {
    let mut configs = Vec::new();
    let service_files = [
        ("wms.xml", ServiceKind::Wms),
        ("wfs.xml", ServiceKind::Wfs),
        ("wcs.xml", ServiceKind::Wcs),
        ("wmts.xml", ServiceKind::Wmts),
    ];

    for (filename, kind) in service_files {
        let path = dir.join(filename);
        if !path.is_file() {
            continue;
        }
        let rel = relative_display(data_dir, &path);
        let entity = match workspace_name {
            Some(ws) => format!("service:{ws}/{}", kind.as_str()),
            None => format!("service:{}", kind.as_str()),
        };

        let root = match parse_xml_file(&path) {
            Ok(n) => n,
            Err(err) => {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Error,
                    source_path: rel,
                    entity,
                    message: format!("failed to parse {filename}: {err}"),
                });
                continue;
            }
        };

        let cfg = parse_service_node(
            &root,
            kind,
            workspace_name,
            &rel,
            &entity,
            remapper,
            remapped_log,
            findings,
        );
        configs.push(cfg);
    }

    // Explicitly flag deprecated/excluded protocols per Decision D-14 (LIC-11).
    for (unsupported_file, proto_name, replacement) in [
        (
            "csw.xml",
            "CSW 2.0.2",
            "OGC API collection metadata links (Decision D-14)",
        ),
        (
            "wps.xml",
            "WPS 1.0/2.0 (XML)",
            "OGC API - Processes (Decision D-14)",
        ),
    ] {
        let path = dir.join(unsupported_file);
        if path.is_file() {
            let rel = relative_display(data_dir, &path);
            let entity = match workspace_name {
                Some(ws) => format!("service:{ws}/{proto_name}"),
                None => format!("service:{proto_name}"),
            };
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Unsupported,
                source_path: rel,
                entity,
                message: format!(
                    "{proto_name} configuration is not supported in GeoServer-RS; migrate to {replacement}"
                ),
            });
        }
    }

    configs
}

#[allow(clippy::too_many_arguments)]
fn parse_service_node(
    root: &XmlNode,
    kind: ServiceKind,
    workspace_name: Option<&str>,
    rel_path: &str,
    entity: &str,
    remapper: &PathRemapper,
    remapped_log: &mut Vec<AppliedPathRemapping>,
    findings: &mut Vec<MigrationFinding>,
) -> MigratedServiceConfig {
    let versions = extract_versions(root);
    let keywords = root.collect_string_list("keywords");
    let mut settings = BTreeMap::new();

    match kind {
        ServiceKind::Wms => {
            let srs_list = root.collect_string_list("srs");
            if !srs_list.is_empty() {
                settings.insert("limited_srs".to_owned(), serde_json::json!(srs_list));
            }
            if let Some(v) = root.child_bool("bboxForEachCRS") {
                settings.insert("bbox_for_each_crs".to_owned(), Value::Bool(v));
            }
            if let Some(v) = root.child_text("interpolation") {
                settings.insert("interpolation".to_owned(), Value::String(v));
            }
            for (xml_tag, key) in [
                ("maxBuffer", "max_buffer"),
                ("maxRequestMemory", "max_request_memory_kb"),
                ("maxRenderingTime", "max_rendering_time_sec"),
                ("maxRenderingErrors", "max_rendering_errors"),
                (
                    "maxRequestedDimensionValues",
                    "max_requested_dimension_values",
                ),
            ] {
                if let Some(n) = root.child_i64(xml_tag) {
                    settings.insert(key.to_owned(), Value::Number(n.into()));
                }
            }
            if let Some(wm) = root.child("watermark") {
                let enabled = wm.child_bool("enabled").unwrap_or(false);
                let position = wm.child_text("position");
                let transparency = wm.child_i64("transparency");
                let url = wm
                    .child_text("url")
                    .map(|u| remapper.remap_and_record(entity, "watermark.url", &u, remapped_log));
                settings.insert(
                    "watermark".to_owned(),
                    serde_json::json!({
                        "enabled": enabled,
                        "position": position,
                        "transparency": transparency,
                        "url": url,
                    }),
                );
            }
        }
        ServiceKind::Wfs => {
            if let Some(v) = root.child_u64("maxFeatures") {
                settings.insert("max_features".to_owned(), Value::Number(v.into()));
            }
            if let Some(v) = root.child_text("serviceLevel") {
                settings.insert("service_level".to_owned(), Value::String(v));
            }
            for (xml_tag, key) in [
                ("featureBounding", "feature_bounding"),
                ("canonicalSchemaLocation", "canonical_schema_location"),
                ("encodeFeatureMember", "encode_feature_member"),
                ("hitsIgnoreMaxFeatures", "hits_ignore_max_features"),
            ] {
                if let Some(b) = root.child_bool(xml_tag) {
                    settings.insert(key.to_owned(), Value::Bool(b));
                }
            }
        }
        ServiceKind::Wcs => {
            if let Some(v) = root.child_bool("subsamplingEnabled") {
                settings.insert("subsampling_enabled".to_owned(), Value::Bool(v));
            }
            if let Some(v) = root.child_text("overviewPolicy") {
                settings.insert("overview_policy".to_owned(), Value::String(v));
            }
            if let Some(v) = root.child_bool("latLon") {
                settings.insert("lat_lon".to_owned(), Value::Bool(v));
            }
            for (xml_tag, key) in [
                ("maxInputMemory", "max_input_memory_kb"),
                ("maxOutputMemory", "max_output_memory_kb"),
            ] {
                if let Some(n) = root.child_i64(xml_tag) {
                    settings.insert(key.to_owned(), Value::Number(n.into()));
                }
            }
            // Flag legacy WCS 1.x versions per Decision D-14.
            let legacy_wcs1: Vec<&str> = versions
                .iter()
                .map(String::as_str)
                .filter(|v| v.starts_with("1."))
                .collect();
            if !legacy_wcs1.is_empty() {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Unsupported,
                    source_path: rel_path.to_owned(),
                    entity: entity.to_owned(),
                    message: format!(
                        "WCS 1.x versions ({}) are not supported in GeoServer-RS (Decision D-14); WCS 2.0.1 and OGC API - Coverages will be served instead",
                        legacy_wcs1.join(", ")
                    ),
                });
            }
        }
        ServiceKind::Wmts => {
            if let Some(meta) = root.child("metadata") {
                let entries = meta.collect_entries();
                if !entries.is_empty() {
                    settings.insert("metadata".to_owned(), serde_json::json!(entries));
                }
            }
        }
    }

    MigratedServiceConfig {
        workspace_name: workspace_name.map(ToOwned::to_owned),
        service: kind,
        enabled: root.child_bool("enabled").unwrap_or(true),
        name: root.child_text("name"),
        title: root.child_text("title"),
        abstract_text: root.child_text_any(&["abstrct", "abstract"]),
        maintainer: root.child_text("maintainer"),
        fees: root.child_text("fees"),
        access_constraints: root.child_text("accessConstraints"),
        online_resource: root.child_text("onlineResource"),
        cite_compliant: root.child_bool("citeCompliant").unwrap_or(false),
        versions,
        keywords,
        settings,
    }
}

fn extract_versions(root: &XmlNode) -> Vec<String> {
    let Some(versions_node) = root.child("versions") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for child in &versions_node.children {
        if child.name == "version" || child.name == "string" {
            let txt = child.trimmed_text();
            if !txt.is_empty() {
                out.push(txt.to_owned());
            }
        } else if let Some(v) = child.child_text("version") {
            out.push(v);
        }
    }
    out
}
