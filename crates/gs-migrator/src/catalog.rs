//! Clean-room parser for legacy GeoServer catalog trees (`MIG-02`, `MIG-10`, `LIC-17`).
//!
//! Public format basis (`LIC-17`, Decision `D-11`, `Apache-2.0 OR MIT`):
//! - Documented legacy `data_dir` catalog directory layout:
//!   - `workspaces/default.xml`
//!   - `workspaces/<ws>/{workspace.xml, namespace.xml, styles/*.xml, layergroups/*.xml}`
//!   - `workspaces/<ws>/<store>/{datastore.xml | coveragestore.xml | wmsstore.xml | wmtsstore.xml}`
//!   - `workspaces/<ws>/<store>/<layer>/{featuretype.xml | coverage.xml | wmslayer.xml | wmtslayer.xml, layer.xml}`
//!   - `layergroups/*.xml` (global layer groups)
//! - SQL View metadata: `<metadata><entry key="JDBC_VIRTUAL_TABLE"><virtualTable>...</virtualTable></entry></metadata>`
//!   validated for parameter regex compliance per `SPEC_REVIEW.md` `R16` (`SEC-10`, `MIG-10`).
//! - Time / Elevation / Custom dimensions under `<metadata><entry key="time|elevation|custom_dimension_*">`.

use crate::crypto::{
    detect_password_scheme, is_secret_param_key, migrate_store_secret, MasterPasswordPromptContext,
    MasterPasswordProvider, SecretMigrationOutcome,
};
use crate::global::{parse_service_configs_in_dir, MigratedServiceConfig};
use crate::mosaic::{parse_mosaic_dir, resolve_mosaic_path, MigratedMosaicConfig};
use crate::remap::{is_path_like_param, AppliedPathRemapping, PathRemapper};
use crate::styles::{
    discover_style_assets, parse_styles_in_dir, MigratedStyle, MigratedStyleAsset,
};
use crate::xml_util::{
    parse_bbox_node, parse_crs_lenient, parse_xml_file, relative_display, XmlNode,
};
use crate::{MigrationFinding, MigrationSeverity};
use gs_catalog::{
    InternationalString, LayerGroupInfo, LayerGroupMode, LayerGroupTarget, LayerInfo,
    ProjectionPolicy, ResourceInfo, ResourceKind, SqlViewDef, SqlViewParam, StoreInfo,
    WorkspaceInfo,
};
use gs_crs::CrsRef;
use gs_kernel::{LayerGroupId, LayerId, MasterKey, SecretString, StoreId, StyleId, WorkspaceId};
use gs_store_api::{DimensionDomain, StoreKind};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Aggregated catalog entities produced by scanning `workspaces/`, `styles/`, and `layergroups/`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MigratedCatalog {
    pub workspaces: Vec<WorkspaceInfo>,
    pub stores: Vec<StoreInfo>,
    pub resources: Vec<ResourceInfo>,
    pub layers: Vec<LayerInfo>,
    pub layer_groups: Vec<LayerGroupInfo>,
    pub styles: Vec<MigratedStyle>,
    #[serde(default)]
    pub style_assets: Vec<MigratedStyleAsset>,
    pub workspace_services: Vec<MigratedServiceConfig>,
    pub mosaics: Vec<MigratedMosaicConfig>,
    pub sql_views_imported: usize,
    pub encrypted_secrets_decrypted: usize,
    pub encrypted_secrets_locked: usize,
}

/// Deferred layer group XML record resolved in a second pass after all layers and nested groups
/// have received their new UUID v7 identifiers.
struct RawLayerGroup {
    legacy_id: Option<String>,
    new_id: LayerGroupId,
    workspace_id: Option<WorkspaceId>,
    workspace_name: Option<String>,
    source_path: String,
    root: XmlNode,
}

/// Context threaded through catalog parsing.
#[derive(Debug)]
pub struct CatalogParseContext<'a> {
    pub data_dir: &'a Path,
    pub remapper: &'a PathRemapper,
    pub remapped_log: &'a mut Vec<AppliedPathRemapping>,
    pub legacy_master_password: &'a mut Option<SecretString>,
    pub master_password_provider: Option<&'a dyn MasterPasswordProvider>,
    pub keystore_path: Option<&'a Path>,
    pub target_master_key: Option<&'a MasterKey>,
    pub dry_run: bool,
    pub findings: &'a mut Vec<MigrationFinding>,
}

