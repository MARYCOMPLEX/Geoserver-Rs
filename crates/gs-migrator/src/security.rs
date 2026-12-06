//! Clean-room parser for legacy GeoServer security files (`MIG-05`, `MIG-06`, `MIG-07`, `R7`, `LIC-17`).
//!
//! Public format basis (`LIC-17`, Decision `D-11`, `Apache-2.0 OR MIT`):
//! - Standard Java `.properties` syntax (key/value pairs with `=`/`:`, `#`/`!` comments,
//!   backslash continuations and escapes).
//! - Documented GeoServer `security/layers.properties` (`ws.layer.mode=roles`, `mode=HIDE|MIXED|CHALLENGE`).
//! - Documented GeoServer `security/services.properties` (`service.operation=roles`).
//! - Documented GeoServer `security/rest.properties` (`ant_pattern;METHODS=roles`).
//! - Documented GeoServer `security/usergroup/<name>/users.xml` (`<userRegistry>`) and
//!   `security/role/<name>/roles.xml` (`<roleRegistry>`), preserving legacy password prefixes
//!   (`digest1:`, `crypt1:`, `pbe:`, etc.) tagged for transparent Argon2id re-hashing on first login (`R7`).
//! - Optional documented GeoFence `rules.xml` export format (`MIG-07`).

use crate::crypto::{LegacyPasswordHash, LegacyPasswordScheme};
use crate::xml_util::{parse_xml_file, read_bounded_utf8, relative_display};
use crate::{MigrationFinding, MigrationSeverity};
use gs_kernel::{RoleId, RuleId, UserId};
use gs_security::{AccessMode, AclEffect, AclRule, CatalogMode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Migrated user record preserving legacy hashed password for first-login re-hashing (`MIG-05`, `R7`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigratedUser {
    pub id: UserId,
    pub service_name: String,
    pub username: String,
    pub enabled: bool,
    pub password: LegacyPasswordHash,
    pub properties: BTreeMap<String, String>,
    pub roles: Vec<String>,
    pub groups: Vec<String>,
}

/// Migrated user group record from `users.xml` (`MIG-05`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigratedGroup {
    pub service_name: String,
    pub name: String,
    pub enabled: bool,
    pub members: Vec<String>,
    pub roles: Vec<String>,
}

/// Migrated role definition from `roles.xml` (`MIG-05`, `ACL-01`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigratedRole {
    pub id: RoleId,
    pub service_name: String,
    pub name: String,
    pub parent_role: Option<String>,
    pub properties: BTreeMap<String, String>,
}

/// Aggregated security migration output (`MIG-05`..`MIG-07`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MigratedSecurity {
    pub catalog_mode: CatalogMode,
    pub users: Vec<MigratedUser>,
    pub groups: Vec<MigratedGroup>,
    pub roles: Vec<MigratedRole>,
    pub acl_rules: Vec<AclRule>,
}

/// Parse standard Java `.properties` text into ordered `(key, value)` pairs.
///
/// Format basis (`LIC-17`): Java `java.util.Properties` public specification (comments starting
/// with `#` or `!`, backslash line continuation, `=` / `:` / whitespace key-value delimiter,
/// standard `\n`, `\r`, `\t`, `\\`, `\=`, `\:` escapes).
#[must_use]
pub fn parse_java_properties(input: &str) -> Vec<(String, String)> {
    let mut logical_lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut continuing = false;

    for raw_line in input.lines() {
        let line = raw_line.trim_end_matches('\r');
        let slice = if continuing {
            line.trim_start_matches([' ', '\t', '\u{000C}'])
        } else {
            let trimmed = line.trim_start_matches([' ', '\t', '\u{000C}']);
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
                continue;
            }
            trimmed
        };

        // Count trailing backslashes to detect odd-count continuation.
        let trailing_backslashes = slice.chars().rev().take_while(|&c| c == '\\').count();
        if trailing_backslashes % 2 == 1 {
            current.push_str(&slice[..slice.len().saturating_sub(1)]);
            continuing = true;
        } else {
            current.push_str(slice);
            logical_lines.push(std::mem::take(&mut current));
            continuing = false;
        }
    }
    if continuing && !current.is_empty() {
        logical_lines.push(current);
    }

    let mut pairs = Vec::with_capacity(logical_lines.len());
    for line in logical_lines {
        if let Some((k, v)) = split_property_line(&line) {
            let key = unescape_java_property(&k);
            let val = unescape_java_property(&v);
            if !key.is_empty() {
                pairs.push((key, val));
            }
        }
    }
    pairs
}

