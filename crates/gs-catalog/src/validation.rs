//! Catalog domain validation, LayerGroup cycle detection & flattening, and AES-256-GCM
//! connection parameter encryption (`CAT-05`, `CAT-06`, `CAT-18`, `CAT-19`, `PER-06`).

use crate::model::{
    LayerGroupInfo, LayerGroupMode, LayerGroupTarget, LayerInfo, ResourceInfo, ServiceConfig,
    StoreInfo, StyleInfo, WorkspaceInfo,
};
use crate::snapshot::CatalogSnapshot;
use compact_str::CompactString;
use gs_kernel::{
    validate_layer_group_name, validate_layer_name, validate_store_name, validate_style_name,
    validate_workspace_name, GsError, GsResult, KeyRing, LayerGroupId, LayerId, StyleId,
    WorkspaceId,
};
use serde_json::Value;
use std::collections::{BTreeSet, HashSet};

/// Maximum permitted nesting depth for nested [`LayerGroupInfo`] hierarchies (`CAT-06`).
pub const MAX_LAYER_GROUP_DEPTH: usize = 32;

/// Validate a [`WorkspaceInfo`] against naming rules and uniqueness inside `snapshot` (`CAT-19`).
pub fn validate_workspace(snapshot: &CatalogSnapshot, ws: &WorkspaceInfo) -> GsResult<()> {
    validate_workspace_name(&ws.name)?;
    if ws.namespace_uri.trim().is_empty() {
        return Err(GsError::Validation {
            message: "workspace namespace_uri must not be empty".to_owned(),
            locator: Some("namespace_uri".to_owned()),
        });
    }
    if let Some(&existing_id) = snapshot.workspaces_by_name.get(ws.name.as_str()) {
        if existing_id != ws.id {
            return Err(GsError::Conflict {
                message: format!("workspace name '{}' already exists", ws.name),
            });
        }
    }
    Ok(())
}

/// Validate a [`StoreInfo`] against naming rules, workspace existence, and uniqueness (`CAT-19`).
pub fn validate_store(snapshot: &CatalogSnapshot, store: &StoreInfo) -> GsResult<()> {
    validate_store_name(&store.name)?;
    if store.store_type.trim().is_empty() {
        return Err(GsError::Validation {
            message: "store_type must not be empty".to_owned(),
            locator: Some("store_type".to_owned()),
        });
    }
    if !snapshot.workspaces_by_id.contains_key(&store.workspace_id) {
        return Err(GsError::NotFound {
            entity: "workspace".to_owned(),
            identifier: store.workspace_id.to_string(),
        });
    }
    if !store.connection_params.is_object() {
        return Err(GsError::Validation {
            message: "store connection_params must be a JSON object".to_owned(),
            locator: Some("connection_params".to_owned()),
        });
    }
    if let Some(&existing_id) = snapshot
        .stores_by_qname
        .get(&(store.workspace_id, CompactString::new(&store.name)))
    {
        if existing_id != store.id {
            return Err(GsError::Conflict {
                message: format!(
                    "store '{}' already exists in workspace {}",
                    store.name, store.workspace_id
                ),
            });
        }
    }
    Ok(())
}

