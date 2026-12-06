//! Persistence repository trait (`PER-01`), SQLite WAL & PostgreSQL implementations,
//! metadata codecs, and SQLite → PostgreSQL migration helper (`PER-17`).

pub mod postgres;
pub mod sqlite;

pub use postgres::{
    postgres_backup_restore_guidance, ClaimedTask, PgBackupGuidance, PostgresCatalogRepo,
    PostgresRepoConfig,
};
pub use sqlite::{
    check_network_fs_path, IntegrityCheckReport, NetworkFsCheckResult, NetworkFsPolicy,
    SqliteCatalogRepo, SqliteLocation, SqliteRepoConfig,
};

use crate::batch::CatalogMutation;
use crate::model::{
    AttributeOverride, AuthorityUrl, ChangelogEntry, ClusterNodeInfo, DataLink, DimensionConfig,
    GlobalSettings, InternationalString, LayerGroupInfo, LayerIdentifier, LayerInfo, MetadataLink,
    PersistedSecurityRole, PersistedSecurityUser, ResourceInfo, ServiceConfig, ServiceType,
    StoreInfo, StyleInfo, StyleVersionInfo, WorkspaceInfo,
};
use crate::snapshot::CatalogSnapshot;
use async_trait::async_trait;
use gs_kernel::{
    GsError, GsResult, KeyRing, LayerGroupId, LayerId, RequestContext, ResourceId, StoreId,
    StyleId, WorkspaceId,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Shared JSON envelope for extended [`ResourceInfo`] metadata stored in `resources.metadata_json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct ResourceMetadataBlob {
    #[serde(default)]
    pub title: InternationalString,
    #[serde(default)]
    pub abstract_text: InternationalString,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub attribute_overrides: Vec<AttributeOverride>,
    #[serde(default)]
    pub dimension_configs: Vec<DimensionConfig>,
    #[serde(default)]
    pub metadata_links: Vec<MetadataLink>,
    #[serde(default)]
    pub data_links: Vec<DataLink>,
    #[serde(default)]
    pub identifiers: Vec<LayerIdentifier>,
    #[serde(default)]
    pub authority_urls: Vec<AuthorityUrl>,
    #[serde(default)]
    pub manual_bbox_override: bool,
}

/// Shared JSON envelope for extended [`LayerInfo`] metadata stored in `layers.metadata_json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct LayerMetadataBlob {
    #[serde(default)]
    pub metadata_links: Vec<MetadataLink>,
    #[serde(default)]
    pub data_links: Vec<DataLink>,
    #[serde(default)]
    pub identifiers: Vec<LayerIdentifier>,
    #[serde(default)]
    pub authority_urls: Vec<AuthorityUrl>,
}

/// Shared JSON envelope for extended [`LayerGroupInfo`] metadata stored in `layer_groups.metadata_json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct LayerGroupMetadataBlob {
    #[serde(default)]
    pub localized_titles: BTreeMap<String, String>,
    #[serde(default)]
    pub localized_abstracts: BTreeMap<String, String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub root_layer_id: Option<LayerId>,
    #[serde(default)]
    pub root_layer_style_id: Option<StyleId>,
}

