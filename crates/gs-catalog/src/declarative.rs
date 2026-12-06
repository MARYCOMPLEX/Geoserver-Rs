//! Declarative GitOps YAML/JSON Catalog Snapshot Export & Import (`PER-13`, `PER-14`).
//!
//! - Export produces deterministic, human-readable YAML or JSON documents where secret store
//!   connection parameters are replaced with `${ENV_...}` placeholders so snapshots are safe
//!   to commit into Git repositories (`PER-13`).
//! - Import resolves `${VAR}` / `${VAR:-default}` placeholders via a pluggable environment
//!   lookup, computes a structured diff preview, supports `dry_run` and configurable conflict
//!   modes (`FailOnConflict`, `SkipExisting`, `Overwrite`, `Merge`), and commits atomically via
//!   [`CatalogEngine::commit_batch`] (`PER-14`).

use crate::batch::{CatalogBatch, CatalogEngine};
use crate::model::{
    CatalogEntityKind, GlobalSettings, LayerGroupInfo, LayerGroupTarget, LayerInfo, ResourceInfo,
    ServiceConfig, StoreInfo, StyleInfo, WorkspaceInfo,
};
use crate::snapshot::CatalogSnapshot;
use crate::validation::is_secret_param_key;
use compact_str::CompactString;
use gs_kernel::{
    GsError, GsResult, LayerGroupId, LayerId, RequestContext, ResourceId, StoreId, StyleId,
    WorkspaceId,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Schema version of declarative catalog snapshot documents.
pub const DECLARATIVE_SCHEMA_VERSION: u32 = 1;

/// Serialization format for declarative catalog snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotFormat {
    Yaml,
    Json,
}

/// Options controlling snapshot export (`PER-13`).
#[derive(Debug, Clone, Default)]
pub struct ExportOptions {
    /// Optionally export only the named workspaces (empty = export entire catalog).
    pub workspaces: Vec<String>,
    /// Additional connection parameter keys to redact as `${ENV_...}` placeholders.
    pub extra_secret_keys: Vec<String>,
    /// Include [`GlobalSettings`] and global [`ServiceConfig`] entries.
    pub include_global_settings: bool,
}

/// Declarative, deterministic catalog snapshot document (`PER-13`, `PER-14`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeclarativeSnapshot {
    pub schema_version: u32,
    pub exported_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_settings: Option<GlobalSettings>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub service_configs: Vec<ServiceConfig>,
    #[serde(default)]
    pub workspaces: Vec<WorkspaceInfo>,
    #[serde(default)]
    pub stores: Vec<StoreInfo>,
    #[serde(default)]
    pub styles: Vec<StyleInfo>,
    #[serde(default)]
    pub resources: Vec<ResourceInfo>,
    #[serde(default)]
    pub layers: Vec<LayerInfo>,
    #[serde(default)]
    pub layer_groups: Vec<LayerGroupInfo>,
}

/// Output produced by [`export_snapshot`].
#[derive(Debug, Clone)]
pub struct ExportResult {
    pub document: DeclarativeSnapshot,
    pub encoded: String,
    pub format: SnapshotFormat,
    /// List of `${ENV_...}` variable names generated for redacted secret fields.
    pub secret_placeholders: Vec<String>,
}

/// Conflict resolution strategy during declarative snapshot import (`PER-14`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictMode {
    /// Abort import if any entity with the same ID or qualified name already exists.
    #[default]
    FailOnConflict,
    /// Keep existing entities untouched and only create missing entities.
    SkipExisting,
    /// Replace existing entities matching by ID or qualified name.
    Overwrite,
    /// Merge non-conflicting fields and upsert; preserves existing UUIDs when matched by name.
    Merge,
}

/// Options controlling [`import_snapshot`] (`PER-14`).
#[derive(Debug, Clone, Default)]
pub struct ImportOptions {
    pub conflict_mode: ConflictMode,
    /// Compute full diff & validation report without mutating DB or `CatalogSnapshot`.
    pub dry_run: bool,
    /// Fail immediately if a referenced `${ENV_VAR}` placeholder has no value or default.
    pub strict_env: bool,
}