/// Validate a [`ResourceInfo`] including CRS, SQL view regex definitions, and references (`CAT-19`, `CAT-30`).
pub fn validate_resource(snapshot: &CatalogSnapshot, res: &ResourceInfo) -> GsResult<()> {
    validate_layer_name(&res.name)?;
    if res.native_name.trim().is_empty() {
        return Err(GsError::Validation {
            message: "resource native_name must not be empty".to_owned(),
            locator: Some("native_name".to_owned()),
        });
    }
    if res.declared_crs.authority.trim().is_empty() || res.declared_crs.code.trim().is_empty() {
        return Err(GsError::Validation {
            message: "resource declared_crs must specify authority and code".to_owned(),
            locator: Some("declared_crs".to_owned()),
        });
    }
    if !snapshot.workspaces_by_id.contains_key(&res.workspace_id) {
        return Err(GsError::NotFound {
            entity: "workspace".to_owned(),
            identifier: res.workspace_id.to_string(),
        });
    }
    let store = snapshot
        .stores_by_id
        .get(&res.store_id)
        .ok_or_else(|| GsError::not_found("store", res.store_id.to_string()))?;
    if store.workspace_id != res.workspace_id {
        return Err(GsError::Validation {
            message: format!(
                "resource workspace {} does not match parent store workspace {}",
                res.workspace_id, store.workspace_id
            ),
            locator: Some("store_id".to_owned()),
        });
    }
    if let Some(&existing_id) = snapshot
        .resources_by_store_name
        .get(&(res.store_id, CompactString::new(&res.name)))
    {
        if existing_id != res.id {
            return Err(GsError::Conflict {
                message: format!(
                    "resource '{}' already exists in store {}",
                    res.name, res.store_id
                ),
            });
        }
    }
    if let Some(sql_view) = &res.sql_view {
        sql_view.validate_definition()?;
    }
    // Check duplicate native_name in attribute_overrides
    let mut seen_attrs = BTreeSet::new();
    for ov in &res.attribute_overrides {
        if ov.native_name.trim().is_empty() {
            return Err(GsError::Validation {
                message: "attribute_override native_name must not be empty".to_owned(),
                locator: Some("attribute_overrides".to_owned()),
            });
        }
        if !seen_attrs.insert(ov.native_name.as_str()) {
            return Err(GsError::Validation {
                message: format!(
                    "duplicate attribute_override for native column '{}'",
                    ov.native_name
                ),
                locator: Some("attribute_overrides".to_owned()),
            });
        }
    }
    Ok(())
}

/// Validate a [`LayerInfo`] against workspace, resource, style visibility, and name uniqueness (`CAT-18`, `CAT-19`).
pub fn validate_layer(snapshot: &CatalogSnapshot, layer: &LayerInfo) -> GsResult<()> {
    validate_layer_name(&layer.name)?;
    if !snapshot.workspaces_by_id.contains_key(&layer.workspace_id) {
        return Err(GsError::not_found(
            "workspace",
            layer.workspace_id.to_string(),
        ));
    }
    let res = snapshot
        .resources_by_id
        .get(&layer.resource_id)
        .ok_or_else(|| GsError::not_found("resource", layer.resource_id.to_string()))?;
    if res.workspace_id != layer.workspace_id {
        return Err(GsError::Validation {
            message: format!(
                "layer workspace {} does not match resource workspace {}",
                layer.workspace_id, res.workspace_id
            ),
            locator: Some("resource_id".to_owned()),
        });
    }
    // Validate default and alternate styles exist and are visible from this workspace
    if let Some(style_id) = layer.default_style_id {
        validate_style_reference(snapshot, Some(layer.workspace_id), style_id)?;
    }
    for &style_id in &layer.alternate_style_ids {
        validate_style_reference(snapshot, Some(layer.workspace_id), style_id)?;
    }

    // Check qualified published name collision (with another layer or workspace layer group)
    if let Some(&existing) = snapshot
        .published_by_qname
        .get(&(layer.workspace_id, CompactString::new(&layer.name)))
    {
        if existing != crate::model::PublishedRef::Layer(layer.id) {
            return Err(GsError::Conflict {
                message: format!(
                    "published name '{}' is already in use in workspace {}",
                    layer.name, layer.workspace_id
                ),
            });
        }
    }
    Ok(())
}

/// Validate a [`StyleInfo`] (`CAT-07`, `CAT-19`).
pub fn validate_style(snapshot: &CatalogSnapshot, style: &StyleInfo) -> GsResult<()> {
    validate_style_name(&style.name)?;
    if let Some(ws_id) = style.workspace_id {
        if !snapshot.workspaces_by_id.contains_key(&ws_id) {
            return Err(GsError::not_found("workspace", ws_id.to_string()));
        }
    }
    if style.raw_content.trim().is_empty() {
        return Err(GsError::Validation {
            message: "style raw_content must not be empty".to_owned(),
            locator: Some("raw_content".to_owned()),
        });
    }
    if let Some(&existing_id) = snapshot
        .styles_by_qname
        .get(&(style.workspace_id, CompactString::new(&style.name)))
    {
        if existing_id != style.id {
            return Err(GsError::Conflict {
                message: format!("style '{}' already exists in this scope", style.name),
            });
        }
    }
    Ok(())
}

