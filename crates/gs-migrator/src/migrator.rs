//! End-to-end `data_dir` migration orchestrator implementing [`crate::LegacyMigrator`] (`MIG-01`..`MIG-14`).
//!
//! Clean-room orchestrator (`Apache-2.0 OR MIT`, Decision `D-11`) coordinating global/service
//! configuration parsing, workspace/store/layer/SQL-view/mosaic/style/layer-group catalog parsing,
//! security ACL/user/role parsing, GWC tile-layer configuration parsing, FreeMarker `.ftl` → `minijinja`
//! conversion, path remapping, dry-run planning, and optional persistence into [`CatalogRepository`].

use crate::catalog::{parse_catalog_tree, CatalogParseContext};
use crate::crypto::{inspect_legacy_keystore, LegacyKeystoreInfo, MasterPasswordProvider};
use crate::global::{
    parse_global_xml, parse_logging_xml, parse_service_configs_in_dir, GlobalSettings,
    LoggingConfig, MigratedServiceConfig,
};
use crate::gwc::{parse_gwc_configs, MigratedGwc};
use crate::mosaic::MigratedMosaicConfig;
use crate::remap::{AppliedPathRemapping, PathRemapper};
use crate::security::{parse_security_dir, MigratedSecurity};
use crate::styles::MigratedStyle;
use crate::templates::{discover_and_convert_ftl_templates, ConvertedTemplate};
use crate::{
    LegacyMigrator, MigrationFinding, MigrationOptions, MigrationReport, MigrationSeverity,
};
use async_trait::async_trait;
use gs_catalog::{
    CatalogRepository, LayerGroupInfo, LayerInfo, ResourceInfo, StoreInfo, WorkspaceInfo,
};
use gs_kernel::{GsError, GsResult, MasterKey, RequestContext};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// Complete structured output produced by [`DataDirMigrator::plan`] before/alongside persistence.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MigrationBundle {
    pub global_settings: Option<GlobalSettings>,
    pub logging: Option<LoggingConfig>,
    pub service_configs: Vec<MigratedServiceConfig>,
    pub workspaces: Vec<WorkspaceInfo>,
    pub stores: Vec<StoreInfo>,
    pub resources: Vec<ResourceInfo>,
    pub layers: Vec<LayerInfo>,
    pub layer_groups: Vec<LayerGroupInfo>,
    pub styles: Vec<MigratedStyle>,
    pub security: MigratedSecurity,
    pub keystore: LegacyKeystoreInfo,
    pub gwc: MigratedGwc,
    pub mosaics: Vec<MigratedMosaicConfig>,
    pub templates: Vec<ConvertedTemplate>,
    pub report: MigrationReport,
}

/// Clean-room legacy GeoServer `data_dir` importer implementing [`LegacyMigrator`].
pub struct DataDirMigrator {
    master_password_provider: Option<Arc<dyn MasterPasswordProvider>>,
    target_master_key: Option<MasterKey>,
    target_repository: Option<Arc<dyn CatalogRepository>>,
    request_context: Option<RequestContext>,
}

impl fmt::Debug for DataDirMigrator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DataDirMigrator")
            .field(
                "has_master_password_provider",
                &self.master_password_provider.is_some(),
            )
            .field("has_target_master_key", &self.target_master_key.is_some())
            .field("has_target_repository", &self.target_repository.is_some())
            .finish()
    }
}

impl Default for DataDirMigrator {
    fn default() -> Self {
        Self::new()
    }
}

impl DataDirMigrator {
    /// Construct a standalone migrator (ideal for `dry_run` inspection or offline bundle generation).
    #[must_use]
    pub fn new() -> Self {
        Self {
            master_password_provider: None,
            target_master_key: None,
            target_repository: None,
            request_context: None,
        }
    }

    /// Attach a lazy prompt/input hook invoked when encrypted legacy store passwords are found (`R7`).
    #[must_use]
    pub fn with_master_password_provider(
        mut self,
        provider: Arc<dyn MasterPasswordProvider>,
    ) -> Self {
        self.master_password_provider = Some(provider);
        self
    }