fn split_property_line(line: &str) -> Option<(String, String)> {
    let mut chars = line.char_indices().peekable();
    let mut escaped = false;
    let mut key_end = None;
    let mut sep_end = None;

    while let Some((idx, ch)) = chars.next() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '=' || ch == ':' {
            key_end = Some(idx);
            sep_end = Some(idx + ch.len_utf8());
            break;
        }
        if ch == ' ' || ch == '\t' || ch == '\u{000C}' {
            key_end = Some(idx);
            // Skip any following whitespace and optional single `=` or `:`.
            let mut next_pos = idx + ch.len_utf8();
            while let Some(&(nidx, nch)) = chars.peek() {
                if nch == ' ' || nch == '\t' || nch == '\u{000C}' {
                    next_pos = nidx + nch.len_utf8();
                    chars.next();
                } else if nch == '=' || nch == ':' {
                    next_pos = nidx + nch.len_utf8();
                    chars.next();
                    break;
                } else {
                    break;
                }
            }
            sep_end = Some(next_pos);
            break;
        }
    }

    match (key_end, sep_end) {
        (Some(ke), Some(se)) => {
            let key = line[..ke].trim_end().to_owned();
            let val = line[se..]
                .trim_start_matches([' ', '\t', '\u{000C}'])
                .to_owned();
            Some((key, val))
        }
        _ => {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some((trimmed.to_owned(), String::new()))
            }
        }
    }
}

fn unescape_java_property(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('f') => out.push('\u{000C}'),
            Some('u') => {
                let mut hex = String::with_capacity(4);
                for _ in 0..4 {
                    if let Some(h) = chars.next() {
                        hex.push(h);
                    }
                }
                if let Ok(code) = u32::from_str_radix(&hex, 16) {
                    if let Some(decoded) = char::from_u32(code) {
                        out.push(decoded);
                        continue;
                    }
                }
                out.push_str("\\u");
                out.push_str(&hex);
            }
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// Parse the full `security/` subtree of a legacy `data_dir` (`MIG-05`, `MIG-06`, `MIG-07`, `R7`).
pub fn parse_security_dir(
    data_dir: &Path,
    findings: &mut Vec<MigrationFinding>,
) -> MigratedSecurity {
    let sec_dir = data_dir.join("security");
    let mut out = MigratedSecurity::default();
    if !sec_dir.is_dir() {
        return out;
    }

    // 1. Parse `security/layers.properties` (also determines global CatalogMode).
    let layers_prop = sec_dir.join("layers.properties");
    if layers_prop.is_file() {
        let (mode, rules) = parse_layers_properties(data_dir, &layers_prop, findings);
        out.catalog_mode = mode;
        out.acl_rules.extend(rules);
    }

    // 2. Parse `security/services.properties`.
    let services_prop = sec_dir.join("services.properties");
    if services_prop.is_file() {
        let rules = parse_services_properties(data_dir, &services_prop, out.catalog_mode, findings);
        out.acl_rules.extend(rules);
    }

    // 3. Parse `security/rest.properties`.
    let rest_prop = sec_dir.join("rest.properties");
    if rest_prop.is_file() {
        let rules = parse_rest_properties(data_dir, &rest_prop, out.catalog_mode, findings);
        out.acl_rules.extend(rules);
    }

    // 4. Parse role services (`security/role/<service>/roles.xml`, plus fallback `security/usergroup/<service>/roles.xml`).
    let mut user_roles: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut group_roles: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for role_file in discover_security_xmls(&sec_dir, "role", "roles.xml") {
        parse_roles_xml(
            data_dir,
            &role_file.path,
            &role_file.service_name,
            &mut out.roles,
            &mut user_roles,
            &mut group_roles,
            findings,
        );
    }
    // Also support collocated `security/usergroup/<service>/roles.xml` when fixtures place both together.
    for role_file in discover_security_xmls(&sec_dir, "usergroup", "roles.xml") {
        parse_roles_xml(
            data_dir,
            &role_file.path,
            &role_file.service_name,
            &mut out.roles,
            &mut user_roles,
            &mut group_roles,
            findings,
        );
    }

    // 5. Parse user/group services (`security/usergroup/<service>/users.xml`).
    for user_file in discover_security_xmls(&sec_dir, "usergroup", "users.xml") {
        parse_users_xml(
            data_dir,
            &user_file.path,
            &user_file.service_name,
            &user_roles,
            &group_roles,
            &mut out.users,
            &mut out.groups,
            findings,
        );
    }

    // 6. Optional GeoFence rules (`MIG-07`): `geofence/rules.xml` or `security/geofence/rules.xml`.
    for candidate in [
        data_dir.join("geofence").join("rules.xml"),
        sec_dir.join("geofence").join("rules.xml"),
    ] {
        if candidate.is_file() {
            let gf_rules =
                parse_geofence_rules_xml(data_dir, &candidate, out.catalog_mode, findings);
            out.acl_rules.extend(gf_rules);
        }
    }

    // Sort ACL rules deterministically by priority.
    out.acl_rules.sort_by_key(|r| r.priority);
    out
}

struct DiscoveredSecurityXml {
    service_name: String,
    path: std::path::PathBuf,
}

fn discover_security_xmls(
    sec_dir: &Path,
    subdir: &str,
    filename: &str,
) -> Vec<DiscoveredSecurityXml> {
    let base = sec_dir.join(subdir);
    let Ok(entries) = std::fs::read_dir(&base) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let target = path.join(filename);
            if target.is_file() {
                let svc = entry.file_name().to_string_lossy().into_owned();
                found.push(DiscoveredSecurityXml {
                    service_name: svc,
                    path: target,
                });
            }
        }
    }
    found.sort_by(|a, b| a.service_name.cmp(&b.service_name));
    found
}