/// Validate a [`ServiceConfig`] (`CAT-15`, `CAT-19`).
pub fn validate_service_config(snapshot: &CatalogSnapshot, cfg: &ServiceConfig) -> GsResult<()> {
    if let Some(ws_id) = cfg.workspace_id {
        if !snapshot.workspaces_by_id.contains_key(&ws_id) {
            return Err(GsError::not_found("workspace", ws_id.to_string()));
        }
    }
    Ok(())
}

/// Validate a [`LayerGroupInfo`] including target existence, workspace scoping, EO mode, and
/// cycle detection (`CAT-05`, `CAT-06`, `CAT-18`, `CAT-19`).
pub fn validate_layer_group(snapshot: &CatalogSnapshot, group: &LayerGroupInfo) -> GsResult<()> {
    validate_layer_group_name(&group.name)?;
    if let Some(ws_id) = group.workspace_id {
        if !snapshot.workspaces_by_id.contains_key(&ws_id) {
            return Err(GsError::not_found("workspace", ws_id.to_string()));
        }
        if let Some(&existing) = snapshot
            .published_by_qname
            .get(&(ws_id, CompactString::new(&group.name)))
        {
            if existing != crate::model::PublishedRef::LayerGroup(group.id) {
                return Err(GsError::Conflict {
                    message: format!(
                        "published name '{}' is already in use in workspace {}",
                        group.name, ws_id
                    ),
                });
            }
        }
    } else if let Some(&existing_id) = snapshot
        .global_layer_groups_by_name
        .get(group.name.as_str())
    {
        if existing_id != group.id {
            return Err(GsError::Conflict {
                message: format!("global layer group '{}' already exists", group.name),
            });
        }
    }

    // Validate EarthObservation root layer if set
    if let Some(root_id) = group.root_layer_id {
        if group.mode != LayerGroupMode::EarthObservation {
            return Err(GsError::Validation {
                message: "root_layer_id is only valid when mode is EARTH_OBSERVATION".to_owned(),
                locator: Some("root_layer_id".to_owned()),
            });
        }
        let root_layer = snapshot
            .layers_by_id
            .get(&root_id)
            .ok_or_else(|| GsError::not_found("layer", root_id.to_string()))?;
        if let Some(ws_id) = group.workspace_id {
            if root_layer.workspace_id != ws_id {
                return Err(GsError::Validation {
                    message: "workspace layer group root layer must belong to the same workspace"
                        .to_owned(),
                    locator: Some("root_layer_id".to_owned()),
                });
            }
        }
        if let Some(style_id) = group.root_layer_style_id {
            validate_style_reference(snapshot, group.workspace_id, style_id)?;
        }
    }

    // Validate all child targets
    for item in &group.items {
        match item {
            LayerGroupTarget::Layer {
                layer_id,
                override_style_id,
            } => {
                let layer = snapshot
                    .layers_by_id
                    .get(layer_id)
                    .ok_or_else(|| GsError::not_found("layer", layer_id.to_string()))?;
                if let Some(ws_id) = group.workspace_id {
                    if layer.workspace_id != ws_id {
                        return Err(GsError::Validation {
                            message: format!(
                                "workspace layer group '{}' cannot reference layer '{}' from another workspace",
                                group.name, layer.name
                            ),
                            locator: Some("items".to_owned()),
                        });
                    }
                }
                if let Some(style_id) = override_style_id {
                    validate_style_reference(snapshot, Some(layer.workspace_id), *style_id)?;
                }
            }
            LayerGroupTarget::Group { group_id } => {
                if *group_id == group.id {
                    return Err(GsError::Validation {
                        message: format!(
                            "layer group '{}' cannot reference itself (direct cycle)",
                            group.name
                        ),
                        locator: Some("items".to_owned()),
                    });
                }
                let child = snapshot
                    .layer_groups_by_id
                    .get(group_id)
                    .ok_or_else(|| GsError::not_found("layer_group", group_id.to_string()))?;
                if let Some(ws_id) = group.workspace_id {
                    if child.workspace_id != Some(ws_id) {
                        return Err(GsError::Validation {
                            message: format!(
                                "workspace layer group '{}' cannot include group '{}' outside its workspace",
                                group.name, child.name
                            ),
                            locator: Some("items".to_owned()),
                        });
                    }
                }
            }
        }
    }

    detect_layer_group_cycle(snapshot, group)?;
    Ok(())
}

