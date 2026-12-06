//! Multi-data-directory profile manager, window state persistence, desktop preferences,
//! and external GIS (QGIS) connection helpers (`DSK-08`, `DSK-09`, `DSK-14`, `DSK-22`, `DSK-33`).

use crate::protocol::LanSharingConfig;
use chrono::{DateTime, Utc};
use gs_kernel::{xml_escape, GsError, GsResult};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const DATA_DIR_PROFILES_FILE: &str = "data-dir-profiles.json";
const WINDOW_STATE_FILE: &str = "window-state.json";
const DESKTOP_SETTINGS_FILE: &str = "desktop-settings.json";

/// Named local GeoServer-RS data-directory profile (`DSK-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataDirProfile {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DataDirProfileFile {
    active_profile_id: Option<String>,
    profiles: Vec<DataDirProfile>,
}

/// Manages switching between multiple local data directories (`DSK-09`).
#[derive(Debug, Clone)]
pub struct DataDirProfileManager {
    state_file: PathBuf,
    data: DataDirProfileFile,
}

impl DataDirProfileManager {
    /// Load or initialize the profile store inside `state_dir`, ensuring `default_data_dir`
    /// exists as an initial profile when empty.
    pub fn load_or_init(state_dir: &Path, default_data_dir: &Path) -> GsResult<Self> {
        fs::create_dir_all(state_dir).map_err(|e| GsError::Config {
            message: format!(
                "failed to create desktop profile directory '{}': {e}",
                state_dir.display()
            ),
        })?;
        let state_file = state_dir.join(DATA_DIR_PROFILES_FILE);
        let mut data = if state_file.exists() {
            let raw = fs::read_to_string(&state_file).map_err(|e| GsError::Config {
                message: format!(
                    "failed to read data-dir profiles '{}': {e}",
                    state_file.display()
                ),
            })?;
            serde_json::from_str::<DataDirProfileFile>(&raw).map_err(|e| GsError::Config {
                message: format!(
                    "failed to parse data-dir profiles '{}': {e}",
                    state_file.display()
                ),
            })?
        } else {
            DataDirProfileFile::default()
        };

        if data.profiles.is_empty() {
            let default_profile = DataDirProfile {
                id: "default".to_owned(),
                name: "Default Workstation".to_owned(),
                path: default_data_dir.to_path_buf(),
                description: Some("Primary local GeoServer-RS data directory".to_owned()),
                created_at: Utc::now(),
                last_used_at: Some(Utc::now()),
                read_only: false,
            };
            data.active_profile_id = Some(default_profile.id.clone());
            data.profiles.push(default_profile);
            let mgr = Self { state_file, data };
            mgr.save()?;
            return Ok(mgr);
        }

        if data.active_profile_id.is_none()
            || !data
                .profiles
                .iter()
                .any(|p| Some(p.id.as_str()) == data.active_profile_id.as_deref())
        {
            data.active_profile_id = data.profiles.first().map(|p| p.id.clone());
        }

        Ok(Self { state_file, data })
    }

    /// Persist profile catalog atomically to disk.
    pub fn save(&self) -> GsResult<()> {
        write_json_atomic(&self.state_file, &self.data)
    }

    /// List all configured data-directory profiles.
    #[must_use]
    pub fn list(&self) -> &[DataDirProfile] {
        &self.data.profiles
    }

    /// Return the currently active profile, if any.
    #[must_use]
    pub fn active(&self) -> Option<&DataDirProfile> {
        let active_id = self.data.active_profile_id.as_deref()?;
        self.data.profiles.iter().find(|p| p.id == active_id)
    }

    /// Return the active profile ID.
    #[must_use]
    pub fn active_id(&self) -> Option<&str> {
        self.data.active_profile_id.as_deref()
    }