/// Parse global styles, workspaces, stores, resources, layers, SQL views, mosaics, and layer groups (`MIG-02`, `MIG-03`, `MIG-09`, `MIG-10`).
pub fn parse_catalog_tree(ctx: &mut CatalogParseContext<'_>) -> MigratedCatalog {
    let mut catalog = MigratedCatalog::default();
    let mut style_id_by_legacy: BTreeMap<String, StyleId> = BTreeMap::new();
    let mut style_id_by_name: BTreeMap<(Option<WorkspaceId>, String), StyleId> = BTreeMap::new();
    let mut layer_id_by_legacy: BTreeMap<String, LayerId> = BTreeMap::new();
    let mut layer_id_by_qname: BTreeMap<String, LayerId> = BTreeMap::new();
    let mut group_id_by_legacy: BTreeMap<String, LayerGroupId> = BTreeMap::new();
    let mut group_id_by_name: BTreeMap<String, LayerGroupId> = BTreeMap::new();
    let mut pending_groups: Vec<RawLayerGroup> = Vec::new();

    // 1. Parse global `styles/*.xml` and discover companion external graphic assets.
    let global_styles_dir = ctx.data_dir.join("styles");
    for ms in parse_styles_in_dir(ctx.data_dir, &global_styles_dir, None, None, ctx.findings) {
        if let Some(ref lid) = ms.legacy_id {
            style_id_by_legacy.insert(lid.clone(), ms.style.id);
        }
        style_id_by_name.insert((None, ms.style.name.clone()), ms.style.id);
        catalog.styles.push(ms);
    }
    catalog
        .style_assets
        .extend(discover_style_assets(&global_styles_dir, None));

    // 2. Discover default workspace ID/name from `workspaces/default.xml` (if present).
    let workspaces_dir = ctx.data_dir.join("workspaces");
    let (default_ws_legacy_id, default_ws_name) = parse_default_workspace_xml(&workspaces_dir);

    // 3. Scan `workspaces/<ws>/` deterministically (sorted by directory name).
    if workspaces_dir.is_dir() {
        let ws_dirs = list_subdirs_sorted(&workspaces_dir);
        for ws_dir in ws_dirs {
            let ws_xml = ws_dir.join("workspace.xml");
            if !ws_xml.is_file() {
                continue;
            }
            let Some((ws_legacy_id, ws_info)) = parse_workspace_dir(
                ctx.data_dir,
                &ws_dir,
                default_ws_legacy_id.as_deref(),
                default_ws_name.as_deref(),
                ctx.findings,
            ) else {
                continue;
            };
            let ws_id = ws_info.id;
            let ws_name = ws_info.name.clone();
            let _ = ws_legacy_id;
            catalog.workspaces.push(ws_info);

            // Workspace-scoped styles (`workspaces/<ws>/styles/*.xml`) and companion graphic assets.
            let ws_styles_dir = ws_dir.join("styles");
            for ms in parse_styles_in_dir(
                ctx.data_dir,
                &ws_styles_dir,
                Some(ws_id),
                Some(&ws_name),
                ctx.findings,
            ) {
                if let Some(ref lid) = ms.legacy_id {
                    style_id_by_legacy.insert(lid.clone(), ms.style.id);
                }
                style_id_by_name.insert((Some(ws_id), ms.style.name.clone()), ms.style.id);
                catalog.styles.push(ms);
            }
            catalog
                .style_assets
                .extend(discover_style_assets(&ws_styles_dir, Some(&ws_name)));

            // Workspace-scoped service overrides (`workspaces/<ws>/{wms,wfs,wcs,wmts}.xml`).
            let ws_svcs = parse_service_configs_in_dir(
                ctx.data_dir,
                &ws_dir,
                Some(&ws_name),
                ctx.remapper,
                ctx.remapped_log,
                ctx.findings,
            );
            catalog.workspace_services.extend(ws_svcs);

            // Collect workspace-scoped layergroups for second-pass resolution.
            collect_raw_layer_groups(
                ctx.data_dir,
                &ws_dir.join("layergroups"),
                Some(ws_id),
                Some(&ws_name),
                &mut pending_groups,
                &mut group_id_by_legacy,
                &mut group_id_by_name,
                ctx.findings,
            );

            // Scan stores inside `workspaces/<ws>/<store>/`.
            for store_dir in list_subdirs_sorted(&ws_dir) {
                let dir_name = store_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                if matches!(dir_name, "styles" | "layergroups") {
                    continue;
                }
                parse_store_and_layers(
                    ctx,
                    &store_dir,
                    ws_id,
                    &ws_name,
                    &style_id_by_legacy,
                    &style_id_by_name,
                    &mut catalog,
                    &mut layer_id_by_legacy,
                    &mut layer_id_by_qname,
                );
            }
        }
    }

    // 4. Collect global `layergroups/*.xml` and resolve all layer group references in pass 2.
    collect_raw_layer_groups(
        ctx.data_dir,
        &ctx.data_dir.join("layergroups"),
        None,
        None,
        &mut pending_groups,
        &mut group_id_by_legacy,
        &mut group_id_by_name,
        ctx.findings,
    );

    for raw_lg in pending_groups {
        if let Some(lg) = resolve_layer_group(
            raw_lg,
            &layer_id_by_legacy,
            &layer_id_by_qname,
            &group_id_by_legacy,
            &group_id_by_name,
            &style_id_by_legacy,
            ctx.findings,
        ) {
            catalog.layer_groups.push(lg);
        }
    }

    catalog
}

fn parse_default_workspace_xml(workspaces_dir: &Path) -> (Option<String>, Option<String>) {
    let default_xml = workspaces_dir.join("default.xml");
    if !default_xml.is_file() {
        return (None, None);
    }
    let Ok(root) = parse_xml_file(&default_xml) else {
        return (None, None);
    };
    (root.child_text("id"), root.child_text("name"))
}

fn parse_workspace_dir(
    data_dir: &Path,
    ws_dir: &Path,
    default_ws_legacy_id: Option<&str>,
    default_ws_name: Option<&str>,
    findings: &mut Vec<MigrationFinding>,
) -> Option<(Option<String>, WorkspaceInfo)> {
    let ws_xml = ws_dir.join("workspace.xml");
    let rel_ws = relative_display(data_dir, &ws_xml);
    let ws_root = match parse_xml_file(&ws_xml) {
        Ok(n) => n,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel_ws,
                entity: "workspace".to_owned(),
                message: format!("failed to parse workspace.xml: {err}"),
            });
            return None;
        }
    };

    let fallback_name = ws_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("default")
        .to_owned();
    let legacy_id = ws_root.child_text("id");
    let name = ws_root.child_text("name").unwrap_or(fallback_name);
    let mut isolated = ws_root.child_bool("isolated").unwrap_or(false);

    // Parse companion `namespace.xml` for URI.
    let ns_xml = ws_dir.join("namespace.xml");
    let mut namespace_uri = format!("urn:geoserver-rs:workspace:{name}");
    if ns_xml.is_file() {
        let rel_ns = relative_display(data_dir, &ns_xml);
        match parse_xml_file(&ns_xml) {
            Ok(ns_root) => {
                if let Some(uri) = ns_root.child_text("uri") {
                    namespace_uri = uri;
                }
                if let Some(ns_iso) = ns_root.child_bool("isolated") {
                    isolated = isolated || ns_iso;
                }
            }
            Err(err) => {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Warning,
                    source_path: rel_ns,
                    entity: format!("workspace:{name}"),
                    message: format!("failed to parse namespace.xml: {err}"),
                });
            }
        }
    } else {
        findings.push(MigrationFinding {
            severity: MigrationSeverity::Warning,
            source_path: rel_ws,
            entity: format!("workspace:{name}"),
            message: format!(
                "missing namespace.xml for workspace '{name}'; synthesized fallback URI '{namespace_uri}'"
            ),
        });
    }

    // Optional workspace-level `settings.xml`.
    let settings = parse_workspace_settings_json(ws_dir);

    let is_default = default_ws_legacy_id.is_some_and(|did| legacy_id.as_deref() == Some(did))
        || default_ws_name.is_some_and(|dname| dname == name);

    let mut info = WorkspaceInfo::new(name, namespace_uri);
    info.is_default = is_default;
    info.isolated = isolated;
    info.settings = settings;
    Some((legacy_id, info))
}

