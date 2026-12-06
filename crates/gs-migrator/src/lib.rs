//! Clean-Room Legacy `data_dir` Importer (`gs-migrator`, `MIG-01`..`MIG-16`).
//!
//! Parses publicly documented XML/SLD/MBStyle/properties/keystore configuration file formats
//! produced by legacy GeoServer data directories to migrate users into GeoServer-RS (`D-02`,
//! `D-11`, `LIC-17`). Authored strictly from documented file formats and black-box schema
//! observation under dual `Apache-2.0 OR MIT` license; zero legacy Java source code was read
//! or translated.

pub mod catalog;
pub mod crypto;
pub mod global;
pub mod gwc;
pub mod migrator;
pub mod mosaic;
pub mod remap;
pub mod security;
pub mod styles;
pub mod templates;
pub mod xml_util;

pub use catalog::MigratedCatalog;
pub use crypto::{
    decrypt_legacy_store_secret, detect_password_scheme, encrypt_cleanroom_crypt1,
    inspect_legacy_keystore, FnMasterPasswordProvider, LegacyKeystoreInfo, LegacyPasswordHash,
    LegacyPasswordScheme, MasterPasswordPromptContext, MasterPasswordProvider,
    SecretMigrationOutcome, StaticMasterPasswordProvider,
};
pub use global::{
    map_legacy_logging_profile, ContactSettings, GlobalSettings, LoggingConfig,
    MigratedServiceConfig, ServiceKind,
};
pub use gwc::{
    GwcGlobalConfig, GwcGridSetConfig, GwcGridSubset, GwcParameterFilter, GwcTileLayerConfig,
    MigratedGwc,
};
pub use migrator::{DataDirMigrator, MigrationBundle};
pub use mosaic::{MigratedMosaicConfig, MosaicRegexCollector};
pub use remap::{parse_remap_spec, AppliedPathRemapping, PathRemapper};
pub use security::{
    parse_java_properties, MigratedGroup, MigratedRole, MigratedSecurity, MigratedUser,
};
pub use styles::{LegacyStyleFormat, MigratedStyle, MigratedStyleAsset};
pub use templates::{convert_ftl_to_minijinja, ConvertedTemplate, UntranslatableDirective};

use async_trait::async_trait;
use gs_kernel::{GsResult, SecretString};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Migration invocation options (`MIG-04`, `MIG-12`, `MIG-14`).
#[derive(Debug, Clone)]
pub struct MigrationOptions {
    pub source_data_dir: PathBuf,
    pub dry_run: bool,
    /// Optional legacy master password used to decrypt legacy encrypted store credentials (`R7`).
    pub legacy_master_password: Option<SecretString>,
    /// Path prefix remapping table (e.g. `/var/gis` -> `/data/gis`, `MIG-12`).
    pub path_remappings: BTreeMap<String, String>,
    pub include_security: bool,
    pub include_gwc: bool,
}

impl MigrationOptions {
    /// Create default options targeting `source_data_dir` with `dry_run = true`,
    /// `include_security = true`, and `include_gwc = true`.
    #[must_use]
    pub fn new(source_data_dir: impl Into<PathBuf>) -> Self {
        Self {
            source_data_dir: source_data_dir.into(),
            dry_run: true,
            legacy_master_password: None,
            path_remappings: BTreeMap::new(),
            include_security: true,
            include_gwc: true,
        }
    }

    /// Configure dry-run mode (`MIG-14`).
    #[must_use]
    pub fn with_dry_run(mut self, dry_run: bool) -> Self {
        self.dry_run = dry_run;
        self
    }

    /// Supply a legacy master password directly (`MIG-04`, `R7`).
    #[must_use]
    pub fn with_legacy_master_password(mut self, password: impl Into<SecretString>) -> Self {
        self.legacy_master_password = Some(password.into());
        self
    }