    /// Create or update a data-directory profile (`DSK-09`).
    pub fn upsert(&mut self, mut profile: DataDirProfile) -> GsResult<DataDirProfile> {
        if profile.name.trim().is_empty() {
            return Err(GsError::invalid_param(
                "name",
                "profile name must not be empty",
            ));
        }
        if profile.path.as_os_str().is_empty() {
            return Err(GsError::invalid_param(
                "path",
                "data directory path must not be empty",
            ));
        }
        if profile.id.trim().is_empty() {
            profile.id = Uuid::now_v7().to_string();
        }
        if let Some(existing) = self.data.profiles.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile.clone();
        } else {
            self.data.profiles.push(profile.clone());
        }
        self.save()?;
        Ok(profile)
    }

    /// Switch the active data directory profile and stamp `last_used_at` (`DSK-09`).
    pub fn switch_active(&mut self, profile_id: &str) -> GsResult<DataDirProfile> {
        let target = self
            .data
            .profiles
            .iter_mut()
            .find(|p| p.id == profile_id)
            .ok_or_else(|| GsError::not_found("data_dir_profile", profile_id))?;
        target.last_used_at = Some(Utc::now());
        let cloned = target.clone();
        self.data.active_profile_id = Some(cloned.id.clone());
        self.save()?;
        Ok(cloned)
    }

    /// Delete a data-directory profile by ID (refuses to delete the final remaining profile).
    pub fn delete(&mut self, profile_id: &str) -> GsResult<()> {
        if self.data.profiles.len() <= 1 {
            return Err(GsError::Conflict {
                message: "cannot delete the last remaining data-directory profile".to_owned(),
            });
        }
        let before = self.data.profiles.len();
        self.data.profiles.retain(|p| p.id != profile_id);
        if self.data.profiles.len() == before {
            return Err(GsError::not_found("data_dir_profile", profile_id));
        }
        if self.data.active_profile_id.as_deref() == Some(profile_id) {
            self.data.active_profile_id = self.data.profiles.first().map(|p| p.id.clone());
        }
        self.save()
    }
}

/// Persisted main window geometry and display state (`DSK-14`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    #[serde(default)]
    pub fullscreen: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor_name: Option<String>,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            x: 80,
            y: 60,
            width: 1440,
            height: 900,
            maximized: false,
            fullscreen: false,
            monitor_name: None,
        }
    }
}

impl WindowState {
    /// Minimum permitted window width.
    pub const MIN_WIDTH: u32 = 800;
    /// Minimum permitted window height.
    pub const MIN_HEIGHT: u32 = 600;
    /// Maximum sane window dimension guard against corrupted state files.
    pub const MAX_DIMENSION: u32 = 16_384;

    /// Clamp geometry values into sane desktop bounds (`DSK-14`).
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.width = self.width.clamp(Self::MIN_WIDTH, Self::MAX_DIMENSION);
        self.height = self.height.clamp(Self::MIN_HEIGHT, Self::MAX_DIMENSION);
        self.x = self.x.clamp(-16_384, 16_384);
        self.y = self.y.clamp(-16_384, 16_384);
        self
    }

    /// Load window state from `<state_dir>/window-state.json`, returning sanitized defaults if absent or corrupt.
    #[must_use]
    pub fn load(state_dir: &Path) -> Self {
        let path = state_dir.join(WINDOW_STATE_FILE);
        fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .map(Self::sanitized)
            .unwrap_or_default()
    }

    /// Persist sanitized window state atomically to `<state_dir>/window-state.json`.
    pub fn save(&self, state_dir: &Path) -> GsResult<()> {
        fs::create_dir_all(state_dir).map_err(|e| GsError::Config {
            message: format!(
                "failed to create state directory '{}': {e}",
                state_dir.display()
            ),
        })?;
        let sanitized = self.clone().sanitized();
        write_json_atomic(&state_dir.join(WINDOW_STATE_FILE), &sanitized)
    }
}

/// Persistent desktop shell user preferences (`DSK-08`, `DSK-11`, `DSK-26`, `DSK-33`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopSettings {
    pub close_to_tray: bool,
    pub keep_running_on_close: bool,
    pub auto_start_on_login: bool,
    pub lan_sharing: LanSharingConfig,
    #[serde(default)]
    pub service_installed: bool,
}

impl Default for DesktopSettings {
    fn default() -> Self {
        Self {
            close_to_tray: true,
            keep_running_on_close: false,
            auto_start_on_login: false,
            lan_sharing: LanSharingConfig::default(),
            service_installed: false,
        }
    }
}