fn parse_workspace_settings_json(ws_dir: &Path) -> Value {
    let settings_xml = ws_dir.join("settings.xml");
    if !settings_xml.is_file() {
        return Value::Object(Map::new());
    }
    let Ok(root) = parse_xml_file(&settings_xml) else {
        return Value::Object(Map::new());
    };
    let mut map = Map::new();
    if let Some(v) = root.child_text("charset") {
        map.insert("charset".to_owned(), Value::String(v));
    }
    if let Some(v) = root.child_u64("numDecimals") {
        map.insert("num_decimals".to_owned(), Value::Number(v.into()));
    }
    if let Some(v) = root.child_text("proxyBaseUrl") {
        map.insert("proxy_base_url".to_owned(), Value::String(v));
    }
    if let Some(v) = root.child_bool("verbose") {
        map.insert("verbose".to_owned(), Value::Bool(v));
    }
    Value::Object(map)
}

#[allow(clippy::too_many_arguments)]
fn parse_store_and_layers(
    ctx: &mut CatalogParseContext<'_>,
    store_dir: &Path,
    ws_id: WorkspaceId,
    ws_name: &str,
    style_id_by_legacy: &BTreeMap<String, StyleId>,
    style_id_by_name: &BTreeMap<(Option<WorkspaceId>, String), StyleId>,
    catalog: &mut MigratedCatalog,
    layer_id_by_legacy: &mut BTreeMap<String, LayerId>,
    layer_id_by_qname: &mut BTreeMap<String, LayerId>,
) {
    let store_candidates = [
        ("datastore.xml", StoreDescriptorKind::Data),
        ("coveragestore.xml", StoreDescriptorKind::Coverage),
        ("wmsstore.xml", StoreDescriptorKind::Wms),
        ("wmtsstore.xml", StoreDescriptorKind::Wmts),
    ];

    let mut found_store: Option<(PathBuf, StoreDescriptorKind)> = None;
    for (fname, kind) in store_candidates {
        let p = store_dir.join(fname);
        if p.is_file() {
            found_store = Some((p, kind));
            break;
        }
    }
    let Some((store_xml_path, desc_kind)) = found_store else {
        return;
    };

    let rel_store = relative_display(ctx.data_dir, &store_xml_path);
    let root = match parse_xml_file(&store_xml_path) {
        Ok(n) => n,
        Err(err) => {
            ctx.findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel_store,
                entity: format!("store:{ws_name}"),
                message: format!("failed to parse store XML: {err}"),
            });
            return;
        }
    };

    let fallback_name = store_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unnamed_store")
        .to_owned();
    let store_name = root.child_text("name").unwrap_or(fallback_name);
    let entity = format!("store:{ws_name}/{store_name}");
    let legacy_type = root.child_text("type").unwrap_or_default();
    let enabled = root.child_bool("enabled").unwrap_or(true);
    let description = root.child_text("description");

    let mut raw_params: BTreeMap<String, String> = BTreeMap::new();
    if let Some(cp) = root.child("connectionParameters") {
        raw_params = cp.collect_entries();
    }
    if let Some(url) = root.child_text("url") {
        raw_params.insert("url".to_owned(), url);
    }
    if let Some(cap_url) = root.child_text("capabilitiesURL") {
        raw_params.insert("capabilities_url".to_owned(), cap_url);
    }
    if let Some(user) = root.child_text("user") {
        raw_params.insert("user".to_owned(), user);
    }
    if let Some(pw) = root.child_text("password") {
        raw_params.insert("password".to_owned(), pw);
    }

    // Preserve raw URL before remapping so ImageMosaic inspection can locate files on disk in source_data_dir.
    let original_url = raw_params.get("url").cloned();

    // Map legacy store type to canonical GeoServer-RS (store_type, StoreKind).
    let (store_type, store_kind) = map_store_type(
        desc_kind,
        &legacy_type,
        &raw_params,
        &rel_store,
        &entity,
        ctx.findings,
    );

    // Apply path remapping (`MIG-12`) & legacy credential decryption/re-encryption (`MIG-04`, `R7`).
    let mut json_params = Map::new();
    for (k, mut v) in raw_params {
        if is_path_like_param(&k, &v) {
            v = ctx
                .remapper
                .remap_and_record(&entity, &k, &v, ctx.remapped_log);
        }

        let scheme = detect_password_scheme(&v);
        if is_secret_param_key(&k) || scheme.is_encrypted_secret() {
            if scheme.is_encrypted_secret() && ctx.legacy_master_password.is_none() {
                if let Some(provider) = ctx.master_password_provider {
                    let prompt_ctx = MasterPasswordPromptContext {
                        source_data_dir: ctx.data_dir.to_path_buf(),
                        entity: entity.clone(),
                        param_key: k.clone(),
                        scheme,
                        keystore_path: ctx.keystore_path.map(Path::to_path_buf),
                    };
                    match provider.provide_master_password(&prompt_ctx) {
                        Ok(Some(pw)) => {
                            *ctx.legacy_master_password = Some(pw);
                        }
                        Ok(None) => {}
                        Err(err) => {
                            ctx.findings.push(MigrationFinding {
                                severity: MigrationSeverity::Warning,
                                source_path: rel_store.clone(),
                                entity: entity.clone(),
                                message: format!(
                                    "master password prompt hook returned error: {err}"
                                ),
                            });
                        }
                    }
                }
            }

            match migrate_store_secret(
                &v,
                ctx.legacy_master_password.as_ref(),
                ctx.target_master_key,
                ctx.dry_run,
            ) {
                SecretMigrationOutcome::Migrated {
                    stored_value,
                    decrypted_from_legacy,
                    reencrypted_with_target_key,
                } => {
                    if decrypted_from_legacy {
                        catalog.encrypted_secrets_decrypted += 1;
                        let reenc_note = if reencrypted_with_target_key {
                            "and re-encrypted with AES-256-GCM MasterKey"
                        } else {
                            "(dry-run/redacted)"
                        };
                        ctx.findings.push(MigrationFinding {
                            severity: MigrationSeverity::Info,
                            source_path: rel_store.clone(),
                            entity: entity.clone(),
                            message: format!(
                                "Decrypted legacy encrypted credential '{k}' {reenc_note}"
                            ),
                        });
                    }
                    json_params.insert(k, Value::String(stored_value));
                }
                SecretMigrationOutcome::MissingMasterPassword { scheme } => {
                    catalog.encrypted_secrets_locked += 1;
                    ctx.findings.push(MigrationFinding {
                        severity: MigrationSeverity::Warning,
                        source_path: rel_store.clone(),
                        entity: entity.clone(),
                        message: format!(
                            "Encrypted store credential '{k}' ({}) requires legacy master password to decrypt (R7, MIG-04)",
                            scheme.prefix()
                        ),
                    });
                    json_params.insert(k, Value::String(gs_kernel::REDACTED_MARKER.to_owned()));
                }
                SecretMigrationOutcome::DecryptionUnavailable { scheme, reason } => {
                    catalog.encrypted_secrets_locked += 1;
                    ctx.findings.push(MigrationFinding {
                        severity: MigrationSeverity::Warning,
                        source_path: rel_store.clone(),
                        entity: entity.clone(),
                        message: format!(
                            "Store credential '{k}' ({}) could not be decrypted automatically: {reason} (R7)",
                            scheme.prefix()
                        ),
                    });
                    json_params.insert(k, Value::String(gs_kernel::REDACTED_MARKER.to_owned()));
                }
            }
        } else {
            json_params.insert(k, Value::String(v));
        }
    }

    // If this is an ImageMosaic coverage store, parse companion `.properties` files (`MIG-09`).
    let mut parsed_mosaic_recursive: Option<bool> = None;
    if store_kind == StoreKind::Mosaic {
        if let Some(ref url_str) = original_url {
            if let Some(mosaic_path) = resolve_mosaic_path(ctx.data_dir, url_str) {
                if let Some(mosaic_cfg) = parse_mosaic_dir(
                    ctx.data_dir,
                    &mosaic_path,
                    ws_name,
                    &store_name,
                    ctx.remapper,
                    ctx.remapped_log,
                    ctx.legacy_master_password,
                    ctx.master_password_provider,
                    ctx.keystore_path,
                    ctx.target_master_key,
                    ctx.dry_run,
                    ctx.findings,
                ) {
                    parsed_mosaic_recursive = Some(mosaic_cfg.recursive);
                    if let Ok(val) = serde_json::to_value(&mosaic_cfg) {
                        json_params.insert("mosaic_config".to_owned(), val);
                    }
                    catalog.mosaics.push(mosaic_cfg);
                }
            }
        }
    }

    // Populate canonical `gs-stores` path/directory keys resolved against `ctx.data_dir` so
    // migrated file/directory/mosaic stores open directly at runtime without missing-param errors.
    populate_canonical_store_paths(
        ctx.data_dir,
        &store_name,
        &store_type,
        store_kind,
        parsed_mosaic_recursive,
        &mut json_params,
    );

    let mut store_info = StoreInfo::new(
        ws_id,
        store_name.clone(),
        store_type,
        store_kind,
        Value::Object(json_params),
    );
    store_info.enabled = enabled;
    store_info.description = description;
    let store_id = store_info.id;
    catalog.stores.push(store_info);

    // Parse layer directories under `workspaces/<ws>/<store>/<layer>/`.
    for layer_dir in list_subdirs_sorted(store_dir) {
        parse_resource_and_layer(
            ctx.data_dir,
            &layer_dir,
            ws_id,
            ws_name,
            store_id,
            style_id_by_legacy,
            style_id_by_name,
            catalog,
            layer_id_by_legacy,
            layer_id_by_qname,
            ctx.findings,
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StoreDescriptorKind {
    Data,
    Coverage,
    Wms,
    Wmts,
}

fn map_store_type(
    desc_kind: StoreDescriptorKind,
    legacy_type: &str,
    params: &BTreeMap<String, String>,
    rel_path: &str,
    entity: &str,
    findings: &mut Vec<MigrationFinding>,
) -> (String, StoreKind) {
    let lower_type = legacy_type.to_ascii_lowercase();
    let dbtype = params
        .get("dbtype")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match desc_kind {
        StoreDescriptorKind::Wms => ("cascading_wms".to_owned(), StoreKind::CascadingWms),
        StoreDescriptorKind::Wmts => ("cascading_wmts".to_owned(), StoreKind::CascadingWmts),
        StoreDescriptorKind::Coverage => {
            if lower_type.contains("mosaic") {
                ("mosaic".to_owned(), StoreKind::Mosaic)
            } else if lower_type.contains("geotiff") || lower_type.contains("cog") {
                ("geotiff".to_owned(), StoreKind::Raster)
            } else if lower_type.contains("worldimage") {
                ("worldimage".to_owned(), StoreKind::Raster)
            } else if lower_type.contains("mbtiles") {
                ("mbtiles".to_owned(), StoreKind::Tile)
            } else if lower_type.contains("pmtiles") {
                ("pmtiles".to_owned(), StoreKind::Tile)
            } else if lower_type.contains("mrsid")
                || lower_type.contains("ecw")
                || lower_type.contains("jp2")
                || lower_type.contains("netcdf")
                || lower_type.contains("arcgrid")
            {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Warning,
                    source_path: rel_path.to_owned(),
                    entity: entity.to_owned(),
                    message: format!(
                        "Coverage store type '{legacy_type}' requires optional 'gdal-ext' feature in GeoServer-RS (R2)"
                    ),
                });
                (
                    normalize_store_type_id(&lower_type, "gdal_raster"),
                    StoreKind::Raster,
                )
            } else {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Warning,
                    source_path: rel_path.to_owned(),
                    entity: entity.to_owned(),
                    message: format!(
                        "Unrecognized legacy coverage store type '{legacy_type}'; imported as generic raster store"
                    ),
                });
                (
                    normalize_store_type_id(&lower_type, "raster"),
                    StoreKind::Raster,
                )
            }
        }
        StoreDescriptorKind::Data => {
            if lower_type.contains("postgis") || dbtype.starts_with("postgis") {
                ("postgis".to_owned(), StoreKind::Vector)
            } else if lower_type.contains("geopackage") || dbtype == "geopkg" {
                ("geopackage".to_owned(), StoreKind::Vector)
            } else if lower_type.contains("shapefile")
                || lower_type.contains("directory of spatial files")
                || params
                    .get("filetype")
                    .is_some_and(|ft| ft.eq_ignore_ascii_case("shapefile"))
                || params.get("url").is_some_and(|u| u.ends_with(".shp"))
            {
                ("shapefile".to_owned(), StoreKind::Vector)
            } else if lower_type.contains("geojson") {
                ("geojson".to_owned(), StoreKind::Vector)
            } else if lower_type.contains("flatgeobuf") {
                ("flatgeobuf".to_owned(), StoreKind::Vector)
            } else if lower_type.contains("parquet") {
                ("geoparquet".to_owned(), StoreKind::Vector)
            } else if lower_type.contains("web feature server") || lower_type == "wfs" {
                ("cascading_wfs".to_owned(), StoreKind::CascadingWfs)
            } else if lower_type.contains("oracle")
                || lower_type.contains("arcsde")
                || lower_type.contains("app-schema")
                || lower_type.contains("sql server")
                || lower_type.contains("mysql")
            {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Unsupported,
                    source_path: rel_path.to_owned(),
                    entity: entity.to_owned(),
                    message: format!(
                        "Legacy vector store type '{legacy_type}' is not enabled in the default pure-Rust core; check optional drivers or gdal-ext"
                    ),
                });
                (
                    normalize_store_type_id(&lower_type, "legacy_vector"),
                    StoreKind::Vector,
                )
            } else {
                let fallback = if !dbtype.is_empty() {
                    dbtype
                } else {
                    normalize_store_type_id(&lower_type, "vector")
                };
                (fallback, StoreKind::Vector)
            }
        }
    }
}