/// Parse `security/layers.properties` into `(CatalogMode, Vec<AclRule>)` (`MIG-06`).
///
/// Format basis (`LIC-17`): documented GeoServer layer access syntax:
/// `mode=HIDE|MIXED|CHALLENGE` and `<workspace>.<layer>.<r|w|a>=<ROLE1>,<ROLE2>,...`.
pub fn parse_layers_properties(
    data_dir: &Path,
    path: &Path,
    findings: &mut Vec<MigrationFinding>,
) -> (CatalogMode, Vec<AclRule>) {
    let rel = relative_display(data_dir, path);
    let content = match read_bounded_utf8(path) {
        Ok(c) => c,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel,
                entity: "security:layers.properties".to_owned(),
                message: format!("failed to read layers.properties: {err}"),
            });
            return (CatalogMode::Hide, Vec::new());
        }
    };

    let pairs = parse_java_properties(&content);
    let mut catalog_mode = CatalogMode::Hide;
    let mut parsed_entries = Vec::new();

    for (key, value) in pairs {
        if key.eq_ignore_ascii_case("mode") {
            match value.trim().to_ascii_uppercase().as_str() {
                "HIDE" => catalog_mode = CatalogMode::Hide,
                "MIXED" => catalog_mode = CatalogMode::Mixed,
                "CHALLENGE" => catalog_mode = CatalogMode::Challenge,
                other => {
                    findings.push(MigrationFinding {
                        severity: MigrationSeverity::Warning,
                        source_path: rel.clone(),
                        entity: "security:layers.properties".to_owned(),
                        message: format!(
                            "unrecognized catalog mode '{other}' in layers.properties; defaulting to HIDE"
                        ),
                    });
                }
            }
            continue;
        }
        parsed_entries.push((key, value));
    }

    let mut rules = Vec::new();
    for (idx, (key, value)) in parsed_entries.into_iter().enumerate() {
        let segments: Vec<&str> = key.split('.').collect();
        let (ws_raw, layer_raw, mode_raw) = match segments.as_slice() {
            [ws, layer, mode] => (*ws, *layer, *mode),
            [ws, mode] => (*ws, "*", *mode),
            _ => {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Warning,
                    source_path: rel.clone(),
                    entity: format!("acl:layers:{key}"),
                    message: format!(
                        "skipping malformed layers.properties rule key '{key}' (expected ws.layer.mode)"
                    ),
                });
                continue;
            }
        };

        let access_mode = match mode_raw.to_ascii_lowercase().as_str() {
            "r" => AccessMode::Read,
            "w" => AccessMode::Write,
            "a" => AccessMode::Admin,
            other => {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Warning,
                    source_path: rel.clone(),
                    entity: format!("acl:layers:{key}"),
                    message: format!(
                        "unknown access mode '{other}' in layers.properties key '{key}'"
                    ),
                });
                continue;
            }
        };

        let workspace_match = (ws_raw != "*").then(|| ws_raw.to_owned());
        let layer_match = (layer_raw != "*").then(|| layer_raw.to_owned());

        // More specific rules get lower priority numbers (evaluated first by CompiledAclIndex).
        let specificity_base = match (&workspace_match, &layer_match) {
            (Some(_), Some(_)) => 100,
            (Some(_), None) => 300,
            (None, Some(_)) => 400,
            (None, None) => 500,
        };
        let base_priority = specificity_base + i32::try_from(idx).unwrap_or(999);

        for role in split_roles(&value) {
            let role_match = (role != "*").then_some(role);
            rules.push(AclRule {
                id: RuleId::new(),
                priority: base_priority,
                effect: AclEffect::Allow,
                role_match,
                user_match: None,
                ip_range: None,
                workspace_match: workspace_match.clone(),
                layer_match: layer_match.clone(),
                service_match: None,
                operation_match: None,
                access_mode,
                catalog_mode,
                cql2_filter: None,
                allowed_attributes: None,
                allowed_area: None,
                allowed_area_crs: None,
            });
        }
    }

    (catalog_mode, rules)
}