/// Persistence repository contract implemented for SQLite WAL and PostgreSQL (`PER-01`).
#[async_trait]
pub trait CatalogRepository: Send + Sync + 'static {
    async fn load_full_snapshot(&self) -> GsResult<CatalogSnapshot>;
    async fn current_revision(&self) -> GsResult<u64>;
    async fn upsert_workspace(&self, ctx: &RequestContext, ws: &WorkspaceInfo) -> GsResult<u64>;
    async fn delete_workspace(&self, ctx: &RequestContext, id: WorkspaceId) -> GsResult<u64>;
    async fn upsert_store(&self, ctx: &RequestContext, store: &StoreInfo) -> GsResult<u64>;
    async fn delete_store(&self, ctx: &RequestContext, id: StoreId) -> GsResult<u64>;
    async fn upsert_resource(&self, ctx: &RequestContext, res: &ResourceInfo) -> GsResult<u64>;
    async fn delete_resource(&self, ctx: &RequestContext, id: ResourceId) -> GsResult<u64>;
    async fn upsert_layer(&self, ctx: &RequestContext, layer: &LayerInfo) -> GsResult<u64>;
    async fn delete_layer(&self, ctx: &RequestContext, id: LayerId) -> GsResult<u64>;
    async fn upsert_layer_group(
        &self,
        ctx: &RequestContext,
        group: &LayerGroupInfo,
    ) -> GsResult<u64>;
    async fn delete_layer_group(&self, ctx: &RequestContext, id: LayerGroupId) -> GsResult<u64>;
    async fn upsert_style(&self, ctx: &RequestContext, style: &StyleInfo) -> GsResult<u64>;
    async fn delete_style(&self, ctx: &RequestContext, id: StyleId) -> GsResult<u64>;

    /// Atomically apply `mutations` in a single ACID transaction with optional `base_revision`
    /// optimistic concurrency verification (`CAT-25`, `PER-07`).
    async fn apply_batch(
        &self,
        ctx: &RequestContext,
        mutations: &[CatalogMutation],
        base_revision: Option<u64>,
    ) -> GsResult<u64> {
        if let Some(expected) = base_revision {
            let current = self.current_revision().await?;
            if current != expected {
                return Err(GsError::PreconditionFailed {
                    message: format!(
                        "catalog revision mismatch: expected {expected}, found {current}"
                    ),
                });
            }
        }
        let mut last_rev = self.current_revision().await?;
        for m in mutations {
            last_rev = match m {
                CatalogMutation::UpsertWorkspace { workspace, .. } => {
                    self.upsert_workspace(ctx, workspace).await?
                }
                CatalogMutation::DeleteWorkspace { id } => self.delete_workspace(ctx, *id).await?,
                CatalogMutation::UpsertStore { store, .. } => self.upsert_store(ctx, store).await?,
                CatalogMutation::DeleteStore { id } => self.delete_store(ctx, *id).await?,
                CatalogMutation::UpsertResource { resource, .. } => {
                    self.upsert_resource(ctx, resource).await?
                }
                CatalogMutation::DeleteResource { id } => self.delete_resource(ctx, *id).await?,
                CatalogMutation::UpsertLayer { layer, .. } => self.upsert_layer(ctx, layer).await?,
                CatalogMutation::DeleteLayer { id } => self.delete_layer(ctx, *id).await?,
                CatalogMutation::UpsertLayerGroup { group, .. } => {
                    self.upsert_layer_group(ctx, group).await?
                }
                CatalogMutation::DeleteLayerGroup { id } => {
                    self.delete_layer_group(ctx, *id).await?
                }
                CatalogMutation::UpsertStyle { style, .. } => self.upsert_style(ctx, style).await?,
                CatalogMutation::DeleteStyle { id } => self.delete_style(ctx, *id).await?,
                CatalogMutation::UpsertServiceConfig { config, .. } => {
                    self.upsert_service_config(ctx, config).await?
                }
                CatalogMutation::DeleteServiceConfig {
                    workspace_id,
                    service_type,
                } => {
                    self.delete_service_config(ctx, *workspace_id, *service_type)
                        .await?
                }
                CatalogMutation::UpdateGlobalSettings { settings, .. } => {
                    self.upsert_global_settings(ctx, settings).await?
                }
            };
        }
        Ok(last_rev)
    }

    /// Upsert a global or workspace [`ServiceConfig`] (`CAT-15`).
    async fn upsert_service_config(
        &self,
        _ctx: &RequestContext,
        _config: &ServiceConfig,
    ) -> GsResult<u64> {
        Err(GsError::UnsupportedOperation {
            operation: "upsert_service_config".to_owned(),
            message: "repository does not implement service config persistence".to_owned(),
        })
    }

    /// Delete a global or workspace [`ServiceConfig`].
    async fn delete_service_config(
        &self,
        _ctx: &RequestContext,
        _workspace_id: Option<WorkspaceId>,
        _service_type: ServiceType,
    ) -> GsResult<u64> {
        Err(GsError::UnsupportedOperation {
            operation: "delete_service_config".to_owned(),
            message: "repository does not implement service config deletion".to_owned(),
        })
    }

    /// Persist [`GlobalSettings`] (`CFG-10`).
    async fn upsert_global_settings(
        &self,
        _ctx: &RequestContext,
        _settings: &GlobalSettings,
    ) -> GsResult<u64> {
        Err(GsError::UnsupportedOperation {
            operation: "upsert_global_settings".to_owned(),
            message: "repository does not implement global settings persistence".to_owned(),
        })
    }

    /// Upsert a spatial/data [`gs_security::AclRule`] into `acl_rules` (`ACL-06`, `MIG-06`).
    async fn upsert_acl_rule(
        &self,
        _ctx: &RequestContext,
        _rule: &gs_security::AclRule,
    ) -> GsResult<u64> {
        Err(GsError::UnsupportedOperation {
            operation: "upsert_acl_rule".to_owned(),
            message: "repository does not implement ACL rule persistence".to_owned(),
        })
    }

    /// Upsert a security role into `security_roles` (`ACL-01`, `MIG-05`).
    async fn upsert_security_role(
        &self,
        _ctx: &RequestContext,
        _role: &PersistedSecurityRole,
    ) -> GsResult<u64> {
        Err(GsError::UnsupportedOperation {
            operation: "upsert_security_role".to_owned(),
            message: "repository does not implement security role persistence".to_owned(),
        })
    }

    /// Upsert a security user into `security_users` (and matching `role_members`) (`AUTH-02`, `MIG-05`).
    async fn upsert_security_user(
        &self,
        _ctx: &RequestContext,
        _user: &PersistedSecurityUser,
    ) -> GsResult<u64> {
        Err(GsError::UnsupportedOperation {
            operation: "upsert_security_user".to_owned(),
            message: "repository does not implement security user persistence".to_owned(),
        })
    }

    /// List immutable version history for a style, newest first (`STY-13`).
    async fn list_style_versions(&self, _style_id: StyleId) -> GsResult<Vec<StyleVersionInfo>> {
        Ok(Vec::new())
    }

    /// Fetch changelog entries strictly newer than `since_revision` ordered ascending (`CLU-02`).
    async fn fetch_changelog_since(
        &self,
        _since_revision: u64,
        _limit: u64,
    ) -> GsResult<Vec<ChangelogEntry>> {
        Ok(Vec::new())
    }

    /// Register or heartbeat a cluster node (`CLU-05`).
    async fn upsert_cluster_node(&self, _node: &ClusterNodeInfo) -> GsResult<()> {
        Ok(())
    }

    /// List all registered cluster nodes (`CLU-05`).
    async fn list_cluster_nodes(&self) -> GsResult<Vec<ClusterNodeInfo>> {
        Ok(Vec::new())
    }

    /// Re-encrypt all persisted store connection parameters under `new_ring` (`KRN-15`, `PER-06`).
    async fn rotate_master_key(
        &self,
        _ctx: &RequestContext,
        _new_ring: &KeyRing,
    ) -> GsResult<usize> {
        Err(GsError::UnsupportedOperation {
            operation: "rotate_master_key".to_owned(),
            message: "repository does not support master key rotation".to_owned(),
        })
    }
}