fn normalize_store_type_id(raw: &str, default_name: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        default_name.to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Populate canonical `gs-stores` connection parameter keys (`"path"` for file/dir stores,
/// `"directory"` for ImageMosaic stores) by stripping `file:` schemes and resolving relative
/// references against the absolute source `data_dir` path.
fn populate_canonical_store_paths(
    data_dir: &Path,
    store_name: &str,
    store_type: &str,
    store_kind: StoreKind,
    mosaic_recursive: Option<bool>,
    json_params: &mut Map<String, Value>,
) {
    if store_kind == StoreKind::Mosaic || store_type == "mosaic" {
        let has_dir = json_params
            .get("directory")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        let raw_source = if has_dir {
            json_params
                .get("directory")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        } else {
            ["url", "path", "location"]
                .iter()
                .find_map(|k| json_params.get(*k).and_then(Value::as_str))
                .map(ToOwned::to_owned)
        };
        if let Some(raw) = raw_source {
            if let Some(mut resolved) = resolve_store_fs_path(data_dir, &raw) {
                let looks_like_file = resolved.is_file()
                    || (!resolved.is_dir()
                        && resolved
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|ext| {
                                matches!(
                                    ext.to_ascii_lowercase().as_str(),
                                    "shp" | "properties" | "tif" | "tiff" | "xml" | "json"
                                )
                            }));
                if looks_like_file {
                    if let Some(parent) = resolved.parent() {
                        if !parent.as_os_str().is_empty() {
                            resolved = parent.to_path_buf();
                        }
                    }
                }
                json_params.insert(
                    "directory".to_owned(),
                    Value::String(resolved.to_string_lossy().into_owned()),
                );
            }
        }
        if !json_params.contains_key("name") {
            json_params.insert("name".to_owned(), Value::String(store_name.to_owned()));
        }
        if let Some(rec) = mosaic_recursive {
            json_params
                .entry("recursive".to_owned())
                .or_insert(Value::Bool(rec));
        }
        return;
    }

    let is_file_store = matches!(
        store_type,
        "shapefile"
            | "geotiff"
            | "cog"
            | "geopackage"
            | "gpkg"
            | "geojson"
            | "flatgeobuf"
            | "geoparquet"
            | "worldimage"
            | "worldfile"
            | "mbtiles"
            | "pmtiles"
            | "csv"
    ) || matches!(store_kind, StoreKind::Raster | StoreKind::Tile);

    if !is_file_store {
        return;
    }

    let candidate_keys: &[&str] = if matches!(store_type, "geopackage" | "gpkg") {
        &["path", "database", "url", "file", "location"]
    } else {
        &["path", "url", "file", "location"]
    };

    let raw_source = candidate_keys
        .iter()
        .find_map(|k| {
            json_params
                .get(*k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(ToOwned::to_owned);

    if let Some(raw) = raw_source {
        if let Some(resolved) = resolve_store_fs_path(data_dir, &raw) {
            json_params.insert(
                "path".to_owned(),
                Value::String(resolved.to_string_lossy().into_owned()),
            );
        }
    }
}

/// Strip `file:` / `file://` / `file:///` URI schemes and resolve relative store paths
/// against the absolute `data_dir` directory.
fn resolve_store_fs_path(data_dir: &Path, raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("jdbc:")
        || trimmed.starts_with("s3://")
        || trimmed.starts_with("gs://")
        || trimmed.starts_with("az://")
    {
        return None;
    }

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

    let decoded = if had_scheme {
        percent_decode_file_uri(body)
    } else {
        body.to_owned()
    };

    let candidate = Path::new(&decoded);
    // Treat both native absolute paths and POSIX `/...` paths (e.g. from `--remap-path`) as absolute.
    if candidate.is_absolute() || decoded.starts_with('/') || decoded.starts_with('\\') {
        return Some(candidate.to_path_buf());
    }

    let abs_base = absolutize_dir(data_dir);
    Some(abs_base.join(candidate))
}

fn absolutize_dir(dir: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(dir) {
        return strip_windows_verbatim_prefix(canon);
    }
    if dir.is_absolute() {
        return dir.to_path_buf();
    }
    match std::env::current_dir() {
        Ok(cwd) => cwd.join(dir),
        Err(_) => dir.to_path_buf(),
    }
}

fn strip_windows_verbatim_prefix(path: PathBuf) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        if !rest.starts_with("UNC\\") {
            return PathBuf::from(rest);
        }
    }
    path
}

fn percent_decode_file_uri(input: &str) -> String {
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

#[allow(clippy::too_many_arguments)]
fn parse_resource_and_layer(
    data_dir: &Path,
    layer_dir: &Path,
    ws_id: WorkspaceId,
    ws_name: &str,
    store_id: StoreId,
    style_id_by_legacy: &BTreeMap<String, StyleId>,
    style_id_by_name: &BTreeMap<(Option<WorkspaceId>, String), StyleId>,
    catalog: &mut MigratedCatalog,
    layer_id_by_legacy: &mut BTreeMap<String, LayerId>,
    layer_id_by_qname: &mut BTreeMap<String, LayerId>,
    findings: &mut Vec<MigrationFinding>,
) {
    let res_candidates = [
        ("featuretype.xml", ResourceKind::Vector),
        ("coverage.xml", ResourceKind::Raster),
        ("wmslayer.xml", ResourceKind::WmsLayer),
        ("wmtslayer.xml", ResourceKind::WmtsLayer),
    ];
    let mut found_res = None;
    for (fname, rkind) in res_candidates {
        let p = layer_dir.join(fname);
        if p.is_file() {
            found_res = Some((p, rkind));
            break;
        }
    }
    let Some((res_path, res_kind)) = found_res else {
        return;
    };

    let rel_res = relative_display(data_dir, &res_path);
    let res_root = match parse_xml_file(&res_path) {
        Ok(n) => n,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel_res,
                entity: format!("resource:{ws_name}"),
                message: format!("failed to parse resource XML: {err}"),
            });
            return;
        }
    };

    let fallback_name = layer_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unnamed_layer")
        .to_owned();
    let name = res_root.child_text("name").unwrap_or(fallback_name);
    let native_name = res_root
        .child_text("nativeName")
        .unwrap_or_else(|| name.clone());
    let entity = format!("layer:{ws_name}:{name}");

    let native_crs = res_root
        .child_text("nativeCRS")
        .and_then(|s| parse_crs_lenient(&s));
    let declared_crs = res_root
        .child_text("srs")
        .and_then(|s| parse_crs_lenient(&s))
        .or_else(|| native_crs.clone())
        .unwrap_or_else(|| {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Warning,
                source_path: rel_res.clone(),
                entity: entity.clone(),
                message:
                    "No valid <srs> or <nativeCRS> found; defaulting declared CRS to EPSG:4326"
                        .to_owned(),
            });
            CrsRef::epsg(4326)
        });

    let projection_policy = match res_root
        .child_text("projectionPolicy")
        .unwrap_or_default()
        .to_ascii_uppercase()
        .as_str()
    {
        "REPROJECT_TO_DECLARED" => ProjectionPolicy::ReprojectToDeclared,
        "NONE" | "KEEP_NATIVE" => ProjectionPolicy::KeepNative,
        _ => ProjectionPolicy::ForceDeclared,
    };

    let native_bbox = res_root
        .child("nativeBoundingBox")
        .and_then(parse_bbox_node)
        .map(|(b, _)| b);
    let latlon_bbox = res_root
        .child("latLonBoundingBox")
        .and_then(parse_bbox_node)
        .map(|(b, _)| b);

    // Schema attribute overrides (`CAT-08`).
    let schema_override = parse_attribute_overrides(&res_root);

    // Dimensions (`time`, `elevation`, `custom_dimension_*`, `CAT-11`).
    let dimensions = parse_dimensions_metadata(&res_root);

    // SQL View (`<metadata><entry key="JDBC_VIRTUAL_TABLE">`, `MIG-10`, `CAT-30`, `R16`).
    let sql_view = parse_sql_view_metadata(&res_root, &rel_res, &entity, findings);
    if sql_view.is_some() {
        catalog.sql_views_imported += 1;
    }

    let title = res_root.child_text("title");
    let abstract_text = res_root.child_text_any(&["abstract", "abstrct"]);
    let localized_titles = res_root.collect_localized_map("internationalTitle");
    let localized_abstracts = res_root.collect_localized_map("internationalAbstract");
    let keywords = res_root.collect_string_list("keywords");

    let mut resource = ResourceInfo::new(
        ws_id,
        store_id,
        name.clone(),
        native_name,
        res_kind,
        declared_crs,
    );
    let resource_id = resource.id;
    resource.native_crs = native_crs;
    resource.projection_policy = projection_policy;
    resource.native_bbox = native_bbox;
    resource.latlon_bbox = latlon_bbox;
    resource.schema_override = schema_override;
    resource.dimensions = dimensions;
    resource.sql_view = sql_view;
    resource.title = InternationalString {
        default: title.clone(),
        localized: localized_titles.clone(),
    };
    resource.abstract_text = InternationalString {
        default: abstract_text.clone(),
        localized: localized_abstracts.clone(),
    };
    resource.keywords = keywords.clone();
    catalog.resources.push(resource);

    // Parse companion `layer.xml` (if present) and combine with resource title/abstract/keywords.
    let layer_xml = layer_dir.join("layer.xml");
    let mut layer_legacy_id = None;
    let mut layer_name = name.clone();
    let mut default_style_id = None;
    let mut alternate_style_ids = Vec::new();
    let mut enabled = res_root.child_bool("enabled").unwrap_or(true);
    let mut advertised = res_root.child_bool("advertised").unwrap_or(true);
    let mut queryable = true;
    let mut opaque = false;
    let mut attribution = None;

    if layer_xml.is_file() {
        let rel_layer = relative_display(data_dir, &layer_xml);
        match parse_xml_file(&layer_xml) {
            Ok(lroot) => {
                layer_legacy_id = lroot.child_text("id");
                if let Some(lname) = lroot.child_text("name") {
                    layer_name = lname;
                }
                if let Some(en) = lroot.child_bool("enabled") {
                    enabled = enabled && en;
                }
                if let Some(adv) = lroot.child_bool("advertised") {
                    advertised = advertised && adv;
                }
                if let Some(q) = lroot.child_bool("queryable") {
                    queryable = q;
                }
                if let Some(op) = lroot.child_bool("opaque") {
                    opaque = op;
                }

                // Resolve default style by legacy ID or name.
                if let Some(ds) = lroot.child("defaultStyle") {
                    default_style_id = resolve_style_ref(
                        ds,
                        ws_id,
                        style_id_by_legacy,
                        style_id_by_name,
                        &rel_layer,
                        &entity,
                        findings,
                    );
                }

                // Resolve alternate styles.
                if let Some(styles_node) = lroot.child("styles") {
                    for snode in styles_node.children_named("style") {
                        if let Some(sid) = resolve_style_ref(
                            snode,
                            ws_id,
                            style_id_by_legacy,
                            style_id_by_name,
                            &rel_layer,
                            &entity,
                            findings,
                        ) {
                            if !alternate_style_ids.contains(&sid) {
                                alternate_style_ids.push(sid);
                            }
                        }
                    }
                }

                if let Some(attr_node) = lroot.child("attribution") {
                    let mut amap = Map::new();
                    for (xml_tag, key) in [
                        ("title", "title"),
                        ("href", "href"),
                        ("logoURL", "logo_url"),
                        ("logoWidth", "logo_width"),
                        ("logoHeight", "logo_height"),
                        ("logoType", "logo_type"),
                    ] {
                        if let Some(v) = attr_node.child_text(xml_tag) {
                            amap.insert(key.to_owned(), Value::String(v));
                        }
                    }
                    if !amap.is_empty() {
                        attribution = Some(Value::Object(amap));
                    }
                }
            }
            Err(err) => {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Error,
                    source_path: rel_layer,
                    entity: entity.clone(),
                    message: format!("failed to parse layer.xml: {err}"),
                });
            }
        }
    }

    let mut layer = LayerInfo::new(ws_id, resource_id, layer_name.clone());
    let layer_id = layer.id;
    if let Some(lid) = layer_legacy_id {
        layer_id_by_legacy.insert(lid, layer_id);
    }
    layer_id_by_qname.insert(format!("{ws_name}:{layer_name}"), layer_id);

    layer.title = title;
    layer.abstract_text = abstract_text;
    layer.localized_titles = localized_titles;
    layer.localized_abstracts = localized_abstracts;
    layer.keywords = keywords;
    layer.default_style_id = default_style_id;
    layer.alternate_style_ids = alternate_style_ids;
    layer.enabled = enabled;
    layer.advertised = advertised;
    layer.queryable = queryable;
    layer.opaque = opaque;
    layer.attribution = attribution;
    catalog.layers.push(layer);
}

