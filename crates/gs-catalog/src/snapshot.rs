//! Structurally-shared persistent [`CatalogSnapshot`] built on `imbl`, reverse reference
//! index, cascade delete/rename impact reports, cloning plans, and paginated/full-text
//! catalog queries (`CAT-16`..`CAT-24`, `CAT-28`, `CAT-29`, `B6`).

use crate::model::{
    CatalogEntityKind, GlobalSettings, LayerGroupInfo, LayerGroupTarget, LayerInfo, PublishedRef,
    ResourceInfo, ResourceKind, ServiceConfig, ServiceType, StoreInfo, StyleInfo, WorkspaceInfo,
};
use compact_str::CompactString;
use gs_kernel::{
    GsError, GsResult, LayerGroupId, LayerId, ResourceId, StoreId, StyleId, VirtualServiceScope,
    WorkspaceId,
};
use gs_security::CompiledAclIndex;
use gs_store_api::SortDirection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::hash::Hash;
use std::sync::Arc;

/// Persistent reverse reference index maintained in O(log n) alongside [`CatalogSnapshot`] (`CAT-24`).
#[derive(Debug, Clone, Default)]
pub struct ReverseRefIndex {
    pub stores_by_workspace: imbl::HashMap<WorkspaceId, imbl::HashSet<StoreId>>,
    pub resources_by_workspace: imbl::HashMap<WorkspaceId, imbl::HashSet<ResourceId>>,
    pub resources_by_store: imbl::HashMap<StoreId, imbl::HashSet<ResourceId>>,
    pub layers_by_workspace: imbl::HashMap<WorkspaceId, imbl::HashSet<LayerId>>,
    pub layers_by_resource: imbl::HashMap<ResourceId, imbl::HashSet<LayerId>>,
    pub layers_by_style: imbl::HashMap<StyleId, imbl::HashSet<LayerId>>,
    pub groups_by_workspace: imbl::HashMap<WorkspaceId, imbl::HashSet<LayerGroupId>>,
    pub groups_by_layer: imbl::HashMap<LayerId, imbl::HashSet<LayerGroupId>>,
    pub groups_by_child_group: imbl::HashMap<LayerGroupId, imbl::HashSet<LayerGroupId>>,
    pub groups_by_style: imbl::HashMap<StyleId, imbl::HashSet<LayerGroupId>>,
    pub styles_by_workspace: imbl::HashMap<WorkspaceId, imbl::HashSet<StyleId>>,
}

fn insert_ref<K, V>(map: &mut imbl::HashMap<K, imbl::HashSet<V>>, key: K, val: V)
where
    K: Clone + Eq + Hash,
    V: Clone + Eq + Hash,
{
    let mut set = map.get(&key).cloned().unwrap_or_default();
    set.insert(val);
    map.insert(key, set);
}

fn remove_ref<K, V>(map: &mut imbl::HashMap<K, imbl::HashSet<V>>, key: &K, val: &V)
where
    K: Clone + Eq + Hash,
    V: Clone + Eq + Hash,
{
    if let Some(existing) = map.get(key) {
        let mut set = existing.clone();
        set.remove(val);
        if set.is_empty() {
            map.remove(key);
        } else {
            map.insert(key.clone(), set);
        }
    }
}