/// Parse `security/services.properties` into `Vec<AclRule>` (`MIG-06`, `ACL-03`).
///
/// Format basis (`LIC-17`): documented GeoServer service access syntax `<service>.<operation>=<ROLES>`.
pub fn parse_services_properties(
    data_dir: &Path,
    path: &Path,
    catalog_mode: CatalogMode,
    findings: &mut Vec<MigrationFinding>,
) -> Vec<AclRule> {
    let rel = relative_display(data_dir, path);
    let content = match read_bounded_utf8(path) {
        Ok(c) => c,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel,
                entity: "security:services.properties".to_owned(),
                message: format!("failed to read services.properties: {err}"),
            });
            return Vec::new();
        }
    };

    let mut rules = Vec::new();
    for (idx, (key, value)) in parse_java_properties(&content).into_iter().enumerate() {
        let Some((svc_raw, op_raw)) = key.split_once('.') else {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Warning,
                source_path: rel.clone(),
                entity: format!("acl:services:{key}"),
                message: format!(
                    "skipping malformed services.properties key '{key}' (expected service.operation)"
                ),
            });
            continue;
        };

        let service_match = (svc_raw != "*").then(|| svc_raw.to_ascii_uppercase());
        let operation_match = (op_raw != "*").then(|| op_raw.to_owned());
        let access_mode = if op_raw.eq_ignore_ascii_case("Transaction")
            || op_raw.eq_ignore_ascii_case("LockFeature")
        {
            AccessMode::Write
        } else {
            AccessMode::Read
        };

        let specificity_base = match (&service_match, &operation_match) {
            (Some(_), Some(_)) => 200,
            (Some(_), None) => 350,
            _ => 550,
        };
        let priority = specificity_base + i32::try_from(idx).unwrap_or(999);

        for role in split_roles(&value) {
            let role_match = (role != "*").then_some(role);
            rules.push(AclRule {
                id: RuleId::new(),
                priority,
                effect: AclEffect::Allow,
                role_match,
                user_match: None,
                ip_range: None,
                workspace_match: None,
                layer_match: None,
                service_match: service_match.clone(),
                operation_match: operation_match.clone(),
                access_mode,
                catalog_mode,
                cql2_filter: None,
                allowed_attributes: None,
                allowed_area: None,
                allowed_area_crs: None,
            });
        }
    }
    rules
}