fn resolve_style_ref(
    node: &XmlNode,
    ws_id: WorkspaceId,
    by_legacy: &BTreeMap<String, StyleId>,
    by_name: &BTreeMap<(Option<WorkspaceId>, String), StyleId>,
    rel_path: &str,
    entity: &str,
    findings: &mut Vec<MigrationFinding>,
) -> Option<StyleId> {
    if let Some(lid) = node.child_text("id") {
        if let Some(&sid) = by_legacy.get(&lid) {
            return Some(sid);
        }
        findings.push(MigrationFinding {
            severity: MigrationSeverity::Warning,
            source_path: rel_path.to_owned(),
            entity: entity.to_owned(),
            message: format!("referenced legacy style id '{lid}' was not found in data_dir"),
        });
        return None;
    }
    if let Some(sname) = node.child_text("name") {
        return by_name
            .get(&(Some(ws_id), sname.clone()))
            .or_else(|| by_name.get(&(None, sname)))
            .copied();
    }
    None
}

fn parse_attribute_overrides(res_root: &XmlNode) -> Option<Value> {
    let attrs_node = res_root.child("attributes")?;
    let mut list = Vec::new();
    for attr in attrs_node.children_named("attribute") {
        if let Some(name) = attr.child_text("name") {
            list.push(serde_json::json!({
                "name": name,
                "min_occurs": attr.child_i64("minOccurs"),
                "max_occurs": attr.child_i64("maxOccurs"),
                "nillable": attr.child_bool("nillable"),
                "binding": attr.child_text("binding"),
                "source": attr.child_text("source"),
            }));
        }
    }
    if list.is_empty() {
        None
    } else {
        Some(Value::Array(list))
    }
}