    /// Add one `--remap-path old=new` rule (`MIG-12`).
    pub fn with_remap_spec(mut self, spec: &str) -> GsResult<Self> {
        let (old, new) = parse_remap_spec(spec)?;
        self.path_remappings.insert(old, new);
        Ok(self)
    }

    /// Add a `(old_prefix, new_prefix)` path remapping rule (`MIG-12`).
    #[must_use]
    pub fn with_path_remap(
        mut self,
        old_prefix: impl Into<String>,
        new_prefix: impl Into<String>,
    ) -> Self {
        self.path_remappings
            .insert(old_prefix.into(), new_prefix.into());
        self
    }

    /// Toggle migration of `security/` files.
    #[must_use]
    pub fn with_include_security(mut self, include: bool) -> Self {
        self.include_security = include;
        self
    }

    /// Toggle migration of GWC (`gwc-gs.xml`, `gwc-layers/*.xml`, `gwc/geowebcache.xml`) files.
    #[must_use]
    pub fn with_include_gwc(mut self, include: bool) -> Self {
        self.include_gwc = include;
        self
    }
}

/// Severity level for a single finding inside [`MigrationReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationSeverity {
    Info,
    Warning,
    Unsupported,
    Error,
}

/// Single diagnostic item recorded during migration (`MIG-13`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationFinding {
    pub severity: MigrationSeverity,
    pub source_path: String,
    pub entity: String,
    pub message: String,
}

/// Summary report emitted by [`LegacyMigrator::migrate`] (`MIG-13`, `MIG-14`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReport {
    pub dry_run: bool,
    pub workspaces_imported: usize,
    pub stores_imported: usize,
    pub layers_imported: usize,
    pub layer_groups_imported: usize,
    pub styles_imported: usize,
    pub acl_rules_imported: usize,
    #[serde(default)]
    pub service_configs_imported: usize,
    #[serde(default)]
    pub users_imported: usize,
    #[serde(default)]
    pub roles_imported: usize,
    #[serde(default)]
    pub gwc_layers_imported: usize,
    #[serde(default)]
    pub gwc_gridsets_imported: usize,
    #[serde(default)]
    pub sql_views_imported: usize,
    #[serde(default)]
    pub mosaics_imported: usize,
    #[serde(default)]
    pub templates_converted: usize,
    #[serde(default)]
    pub templates_with_warnings: usize,
    #[serde(default)]
    pub encrypted_secrets_decrypted: usize,
    #[serde(default)]
    pub encrypted_secrets_locked: usize,
    #[serde(default)]
    pub warnings_count: usize,
    #[serde(default)]
    pub unsupported_count: usize,
    #[serde(default)]
    pub errors_count: usize,
    #[serde(default)]
    pub applied_path_remappings: Vec<AppliedPathRemapping>,
    pub findings: Vec<MigrationFinding>,
}

impl MigrationReport {
    /// Iterator over all `Warning` findings in the report.
    pub fn warnings(&self) -> impl Iterator<Item = &MigrationFinding> {
        self.findings
            .iter()
            .filter(|f| f.severity == MigrationSeverity::Warning)
    }

    /// Iterator over all `Unsupported` findings in the report.
    pub fn unsupported_items(&self) -> impl Iterator<Item = &MigrationFinding> {
        self.findings
            .iter()
            .filter(|f| f.severity == MigrationSeverity::Unsupported)
    }

    /// Iterator over all `Error` findings in the report.
    pub fn errors(&self) -> impl Iterator<Item = &MigrationFinding> {
        self.findings
            .iter()
            .filter(|f| f.severity == MigrationSeverity::Error)
    }

    /// Returns `true` if any `Error` findings were recorded.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.errors_count > 0
    }
}

/// Contract implemented by the `gs-migrator` data_dir importer.
#[async_trait]
pub trait LegacyMigrator: Send + Sync {
    async fn migrate(&self, options: &MigrationOptions) -> GsResult<MigrationReport>;
}