impl DesktopSettings {
    /// Load desktop settings from `<state_dir>/desktop-settings.json` or return defaults.
    #[must_use]
    pub fn load(state_dir: &Path) -> Self {
        let path = state_dir.join(DESKTOP_SETTINGS_FILE);
        fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .unwrap_or_default()
    }

    /// Save desktop settings atomically to `<state_dir>/desktop-settings.json`.
    pub fn save(&self, state_dir: &Path) -> GsResult<()> {
        fs::create_dir_all(state_dir).map_err(|e| GsError::Config {
            message: format!(
                "failed to create state directory '{}': {e}",
                state_dir.display()
            ),
        })?;
        write_json_atomic(&state_dir.join(DESKTOP_SETTINGS_FILE), self)
    }
}

/// Service endpoint URLs & QGIS project integration helper (`DSK-07`, `DSK-22`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalGisEndpoints {
    pub wms_url: String,
    pub wfs_url: String,
    pub wmts_url: String,
    pub wcs_url: String,
    pub ogc_api_features_url: String,
    pub ogc_api_tiles_url: String,
}

impl ExternalGisEndpoints {
    /// Derive standard OGC service endpoints from an engine base URL (e.g., `http://127.0.0.1:18080`).
    #[must_use]
    pub fn from_base_url(base_url: &str) -> Self {
        let trimmed = base_url.trim_end_matches('/');
        Self {
            wms_url: format!("{trimmed}/geoserver/wms"),
            wfs_url: format!("{trimmed}/geoserver/wfs"),
            wmts_url: format!("{trimmed}/geoserver/gwc/service/wmts"),
            wcs_url: format!("{trimmed}/geoserver/wcs"),
            ogc_api_features_url: format!("{trimmed}/geoserver/ogc/features/v1"),
            ogc_api_tiles_url: format!("{trimmed}/geoserver/ogc/tiles/v1"),
        }
    }

    /// Generate a minimal clean-room QGIS `.qgs` XML project referencing a local WMS layer (`DSK-22`).
    #[must_use]
    pub fn render_qgis_project_xml(
        &self,
        project_title: &str,
        layer_name: &str,
        crs: &str,
    ) -> String {
        let title_esc = xml_escape(project_title);
        let layer_esc = xml_escape(layer_name);
        let crs_esc = xml_escape(crs);
        let wms_esc = xml_escape(&self.wms_url);
        let datasource = format!(
            "crs={crs_esc}&amp;dpiMode=7&amp;format=image/png&amp;layers={layer_esc}&amp;styles=&amp;url={wms_esc}"
        );
        format!(
            r#"<!DOCTYPE qgis PUBLIC 'http://mrcc.com/qgis.dtd' 'SYSTEM'>
<qgis projectname="{title_esc}" version="3.34.0">
  <title>{title_esc}</title>
  <projectCrs>
    <spatialrefsys>
      <authid>{crs_esc}</authid>
    </spatialrefsys>
  </projectCrs>
  <projectlayers>
    <maplayer type="raster" autoRefreshEnabled="0">
      <id>{layer_esc}</id>
      <datasource>{datasource}</datasource>
      <layername>{layer_esc}</layername>
      <provider>wms</provider>
    </maplayer>
  </projectlayers>
</qgis>
"#
        )
    }
}

/// Shared helper: write JSON atomically via write-temp-and-rename.
pub(crate) fn write_json_atomic<T: Serialize>(target: &Path, value: &T) -> GsResult<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| GsError::Config {
            message: format!("failed to create directory '{}': {e}", parent.display()),
        })?;
    }
    let tmp = target.with_extension(format!("tmp.{}", Uuid::now_v7()));
    let json = serde_json::to_string_pretty(value)
        .map_err(|e| GsError::internal(format!("JSON serialization failed: {e}")))?;
    fs::write(&tmp, json).map_err(|e| GsError::Config {
        message: format!("failed to write temp file '{}': {e}", tmp.display()),
    })?;
    if target.exists() {
        let _ = fs::remove_file(target);
    }
    fs::rename(&tmp, target).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        GsError::Config {
            message: format!("failed to replace '{}': {e}", target.display()),
        }
    })?;
    Ok(())
}