fn parse_dimensions_metadata(res_root: &XmlNode) -> Vec<DimensionDomain> {
    let Some(meta) = res_root.child("metadata") else {
        return Vec::new();
    };
    let mut dims = Vec::new();
    for entry in meta.children_named("entry") {
        let Some(key) = entry.attr("key") else {
            continue;
        };
        let dim_name = if key == "time" || key == "elevation" {
            key.to_owned()
        } else if let Some(custom) = key.strip_prefix("custom_dimension_") {
            custom.to_owned()
        } else {
            continue;
        };
        let Some(info) = entry.child("dimensionInfo") else {
            continue;
        };
        if info.child_bool("enabled") == Some(false) {
            continue;
        }
        let default_value = info.child("defaultValue").and_then(|dv| {
            dv.child_text("strategy")
                .or_else(|| dv.child_text("referenceValue"))
        });
        let extent_values = info
            .child_text("presentation")
            .into_iter()
            .collect::<Vec<_>>();
        dims.push(DimensionDomain {
            name: dim_name,
            units: info.child_text("units"),
            unit_symbol: info.child_text("unitSymbol"),
            default_value,
            nearest_match: info.child_bool("nearestMatchEnabled").unwrap_or(false),
            extent_values,
        });
    }
    dims
}

/// Parse `<metadata><entry key="JDBC_VIRTUAL_TABLE"><virtualTable>` into [`SqlViewDef`] (`MIG-10`, `R16`).
pub fn parse_sql_view_metadata(
    res_root: &XmlNode,
    rel_path: &str,
    entity: &str,
    findings: &mut Vec<MigrationFinding>,
) -> Option<SqlViewDef> {
    let entry = res_root.metadata_entry("JDBC_VIRTUAL_TABLE")?;
    let vt = entry.child("virtualTable").unwrap_or(entry);
    let sql = vt.child_text("sql")?;

    let geom_node = vt.child("geometry");
    let geometry_column = geom_node.and_then(|g| g.child_text("name"));
    let geometry_srid = geom_node
        .and_then(|g| g.child_i64("srid"))
        .and_then(|v| i32::try_from(v).ok());
    let key_column = vt.child_text("keyColumn");

    let mut params = Vec::new();
    let mut declared_names = BTreeSet::new();

    for pnode in vt.children_named("parameter") {
        let Some(pname) = pnode.child_text("name") else {
            continue;
        };
        declared_names.insert(pname.clone());
        let default_value = pnode.child_text("defaultValue").unwrap_or_default();
        let validation_regex = pnode.child_text("regexpValidator").unwrap_or_default();

        // Enforce R16 / SEC-10 regex validation check!
        if validation_regex.trim().is_empty() {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Warning,
                source_path: rel_path.to_owned(),
                entity: entity.to_owned(),
                message: format!(
                    "SQL View parameter '{pname}' has no regexpValidator; GeoServer-RS requires explicit regex validation to prevent SQL injection (R16, SEC-10)"
                ),
            });
        } else if let Err(err) = Regex::new(&validation_regex) {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Warning,
                source_path: rel_path.to_owned(),
                entity: entity.to_owned(),
                message: format!(
                    "SQL View parameter '{pname}' has invalid regexpValidator '{validation_regex}': {err} (R16)"
                ),
            });
        }

        params.push(SqlViewParam {
            name: pname,
            default_value,
            validation_regex,
        });
    }

    // Warn if `%param%` placeholders in SQL are missing a `<parameter>` definition.
    static PLACEHOLDER_RE: OnceLock<Regex> = OnceLock::new();
    let ph_re = PLACEHOLDER_RE
        .get_or_init(|| Regex::new(r"%([A-Za-z_][A-Za-z0-9_]*)%").expect("valid static regex"));
    for cap in ph_re.captures_iter(&sql) {
        let ph_name = &cap[1];
        if !declared_names.contains(ph_name) {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Warning,
                source_path: rel_path.to_owned(),
                entity: entity.to_owned(),
                message: format!(
                    "SQL View references placeholder '%{ph_name}%' without a declared <parameter> validator (R16)"
                ),
            });
        }
    }

    Some(SqlViewDef {
        sql,
        geometry_column,
        geometry_srid,
        key_column,
        params,
    })
}

