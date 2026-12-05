//! Clean-Room Legacy `data_dir` Importer (`gs-migrator`, `MIG-01`..`MIG-16`).
//!
//! Parses public XML/SLD/properties/keystore configuration file formats produced by
//! legacy GeoServer data directories to migrate users into GeoServer-RS (`D-02`, `LIC-17`).
//! Authored strictly from documented file formats and black-box schema observation.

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

/// Summary report emitted by [`LegacyMigrator::migrate`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReport {
    pub dry_run: bool,
    pub workspaces_imported: usize,
    pub stores_imported: usize,
    pub layers_imported: usize,
    pub layer_groups_imported: usize,
    pub styles_imported: usize,
    pub acl_rules_imported: usize,
    pub findings: Vec<MigrationFinding>,
}

/// Contract implemented by the `gs-migrator` data_dir importer.
#[async_trait]
pub trait LegacyMigrator: Send + Sync {
    async fn migrate(&self, options: &MigrationOptions) -> GsResult<MigrationReport>;
}