/// Report returned by [`migrate_catalog_repository`] / [`migrate_sqlite_to_postgres`] (`PER-17`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbMigrationReport {
    pub source_revision: u64,
    pub target_revision: u64,
    pub workspaces_migrated: usize,
    pub stores_migrated: usize,
    pub styles_migrated: usize,
    pub resources_migrated: usize,
    pub layers_migrated: usize,
    pub layer_groups_migrated: usize,
    pub service_configs_migrated: usize,
    pub global_settings_migrated: bool,
}

/// Migrate a complete catalog from any source [`CatalogRepository`] (e.g. [`SqliteCatalogRepo`])
/// into a target [`CatalogRepository`] (e.g. [`PostgresCatalogRepo`]) in dependency order inside
/// a single atomic batch transaction (`PER-17`).
///
/// Store credentials are decrypted using the source repository's [`KeyRing`] and transparently
/// re-encrypted using the target repository's [`KeyRing`].
pub async fn migrate_catalog_repository(
    ctx: &RequestContext,
    source: &dyn CatalogRepository,
    target: &dyn CatalogRepository,
) -> GsResult<DbMigrationReport> {
    ctx.check_cancelled()?;
    let snap = source.load_full_snapshot().await?;
    let source_revision = snap.revision;

    let mut mutations = Vec::new();

    // 1. Workspaces (deterministic order, non-default first then default last so single-default sticks cleanly)
    let mut workspaces: Vec<WorkspaceInfo> = snap
        .workspaces_by_id
        .values()
        .map(|w| (**w).clone())
        .collect();
    workspaces.sort_by(|a, b| {
        a.is_default
            .cmp(&b.is_default)
            .then_with(|| a.name.cmp(&b.name))
    });
    let workspaces_migrated = workspaces.len();
    for ws in workspaces {
        mutations.push(CatalogMutation::UpsertWorkspace {
            workspace: Box::new(ws),
            expected: crate::model::ExpectedVersion::Any,
        });
    }

    // 2. Stores
    let mut stores: Vec<StoreInfo> = snap.stores_by_id.values().map(|s| (**s).clone()).collect();
    stores.sort_by(|a, b| a.name.cmp(&b.name));
    let stores_migrated = stores.len();
    for st in stores {
        mutations.push(CatalogMutation::UpsertStore {
            store: Box::new(st),
            expected: crate::model::ExpectedVersion::Any,
        });
    }

    // 3. Styles
    let mut styles: Vec<StyleInfo> = snap.styles_by_id.values().map(|s| (**s).clone()).collect();
    styles.sort_by(|a, b| a.name.cmp(&b.name));
    let styles_migrated = styles.len();
    for sy in styles {
        mutations.push(CatalogMutation::UpsertStyle {
            style: Box::new(sy),
            expected: crate::model::ExpectedVersion::Any,
            version_comment: Some("migrated from SQLite".to_owned()),
        });
    }

    // 4. Resources
    let mut resources: Vec<ResourceInfo> = snap
        .resources_by_id
        .values()
        .map(|r| (**r).clone())
        .collect();
    resources.sort_by(|a, b| a.name.cmp(&b.name));
    let resources_migrated = resources.len();
    for res in resources {
        mutations.push(CatalogMutation::UpsertResource {
            resource: Box::new(res),
            expected: crate::model::ExpectedVersion::Any,
        });
    }

    // 5. Layers
    let mut layers: Vec<LayerInfo> = snap.layers_by_id.values().map(|l| (**l).clone()).collect();
    layers.sort_by(|a, b| a.name.cmp(&b.name));
    let layers_migrated = layers.len();
    for lay in layers {
        mutations.push(CatalogMutation::UpsertLayer {
            layer: Box::new(lay),
            expected: crate::model::ExpectedVersion::Any,
        });
    }

    // 6. Layer groups sorted topologically (leaf groups before parent groups)
    let groups = topological_sort_groups(&snap);
    let layer_groups_migrated = groups.len();
    for grp in groups {
        mutations.push(CatalogMutation::UpsertLayerGroup {
            group: Box::new(grp),
            expected: crate::model::ExpectedVersion::Any,
        });
    }

    // 7. Service configs
    let mut configs: Vec<ServiceConfig> = snap
        .service_configs
        .values()
        .map(|c| (**c).clone())
        .collect();
    configs.sort_by_key(|c| (c.workspace_id, c.service_type));
    let service_configs_migrated = configs.len();
    for cfg in configs {
        mutations.push(CatalogMutation::UpsertServiceConfig {
            config: Box::new(cfg),
            expected: crate::model::ExpectedVersion::Any,
        });
    }

    // 8. Global settings
    mutations.push(CatalogMutation::UpdateGlobalSettings {
        settings: Box::new((*snap.global_settings).clone()),
        expected: crate::model::ExpectedVersion::Any,
    });

    let target_revision = target.apply_batch(ctx, &mutations, None).await?;

    Ok(DbMigrationReport {
        source_revision,
        target_revision,
        workspaces_migrated,
        stores_migrated,
        styles_migrated,
        resources_migrated,
        layers_migrated,
        layer_groups_migrated,
        service_configs_migrated,
        global_settings_migrated: true,
    })
}