/// Parse `security/rest.properties` into `Vec<AclRule>` (`MIG-06`, `ACL-04`, `LIC-18`).
///
/// Format basis (`LIC-17`): documented GeoServer REST security syntax
/// `<ant_path>;<METHOD1,METHOD2>=<ROLE1,ROLE2>`.
pub fn parse_rest_properties(
    data_dir: &Path,
    path: &Path,
    catalog_mode: CatalogMode,
    findings: &mut Vec<MigrationFinding>,
) -> Vec<AclRule> {
    let rel = relative_display(data_dir, path);
    let content = match read_bounded_utf8(path) {
        Ok(c) => c,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel,
                entity: "security:rest.properties".to_owned(),
                message: format!("failed to read rest.properties: {err}"),
            });
            return Vec::new();
        }
    };

    let pairs = parse_java_properties(&content);
    if !pairs.is_empty() {
        findings.push(MigrationFinding {
            severity: MigrationSeverity::Warning,
            source_path: rel.clone(),
            entity: "security:rest.properties".to_owned(),
            message: "Imported legacy REST ACL patterns; note that GeoServer-RS uses /api/v1/* rather than /geoserver/rest/* (LIC-18) — review path patterns after migration".to_owned(),
        });
    }

    let mut rules = Vec::new();
    for (idx, (key, value)) in pairs.into_iter().enumerate() {
        let (path_pattern, methods_raw) = match key.split_once(';') {
            Some((p, m)) => (p.trim(), m.trim()),
            None => (key.trim(), "GET,POST,PUT,PATCH,DELETE"),
        };

        let methods: Vec<&str> = methods_raw
            .split(',')
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .collect();
        let roles = split_roles(&value);
        let priority = 600 + i32::try_from(idx).unwrap_or(999);

        for method in methods {
            let method_upper = method.to_ascii_uppercase();
            let access_mode = match method_upper.as_str() {
                "GET" | "HEAD" | "OPTIONS" => AccessMode::Read,
                _ => AccessMode::Admin,
            };
            for role in &roles {
                let role_match = (role != "*").then(|| role.clone());
                rules.push(AclRule {
                    id: RuleId::new(),
                    priority,
                    effect: AclEffect::Allow,
                    role_match,
                    user_match: None,
                    ip_range: None,
                    workspace_match: None,
                    layer_match: None,
                    service_match: Some("REST".to_owned()),
                    operation_match: Some(format!("{method_upper}:{path_pattern}")),
                    access_mode,
                    catalog_mode,
                    cql2_filter: None,
                    allowed_attributes: None,
                    allowed_area: None,
                    allowed_area_crs: None,
                });
            }
        }
    }
    rules
}

#[allow(clippy::too_many_arguments)]
fn parse_users_xml(
    data_dir: &Path,
    path: &Path,
    service_name: &str,
    user_roles: &BTreeMap<String, Vec<String>>,
    group_roles: &BTreeMap<String, Vec<String>>,
    users_out: &mut Vec<MigratedUser>,
    groups_out: &mut Vec<MigratedGroup>,
    findings: &mut Vec<MigrationFinding>,
) {
    let rel = relative_display(data_dir, path);
    let root = match parse_xml_file(path) {
        Ok(n) => n,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel,
                entity: format!("security:usergroup:{service_name}"),
                message: format!("failed to parse users.xml: {err}"),
            });
            return;
        }
    };

    // Map username -> list of group names while reading <groups>.
    let mut user_groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(groups_node) = root.child("groups") {
        for g in groups_node.children_named("group") {
            let Some(name) = g.attr("name").filter(|s| !s.is_empty()) else {
                continue;
            };
            let enabled = g
                .attr("enabled")
                .map(|v| !v.eq_ignore_ascii_case("false"))
                .unwrap_or(true);
            let mut members = Vec::new();
            for m in g.children_named("member") {
                if let Some(username) = m.attr("username").filter(|s| !s.is_empty()) {
                    members.push(username.to_owned());
                    user_groups
                        .entry(username.to_owned())
                        .or_default()
                        .push(name.to_owned());
                }
            }
            groups_out.push(MigratedGroup {
                service_name: service_name.to_owned(),
                name: name.to_owned(),
                enabled,
                members,
                roles: group_roles.get(name).cloned().unwrap_or_default(),
            });
        }
    }

    if let Some(users_node) = root.child("users") {
        for u in users_node.children_named("user") {
            let Some(username) = u.attr("name").filter(|s| !s.is_empty()) else {
                continue;
            };
            let enabled = u
                .attr("enabled")
                .map(|v| !v.eq_ignore_ascii_case("false"))
                .unwrap_or(true);
            let raw_pw = u.attr("password").unwrap_or_default();
            let password = LegacyPasswordHash::classify(raw_pw);

            match password.scheme {
                LegacyPasswordScheme::Plain => {
                    findings.push(MigrationFinding {
                        severity: MigrationSeverity::Warning,
                        source_path: rel.clone(),
                        entity: format!("user:{username}"),
                        message: "User has a legacy 'plain:' password; tagged for immediate Argon2id re-hashing on first login (R7)".to_owned(),
                    });
                }
                LegacyPasswordScheme::Digest1
                | LegacyPasswordScheme::Crypt1
                | LegacyPasswordScheme::Pbe
                | LegacyPasswordScheme::WeakPbe
                | LegacyPasswordScheme::StrongPbe => {
                    findings.push(MigrationFinding {
                        severity: MigrationSeverity::Info,
                        source_path: rel.clone(),
                        entity: format!("user:{username}"),
                        message: format!(
                            "Preserved legacy '{}' password hash; tagged for transparent Argon2id re-hash on first login (R7)",
                            password.scheme.prefix()
                        ),
                    });
                }
                LegacyPasswordScheme::Empty | LegacyPasswordScheme::Unknown => {
                    findings.push(MigrationFinding {
                        severity: MigrationSeverity::Warning,
                        source_path: rel.clone(),
                        entity: format!("user:{username}"),
                        message: "User password has an empty or unrecognized legacy prefix; administrator password reset recommended".to_owned(),
                    });
                }
            }

            let mut properties = BTreeMap::new();
            for prop in u.children_named("property") {
                if let Some(pname) = prop.attr("name").filter(|s| !s.is_empty()) {
                    properties.insert(pname.to_owned(), prop.trimmed_text().to_owned());
                }
            }

            users_out.push(MigratedUser {
                id: UserId::new(),
                service_name: service_name.to_owned(),
                username: username.to_owned(),
                enabled,
                password,
                properties,
                roles: user_roles.get(username).cloned().unwrap_or_default(),
                groups: user_groups.remove(username).unwrap_or_default(),
            });
        }
    }
}