#[allow(clippy::too_many_arguments)]
fn collect_raw_layer_groups(
    data_dir: &Path,
    dir: &Path,
    ws_id: Option<WorkspaceId>,
    ws_name: Option<&str>,
    out: &mut Vec<RawLayerGroup>,
    group_id_by_legacy: &mut BTreeMap<String, LayerGroupId>,
    group_id_by_name: &mut BTreeMap<String, LayerGroupId>,
    findings: &mut Vec<MigrationFinding>,
) {
    if !dir.is_dir() {
        return;
    }
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
            {
                files.push(p);
            }
        }
    }
    files.sort();

    for f in files {
        let rel = relative_display(data_dir, &f);
        let root = match parse_xml_file(&f) {
            Ok(n) => n,
            Err(err) => {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Error,
                    source_path: rel,
                    entity: "layergroup".to_owned(),
                    message: format!("failed to parse layergroup XML: {err}"),
                });
                continue;
            }
        };
        if root.name != "layerGroup" {
            continue;
        }
        let new_id = LayerGroupId::new();
        let legacy_id = root.child_text("id");
        let name = root.child_text("name").unwrap_or_else(|| {
            f.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("unnamed_group")
                .to_owned()
        });
        if let Some(ref lid) = legacy_id {
            group_id_by_legacy.insert(lid.clone(), new_id);
        }
        let qname = match ws_name {
            Some(ws) => format!("{ws}:{name}"),
            None => name,
        };
        group_id_by_name.insert(qname, new_id);

        out.push(RawLayerGroup {
            legacy_id,
            new_id,
            workspace_id: ws_id,
            workspace_name: ws_name.map(ToOwned::to_owned),
            source_path: rel,
            root,
        });
    }
}