impl ReverseRefIndex {
    /// Return all stores belonging to `workspace_id`.
    #[must_use]
    pub fn stores_in_workspace(&self, workspace_id: WorkspaceId) -> Vec<StoreId> {
        self.stores_by_workspace
            .get(&workspace_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Return all resources belonging to `store_id`.
    #[must_use]
    pub fn resources_in_store(&self, store_id: StoreId) -> Vec<ResourceId> {
        self.resources_by_store
            .get(&store_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Return all layers referencing `resource_id`.
    #[must_use]
    pub fn layers_for_resource(&self, resource_id: ResourceId) -> Vec<LayerId> {
        self.layers_by_resource
            .get(&resource_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Return all layers referencing `style_id` as default or alternate style.
    #[must_use]
    pub fn layers_using_style(&self, style_id: StyleId) -> Vec<LayerId> {
        self.layers_by_style
            .get(&style_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Return all layer groups containing `layer_id` (as item or EO root layer).
    #[must_use]
    pub fn groups_referencing_layer(&self, layer_id: LayerId) -> Vec<LayerGroupId> {
        self.groups_by_layer
            .get(&layer_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Return all parent layer groups containing `child_group_id`.
    #[must_use]
    pub fn parent_groups_of(&self, child_group_id: LayerGroupId) -> Vec<LayerGroupId> {
        self.groups_by_child_group
            .get(&child_group_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Return all layer groups referencing `style_id` as override or EO root style.
    #[must_use]
    pub fn groups_using_style(&self, style_id: StyleId) -> Vec<LayerGroupId> {
        self.groups_by_style
            .get(&style_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Return all workspace-scoped styles belonging to `workspace_id`.
    #[must_use]
    pub fn styles_in_workspace(&self, workspace_id: WorkspaceId) -> Vec<StyleId> {
        self.styles_by_workspace
            .get(&workspace_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }
}

/// Immutable, structurally-shared catalog snapshot served lock-free via [`arc_swap::ArcSwap`] (`CAT-23`, `B6`).
///
/// Uses persistent `imbl::HashMap` structures so single-entity mutations share >99% of
/// internal tree nodes in `O(log n)` time and memory rather than cloning the whole catalog.
#[derive(Debug, Clone)]
pub struct CatalogSnapshot {
    pub revision: u64,
    pub workspaces_by_id: imbl::HashMap<WorkspaceId, Arc<WorkspaceInfo>>,
    pub workspaces_by_name: imbl::HashMap<CompactString, WorkspaceId>,
    pub default_workspace: Option<WorkspaceId>,
    pub stores_by_id: imbl::HashMap<StoreId, Arc<StoreInfo>>,
    pub resources_by_id: imbl::HashMap<ResourceId, Arc<ResourceInfo>>,
    pub layers_by_id: imbl::HashMap<LayerId, Arc<LayerInfo>>,
    pub published_by_qname: imbl::HashMap<(WorkspaceId, CompactString), PublishedRef>,
    pub layer_groups_by_id: imbl::HashMap<LayerGroupId, Arc<LayerGroupInfo>>,
    pub styles_by_id: imbl::HashMap<StyleId, Arc<StyleInfo>>,
    pub acl_index: Arc<CompiledAclIndex>,

    // Extended O(log n) lookup indexes & configuration state
    pub stores_by_qname: imbl::HashMap<(WorkspaceId, CompactString), StoreId>,
    pub resources_by_store_name: imbl::HashMap<(StoreId, CompactString), ResourceId>,
    pub global_layer_groups_by_name: imbl::HashMap<CompactString, LayerGroupId>,
    pub styles_by_qname: imbl::HashMap<(Option<WorkspaceId>, CompactString), StyleId>,
    pub service_configs: imbl::HashMap<(Option<WorkspaceId>, ServiceType), Arc<ServiceConfig>>,
    pub global_settings: Arc<GlobalSettings>,
    pub reverse_index: ReverseRefIndex,
}

impl Default for CatalogSnapshot {
    fn default() -> Self {
        Self {
            revision: 0,
            workspaces_by_id: imbl::HashMap::new(),
            workspaces_by_name: imbl::HashMap::new(),
            default_workspace: None,
            stores_by_id: imbl::HashMap::new(),
            resources_by_id: imbl::HashMap::new(),
            layers_by_id: imbl::HashMap::new(),
            published_by_qname: imbl::HashMap::new(),
            layer_groups_by_id: imbl::HashMap::new(),
            styles_by_id: imbl::HashMap::new(),
            acl_index: Arc::new(CompiledAclIndex::default()),
            stores_by_qname: imbl::HashMap::new(),
            resources_by_store_name: imbl::HashMap::new(),
            global_layer_groups_by_name: imbl::HashMap::new(),
            styles_by_qname: imbl::HashMap::new(),
            service_configs: imbl::HashMap::new(),
            global_settings: Arc::new(GlobalSettings::default()),
            reverse_index: ReverseRefIndex::default(),
        }
    }
}

impl CatalogSnapshot {
    /// Resolve a `"ws:name"` or local `"name"` (within a workspace or default workspace) in O(1).
    ///
    /// Preserves the core signature while also checking global layer groups when unqualified.
    #[must_use]
    pub fn resolve_published(
        &self,
        scope_workspace: Option<WorkspaceId>,
        raw_name: &str,
    ) -> Option<PublishedRef> {
        if let Some((ws_name, local)) = raw_name.split_once(':') {
            let ws_id = *self.workspaces_by_name.get(ws_name)?;
            return self
                .published_by_qname
                .get(&(ws_id, CompactString::new(local)))
                .copied();
        }
        if let Some(ws_id) = scope_workspace {
            if let Some(hit) = self
                .published_by_qname
                .get(&(ws_id, CompactString::new(raw_name)))
                .copied()
            {
                return Some(hit);
            }
        }
        if let Some(default_ws) = self.default_workspace {
            if scope_workspace.is_none() {
                if let Some(hit) = self
                    .published_by_qname
                    .get(&(default_ws, CompactString::new(raw_name)))
                    .copied()
                {
                    return Some(hit);
                }
            }
        }
        if scope_workspace.is_none() {
            if let Some(&gid) = self.global_layer_groups_by_name.get(raw_name) {
                return Some(PublishedRef::LayerGroup(gid));
            }
        }
        None
    }

    /// Resolve a published layer or group strictly honoring [`VirtualServiceScope`] and
    /// isolated workspace rules (`CAT-16`, `CAT-17`, `CAT-18`).
    ///
    /// Entities inside an `isolated == true` workspace are ONLY visible when accessed through
    /// that workspace's (or layer's) virtual service scope, never from [`VirtualServiceScope::Global`].
    #[must_use]
    pub fn resolve_published_scoped(
        &self,
        scope: VirtualServiceScope,
        raw_name: &str,
    ) -> Option<PublishedRef> {
        match scope {
            VirtualServiceScope::Global => {
                let candidate = self.resolve_published(None, raw_name)?;
                if self.is_published_in_isolated_workspace(candidate) {
                    return None;
                }
                Some(candidate)
            }
            VirtualServiceScope::Workspace { workspace_id } => {
                // Inside a workspace virtual service, restrict strictly to that workspace.
                let local = if let Some((ws_prefix, local)) = raw_name.split_once(':') {
                    let prefix_ws = *self.workspaces_by_name.get(ws_prefix)?;
                    if prefix_ws != workspace_id {
                        return None;
                    }
                    local
                } else {
                    raw_name
                };
                self.published_by_qname
                    .get(&(workspace_id, CompactString::new(local)))
                    .copied()
            }
            VirtualServiceScope::Layer {
                workspace_id,
                layer_id,
            } => {
                let resolved = self.resolve_published_scoped(
                    VirtualServiceScope::Workspace { workspace_id },
                    raw_name,
                )?;
                match resolved {
                    PublishedRef::Layer(id) if id == layer_id => Some(resolved),
                    _ => None,
                }
            }
        }
    }

    fn is_published_in_isolated_workspace(&self, r: PublishedRef) -> bool {
        let ws_id = match r {
            PublishedRef::Layer(lid) => self.layers_by_id.get(&lid).map(|l| l.workspace_id),
            PublishedRef::LayerGroup(gid) => self
                .layer_groups_by_id
                .get(&gid)
                .and_then(|g| g.workspace_id),
        };
        ws_id
            .and_then(|id| self.workspaces_by_id.get(&id))
            .is_some_and(|w| w.isolated)
    }

    /// Resolve a style by `"ws:style"` or unqualified `"style"` (workspace first, then global) (`CAT-07`).
    #[must_use]
    pub fn resolve_style(
        &self,
        scope_workspace: Option<WorkspaceId>,
        raw_name: &str,
    ) -> Option<Arc<StyleInfo>> {
        if let Some((ws_name, local)) = raw_name.split_once(':') {
            let ws_id = *self.workspaces_by_name.get(ws_name)?;
            let id = *self
                .styles_by_qname
                .get(&(Some(ws_id), CompactString::new(local)))?;
            return self.styles_by_id.get(&id).cloned();
        }
        if let Some(ws_id) = scope_workspace {
            if let Some(&id) = self
                .styles_by_qname
                .get(&(Some(ws_id), CompactString::new(raw_name)))
            {
                return self.styles_by_id.get(&id).cloned();
            }
        }
        let global_id = *self
            .styles_by_qname
            .get(&(None, CompactString::new(raw_name)))?;
        self.styles_by_id.get(&global_id).cloned()
    }

    /// Resolve effective [`ServiceConfig`] for a protocol, falling back from workspace override
    /// to global config (`CAT-15`).
    #[must_use]
    pub fn effective_service_config(
        &self,
        workspace_id: Option<WorkspaceId>,
        service_type: ServiceType,
    ) -> Option<Arc<ServiceConfig>> {
        if let Some(ws_id) = workspace_id {
            if let Some(cfg) = self.service_configs.get(&(Some(ws_id), service_type)) {
                return Some(Arc::clone(cfg));
            }
        }
        self.service_configs.get(&(None, service_type)).cloned()
    }

    /// Format qualified name `"workspace:layer"` for a layer if its workspace exists.
    #[must_use]
    pub fn qualified_layer_name(&self, layer_id: LayerId) -> Option<String> {
        let layer = self.layers_by_id.get(&layer_id)?;
        let ws = self.workspaces_by_id.get(&layer.workspace_id)?;
        Some(format!("{}:{}", ws.name, layer.name))
    }

    // -------------------------------------------------------------------------
    // Persistent O(log n) structural-sharing mutation helpers (`CAT-23`, `CAT-24`)
    // -------------------------------------------------------------------------

    /// Insert or update a workspace in-place on a structurally-shared clone (`O(log n)`).
    pub fn apply_workspace(&mut self, ws: WorkspaceInfo) {
        if let Some(old) = self.workspaces_by_id.get(&ws.id).cloned() {
            if old.name != ws.name {
                self.workspaces_by_name.remove(old.name.as_str());
            }
            if old.is_default && !ws.is_default && self.default_workspace == Some(ws.id) {
                self.default_workspace = None;
            }
        }
        if ws.is_default {
            // Clear previous default workspace flag in snapshot to maintain single-default invariant (`CAT-16`).
            if let Some(prev_id) = self.default_workspace {
                if prev_id != ws.id {
                    if let Some(prev) = self.workspaces_by_id.get(&prev_id) {
                        let mut cleared = (**prev).clone();
                        cleared.is_default = false;
                        self.workspaces_by_id.insert(prev_id, Arc::new(cleared));
                    }
                }
            }
            self.default_workspace = Some(ws.id);
        }
        self.workspaces_by_name
            .insert(CompactString::new(&ws.name), ws.id);
        self.workspaces_by_id.insert(ws.id, Arc::new(ws));
    }

    /// Remove a workspace from the snapshot indexes (`O(log n)`).
    pub fn remove_workspace(&mut self, id: WorkspaceId) -> Option<Arc<WorkspaceInfo>> {
        let removed = self.workspaces_by_id.remove(&id)?;
        self.workspaces_by_name.remove(removed.name.as_str());
        if self.default_workspace == Some(id) {
            self.default_workspace = None;
        }
        self.reverse_index.stores_by_workspace.remove(&id);
        self.reverse_index.resources_by_workspace.remove(&id);
        self.reverse_index.layers_by_workspace.remove(&id);
        self.reverse_index.groups_by_workspace.remove(&id);
        self.reverse_index.styles_by_workspace.remove(&id);
        Some(removed)
    }

    /// Insert or update a store (`O(log n)`).
    pub fn apply_store(&mut self, store: StoreInfo) {
        if let Some(old) = self.stores_by_id.get(&store.id).cloned() {
            self.stores_by_qname
                .remove(&(old.workspace_id, CompactString::new(&old.name)));
            remove_ref(
                &mut self.reverse_index.stores_by_workspace,
                &old.workspace_id,
                &old.id,
            );
        }
        self.stores_by_qname.insert(
            (store.workspace_id, CompactString::new(&store.name)),
            store.id,
        );
        insert_ref(
            &mut self.reverse_index.stores_by_workspace,
            store.workspace_id,
            store.id,
        );
        self.stores_by_id.insert(store.id, Arc::new(store));
    }

    /// Remove a store from the snapshot (`O(log n)`).
    pub fn remove_store(&mut self, id: StoreId) -> Option<Arc<StoreInfo>> {
        let old = self.stores_by_id.remove(&id)?;
        self.stores_by_qname
            .remove(&(old.workspace_id, CompactString::new(&old.name)));
        remove_ref(
            &mut self.reverse_index.stores_by_workspace,
            &old.workspace_id,
            &old.id,
        );
        self.reverse_index.resources_by_store.remove(&id);
        Some(old)
    }

    /// Insert or update a resource (`O(log n)`).
    pub fn apply_resource(&mut self, res: ResourceInfo) {
        if let Some(old) = self.resources_by_id.get(&res.id).cloned() {
            self.resources_by_store_name
                .remove(&(old.store_id, CompactString::new(&old.name)));
            remove_ref(
                &mut self.reverse_index.resources_by_workspace,
                &old.workspace_id,
                &old.id,
            );
            remove_ref(
                &mut self.reverse_index.resources_by_store,
                &old.store_id,
                &old.id,
            );
        }
        self.resources_by_store_name
            .insert((res.store_id, CompactString::new(&res.name)), res.id);
        insert_ref(
            &mut self.reverse_index.resources_by_workspace,
            res.workspace_id,
            res.id,
        );
        insert_ref(
            &mut self.reverse_index.resources_by_store,
            res.store_id,
            res.id,
        );
        self.resources_by_id.insert(res.id, Arc::new(res));
    }

    /// Remove a resource from the snapshot (`O(log n)`).
    pub fn remove_resource(&mut self, id: ResourceId) -> Option<Arc<ResourceInfo>> {
        let old = self.resources_by_id.remove(&id)?;
        self.resources_by_store_name
            .remove(&(old.store_id, CompactString::new(&old.name)));
        remove_ref(
            &mut self.reverse_index.resources_by_workspace,
            &old.workspace_id,
            &old.id,
        );
        remove_ref(
            &mut self.reverse_index.resources_by_store,
            &old.store_id,
            &old.id,
        );
        self.reverse_index.layers_by_resource.remove(&id);
        Some(old)
    }

    /// Insert or update a published layer (`O(log n)`).
    pub fn apply_layer(&mut self, layer: LayerInfo) {
        if let Some(old) = self.layers_by_id.get(&layer.id).cloned() {
            self.published_by_qname
                .remove(&(old.workspace_id, CompactString::new(&old.name)));
            remove_ref(
                &mut self.reverse_index.layers_by_workspace,
                &old.workspace_id,
                &old.id,
            );
            remove_ref(
                &mut self.reverse_index.layers_by_resource,
                &old.resource_id,
                &old.id,
            );
            for sid in old.referenced_style_ids() {
                remove_ref(&mut self.reverse_index.layers_by_style, &sid, &old.id);
            }
        }
        self.published_by_qname.insert(
            (layer.workspace_id, CompactString::new(&layer.name)),
            PublishedRef::Layer(layer.id),
        );
        insert_ref(
            &mut self.reverse_index.layers_by_workspace,
            layer.workspace_id,
            layer.id,
        );
        insert_ref(
            &mut self.reverse_index.layers_by_resource,
            layer.resource_id,
            layer.id,
        );
        for sid in layer.referenced_style_ids() {
            insert_ref(&mut self.reverse_index.layers_by_style, sid, layer.id);
        }
        self.layers_by_id.insert(layer.id, Arc::new(layer));
    }

    /// Remove a layer from the snapshot (`O(log n)`).
    pub fn remove_layer(&mut self, id: LayerId) -> Option<Arc<LayerInfo>> {
        let old = self.layers_by_id.remove(&id)?;
        self.published_by_qname
            .remove(&(old.workspace_id, CompactString::new(&old.name)));
        remove_ref(
            &mut self.reverse_index.layers_by_workspace,
            &old.workspace_id,
            &old.id,
        );
        remove_ref(
            &mut self.reverse_index.layers_by_resource,
            &old.resource_id,
            &old.id,
        );
        for sid in old.referenced_style_ids() {
            remove_ref(&mut self.reverse_index.layers_by_style, &sid, &old.id);
        }
        self.reverse_index.groups_by_layer.remove(&id);
        Some(old)
    }

    /// Insert or update a layer group (`O(log n)`).
    pub fn apply_layer_group(&mut self, group: LayerGroupInfo) {
        if let Some(old) = self.layer_groups_by_id.get(&group.id).cloned() {
            self.unindex_layer_group(&old);
        }
        if let Some(ws_id) = group.workspace_id {
            self.published_by_qname.insert(
                (ws_id, CompactString::new(&group.name)),
                PublishedRef::LayerGroup(group.id),
            );
            insert_ref(&mut self.reverse_index.groups_by_workspace, ws_id, group.id);
        } else {
            self.global_layer_groups_by_name
                .insert(CompactString::new(&group.name), group.id);
        }
        if let Some(root_lid) = group.root_layer_id {
            insert_ref(&mut self.reverse_index.groups_by_layer, root_lid, group.id);
        }
        if let Some(root_sid) = group.root_layer_style_id {
            insert_ref(&mut self.reverse_index.groups_by_style, root_sid, group.id);
        }
        for item in &group.items {
            match item {
                LayerGroupTarget::Layer {
                    layer_id,
                    override_style_id,
                } => {
                    insert_ref(&mut self.reverse_index.groups_by_layer, *layer_id, group.id);
                    if let Some(sid) = override_style_id {
                        insert_ref(&mut self.reverse_index.groups_by_style, *sid, group.id);
                    }
                }
                LayerGroupTarget::Group { group_id } => {
                    insert_ref(
                        &mut self.reverse_index.groups_by_child_group,
                        *group_id,
                        group.id,
                    );
                }
            }
        }
        self.layer_groups_by_id.insert(group.id, Arc::new(group));
    }

    /// Remove a layer group from the snapshot (`O(log n)`).
    pub fn remove_layer_group(&mut self, id: LayerGroupId) -> Option<Arc<LayerGroupInfo>> {
        let old = self.layer_groups_by_id.remove(&id)?;
        self.unindex_layer_group(&old);
        self.reverse_index.groups_by_child_group.remove(&id);
        Some(old)
    }

    fn unindex_layer_group(&mut self, old: &LayerGroupInfo) {
        if let Some(ws_id) = old.workspace_id {
            self.published_by_qname
                .remove(&(ws_id, CompactString::new(&old.name)));
            remove_ref(&mut self.reverse_index.groups_by_workspace, &ws_id, &old.id);
        } else {
            self.global_layer_groups_by_name.remove(old.name.as_str());
        }
        if let Some(root_lid) = old.root_layer_id {
            remove_ref(&mut self.reverse_index.groups_by_layer, &root_lid, &old.id);
        }
        if let Some(root_sid) = old.root_layer_style_id {
            remove_ref(&mut self.reverse_index.groups_by_style, &root_sid, &old.id);
        }
        for item in &old.items {
            match item {
                LayerGroupTarget::Layer {
                    layer_id,
                    override_style_id,
                } => {
                    remove_ref(&mut self.reverse_index.groups_by_layer, layer_id, &old.id);
                    if let Some(sid) = override_style_id {
                        remove_ref(&mut self.reverse_index.groups_by_style, sid, &old.id);
                    }
                }
                LayerGroupTarget::Group { group_id } => {
                    remove_ref(
                        &mut self.reverse_index.groups_by_child_group,
                        group_id,
                        &old.id,
                    );
                }
            }
        }
    }

    /// Insert or update a style (`O(log n)`).
    pub fn apply_style(&mut self, style: StyleInfo) {
        if let Some(old) = self.styles_by_id.get(&style.id).cloned() {
            self.styles_by_qname
                .remove(&(old.workspace_id, CompactString::new(&old.name)));
            if let Some(ws_id) = old.workspace_id {
                remove_ref(&mut self.reverse_index.styles_by_workspace, &ws_id, &old.id);
            }
        }
        self.styles_by_qname.insert(
            (style.workspace_id, CompactString::new(&style.name)),
            style.id,
        );
        if let Some(ws_id) = style.workspace_id {
            insert_ref(&mut self.reverse_index.styles_by_workspace, ws_id, style.id);
        }
        self.styles_by_id.insert(style.id, Arc::new(style));
    }

    /// Remove a style from the snapshot (`O(log n)`).
    pub fn remove_style(&mut self, id: StyleId) -> Option<Arc<StyleInfo>> {
        let old = self.styles_by_id.remove(&id)?;
        self.styles_by_qname
            .remove(&(old.workspace_id, CompactString::new(&old.name)));
        if let Some(ws_id) = old.workspace_id {
            remove_ref(&mut self.reverse_index.styles_by_workspace, &ws_id, &old.id);
        }
        self.reverse_index.layers_by_style.remove(&id);
        self.reverse_index.groups_by_style.remove(&id);
        Some(old)
    }

    /// Insert or update a global or workspace [`ServiceConfig`] (`O(log n)`).
    pub fn apply_service_config(&mut self, cfg: ServiceConfig) {
        self.service_configs
            .insert((cfg.workspace_id, cfg.service_type), Arc::new(cfg));
    }

    /// Remove a global or workspace [`ServiceConfig`].
    pub fn remove_service_config(
        &mut self,
        workspace_id: Option<WorkspaceId>,
        service_type: ServiceType,
    ) -> Option<Arc<ServiceConfig>> {
        self.service_configs.remove(&(workspace_id, service_type))
    }

    /// Replace global server settings.
    pub fn apply_global_settings(&mut self, settings: GlobalSettings) {
        self.global_settings = Arc::new(settings);
    }

    /// Replace the compiled ACL index.
    pub fn set_acl_index(&mut self, index: CompiledAclIndex) {
        self.acl_index = Arc::new(index);
    }

    // -------------------------------------------------------------------------
    // Cascade Delete Impact Analysis (`CAT-20`, `CAT-24`)
    // -------------------------------------------------------------------------

    /// Compute full transitive impact of deleting a workspace (`CAT-20`).
    pub fn impact_delete_workspace(&self, id: WorkspaceId) -> GsResult<CascadeDeleteReport> {
        let ws = self
            .workspaces_by_id
            .get(&id)
            .ok_or_else(|| GsError::not_found("workspace", id.to_string()))?;

        let mut report =
            CascadeDeleteReport::new(CatalogEntityKind::Workspace, id.to_string(), &ws.name);
        report.deleted_workspaces.push(id);

        let stores = self.reverse_index.stores_in_workspace(id);
        let resources: Vec<ResourceId> = self
            .reverse_index
            .resources_by_workspace
            .get(&id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        let layers: Vec<LayerId> = self
            .reverse_index
            .layers_by_workspace
            .get(&id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        let groups: Vec<LayerGroupId> = self
            .reverse_index
            .groups_by_workspace
            .get(&id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        let styles = self.reverse_index.styles_in_workspace(id);

        report.deleted_stores.extend(stores);
        report.deleted_resources.extend(resources);
        report.deleted_layers.extend(&layers);
        report.deleted_layer_groups.extend(&groups);
        report.deleted_styles.extend(&styles);

        // External (global) layer groups referencing deleted layers/groups/styles will be modified
        let del_group_set: HashSet<LayerGroupId> = groups.iter().copied().collect();
        let mut modified_groups = BTreeSet::new();
        for &lid in &layers {
            for gid in self.reverse_index.groups_referencing_layer(lid) {
                if !del_group_set.contains(&gid) {
                    modified_groups.insert(gid);
                }
            }
        }
        for &gid in &groups {
            for parent in self.reverse_index.parent_groups_of(gid) {
                if !del_group_set.contains(&parent) {
                    modified_groups.insert(parent);
                }
            }
        }
        for &sid in &styles {
            for gid in self.reverse_index.groups_using_style(sid) {
                if !del_group_set.contains(&gid) {
                    modified_groups.insert(gid);
                }
            }
        }
        report.modified_layer_groups.extend(modified_groups);
        report.recompute_blocked();
        Ok(report)
    }

    /// Compute full transitive impact of deleting a store (`CAT-20`).
    pub fn impact_delete_store(&self, id: StoreId) -> GsResult<CascadeDeleteReport> {
        let store = self
            .stores_by_id
            .get(&id)
            .ok_or_else(|| GsError::not_found("store", id.to_string()))?;
        let mut report =
            CascadeDeleteReport::new(CatalogEntityKind::Store, id.to_string(), &store.name);
        report.deleted_stores.push(id);

        let resources = self.reverse_index.resources_in_store(id);
        let mut modified_groups = BTreeSet::new();
        for &rid in &resources {
            report.deleted_resources.push(rid);
            for lid in self.reverse_index.layers_for_resource(rid) {
                report.deleted_layers.push(lid);
                for gid in self.reverse_index.groups_referencing_layer(lid) {
                    modified_groups.insert(gid);
                }
            }
        }
        report.modified_layer_groups.extend(modified_groups);
        report.recompute_blocked();
        Ok(report)
    }

    /// Compute impact of deleting a resource (`CAT-20`).
    pub fn impact_delete_resource(&self, id: ResourceId) -> GsResult<CascadeDeleteReport> {
        let res = self
            .resources_by_id
            .get(&id)
            .ok_or_else(|| GsError::not_found("resource", id.to_string()))?;
        let mut report =
            CascadeDeleteReport::new(CatalogEntityKind::Resource, id.to_string(), &res.name);
        report.deleted_resources.push(id);
        let mut modified_groups = BTreeSet::new();
        for lid in self.reverse_index.layers_for_resource(id) {
            report.deleted_layers.push(lid);
            for gid in self.reverse_index.groups_referencing_layer(lid) {
                modified_groups.insert(gid);
            }
        }
        report.modified_layer_groups.extend(modified_groups);
        report.recompute_blocked();
        Ok(report)
    }

    /// Compute impact of deleting a layer (`CAT-20`).
    pub fn impact_delete_layer(&self, id: LayerId) -> GsResult<CascadeDeleteReport> {
        let layer = self
            .layers_by_id
            .get(&id)
            .ok_or_else(|| GsError::not_found("layer", id.to_string()))?;
        let mut report =
            CascadeDeleteReport::new(CatalogEntityKind::Layer, id.to_string(), &layer.name);
        report.deleted_layers.push(id);
        report
            .modified_layer_groups
            .extend(self.reverse_index.groups_referencing_layer(id));
        report.recompute_blocked();
        Ok(report)
    }

    /// Compute impact of deleting a layer group (`CAT-20`).
    pub fn impact_delete_layer_group(&self, id: LayerGroupId) -> GsResult<CascadeDeleteReport> {
        let group = self
            .layer_groups_by_id
            .get(&id)
            .ok_or_else(|| GsError::not_found("layer_group", id.to_string()))?;
        let mut report =
            CascadeDeleteReport::new(CatalogEntityKind::LayerGroup, id.to_string(), &group.name);
        report.deleted_layer_groups.push(id);
        report
            .modified_layer_groups
            .extend(self.reverse_index.parent_groups_of(id));
        report.recompute_blocked();
        Ok(report)
    }

    /// Compute impact of deleting a style (`CAT-20`).
    pub fn impact_delete_style(&self, id: StyleId) -> GsResult<CascadeDeleteReport> {
        let style = self
            .styles_by_id
            .get(&id)
            .ok_or_else(|| GsError::not_found("style", id.to_string()))?;
        let mut report =
            CascadeDeleteReport::new(CatalogEntityKind::Style, id.to_string(), &style.name);
        report.deleted_styles.push(id);
        report
            .modified_layers
            .extend(self.reverse_index.layers_using_style(id));
        report
            .modified_layer_groups
            .extend(self.reverse_index.groups_using_style(id));
        report.recompute_blocked();
        Ok(report)
    }

    // -------------------------------------------------------------------------
    // Rename Cascade Analysis (`CAT-21`)
    // -------------------------------------------------------------------------

    /// Compute all downstream references affected by renaming a workspace (`CAT-21`).
    pub fn plan_rename_workspace(
        &self,
        id: WorkspaceId,
        new_name: &str,
    ) -> GsResult<RenameCascadeReport> {
        gs_kernel::validate_workspace_name(new_name)?;
        let ws = self
            .workspaces_by_id
            .get(&id)
            .ok_or_else(|| GsError::not_found("workspace", id.to_string()))?;
        if let Some(&other) = self.workspaces_by_name.get(new_name) {
            if other != id {
                return Err(GsError::Conflict {
                    message: format!("workspace name '{new_name}' is already taken"),
                });
            }
        }

        let affected_layers: Vec<LayerId> = self
            .reverse_index
            .layers_by_workspace
            .get(&id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        let affected_layer_groups: Vec<LayerGroupId> = self
            .reverse_index
            .groups_by_workspace
            .get(&id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        let affected_styles = self.reverse_index.styles_in_workspace(id);
        let affected_acl_rule_ids: Vec<gs_kernel::RuleId> = self
            .acl_index
            .rules
            .iter()
            .filter(|r| r.workspace_match.as_deref() == Some(ws.name.as_str()))
            .map(|r| r.id)
            .collect();

        Ok(RenameCascadeReport {
            entity_kind: CatalogEntityKind::Workspace,
            entity_id: id.to_string(),
            old_name: ws.name.clone(),
            new_name: new_name.to_owned(),
            affected_layers,
            affected_layer_groups,
            affected_styles,
            affected_acl_rule_ids,
            tile_cache_invalidation_layers: self
                .reverse_index
                .layers_by_workspace
                .get(&id)
                .map(|s| s.iter().copied().collect())
                .unwrap_or_default(),
        })
    }

    /// Compute all downstream references affected by renaming a layer (`CAT-21`).
    pub fn plan_rename_layer(&self, id: LayerId, new_name: &str) -> GsResult<RenameCascadeReport> {
        gs_kernel::validate_layer_name(new_name)?;
        let layer = self
            .layers_by_id
            .get(&id)
            .ok_or_else(|| GsError::not_found("layer", id.to_string()))?;
        if let Some(&existing) = self
            .published_by_qname
            .get(&(layer.workspace_id, CompactString::new(new_name)))
        {
            if existing != PublishedRef::Layer(id) {
                return Err(GsError::Conflict {
                    message: format!("published name '{new_name}' already exists in workspace"),
                });
            }
        }
        let ws_name = self
            .workspaces_by_id
            .get(&layer.workspace_id)
            .map(|w| w.name.as_str());
        let affected_acl_rule_ids: Vec<gs_kernel::RuleId> = self
            .acl_index
            .rules
            .iter()
            .filter(|r| {
                r.layer_match.as_deref() == Some(layer.name.as_str())
                    && (r.workspace_match.is_none() || r.workspace_match.as_deref() == ws_name)
            })
            .map(|r| r.id)
            .collect();

        Ok(RenameCascadeReport {
            entity_kind: CatalogEntityKind::Layer,
            entity_id: id.to_string(),
            old_name: layer.name.clone(),
            new_name: new_name.to_owned(),
            affected_layers: vec![id],
            affected_layer_groups: self.reverse_index.groups_referencing_layer(id),
            affected_styles: Vec::new(),
            affected_acl_rule_ids,
            tile_cache_invalidation_layers: vec![id],
        })
    }

    /// Compute all downstream references affected by renaming a style (`CAT-21`).
    pub fn plan_rename_style(&self, id: StyleId, new_name: &str) -> GsResult<RenameCascadeReport> {
        gs_kernel::validate_style_name(new_name)?;
        let style = self
            .styles_by_id
            .get(&id)
            .ok_or_else(|| GsError::not_found("style", id.to_string()))?;
        if let Some(&existing) = self
            .styles_by_qname
            .get(&(style.workspace_id, CompactString::new(new_name)))
        {
            if existing != id {
                return Err(GsError::Conflict {
                    message: format!("style name '{new_name}' already exists in this scope"),
                });
            }
        }
        let affected_layers = self.reverse_index.layers_using_style(id);
        let affected_layer_groups = self.reverse_index.groups_using_style(id);
        Ok(RenameCascadeReport {
            entity_kind: CatalogEntityKind::Style,
            entity_id: id.to_string(),
            old_name: style.name.clone(),
            new_name: new_name.to_owned(),
            tile_cache_invalidation_layers: affected_layers.clone(),
            affected_layers,
            affected_layer_groups,
            affected_styles: vec![id],
            affected_acl_rule_ids: Vec::new(),
        })
    }

    // -------------------------------------------------------------------------
    // Entity Cloning Helpers (`CAT-22`)
    // -------------------------------------------------------------------------

    /// Deep-clone a workspace (and all contained stores, resources, styles, layers, layer groups,
    /// and workspace service configs) into a fresh set of entities with newly generated UUID v7 IDs.
    pub fn build_cloned_workspace(
        &self,
        source_id: WorkspaceId,
        new_name: &str,
        new_namespace_uri: &str,
    ) -> GsResult<ClonedWorkspaceBundle> {
        gs_kernel::validate_workspace_name(new_name)?;
        let src_ws = self
            .workspaces_by_id
            .get(&source_id)
            .ok_or_else(|| GsError::not_found("workspace", source_id.to_string()))?;
        if self.workspaces_by_name.contains_key(new_name) {
            return Err(GsError::Conflict {
                message: format!("workspace '{new_name}' already exists"),
            });
        }

        let now = chrono::Utc::now();
        let mut new_ws = (**src_ws).clone();
        new_ws.id = WorkspaceId::new();
        new_ws.name = new_name.to_owned();
        new_ws.namespace_uri = new_namespace_uri.to_owned();
        new_ws.is_default = false;
        new_ws.version = 1;
        new_ws.updated_at = now;

        let mut store_id_map: BTreeMap<StoreId, StoreId> = BTreeMap::new();
        let mut stores = Vec::new();
        for sid in self.reverse_index.stores_in_workspace(source_id) {
            if let Some(st) = self.stores_by_id.get(&sid) {
                let mut cloned = (**st).clone();
                cloned.id = StoreId::new();
                cloned.workspace_id = new_ws.id;
                cloned.version = 1;
                cloned.updated_at = now;
                store_id_map.insert(sid, cloned.id);
                stores.push(cloned);
            }
        }

        let mut style_id_map: BTreeMap<StyleId, StyleId> = BTreeMap::new();
        let mut styles = Vec::new();
        for sid in self.reverse_index.styles_in_workspace(source_id) {
            if let Some(st) = self.styles_by_id.get(&sid) {
                let mut cloned = (**st).clone();
                cloned.id = StyleId::new();
                cloned.workspace_id = Some(new_ws.id);
                cloned.version = 1;
                cloned.updated_at = now;
                style_id_map.insert(sid, cloned.id);
                styles.push(cloned);
            }
        }

        let mut res_id_map: BTreeMap<ResourceId, ResourceId> = BTreeMap::new();
        let mut resources = Vec::new();
        if let Some(res_ids) = self.reverse_index.resources_by_workspace.get(&source_id) {
            for &rid in res_ids {
                if let Some(r) = self.resources_by_id.get(&rid) {
                    let Some(&mapped_store) = store_id_map.get(&r.store_id) else {
                        continue;
                    };
                    let mut cloned = (**r).clone();
                    cloned.id = ResourceId::new();
                    cloned.workspace_id = new_ws.id;
                    cloned.store_id = mapped_store;
                    cloned.version = 1;
                    cloned.updated_at = now;
                    res_id_map.insert(rid, cloned.id);
                    resources.push(cloned);
                }
            }
        }

        let mut layer_id_map: BTreeMap<LayerId, LayerId> = BTreeMap::new();
        let mut layers = Vec::new();
        if let Some(layer_ids) = self.reverse_index.layers_by_workspace.get(&source_id) {
            for &lid in layer_ids {
                if let Some(l) = self.layers_by_id.get(&lid) {
                    let Some(&mapped_res) = res_id_map.get(&l.resource_id) else {
                        continue;
                    };
                    let mut cloned = (**l).clone();
                    cloned.id = LayerId::new();
                    cloned.workspace_id = new_ws.id;
                    cloned.resource_id = mapped_res;
                    cloned.default_style_id = cloned
                        .default_style_id
                        .map(|s| style_id_map.get(&s).copied().unwrap_or(s));
                    cloned.alternate_style_ids = cloned
                        .alternate_style_ids
                        .into_iter()
                        .map(|s| style_id_map.get(&s).copied().unwrap_or(s))
                        .collect();
                    cloned.version = 1;
                    cloned.updated_at = now;
                    layer_id_map.insert(lid, cloned.id);
                    layers.push(cloned);
                }
            }
        }

        // First allocate new group IDs so nested groups remap cleanly
        let mut group_id_map: BTreeMap<LayerGroupId, LayerGroupId> = BTreeMap::new();
        let src_group_ids: Vec<LayerGroupId> = self
            .reverse_index
            .groups_by_workspace
            .get(&source_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        for &gid in &src_group_ids {
            group_id_map.insert(gid, LayerGroupId::new());
        }

        let mut layer_groups = Vec::new();
        for gid in src_group_ids {
            if let Some(g) = self.layer_groups_by_id.get(&gid) {
                let mut cloned = (**g).clone();
                cloned.id = group_id_map[&gid];
                cloned.workspace_id = Some(new_ws.id);
                cloned.root_layer_id = cloned
                    .root_layer_id
                    .and_then(|l| layer_id_map.get(&l).copied());
                cloned.root_layer_style_id = cloned
                    .root_layer_style_id
                    .map(|s| style_id_map.get(&s).copied().unwrap_or(s));
                cloned.items = cloned
                    .items
                    .into_iter()
                    .filter_map(|item| match item {
                        LayerGroupTarget::Layer {
                            layer_id,
                            override_style_id,
                        } => layer_id_map.get(&layer_id).copied().map(|mapped_l| {
                            LayerGroupTarget::Layer {
                                layer_id: mapped_l,
                                override_style_id: override_style_id
                                    .map(|s| style_id_map.get(&s).copied().unwrap_or(s)),
                            }
                        }),
                        LayerGroupTarget::Group { group_id } => group_id_map
                            .get(&group_id)
                            .copied()
                            .map(|mapped_g| LayerGroupTarget::Group { group_id: mapped_g }),
                    })
                    .collect();
                cloned.version = 1;
                cloned.updated_at = now;
                layer_groups.push(cloned);
            }
        }

        let mut service_configs = Vec::new();
        for svc in [
            ServiceType::Wms,
            ServiceType::Wfs,
            ServiceType::Wcs,
            ServiceType::Wmts,
            ServiceType::OgcApi,
        ] {
            if let Some(cfg) = self.service_configs.get(&(Some(source_id), svc)) {
                let mut cloned = (**cfg).clone();
                cloned.id = uuid::Uuid::now_v7();
                cloned.workspace_id = Some(new_ws.id);
                cloned.version = 1;
                cloned.updated_at = now;
                service_configs.push(cloned);
            }
        }

        Ok(ClonedWorkspaceBundle {
            workspace: new_ws,
            stores,
            styles,
            resources,
            layers,
            layer_groups,
            service_configs,
        })
    }

    /// Build a cloned layer (and cloned underlying resource) with a new name (`CAT-22`).
    pub fn build_cloned_layer(
        &self,
        source_layer_id: LayerId,
        new_name: &str,
    ) -> GsResult<(ResourceInfo, LayerInfo)> {
        gs_kernel::validate_layer_name(new_name)?;
        let src_layer = self
            .layers_by_id
            .get(&source_layer_id)
            .ok_or_else(|| GsError::not_found("layer", source_layer_id.to_string()))?;
        let src_res = self
            .resources_by_id
            .get(&src_layer.resource_id)
            .ok_or_else(|| GsError::not_found("resource", src_layer.resource_id.to_string()))?;

        let now = chrono::Utc::now();
        let mut new_res = (**src_res).clone();
        new_res.id = ResourceId::new();
        new_res.name = new_name.to_owned();
        new_res.version = 1;
        new_res.updated_at = now;

        let mut new_layer = (**src_layer).clone();
        new_layer.id = LayerId::new();
        new_layer.resource_id = new_res.id;
        new_layer.name = new_name.to_owned();
        new_layer.version = 1;
        new_layer.updated_at = now;
        Ok((new_res, new_layer))
    }

    /// Build a cloned style with a new name and optional target workspace (`CAT-22`).
    pub fn build_cloned_style(
        &self,
        source_style_id: StyleId,
        new_name: &str,
        target_workspace: Option<WorkspaceId>,
    ) -> GsResult<StyleInfo> {
        gs_kernel::validate_style_name(new_name)?;
        let src = self
            .styles_by_id
            .get(&source_style_id)
            .ok_or_else(|| GsError::not_found("style", source_style_id.to_string()))?;
        let mut cloned = (**src).clone();
        cloned.id = StyleId::new();
        cloned.workspace_id = target_workspace;
        cloned.name = new_name.to_owned();
        cloned.version = 1;
        cloned.updated_at = chrono::Utc::now();
        Ok(cloned)
    }

    // -------------------------------------------------------------------------
    // Paginated, Sorted, Filtered Queries & Full-Text Search (`CAT-28`, `CAT-29`)
    // -------------------------------------------------------------------------

    /// Query workspaces with filtering, sorting, and pagination (`CAT-28`).
    #[must_use]
    pub fn query_workspaces(&self, q: &CatalogQuery) -> CatalogPage<Arc<WorkspaceInfo>> {
        let mut items: Vec<Arc<WorkspaceInfo>> = self
            .workspaces_by_id
            .values()
            .filter(|w| match_search(q.search.as_deref(), &[&w.name, &w.namespace_uri]))
            .cloned()
            .collect();
        sort_items(
            &mut items,
            q.sort_by,
            q.sort_dir,
            |w| &w.name,
            |w| w.updated_at,
            |w| w.version,
        );
        paginate(items, q.offset, q.limit)
    }

    /// Query stores with filtering, sorting, and pagination (`CAT-28`).
    #[must_use]
    pub fn query_stores(&self, q: &CatalogQuery) -> CatalogPage<Arc<StoreInfo>> {
        let mut items: Vec<Arc<StoreInfo>> = self
            .stores_by_id
            .values()
            .filter(|s| {
                q.workspace_id.is_none_or(|ws| s.workspace_id == ws)
                    && q.enabled.is_none_or(|e| s.enabled == e)
                    && match_search(
                        q.search.as_deref(),
                        &[
                            &s.name,
                            &s.store_type,
                            s.description.as_deref().unwrap_or(""),
                        ],
                    )
            })
            .cloned()
            .collect();
        sort_items(
            &mut items,
            q.sort_by,
            q.sort_dir,
            |s| &s.name,
            |s| s.updated_at,
            |s| s.version,
        );
        paginate(items, q.offset, q.limit)
    }

    /// Query resources with filtering, sorting, and pagination (`CAT-28`).
    #[must_use]
    pub fn query_resources(&self, q: &CatalogQuery) -> CatalogPage<Arc<ResourceInfo>> {
        let mut items: Vec<Arc<ResourceInfo>> = self
            .resources_by_id
            .values()
            .filter(|r| {
                q.workspace_id.is_none_or(|ws| r.workspace_id == ws)
                    && q.store_id.is_none_or(|st| r.store_id == st)
                    && q.kind.is_none_or(|k| r.kind == k)
                    && match_resource_search(q.search.as_deref(), r)
            })
            .cloned()
            .collect();
        sort_items(
            &mut items,
            q.sort_by,
            q.sort_dir,
            |r| &r.name,
            |r| r.updated_at,
            |r| r.version,
        );
        paginate(items, q.offset, q.limit)
    }

    /// Query layers with filtering, sorting, and pagination (`CAT-28`).
    #[must_use]
    pub fn query_layers(&self, q: &CatalogQuery) -> CatalogPage<Arc<LayerInfo>> {
        let mut items: Vec<Arc<LayerInfo>> = self
            .layers_by_id
            .values()
            .filter(|l| {
                q.workspace_id.is_none_or(|ws| l.workspace_id == ws)
                    && q.enabled.is_none_or(|e| l.enabled == e)
                    && q.advertised.is_none_or(|a| l.advertised == a)
                    && q.store_id.is_none_or(|st| {
                        self.resources_by_id
                            .get(&l.resource_id)
                            .is_some_and(|r| r.store_id == st)
                    })
                    && q.kind.is_none_or(|k| {
                        self.resources_by_id
                            .get(&l.resource_id)
                            .is_some_and(|r| r.kind == k)
                    })
                    && match_layer_search(q.search.as_deref(), l)
            })
            .cloned()
            .collect();
        sort_items(
            &mut items,
            q.sort_by,
            q.sort_dir,
            |l| &l.name,
            |l| l.updated_at,
            |l| l.version,
        );
        paginate(items, q.offset, q.limit)
    }

    /// Query layer groups with filtering, sorting, and pagination (`CAT-28`).
    #[must_use]
    pub fn query_layer_groups(&self, q: &CatalogQuery) -> CatalogPage<Arc<LayerGroupInfo>> {
        let mut items: Vec<Arc<LayerGroupInfo>> = self
            .layer_groups_by_id
            .values()
            .filter(|g| {
                q.workspace_id.is_none_or(|ws| g.workspace_id == Some(ws))
                    && q.enabled.is_none_or(|e| g.enabled == e)
                    && q.advertised.is_none_or(|a| g.advertised == a)
                    && match_search(
                        q.search.as_deref(),
                        &[
                            &g.name,
                            g.title.as_deref().unwrap_or(""),
                            g.abstract_text.as_deref().unwrap_or(""),
                        ],
                    )
            })
            .cloned()
            .collect();
        sort_items(
            &mut items,
            q.sort_by,
            q.sort_dir,
            |g| &g.name,
            |g| g.updated_at,
            |g| g.version,
        );
        paginate(items, q.offset, q.limit)
    }

    /// Query styles with filtering, sorting, and pagination (`CAT-28`).
    #[must_use]
    pub fn query_styles(&self, q: &CatalogQuery) -> CatalogPage<Arc<StyleInfo>> {
        let mut items: Vec<Arc<StyleInfo>> = self
            .styles_by_id
            .values()
            .filter(|s| {
                q.workspace_id.is_none_or(|ws| s.workspace_id == Some(ws))
                    && match_search(
                        q.search.as_deref(),
                        &[&s.name, s.description.as_deref().unwrap_or("")],
                    )
            })
            .cloned()
            .collect();
        sort_items(
            &mut items,
            q.sort_by,
            q.sort_dir,
            |s| &s.name,
            |s| s.updated_at,
            |s| s.version,
        );
        paginate(items, q.offset, q.limit)
    }

    /// Cross-catalog full-text search over names, titles, localized titles, abstracts, and
    /// keywords (`CAT-29`).
    #[must_use]
    pub fn search(&self, raw_query: &str, limit: usize) -> Vec<CatalogSearchHit> {
        let needle = raw_query.trim().to_ascii_lowercase();
        if needle.is_empty() || limit == 0 {
            return Vec::new();
        }
        let tokens: Vec<&str> = needle.split_whitespace().collect();
        let mut hits = Vec::new();

        for ws in self.workspaces_by_id.values() {
            let score = score_fields(&tokens, &ws.name, &[&ws.namespace_uri], &[]);
            if score > 0 {
                hits.push(CatalogSearchHit {
                    entity_kind: CatalogEntityKind::Workspace,
                    id: ws.id.to_string(),
                    workspace_name: Some(ws.name.clone()),
                    name: ws.name.clone(),
                    title: None,
                    score,
                    snippet: Some(ws.namespace_uri.clone()),
                });
            }
        }

        for st in self.stores_by_id.values() {
            let score = score_fields(
                &tokens,
                &st.name,
                &[&st.store_type, st.description.as_deref().unwrap_or("")],
                &[],
            );
            if score > 0 {
                let ws_name = self
                    .workspaces_by_id
                    .get(&st.workspace_id)
                    .map(|w| w.name.clone());
                hits.push(CatalogSearchHit {
                    entity_kind: CatalogEntityKind::Store,
                    id: st.id.to_string(),
                    workspace_name: ws_name,
                    name: st.name.clone(),
                    title: None,
                    score,
                    snippet: st
                        .description
                        .clone()
                        .or_else(|| Some(st.store_type.clone())),
                });
            }
        }

        for l in self.layers_by_id.values() {
            let mut texts: Vec<&str> = Vec::new();
            if let Some(t) = l.title.as_deref() {
                texts.push(t);
            }
            if let Some(a) = l.abstract_text.as_deref() {
                texts.push(a);
            }
            for v in l.localized_titles.values() {
                texts.push(v.as_str());
            }
            for v in l.localized_abstracts.values() {
                texts.push(v.as_str());
            }
            let kw: Vec<&str> = l.keywords.iter().map(String::as_str).collect();
            let score = score_fields(&tokens, &l.name, &texts, &kw);
            if score > 0 {
                let ws_name = self
                    .workspaces_by_id
                    .get(&l.workspace_id)
                    .map(|w| w.name.clone());
                hits.push(CatalogSearchHit {
                    entity_kind: CatalogEntityKind::Layer,
                    id: l.id.to_string(),
                    workspace_name: ws_name,
                    name: l.name.clone(),
                    title: l.title.clone(),
                    score,
                    snippet: l.abstract_text.clone(),
                });
            }
        }

        for g in self.layer_groups_by_id.values() {
            let mut texts: Vec<&str> = Vec::new();
            if let Some(t) = g.title.as_deref() {
                texts.push(t);
            }
            if let Some(a) = g.abstract_text.as_deref() {
                texts.push(a);
            }
            for v in g.localized_titles.values() {
                texts.push(v.as_str());
            }
            let kw: Vec<&str> = g.keywords.iter().map(String::as_str).collect();
            let score = score_fields(&tokens, &g.name, &texts, &kw);
            if score > 0 {
                let ws_name = g
                    .workspace_id
                    .and_then(|wid| self.workspaces_by_id.get(&wid))
                    .map(|w| w.name.clone());
                hits.push(CatalogSearchHit {
                    entity_kind: CatalogEntityKind::LayerGroup,
                    id: g.id.to_string(),
                    workspace_name: ws_name,
                    name: g.name.clone(),
                    title: g.title.clone(),
                    score,
                    snippet: g.abstract_text.clone(),
                });
            }
        }

        for s in self.styles_by_id.values() {
            let score = score_fields(
                &tokens,
                &s.name,
                &[s.description.as_deref().unwrap_or("")],
                &[],
            );
            if score > 0 {
                let ws_name = s
                    .workspace_id
                    .and_then(|wid| self.workspaces_by_id.get(&wid))
                    .map(|w| w.name.clone());
                hits.push(CatalogSearchHit {
                    entity_kind: CatalogEntityKind::Style,
                    id: s.id.to_string(),
                    workspace_name: ws_name,
                    name: s.name.clone(),
                    title: None,
                    score,
                    snippet: s.description.clone(),
                });
            }
        }

        hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
        hits.truncate(limit);
        hits
    }
}

/// Impact report detailing every entity deleted or detached by a delete operation (`CAT-20`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CascadeDeleteReport {
    pub target_kind: CatalogEntityKind,
    pub target_id: String,
    pub target_name: String,
    /// `true` if dependent entities exist and non-cascade deletion should be blocked.
    pub has_dependents: bool,
    pub deleted_workspaces: Vec<WorkspaceId>,
    pub deleted_stores: Vec<StoreId>,
    pub deleted_resources: Vec<ResourceId>,
    pub deleted_layers: Vec<LayerId>,
    pub deleted_layer_groups: Vec<LayerGroupId>,
    pub deleted_styles: Vec<StyleId>,
    /// Layers whose default/alternate style reference will be cleared or detached.
    pub modified_layers: Vec<LayerId>,
    /// Layer groups whose member items or style overrides will be detached.
    pub modified_layer_groups: Vec<LayerGroupId>,
}

impl CascadeDeleteReport {
    fn new(kind: CatalogEntityKind, id: String, name: &str) -> Self {
        Self {
            target_kind: kind,
            target_id: id,
            target_name: name.to_owned(),
            has_dependents: false,
            deleted_workspaces: Vec::new(),
            deleted_stores: Vec::new(),
            deleted_resources: Vec::new(),
            deleted_layers: Vec::new(),
            deleted_layer_groups: Vec::new(),
            deleted_styles: Vec::new(),
            modified_layers: Vec::new(),
            modified_layer_groups: Vec::new(),
        }
    }

    fn recompute_blocked(&mut self) {
        let total_deleted = self.deleted_workspaces.len()
            + self.deleted_stores.len()
            + self.deleted_resources.len()
            + self.deleted_layers.len()
            + self.deleted_layer_groups.len()
            + self.deleted_styles.len();
        self.has_dependents = total_deleted > 1
            || !self.modified_layers.is_empty()
            || !self.modified_layer_groups.is_empty();
    }

    /// Total number of entities that will be removed (including target).
    #[must_use]
    pub fn total_deleted_count(&self) -> usize {
        self.deleted_workspaces.len()
            + self.deleted_stores.len()
            + self.deleted_resources.len()
            + self.deleted_layers.len()
            + self.deleted_layer_groups.len()
            + self.deleted_styles.len()
    }
}

/// Cascade analysis report emitted when renaming a workspace, layer, or style (`CAT-21`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameCascadeReport {
    pub entity_kind: CatalogEntityKind,
    pub entity_id: String,
    pub old_name: String,
    pub new_name: String,
    pub affected_layers: Vec<LayerId>,
    pub affected_layer_groups: Vec<LayerGroupId>,
    pub affected_styles: Vec<StyleId>,
    pub affected_acl_rule_ids: Vec<gs_kernel::RuleId>,
    pub tile_cache_invalidation_layers: Vec<LayerId>,
}

/// Complete deep-cloned workspace entity graph ready for atomic batch commit (`CAT-22`).
#[derive(Debug, Clone)]
pub struct ClonedWorkspaceBundle {
    pub workspace: WorkspaceInfo,
    pub stores: Vec<StoreInfo>,
    pub styles: Vec<StyleInfo>,
    pub resources: Vec<ResourceInfo>,
    pub layers: Vec<LayerInfo>,
    pub layer_groups: Vec<LayerGroupInfo>,
    pub service_configs: Vec<ServiceConfig>,
}

/// Sort key supported by [`CatalogQuery`] (`CAT-28`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogSortField {
    #[default]
    Name,
    UpdatedAt,
    Version,
}

/// Paginated, sorted, filterable catalog query specification (`CAT-28`, `CAT-29`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogQuery {
    pub workspace_id: Option<WorkspaceId>,
    pub store_id: Option<StoreId>,
    pub enabled: Option<bool>,
    pub advertised: Option<bool>,
    pub kind: Option<ResourceKind>,
    pub search: Option<String>,
    #[serde(default)]
    pub sort_by: CatalogSortField,
    #[serde(default = "default_sort_asc")]
    pub sort_dir: SortDirection,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_page_limit")]
    pub limit: usize,
}

const fn default_sort_asc() -> SortDirection {
    SortDirection::Asc
}

const fn default_page_limit() -> usize {
    50
}

impl Default for CatalogQuery {
    fn default() -> Self {
        Self {
            workspace_id: None,
            store_id: None,
            enabled: None,
            advertised: None,
            kind: None,
            search: None,
            sort_by: CatalogSortField::Name,
            sort_dir: SortDirection::Asc,
            offset: 0,
            limit: 50,
        }
    }
}

/// Paginated query result envelope (`CAT-28`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogPage<T> {
    pub items: Vec<T>,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
}

/// Ranked cross-catalog full-text search hit (`CAT-29`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogSearchHit {
    pub entity_kind: CatalogEntityKind,
    pub id: String,
    pub workspace_name: Option<String>,
    pub name: String,
    pub title: Option<String>,
    pub score: u32,
    pub snippet: Option<String>,
}

fn match_search(query: Option<&str>, fields: &[&str]) -> bool {
    let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let tokens: Vec<String> = q
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .collect();
    tokens.iter().all(|tok| {
        fields
            .iter()
            .any(|f| f.to_ascii_lowercase().contains(tok.as_str()))
    })
}

fn match_resource_search(query: Option<&str>, r: &ResourceInfo) -> bool {
    let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let mut fields: Vec<&str> = vec![&r.name, &r.native_name];
    fields.extend(r.title.all_values());
    fields.extend(r.abstract_text.all_values());
    for kw in &r.keywords {
        fields.push(kw.as_str());
    }
    match_search(Some(q), &fields)
}

fn match_layer_search(query: Option<&str>, l: &LayerInfo) -> bool {
    let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let mut fields: Vec<&str> = vec![&l.name];
    if let Some(t) = l.title.as_deref() {
        fields.push(t);
    }
    if let Some(a) = l.abstract_text.as_deref() {
        fields.push(a);
    }
    for v in l.localized_titles.values() {
        fields.push(v.as_str());
    }
    for v in l.localized_abstracts.values() {
        fields.push(v.as_str());
    }
    for kw in &l.keywords {
        fields.push(kw.as_str());
    }
    match_search(Some(q), &fields)
}

fn score_fields(tokens: &[&str], primary_name: &str, texts: &[&str], keywords: &[&str]) -> u32 {
    let name_lower = primary_name.to_ascii_lowercase();
    let mut total = 0u32;
    for &tok in tokens {
        let mut best = 0u32;
        if name_lower == tok {
            best = best.max(100);
        } else if name_lower.starts_with(tok) {
            best = best.max(70);
        } else if name_lower.contains(tok) {
            best = best.max(45);
        }
        for kw in keywords {
            let kwl = kw.to_ascii_lowercase();
            if kwl == tok {
                best = best.max(60);
            } else if kwl.contains(tok) {
                best = best.max(30);
            }
        }
        for t in texts {
            if !t.is_empty() && t.to_ascii_lowercase().contains(tok) {
                best = best.max(20);
            }
        }
        if best == 0 {
            return 0;
        }
        total = total.saturating_add(best);
    }
    total
}

fn sort_items<T, FN, FD, FV>(
    items: &mut [T],
    field: CatalogSortField,
    dir: SortDirection,
    name_fn: FN,
    updated_fn: FD,
    version_fn: FV,
) where
    FN: Fn(&T) -> &str,
    FD: Fn(&T) -> chrono::DateTime<chrono::Utc>,
    FV: Fn(&T) -> u64,
{
    items.sort_by(|a, b| {
        let ord = match field {
            CatalogSortField::Name => name_fn(a).cmp(name_fn(b)),
            CatalogSortField::UpdatedAt => updated_fn(a).cmp(&updated_fn(b)),
            CatalogSortField::Version => version_fn(a).cmp(&version_fn(b)),
        };
        match dir {
            SortDirection::Asc => ord,
            SortDirection::Desc => ord.reverse(),
        }
    });
}

fn paginate<T>(items: Vec<T>, offset: usize, limit: usize) -> CatalogPage<T> {
    let total = items.len();
    let effective_limit = limit.min(10_000);
    let paged = items
        .into_iter()
        .skip(offset)
        .take(effective_limit)
        .collect();
    CatalogPage {
        items: paged,
        total,
        offset,
        limit: effective_limit,
    }
}