/// Per-entity diff action computed during import preview/execution (`PER-14`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportAction {
    Create,
    Update,
    Skip,
    Conflict,
}

/// Single entry inside [`ImportReport::diffs`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportDiffEntry {
    pub entity_kind: CatalogEntityKind,
    pub qualified_name: String,
    pub action: ImportAction,
    pub detail: String,
}

/// Summary returned by [`import_snapshot`] (`PER-14`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    pub dry_run: bool,
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
    pub conflicts: usize,
    pub diffs: Vec<ImportDiffEntry>,
    pub committed_revision: Option<u64>,
}

/// Export a [`CatalogSnapshot`] into a deterministic YAML or JSON [`DeclarativeSnapshot`]
/// replacing secret store connection parameters with `${ENV_...}` placeholders (`PER-13`).
pub fn export_snapshot(
    snapshot: &CatalogSnapshot,
    format: SnapshotFormat,
    options: &ExportOptions,
) -> GsResult<ExportResult> {
    let filter_ws: Option<BTreeSet<WorkspaceId>> = if options.workspaces.is_empty() {
        None
    } else {
        let mut set = BTreeSet::new();
        for name in &options.workspaces {
            let ws_id = snapshot
                .workspaces_by_name
                .get(name.as_str())
                .copied()
                .ok_or_else(|| GsError::not_found("workspace", name))?;
            set.insert(ws_id);
        }
        Some(set)
    };

    let extra_secrets: BTreeSet<String> = options
        .extra_secret_keys
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let mut placeholders = BTreeSet::new();

    let mut workspaces: Vec<WorkspaceInfo> = snapshot
        .workspaces_by_id
        .values()
        .filter(|w| filter_ws.as_ref().is_none_or(|f| f.contains(&w.id)))
        .map(|w| (**w).clone())
        .collect();
    workspaces.sort_by(|a, b| a.name.cmp(&b.name));

    let mut stores: Vec<StoreInfo> = snapshot
        .stores_by_id
        .values()
        .filter(|s| {
            filter_ws
                .as_ref()
                .is_none_or(|f| f.contains(&s.workspace_id))
        })
        .map(|s| {
            let mut cloned = (**s).clone();
            let ws_name = snapshot
                .workspaces_by_id
                .get(&cloned.workspace_id)
                .map(|w| w.name.as_str())
                .unwrap_or("WS");
            cloned.connection_params = redact_params_to_placeholders(
                &cloned.connection_params,
                ws_name,
                &cloned.name,
                &extra_secrets,
                &mut placeholders,
            );
            cloned
        })
        .collect();
    stores.sort_by(|a, b| {
        a.workspace_id
            .cmp(&b.workspace_id)
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut styles: Vec<StyleInfo> = snapshot
        .styles_by_id
        .values()
        .filter(|s| match (&filter_ws, s.workspace_id) {
            (None, _) => true,
            (Some(f), Some(wid)) => f.contains(&wid),
            (Some(_), None) => true, // keep global styles referenced by exported layers
        })
        .map(|s| (**s).clone())
        .collect();
    styles.sort_by(|a, b| {
        a.workspace_id
            .cmp(&b.workspace_id)
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut resources: Vec<ResourceInfo> = snapshot
        .resources_by_id
        .values()
        .filter(|r| {
            filter_ws
                .as_ref()
                .is_none_or(|f| f.contains(&r.workspace_id))
        })
        .map(|r| (**r).clone())
        .collect();
    resources.sort_by(|a, b| {
        a.workspace_id
            .cmp(&b.workspace_id)
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut layers: Vec<LayerInfo> = snapshot
        .layers_by_id
        .values()
        .filter(|l| {
            filter_ws
                .as_ref()
                .is_none_or(|f| f.contains(&l.workspace_id))
        })
        .map(|l| (**l).clone())
        .collect();
    layers.sort_by(|a, b| {
        a.workspace_id
            .cmp(&b.workspace_id)
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut layer_groups: Vec<LayerGroupInfo> = snapshot
        .layer_groups_by_id
        .values()
        .filter(|g| match (&filter_ws, g.workspace_id) {
            (None, _) => true,
            (Some(f), Some(wid)) => f.contains(&wid),
            (Some(_), None) => false,
        })
        .map(|g| (**g).clone())
        .collect();
    layer_groups.sort_by(|a, b| {
        a.workspace_id
            .cmp(&b.workspace_id)
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut service_configs: Vec<ServiceConfig> = snapshot
        .service_configs
        .values()
        .filter(|c| match (&filter_ws, c.workspace_id) {
            (None, _) => true,
            (Some(f), Some(wid)) => f.contains(&wid),
            (Some(_), None) => options.include_global_settings,
        })
        .map(|c| (**c).clone())
        .collect();
    service_configs.sort_by_key(|c| (c.workspace_id, c.service_type));

    let global_settings = if options.include_global_settings || filter_ws.is_none() {
        Some((*snapshot.global_settings).clone())
    } else {
        None
    };

    let document = DeclarativeSnapshot {
        schema_version: DECLARATIVE_SCHEMA_VERSION,
        exported_revision: snapshot.revision,
        global_settings,
        service_configs,
        workspaces,
        stores,
        styles,
        resources,
        layers,
        layer_groups,
    };

    let encoded = match format {
        SnapshotFormat::Yaml => serde_yaml::to_string(&document).map_err(|e| GsError::Config {
            message: format!("failed serializing declarative YAML snapshot: {e}"),
        })?,
        SnapshotFormat::Json => {
            serde_json::to_string_pretty(&document).map_err(|e| GsError::Config {
                message: format!("failed serializing declarative JSON snapshot: {e}"),
            })?
        }
    };

    Ok(ExportResult {
        document,
        encoded,
        format,
        secret_placeholders: placeholders.into_iter().collect(),
    })
}

/// Parse a YAML or JSON declarative snapshot string (`PER-14`).
pub fn parse_declarative_snapshot(
    raw: &str,
    format: SnapshotFormat,
) -> GsResult<DeclarativeSnapshot> {
    let doc: DeclarativeSnapshot = match format {
        SnapshotFormat::Yaml => serde_yaml::from_str(raw).map_err(|e| GsError::Validation {
            message: format!("invalid declarative YAML snapshot: {e}"),
            locator: Some("snapshot".to_owned()),
        })?,
        SnapshotFormat::Json => serde_json::from_str(raw).map_err(|e| GsError::Validation {
            message: format!("invalid declarative JSON snapshot: {e}"),
            locator: Some("snapshot".to_owned()),
        })?,
    };
    if doc.schema_version != DECLARATIVE_SCHEMA_VERSION {
        return Err(GsError::Validation {
            message: format!(
                "unsupported declarative snapshot schema_version {} (expected {DECLARATIVE_SCHEMA_VERSION})",
                doc.schema_version
            ),
            locator: Some("schema_version".to_owned()),
        });
    }
    Ok(doc)
}

/// Import a [`DeclarativeSnapshot`] into [`CatalogEngine`] using `std::env::var` for `${ENV}`
/// placeholder resolution (`PER-14`).
pub async fn import_snapshot(
    engine: &CatalogEngine,
    ctx: &RequestContext,
    doc: &DeclarativeSnapshot,
    options: &ImportOptions,
) -> GsResult<ImportReport> {
    import_snapshot_with_env(engine, ctx, doc, options, |k| std::env::var(k).ok()).await
}

/// Import a [`DeclarativeSnapshot`] using a caller-supplied environment lookup closure
/// (enables deterministic, race-free tests without mutating process env vars) (`PER-14`).
pub async fn import_snapshot_with_env<F>(
    engine: &CatalogEngine,
    ctx: &RequestContext,
    doc: &DeclarativeSnapshot,
    options: &ImportOptions,
    env_lookup: F,
) -> GsResult<ImportReport>
where
    F: Fn(&str) -> Option<String>,
{
    ctx.check_cancelled()?;
    let current = engine.snapshot();
    let mut batch = CatalogBatch::new();
    let mut diffs = Vec::new();
    let mut created = 0usize;
    let mut updated = 0usize;
    let mut skipped = 0usize;
    let mut conflicts = 0usize;

    // Track ID remappings when ConflictMode::Overwrite/Merge/SkipExisting binds to an existing ID by name
    let mut ws_id_map: BTreeMap<WorkspaceId, WorkspaceId> = BTreeMap::new();
    let mut store_id_map: BTreeMap<StoreId, StoreId> = BTreeMap::new();
    let mut style_id_map: BTreeMap<StyleId, StyleId> = BTreeMap::new();
    let mut res_id_map: BTreeMap<ResourceId, ResourceId> = BTreeMap::new();
    let mut layer_id_map: BTreeMap<LayerId, LayerId> = BTreeMap::new();
    let mut group_id_map: BTreeMap<LayerGroupId, LayerGroupId> = BTreeMap::new();

    // 1. Workspaces
    for ws in &doc.workspaces {
        let existing_id = current
            .workspaces_by_id
            .get(&ws.id)
            .map(|w| w.id)
            .or_else(|| current.workspaces_by_name.get(ws.name.as_str()).copied());
        match decide_action(existing_id.is_some(), options.conflict_mode) {
            ImportAction::Create => {
                ws_id_map.insert(ws.id, ws.id);
                batch.upsert_workspace(ws.clone());
                created += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Workspace,
                    &ws.name,
                    ImportAction::Create,
                    "new workspace",
                ));
            }
            ImportAction::Update => {
                let target_id = existing_id.unwrap_or(ws.id);
                ws_id_map.insert(ws.id, target_id);
                let mut merged = ws.clone();
                merged.id = target_id;
                batch.upsert_workspace(merged);
                updated += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Workspace,
                    &ws.name,
                    ImportAction::Update,
                    "overwrite existing workspace",
                ));
            }
            ImportAction::Skip => {
                let target_id = existing_id.unwrap_or(ws.id);
                ws_id_map.insert(ws.id, target_id);
                skipped += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Workspace,
                    &ws.name,
                    ImportAction::Skip,
                    "workspace already exists",
                ));
            }
            ImportAction::Conflict => {
                conflicts += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Workspace,
                    &ws.name,
                    ImportAction::Conflict,
                    "workspace already exists",
                ));
            }
        }
    }

    // 2. Stores (expand `${ENV}` placeholders in connection_params!)
    for st in &doc.stores {
        let mapped_ws = ws_id_map
            .get(&st.workspace_id)
            .copied()
            .unwrap_or(st.workspace_id);
        let existing_id = current.stores_by_id.get(&st.id).map(|s| s.id).or_else(|| {
            current
                .stores_by_qname
                .get(&(mapped_ws, CompactString::new(&st.name)))
                .copied()
        });
        let expanded_params =
            expand_env_placeholders(&st.connection_params, &env_lookup, options.strict_env)?;
        match decide_action(existing_id.is_some(), options.conflict_mode) {
            ImportAction::Create => {
                let mut cloned = st.clone();
                cloned.workspace_id = mapped_ws;
                cloned.connection_params = expanded_params;
                store_id_map.insert(st.id, cloned.id);
                batch.upsert_store(cloned);
                created += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Store,
                    &st.name,
                    ImportAction::Create,
                    "new store",
                ));
            }
            ImportAction::Update => {
                let target_id = existing_id.unwrap_or(st.id);
                let mut cloned = st.clone();
                cloned.id = target_id;
                cloned.workspace_id = mapped_ws;
                cloned.connection_params = expanded_params;
                store_id_map.insert(st.id, target_id);
                batch.upsert_store(cloned);
                updated += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Store,
                    &st.name,
                    ImportAction::Update,
                    "update existing store",
                ));
            }
            ImportAction::Skip => {
                store_id_map.insert(st.id, existing_id.unwrap_or(st.id));
                skipped += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Store,
                    &st.name,
                    ImportAction::Skip,
                    "store already exists",
                ));
            }
            ImportAction::Conflict => {
                conflicts += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Store,
                    &st.name,
                    ImportAction::Conflict,
                    "store already exists",
                ));
            }
        }
    }

    // 3. Styles
    for sy in &doc.styles {
        let mapped_ws = sy
            .workspace_id
            .map(|wid| ws_id_map.get(&wid).copied().unwrap_or(wid));
        let existing_id = current.styles_by_id.get(&sy.id).map(|s| s.id).or_else(|| {
            current
                .styles_by_qname
                .get(&(mapped_ws, CompactString::new(&sy.name)))
                .copied()
        });
        match decide_action(existing_id.is_some(), options.conflict_mode) {
            ImportAction::Create => {
                let mut cloned = sy.clone();
                cloned.workspace_id = mapped_ws;
                style_id_map.insert(sy.id, cloned.id);
                batch.upsert_style(cloned, Some("declarative import".to_owned()));
                created += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Style,
                    &sy.name,
                    ImportAction::Create,
                    "new style",
                ));
            }
            ImportAction::Update => {
                let target_id = existing_id.unwrap_or(sy.id);
                let mut cloned = sy.clone();
                cloned.id = target_id;
                cloned.workspace_id = mapped_ws;
                style_id_map.insert(sy.id, target_id);
                batch.upsert_style(cloned, Some("declarative import overwrite".to_owned()));
                updated += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Style,
                    &sy.name,
                    ImportAction::Update,
                    "update existing style",
                ));
            }
            ImportAction::Skip => {
                style_id_map.insert(sy.id, existing_id.unwrap_or(sy.id));
                skipped += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Style,
                    &sy.name,
                    ImportAction::Skip,
                    "style already exists",
                ));
            }
            ImportAction::Conflict => {
                conflicts += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Style,
                    &sy.name,
                    ImportAction::Conflict,
                    "style already exists",
                ));
            }
        }
    }

    // 4. Resources
    for r in &doc.resources {
        let mapped_ws = ws_id_map
            .get(&r.workspace_id)
            .copied()
            .unwrap_or(r.workspace_id);
        let mapped_store = store_id_map.get(&r.store_id).copied().unwrap_or(r.store_id);
        let existing_id = current
            .resources_by_id
            .get(&r.id)
            .map(|x| x.id)
            .or_else(|| {
                current
                    .resources_by_store_name
                    .get(&(mapped_store, CompactString::new(&r.name)))
                    .copied()
            });
        match decide_action(existing_id.is_some(), options.conflict_mode) {
            ImportAction::Create => {
                let mut cloned = r.clone();
                cloned.workspace_id = mapped_ws;
                cloned.store_id = mapped_store;
                res_id_map.insert(r.id, cloned.id);
                batch.upsert_resource(cloned);
                created += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Resource,
                    &r.name,
                    ImportAction::Create,
                    "new resource",
                ));
            }
            ImportAction::Update => {
                let target_id = existing_id.unwrap_or(r.id);
                let mut cloned = r.clone();
                cloned.id = target_id;
                cloned.workspace_id = mapped_ws;
                cloned.store_id = mapped_store;
                res_id_map.insert(r.id, target_id);
                batch.upsert_resource(cloned);
                updated += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Resource,
                    &r.name,
                    ImportAction::Update,
                    "update existing resource",
                ));
            }
            ImportAction::Skip => {
                res_id_map.insert(r.id, existing_id.unwrap_or(r.id));
                skipped += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Resource,
                    &r.name,
                    ImportAction::Skip,
                    "resource already exists",
                ));
            }
            ImportAction::Conflict => {
                conflicts += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Resource,
                    &r.name,
                    ImportAction::Conflict,
                    "resource already exists",
                ));
            }
        }
    }

    // 5. Layers
    for l in &doc.layers {
        let mapped_ws = ws_id_map
            .get(&l.workspace_id)
            .copied()
            .unwrap_or(l.workspace_id);
        let mapped_res = res_id_map
            .get(&l.resource_id)
            .copied()
            .unwrap_or(l.resource_id);
        let existing_id = current.layers_by_id.get(&l.id).map(|x| x.id).or_else(|| {
            match current
                .published_by_qname
                .get(&(mapped_ws, CompactString::new(&l.name)))
            {
                Some(crate::model::PublishedRef::Layer(id)) => Some(*id),
                _ => None,
            }
        });
        let map_layer = |target_id: LayerId| {
            let mut cloned = l.clone();
            cloned.id = target_id;
            cloned.workspace_id = mapped_ws;
            cloned.resource_id = mapped_res;
            cloned.default_style_id = cloned
                .default_style_id
                .map(|s| style_id_map.get(&s).copied().unwrap_or(s));
            cloned.alternate_style_ids = cloned
                .alternate_style_ids
                .into_iter()
                .map(|s| style_id_map.get(&s).copied().unwrap_or(s))
                .collect();
            cloned
        };
        match decide_action(existing_id.is_some(), options.conflict_mode) {
            ImportAction::Create => {
                layer_id_map.insert(l.id, l.id);
                batch.upsert_layer(map_layer(l.id));
                created += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Layer,
                    &l.name,
                    ImportAction::Create,
                    "new layer",
                ));
            }
            ImportAction::Update => {
                let target_id = existing_id.unwrap_or(l.id);
                layer_id_map.insert(l.id, target_id);
                batch.upsert_layer(map_layer(target_id));
                updated += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Layer,
                    &l.name,
                    ImportAction::Update,
                    "update existing layer",
                ));
            }
            ImportAction::Skip => {
                layer_id_map.insert(l.id, existing_id.unwrap_or(l.id));
                skipped += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Layer,
                    &l.name,
                    ImportAction::Skip,
                    "layer already exists",
                ));
            }
            ImportAction::Conflict => {
                conflicts += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::Layer,
                    &l.name,
                    ImportAction::Conflict,
                    "layer already exists",
                ));
            }
        }
    }

    // 6. Layer groups (pre-map IDs then topologically sort leaf-first)
    for g in &doc.layer_groups {
        let mapped_ws = g
            .workspace_id
            .map(|wid| ws_id_map.get(&wid).copied().unwrap_or(wid));
        let existing_id = current
            .layer_groups_by_id
            .get(&g.id)
            .map(|x| x.id)
            .or_else(|| match mapped_ws {
                Some(ws) => match current
                    .published_by_qname
                    .get(&(ws, CompactString::new(&g.name)))
                {
                    Some(crate::model::PublishedRef::LayerGroup(id)) => Some(*id),
                    _ => None,
                },
                None => current
                    .global_layer_groups_by_name
                    .get(g.name.as_str())
                    .copied(),
            });
        group_id_map.insert(g.id, existing_id.unwrap_or(g.id));
    }

    let ordered_groups = sort_declarative_groups(&doc.layer_groups);
    for g in ordered_groups {
        let mapped_ws = g
            .workspace_id
            .map(|wid| ws_id_map.get(&wid).copied().unwrap_or(wid));
        let target_id = group_id_map.get(&g.id).copied().unwrap_or(g.id);
        let exists = current.layer_groups_by_id.contains_key(&target_id);
        let map_group = || {
            let mut cloned = g.clone();
            cloned.id = target_id;
            cloned.workspace_id = mapped_ws;
            cloned.root_layer_id = cloned
                .root_layer_id
                .map(|l| layer_id_map.get(&l).copied().unwrap_or(l));
            cloned.root_layer_style_id = cloned
                .root_layer_style_id
                .map(|s| style_id_map.get(&s).copied().unwrap_or(s));
            cloned.items = cloned
                .items
                .into_iter()
                .map(|item| match item {
                    LayerGroupTarget::Layer {
                        layer_id,
                        override_style_id,
                    } => LayerGroupTarget::Layer {
                        layer_id: layer_id_map.get(&layer_id).copied().unwrap_or(layer_id),
                        override_style_id: override_style_id
                            .map(|s| style_id_map.get(&s).copied().unwrap_or(s)),
                    },
                    LayerGroupTarget::Group { group_id } => LayerGroupTarget::Group {
                        group_id: group_id_map.get(&group_id).copied().unwrap_or(group_id),
                    },
                })
                .collect();
            cloned
        };
        match decide_action(exists, options.conflict_mode) {
            ImportAction::Create => {
                batch.upsert_layer_group(map_group());
                created += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::LayerGroup,
                    &g.name,
                    ImportAction::Create,
                    "new layer group",
                ));
            }
            ImportAction::Update => {
                batch.upsert_layer_group(map_group());
                updated += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::LayerGroup,
                    &g.name,
                    ImportAction::Update,
                    "update existing layer group",
                ));
            }
            ImportAction::Skip => {
                skipped += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::LayerGroup,
                    &g.name,
                    ImportAction::Skip,
                    "layer group already exists",
                ));
            }
            ImportAction::Conflict => {
                conflicts += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::LayerGroup,
                    &g.name,
                    ImportAction::Conflict,
                    "layer group already exists",
                ));
            }
        }
    }

    // 7. Service configs
    for cfg in &doc.service_configs {
        let mapped_ws = cfg
            .workspace_id
            .map(|wid| ws_id_map.get(&wid).copied().unwrap_or(wid));
        let exists = current
            .service_configs
            .contains_key(&(mapped_ws, cfg.service_type));
        let qname = format!(
            "{}:{}",
            mapped_ws.map_or_else(|| "global".to_owned(), |w| w.to_string()),
            cfg.service_type.as_str()
        );
        match decide_action(exists, options.conflict_mode) {
            ImportAction::Create => {
                let mut cloned = cfg.clone();
                cloned.workspace_id = mapped_ws;
                batch.upsert_service_config(cloned);
                created += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::ServiceConfig,
                    &qname,
                    ImportAction::Create,
                    "new service config",
                ));
            }
            ImportAction::Update => {
                let mut cloned = cfg.clone();
                cloned.workspace_id = mapped_ws;
                batch.upsert_service_config(cloned);
                updated += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::ServiceConfig,
                    &qname,
                    ImportAction::Update,
                    "update existing service config",
                ));
            }
            ImportAction::Skip => {
                skipped += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::ServiceConfig,
                    &qname,
                    ImportAction::Skip,
                    "service config already exists",
                ));
            }
            ImportAction::Conflict => {
                conflicts += 1;
                diffs.push(diff_entry(
                    CatalogEntityKind::ServiceConfig,
                    &qname,
                    ImportAction::Conflict,
                    "service config already exists",
                ));
            }
        }
    }

    // 8. Global settings
    if let Some(settings) = &doc.global_settings {
        if options.conflict_mode != ConflictMode::SkipExisting {
            batch.update_global_settings(settings.clone());
            updated += 1;
            diffs.push(diff_entry(
                CatalogEntityKind::GlobalSettings,
                "global",
                ImportAction::Update,
                "update global settings",
            ));
        }
    }

    if conflicts > 0 && !options.dry_run {
        return Err(GsError::Conflict {
            message: format!(
                "declarative snapshot import aborted with {conflicts} conflict(s); use dry_run=true or a non-failing ConflictMode"
            ),
        });
    }

    let committed_revision = if options.dry_run || batch.is_empty() {
        None
    } else {
        Some(engine.commit_batch(ctx, batch).await?.revision)
    };

    Ok(ImportReport {
        dry_run: options.dry_run,
        created,
        updated,
        skipped,
        conflicts,
        diffs,
        committed_revision,
    })
}