    /// Attach a GeoServer-RS [`MasterKey`] so decrypted store credentials are immediately
    /// re-encrypted with AES-256-GCM (`enc:v1:...`) rather than left in plaintext (`KRN-14`, `R7`).
    #[must_use]
    pub fn with_target_master_key(mut self, key: MasterKey) -> Self {
        self.target_master_key = Some(key);
        self
    }

    /// Attach a live [`CatalogRepository`] to persist imported entities when `options.dry_run == false`.
    #[must_use]
    pub fn with_target_repository(
        mut self,
        repo: Arc<dyn CatalogRepository>,
        ctx: RequestContext,
    ) -> Self {
        self.target_repository = Some(repo);
        self.request_context = Some(ctx);
        self
    }

    /// Scan, parse, convert, and validate the legacy `data_dir` without modifying any target store,
    /// returning both the full [`MigrationBundle`] and structured [`MigrationReport`].
    pub fn plan(&self, options: &MigrationOptions) -> GsResult<MigrationBundle> {
        let data_dir = &options.source_data_dir;
        if !data_dir.exists() {
            return Err(GsError::not_found(
                "data_dir",
                data_dir.display().to_string(),
            ));
        }
        if !data_dir.is_dir() {
            return Err(GsError::invalid_param(
                "source_data_dir",
                format!("'{}' is not a directory", data_dir.display()),
            ));
        }

        let remapper = PathRemapper::from_map(&options.path_remappings);
        let mut applied_remappings: Vec<AppliedPathRemapping> = Vec::new();
        let mut findings: Vec<MigrationFinding> = Vec::new();
        let mut legacy_master_password = options.legacy_master_password.clone();

        // Inspect legacy keystore / master password metadata (`MIG-04`).
        let keystore = inspect_legacy_keystore(data_dir);
        let keystore_abs = keystore
            .jceks_path
            .as_deref()
            .map(|p| data_dir.join(p));
        if keystore.has_jceks_keystore && legacy_master_password.is_none() && self.master_password_provider.is_none() {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Info,
                source_path: "security/geoserver.jceks".to_owned(),
                entity: "security:keystore".to_owned(),
                message: "Detected legacy JCEKS keystore; supply legacy_master_password or a MasterPasswordProvider hook if encrypted stores exist (MIG-04, R7)".to_owned(),
            });
        }

        // Phase 1: Global, logging, and root service XMLs (`MIG-01`).
        let global_settings = parse_global_xml(data_dir, &mut findings);
        let logging = parse_logging_xml(
            data_dir,
            &remapper,
            &mut applied_remappings,
            &mut findings,
        );
        let mut service_configs = parse_service_configs_in_dir(
            data_dir,
            data_dir,
            None,
            &remapper,
            &mut applied_remappings,
            &mut findings,
        );

        // Phase 2: Workspaces, styles, stores, resources, SQL views, mosaics, layers, layer groups (`MIG-02`, `MIG-03`, `MIG-09`, `MIG-10`).
        let mut parse_ctx = CatalogParseContext {
            data_dir,
            remapper: &remapper,
            remapped_log: &mut applied_remappings,
            legacy_master_password: &mut legacy_master_password,
            master_password_provider: self.master_password_provider.as_deref(),
            keystore_path: keystore_abs.as_deref(),
            target_master_key: self.target_master_key.as_ref(),
            dry_run: options.dry_run,
            findings: &mut findings,
        };
        let mut catalog = parse_catalog_tree(&mut parse_ctx);
        service_configs.append(&mut catalog.workspace_services);

        // Phase 3: Security (`MIG-05`, `MIG-06`, `MIG-07`, `R7`).
        let security = if options.include_security {
            parse_security_dir(data_dir, &mut findings)
        } else {
            MigratedSecurity::default()
        };

        // Phase 4: GeoWebCache (`MIG-08`).
        let gwc = if options.include_gwc {
            parse_gwc_configs(data_dir, &mut findings)
        } else {
            MigratedGwc::default()
        };

        // Attach GWC layer configs onto matching migrated `LayerInfo` entries by qualified name (`ws:layer`).
        if !gwc.tile_layers.is_empty() {
            let ws_name_by_id: BTreeMap<_, _> = catalog
                .workspaces
                .iter()
                .map(|w| (w.id, w.name.as_str()))
                .collect();
            let gwc_by_name: BTreeMap<_, _> = gwc
                .tile_layers
                .iter()
                .map(|tl| (tl.name.as_str(), tl))
                .collect();
            for layer in &mut catalog.layers {
                if let Some(ws_name) = ws_name_by_id.get(&layer.workspace_id) {
                    let qname = format!("{ws_name}:{}", layer.name);
                    if let Some(tl) = gwc_by_name
                        .get(qname.as_str())
                        .or_else(|| gwc_by_name.get(layer.name.as_str()))
                    {
                        if let Ok(val) = serde_json::to_value(tl) {
                            layer.tile_cache_config = Some(val);
                        }
                    }
                }
            }
        }

        // Phase 5: FreeMarker `.ftl` → `minijinja` conversion (`MIG-11`, `R6`).
        let templates = discover_and_convert_ftl_templates(data_dir, &mut findings);
        let templates_with_warnings = templates
            .iter()
            .filter(|t| !t.untranslatable_directives.is_empty() || !t.minijinja_syntax_valid)
            .count();

        // Tally finding severities for quick executive summary (`MIG-13`).
        let mut warnings_count = 0usize;
        let mut unsupported_count = 0usize;
        let mut errors_count = 0usize;
        for f in &findings {
            match f.severity {
                MigrationSeverity::Warning => warnings_count += 1,
                MigrationSeverity::Unsupported => unsupported_count += 1,
                MigrationSeverity::Error => errors_count += 1,
                MigrationSeverity::Info => {}
            }
        }

        let report = MigrationReport {
            dry_run: options.dry_run,
            workspaces_imported: catalog.workspaces.len(),
            stores_imported: catalog.stores.len(),
            layers_imported: catalog.layers.len(),
            layer_groups_imported: catalog.layer_groups.len(),
            styles_imported: catalog.styles.len(),
            acl_rules_imported: security.acl_rules.len(),
            service_configs_imported: service_configs.len(),
            users_imported: security.users.len(),
            roles_imported: security.roles.len(),
            gwc_layers_imported: gwc.tile_layers.len(),
            gwc_gridsets_imported: gwc.gridsets.len(),
            sql_views_imported: catalog.sql_views_imported,
            mosaics_imported: catalog.mosaics.len(),
            templates_converted: templates.len(),
            templates_with_warnings,
            encrypted_secrets_decrypted: catalog.encrypted_secrets_decrypted,
            encrypted_secrets_locked: catalog.encrypted_secrets_locked,
            warnings_count,
            unsupported_count,
            errors_count,
            applied_path_remappings: applied_remappings,
            findings,
        };

        Ok(MigrationBundle {
            global_settings,
            logging,
            service_configs,
            workspaces: catalog.workspaces,
            stores: catalog.stores,
            resources: catalog.resources,
            layers: catalog.layers,
            layer_groups: catalog.layer_groups,
            styles: catalog.styles,
            security,
            keystore,
            gwc,
            mosaics: catalog.mosaics,
            templates,
            report,
        })
    }

    /// Persist a planned [`MigrationBundle`] into the attached [`CatalogRepository`] in dependency order:
    /// workspaces → styles → stores → resources → layers → layer groups.
    pub async fn apply_bundle(&self, bundle: &MigrationBundle) -> GsResult<()> {
        let (Some(repo), Some(ctx)) = (&self.target_repository, &self.request_context) else {
            return Ok(());
        };
        for ws in &bundle.workspaces {
            repo.upsert_workspace(ctx, ws).await?;
        }
        for ms in &bundle.styles {
            repo.upsert_style(ctx, &ms.style).await?;
        }
        for store in &bundle.stores {
            repo.upsert_store(ctx, store).await?;
        }
        for res in &bundle.resources {
            repo.upsert_resource(ctx, res).await?;
        }
        for layer in &bundle.layers {
            repo.upsert_layer(ctx, layer).await?;
        }
        for lg in &bundle.layer_groups {
            repo.upsert_layer_group(ctx, lg).await?;
        }
        Ok(())
    }
}

#[async_trait]
impl LegacyMigrator for DataDirMigrator {
    async fn migrate(&self, options: &MigrationOptions) -> GsResult<MigrationReport> {
        let bundle = self.plan(options)?;
        if !options.dry_run {
            self.apply_bundle(&bundle).await?;
        }
        Ok(bundle.report)
    }
}