fn validate_style_reference(
    snapshot: &CatalogSnapshot,
    consumer_workspace: Option<WorkspaceId>,
    style_id: StyleId,
) -> GsResult<()> {
    let style = snapshot
        .styles_by_id
        .get(&style_id)
        .ok_or_else(|| GsError::not_found("style", style_id.to_string()))?;
    if let (Some(style_ws), Some(consumer_ws)) = (style.workspace_id, consumer_workspace) {
        if style_ws != consumer_ws {
            return Err(GsError::Validation {
                message: format!(
                    "style '{}' belongs to workspace {} and cannot be used from workspace {}",
                    style.name, style_ws, consumer_ws
                ),
                locator: Some("style_id".to_owned()),
            });
        }
    }
    Ok(())
}

/// Detect direct or transitive cycles and excessive nesting depth for a candidate
/// [`LayerGroupInfo`] against the current [`CatalogSnapshot`] (`CAT-06`).
pub fn detect_layer_group_cycle(
    snapshot: &CatalogSnapshot,
    candidate: &LayerGroupInfo,
) -> GsResult<()> {
    let mut stack = vec![candidate.id];
    let mut visited_safe = HashSet::new();
    dfs_check_group(
        snapshot,
        candidate,
        candidate.id,
        &mut stack,
        &mut visited_safe,
    )
}

fn dfs_check_group(
    snapshot: &CatalogSnapshot,
    candidate: &LayerGroupInfo,
    current_id: LayerGroupId,
    stack: &mut Vec<LayerGroupId>,
    visited_safe: &mut HashSet<LayerGroupId>,
) -> GsResult<()> {
    if stack.len() > MAX_LAYER_GROUP_DEPTH {
        return Err(GsError::Validation {
            message: format!(
                "layer group nesting exceeds maximum depth of {MAX_LAYER_GROUP_DEPTH}"
            ),
            locator: Some("items".to_owned()),
        });
    }

    let items: &[LayerGroupTarget] = if current_id == candidate.id {
        &candidate.items
    } else if let Some(group) = snapshot.layer_groups_by_id.get(&current_id) {
        &group.items
    } else {
        return Ok(());
    };

    for item in items {
        if let LayerGroupTarget::Group { group_id } = item {
            if let Some(pos) = stack.iter().position(|id| id == group_id) {
                let mut chain: Vec<String> = stack[pos..]
                    .iter()
                    .map(|id| group_label(snapshot, candidate, *id))
                    .collect();
                chain.push(group_label(snapshot, candidate, *group_id));
                return Err(GsError::Validation {
                    message: format!("layer group cycle detected: {}", chain.join(" -> ")),
                    locator: Some("items".to_owned()),
                });
            }
            if visited_safe.contains(group_id) {
                continue;
            }
            stack.push(*group_id);
            dfs_check_group(snapshot, candidate, *group_id, stack, visited_safe)?;
            stack.pop();
        }
    }

    visited_safe.insert(current_id);
    Ok(())
}

fn group_label(snapshot: &CatalogSnapshot, candidate: &LayerGroupInfo, id: LayerGroupId) -> String {
    if id == candidate.id {
        return candidate.name.clone();
    }
    snapshot
        .layer_groups_by_id
        .get(&id)
        .map(|g| g.name.clone())
        .unwrap_or_else(|| id.to_string())
}

/// Flattened renderable layer entry produced by expanding a [`LayerGroupInfo`] (`CAT-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedGroupLayer {
    pub layer_id: LayerId,
    pub style_id: Option<StyleId>,
}