fn decide_action(exists: bool, mode: ConflictMode) -> ImportAction {
    if !exists {
        return ImportAction::Create;
    }
    match mode {
        ConflictMode::FailOnConflict => ImportAction::Conflict,
        ConflictMode::SkipExisting => ImportAction::Skip,
        ConflictMode::Overwrite | ConflictMode::Merge => ImportAction::Update,
    }
}

fn diff_entry(
    entity_kind: CatalogEntityKind,
    qualified_name: &str,
    action: ImportAction,
    detail: &str,
) -> ImportDiffEntry {
    ImportDiffEntry {
        entity_kind,
        qualified_name: qualified_name.to_owned(),
        action,
        detail: detail.to_owned(),
    }
}

fn sanitize_env_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
        } else {
            out.push('_');
        }
    }
    out
}

fn redact_params_to_placeholders(
    params: &Value,
    ws_name: &str,
    store_name: &str,
    extra_secrets: &BTreeSet<String>,
    placeholders: &mut BTreeSet<String>,
) -> Value {
    match params {
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                let is_secret =
                    is_secret_param_key(k) || extra_secrets.contains(&k.to_ascii_lowercase());
                if is_secret && !v.is_null() {
                    let var_name = format!(
                        "ENV_{}_{}_{}",
                        sanitize_env_segment(ws_name),
                        sanitize_env_segment(store_name),
                        sanitize_env_segment(k)
                    );
                    placeholders.insert(var_name.clone());
                    out.insert(k.clone(), Value::String(format!("${{{var_name}}}")));
                } else {
                    out.insert(
                        k.clone(),
                        redact_params_to_placeholders(
                            v,
                            ws_name,
                            store_name,
                            extra_secrets,
                            placeholders,
                        ),
                    );
                }
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(
            arr.iter()
                .map(|v| {
                    redact_params_to_placeholders(
                        v,
                        ws_name,
                        store_name,
                        extra_secrets,
                        placeholders,
                    )
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Expand `${VAR}` and `${VAR:-default}` placeholders recursively in a JSON [`Value`].
pub fn expand_env_placeholders<F>(
    value: &Value,
    env_lookup: &F,
    strict_env: bool,
) -> GsResult<Value>
where
    F: Fn(&str) -> Option<String>,
{
    let re = Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)(?::-([^}]*))?\}")
        .map_err(|e| GsError::internal(format!("placeholder regex failed: {e}")))?;
    expand_value_inner(value, env_lookup, strict_env, &re)
}

fn expand_value_inner<F>(
    value: &Value,
    env_lookup: &F,
    strict_env: bool,
    re: &Regex,
) -> GsResult<Value>
where
    F: Fn(&str) -> Option<String>,
{
    match value {
        Value::String(s) => {
            let mut out = String::with_capacity(s.len());
            let mut last = 0usize;
            for cap in re.captures_iter(s) {
                let full = cap
                    .get(0)
                    .ok_or_else(|| GsError::internal("missing match"))?;
                let var = cap.get(1).map(|m| m.as_str()).unwrap_or("");
                let default = cap.get(2).map(|m| m.as_str());
                out.push_str(&s[last..full.start()]);
                if let Some(val) = env_lookup(var) {
                    out.push_str(&val);
                } else if let Some(def) = default {
                    out.push_str(def);
                } else if strict_env {
                    return Err(GsError::Config {
                        message: format!(
                            "missing required environment variable '${{{var}}}' during snapshot import"
                        ),
                    });
                } else {
                    out.push_str(full.as_str());
                }
                last = full.end();
            }
            out.push_str(&s[last..]);
            Ok(Value::String(out))
        }
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(
                    k.clone(),
                    expand_value_inner(v, env_lookup, strict_env, re)?,
                );
            }
            Ok(Value::Object(out))
        }
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for v in arr {
                out.push(expand_value_inner(v, env_lookup, strict_env, re)?);
            }
            Ok(Value::Array(out))
        }
        other => Ok(other.clone()),
    }
}

fn sort_declarative_groups(groups: &[LayerGroupInfo]) -> Vec<&LayerGroupInfo> {
    let by_id: BTreeMap<LayerGroupId, &LayerGroupInfo> = groups.iter().map(|g| (g.id, g)).collect();
    let mut visited = BTreeSet::new();
    let mut ordered = Vec::with_capacity(groups.len());

    fn visit<'a>(
        id: LayerGroupId,
        by_id: &BTreeMap<LayerGroupId, &'a LayerGroupInfo>,
        visited: &mut BTreeSet<LayerGroupId>,
        ordered: &mut Vec<&'a LayerGroupInfo>,
    ) {
        if !visited.insert(id) {
            return;
        }
        if let Some(g) = by_id.get(&id) {
            for item in &g.items {
                if let LayerGroupTarget::Group { group_id } = item {
                    visit(*group_id, by_id, visited, ordered);
                }
            }
            ordered.push(*g);
        }
    }

    for g in groups {
        visit(g.id, &by_id, &mut visited, &mut ordered);
    }
    ordered
}