fn parse_roles_xml(
    data_dir: &Path,
    path: &Path,
    service_name: &str,
    roles_out: &mut Vec<MigratedRole>,
    user_roles: &mut BTreeMap<String, Vec<String>>,
    group_roles: &mut BTreeMap<String, Vec<String>>,
    findings: &mut Vec<MigrationFinding>,
) {
    let rel = relative_display(data_dir, path);
    let root = match parse_xml_file(path) {
        Ok(n) => n,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel,
                entity: format!("security:role:{service_name}"),
                message: format!("failed to parse roles.xml: {err}"),
            });
            return;
        }
    };

    if let Some(role_list) = root.child("roleList") {
        for r in role_list.children_named("role") {
            let Some(id_name) = r.attr("id").filter(|s| !s.is_empty()) else {
                continue;
            };
            let parent_role = r
                .attr("parentID")
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let mut properties = BTreeMap::new();
            for prop in r.children_named("property") {
                if let Some(pname) = prop.attr("name").filter(|s| !s.is_empty()) {
                    properties.insert(pname.to_owned(), prop.trimmed_text().to_owned());
                }
            }
            roles_out.push(MigratedRole {
                id: RoleId::new(),
                service_name: service_name.to_owned(),
                name: id_name.to_owned(),
                parent_role,
                properties,
            });
        }
    }

    if let Some(user_list) = root.child("userList") {
        for ur in user_list.children_named("userRoles") {
            if let Some(username) = ur.attr("username").filter(|s| !s.is_empty()) {
                let entry = user_roles.entry(username.to_owned()).or_default();
                for rref in ur.children_named("roleRef") {
                    if let Some(rid) = rref.attr("roleID").filter(|s| !s.is_empty()) {
                        if !entry.iter().any(|existing| existing == rid) {
                            entry.push(rid.to_owned());
                        }
                    }
                }
            }
        }
    }

    if let Some(group_list) = root.child("groupList") {
        for gr in group_list.children_named("groupRoles") {
            if let Some(groupname) = gr.attr("groupname").filter(|s| !s.is_empty()) {
                let entry = group_roles.entry(groupname.to_owned()).or_default();
                for rref in gr.children_named("roleRef") {
                    if let Some(rid) = rref.attr("roleID").filter(|s| !s.is_empty()) {
                        if !entry.iter().any(|existing| existing == rid) {
                            entry.push(rid.to_owned());
                        }
                    }
                }
            }
        }
    }
}