fn resolve_layer_group(
    raw: RawLayerGroup,
    layer_id_by_legacy: &BTreeMap<String, LayerId>,
    layer_id_by_qname: &BTreeMap<String, LayerId>,
    group_id_by_legacy: &BTreeMap<String, LayerGroupId>,
    group_id_by_name: &BTreeMap<String, LayerGroupId>,
    style_id_by_legacy: &BTreeMap<String, StyleId>,
    findings: &mut Vec<MigrationFinding>,
) -> Option<LayerGroupInfo> {
    let _ = raw.legacy_id;
    let name = raw.root.child_text("name")?;
    let entity = match raw.workspace_name.as_deref() {
        Some(ws) => format!("layergroup:{ws}:{name}"),
        None => format!("layergroup:{name}"),
    };

    let mode = match raw
        .root
        .child_text("mode")
        .unwrap_or_default()
        .to_ascii_uppercase()
        .as_str()
    {
        "OPAQUE_CONTAINER" | "OPAQUE" => LayerGroupMode::Opaque,
        "NAMED" => LayerGroupMode::Named,
        "CONTAINER" => LayerGroupMode::Container,
        "EO" | "EARTH_OBSERVATION" => LayerGroupMode::EarthObservation,
        _ => LayerGroupMode::Single,
    };

    // Positional style overrides from `<styles><style>...</style>...</styles>`.
    let style_overrides: Vec<Option<StyleId>> = raw
        .root
        .child("styles")
        .map(|sn| {
            sn.children
                .iter()
                .map(|c| {
                    c.child_text("id")
                        .and_then(|sid| style_id_by_legacy.get(&sid).copied())
                })
                .collect()
        })
        .unwrap_or_default();

    // Publishables container (`<publishables>` in modern XML, or `<layers>` in older XML).
    let pub_nodes: Vec<&XmlNode> = if let Some(p) = raw.root.child("publishables") {
        p.children.iter().collect()
    } else if let Some(l) = raw.root.child("layers") {
        l.children.iter().collect()
    } else {
        Vec::new()
    };

    let mut items = Vec::new();
    for (idx, pnode) in pub_nodes.iter().enumerate() {
        let override_style_id = style_overrides.get(idx).copied().flatten();
        let is_group = pnode
            .attr("type")
            .is_some_and(|t| t.eq_ignore_ascii_case("layerGroup"))
            || pnode.name.eq_ignore_ascii_case("layerGroup");
        let target_ref = pnode.child_text("id").or_else(|| pnode.child_text("name"));
        let Some(tref) = target_ref else {
            continue;
        };

        if is_group {
            if let Some(&gid) = group_id_by_legacy
                .get(&tref)
                .or_else(|| group_id_by_name.get(&tref))
            {
                items.push(LayerGroupTarget::Group { group_id: gid });
            } else {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Warning,
                    source_path: raw.source_path.clone(),
                    entity: entity.clone(),
                    message: format!("layerGroup references unknown nested group '{tref}'"),
                });
            }
        } else if let Some(&lid) = layer_id_by_legacy
            .get(&tref)
            .or_else(|| layer_id_by_qname.get(&tref))
        {
            items.push(LayerGroupTarget::Layer {
                layer_id: lid,
                override_style_id,
            });
        } else {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Warning,
                source_path: raw.source_path.clone(),
                entity: entity.clone(),
                message: format!("layerGroup references unknown layer '{tref}'"),
            });
        }
    }

    let (bounds, bounds_crs) = raw
        .root
        .child("bounds")
        .and_then(parse_bbox_node)
        .map(|(b, c)| (Some(b), c))
        .unwrap_or((None, None));

    let mut group = LayerGroupInfo::new(raw.workspace_id, name);
    group.id = raw.new_id;
    group.title = raw.root.child_text("title");
    group.abstract_text = raw
        .root
        .child_text_any(&["abstractTxt", "abstract", "abstrct"]);
    group.mode = mode;
    group.bounds = bounds;
    group.bounds_crs = bounds_crs;
    group.items = items;
    group.enabled = raw.root.child_bool("enabled").unwrap_or(true);
    group.advertised = raw.root.child_bool("advertised").unwrap_or(true);
    group.localized_titles = raw.root.collect_localized_map("internationalTitle");
    group.localized_abstracts = raw.root.collect_localized_map("internationalAbstract");
    group.keywords = raw.root.collect_string_list("keywords");
    Some(group)
}

fn list_subdirs_sorted(dir: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                dirs.push(p);
            }
        }
    }
    dirs.sort();
    dirs
}