/// Convenience typed helper specifically for SQLite → PostgreSQL migration (`PER-17`).
pub async fn migrate_sqlite_to_postgres(
    ctx: &RequestContext,
    source: &SqliteCatalogRepo,
    target: &PostgresCatalogRepo,
) -> GsResult<DbMigrationReport> {
    migrate_catalog_repository(ctx, source, target).await
}

fn topological_sort_groups(snap: &CatalogSnapshot) -> Vec<LayerGroupInfo> {
    use std::collections::HashSet;
    let mut visited = HashSet::new();
    let mut ordered = Vec::new();

    fn visit(
        snap: &CatalogSnapshot,
        id: LayerGroupId,
        visited: &mut HashSet<LayerGroupId>,
        ordered: &mut Vec<LayerGroupInfo>,
    ) {
        if !visited.insert(id) {
            return;
        }
        if let Some(grp) = snap.layer_groups_by_id.get(&id) {
            for item in &grp.items {
                if let crate::model::LayerGroupTarget::Group { group_id } = item {
                    visit(snap, *group_id, visited, ordered);
                }
            }
            ordered.push((**grp).clone());
        }
    }

    let mut all_ids: Vec<LayerGroupId> = snap.layer_groups_by_id.keys().copied().collect();
    all_ids.sort();
    for id in all_ids {
        visit(snap, id, &mut visited, &mut ordered);
    }
    ordered
}