/// Optional clean-room parser for documented GeoFence `rules.xml` exports (`MIG-07`).
fn parse_geofence_rules_xml(
    data_dir: &Path,
    path: &Path,
    default_catalog_mode: CatalogMode,
    findings: &mut Vec<MigrationFinding>,
) -> Vec<AclRule> {
    let rel = relative_display(data_dir, path);
    let root = match parse_xml_file(path) {
        Ok(n) => n,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Warning,
                source_path: rel,
                entity: "security:geofence".to_owned(),
                message: format!("failed to parse GeoFence rules.xml: {err}"),
            });
            return Vec::new();
        }
    };

    let mut rules = Vec::new();
    for (idx, rule_node) in root.children_named("Rule").enumerate() {
        let priority = rule_node
            .child_i64("priority")
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or_else(|| i32::try_from(idx).unwrap_or(0));
        let access_raw = rule_node
            .child_text("access")
            .unwrap_or_else(|| "ALLOW".to_owned());
        let effect = match access_raw.to_ascii_uppercase().as_str() {
            "DENY" => AclEffect::Deny,
            "ALLOW" => AclEffect::Allow,
            "LIMIT" => {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Warning,
                    source_path: rel.clone(),
                    entity: format!("geofence:rule:{priority}"),
                    message: "GeoFence LIMIT rule imported as ALLOW with extracted CQL/attribute filters; verify spatial limits manually".to_owned(),
                });
                AclEffect::Allow
            }
            other => {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Warning,
                    source_path: rel.clone(),
                    entity: format!("geofence:rule:{priority}"),
                    message: format!("unrecognized GeoFence access '{other}', defaulting to DENY"),
                });
                AclEffect::Deny
            }
        };

        let details = rule_node.child("layerDetails");
        let cql2_filter = details.and_then(|d| d.child_text("cqlFilterRead"));
        let allowed_attributes = details.and_then(|d| {
            let attrs: Vec<String> = d
                .children_named("attribute")
                .filter_map(|a| {
                    let access = a.child_text("access").unwrap_or_default();
                    if access.eq_ignore_ascii_case("NONE") {
                        None
                    } else {
                        a.child_text("name")
                    }
                })
                .collect();
            if attrs.is_empty() {
                None
            } else {
                Some(attrs)
            }
        });

        let has_area = rule_node
            .child("limits")
            .and_then(|l| l.child_text("allowedArea"))
            .is_some()
            || details.and_then(|d| d.child_text("area")).is_some();
        if has_area {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Warning,
                source_path: rel.clone(),
                entity: format!("geofence:rule:{priority}"),
                message: "GeoFence spatial WKT/EWKT allowedArea detected; import and verify target CRS fence polygon via /api/v1/acl".to_owned(),
            });
        }

        let catalog_mode = rule_node
            .child("limits")
            .and_then(|l| l.child_text("catalogMode"))
            .map(|m| match m.to_ascii_uppercase().as_str() {
                "MIXED" => CatalogMode::Mixed,
                "CHALLENGE" => CatalogMode::Challenge,
                _ => CatalogMode::Hide,
            })
            .unwrap_or(default_catalog_mode);

        let service_match = rule_node
            .child_text("service")
            .filter(|s| s != "*")
            .map(|s| s.to_ascii_uppercase());
        let operation_match = rule_node.child_text("request").filter(|s| s != "*");
        let access_mode = if operation_match
            .as_deref()
            .is_some_and(|op| op.eq_ignore_ascii_case("Transaction"))
        {
            AccessMode::Write
        } else {
            AccessMode::Read
        };

        rules.push(AclRule {
            id: RuleId::new(),
            priority,
            effect,
            role_match: rule_node.child_text("roleName").filter(|s| s != "*"),
            user_match: rule_node.child_text("userName").filter(|s| s != "*"),
            ip_range: None,
            workspace_match: rule_node.child_text("workspace").filter(|s| s != "*"),
            layer_match: rule_node.child_text("layer").filter(|s| s != "*"),
            service_match,
            operation_match,
            access_mode,
            catalog_mode,
            cql2_filter,
            allowed_attributes,
            allowed_area: None,
            allowed_area_crs: None,
        });
    }
    rules
}

fn split_roles(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}