/// Expand a [`LayerGroupInfo`] into an ordered list of leaf layers (with style overrides)
/// respecting all 5 [`LayerGroupMode`]s and guarding against cycles (`CAT-05`, `CAT-06`).
pub fn expand_layer_group(
    snapshot: &CatalogSnapshot,
    group_id: LayerGroupId,
) -> GsResult<Vec<ResolvedGroupLayer>> {
    let mut out = Vec::new();
    let mut stack = Vec::new();
    expand_recursive(snapshot, group_id, &mut stack, &mut out)?;
    Ok(out)
}

fn expand_recursive(
    snapshot: &CatalogSnapshot,
    group_id: LayerGroupId,
    stack: &mut Vec<LayerGroupId>,
    out: &mut Vec<ResolvedGroupLayer>,
) -> GsResult<()> {
    if stack.contains(&group_id) {
        return Err(GsError::Validation {
            message: format!("cycle encountered while expanding layer group {group_id}"),
            locator: Some("layer_group".to_owned()),
        });
    }
    if stack.len() >= MAX_LAYER_GROUP_DEPTH {
        return Err(GsError::Validation {
            message: format!(
                "layer group expansion exceeded maximum depth of {MAX_LAYER_GROUP_DEPTH}"
            ),
            locator: Some("layer_group".to_owned()),
        });
    }
    let group = snapshot
        .layer_groups_by_id
        .get(&group_id)
        .ok_or_else(|| GsError::not_found("layer_group", group_id.to_string()))?;

    stack.push(group_id);

    // EarthObservation mode renders its root band layer first before overlay items.
    if group.mode == LayerGroupMode::EarthObservation {
        if let Some(root_id) = group.root_layer_id {
            if let Some(layer) = snapshot.layers_by_id.get(&root_id) {
                if layer.enabled {
                    out.push(ResolvedGroupLayer {
                        layer_id: root_id,
                        style_id: group.root_layer_style_id.or(layer.default_style_id),
                    });
                }
            }
        }
    }

    for item in &group.items {
        match item {
            LayerGroupTarget::Layer {
                layer_id,
                override_style_id,
            } => {
                if let Some(layer) = snapshot.layers_by_id.get(layer_id) {
                    if layer.enabled {
                        out.push(ResolvedGroupLayer {
                            layer_id: *layer_id,
                            style_id: override_style_id.or(layer.default_style_id),
                        });
                    }
                }
            }
            LayerGroupTarget::Group { group_id: child_id } => {
                if let Some(child) = snapshot.layer_groups_by_id.get(child_id) {
                    if child.enabled {
                        expand_recursive(snapshot, *child_id, stack, out)?;
                    }
                }
            }
        }
    }

    stack.pop();
    Ok(())
}

/// Encrypt a store's `connection_params` JSON object using AES-256-GCM (`PER-06`).
pub fn encrypt_connection_params(ring: &KeyRing, params: &Value) -> GsResult<String> {
    let serialized = serde_json::to_vec(params).map_err(|e| GsError::Crypto {
        message: format!("failed to serialize store connection_params: {e}"),
    })?;
    ring.encrypt(&serialized)
}

/// Decrypt an AES-256-GCM encrypted store `conn_encrypted` envelope back into JSON (`PER-06`).
pub fn decrypt_connection_params(ring: &KeyRing, encoded: &str) -> GsResult<Value> {
    let plaintext = ring.decrypt(encoded)?;
    serde_json::from_slice(plaintext.expose_secret()).map_err(|e| GsError::Crypto {
        message: format!("failed to parse decrypted store connection_params JSON: {e}"),
    })
}

/// Heuristic predicate determining whether a connection parameter key holds secret material
/// (used for declarative `${ENV}` placeholder export and log/UI redaction).
#[must_use]
pub fn is_secret_param_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "password"
            | "passwd"
            | "pass"
            | "pwd"
            | "secret"
            | "secret_key"
            | "secret_access_key"
            | "aws_secret_access_key"
            | "client_secret"
            | "private_key"
            | "token"
            | "access_token"
            | "auth_token"
            | "bearer_token"
            | "api_key"
            | "apikey"
            | "authkey"
            | "passphrase"
            | "credentials"
            | "dsn"
            | "connection_string"
    ) || lower.ends_with("_password")
        || lower.ends_with("_secret")
        || lower.ends_with("_token")
        || lower.ends_with("_key")
}
