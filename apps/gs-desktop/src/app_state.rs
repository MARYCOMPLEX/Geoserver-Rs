//! Unified platform-independent desktop shell controller (`DesktopShellController`).
//!
//! Backs every Tauri v2 IPC command expected by `ui/src/platform/adapter.ts` so the entire
//! desktop control surface (sidecar supervision, remote profiles, OS keyring / encrypted vault,
//! data-directory switching, dialogs, tray status, LAN sharing, offline update verification,
//! and QGIS integration) is 100% testable under default headless features (`DSK-01`..`DSK-33`).

use crate::credentials::{ChainedCredentialStore, CredentialBackend, RemoteProfileStore};
use crate::dialogs::{
    save_bytes_atomically, NativeDialogProvider, OsNativeDialogProvider, PickFilesRequest,
    SaveFileRequest,
};
use crate::locks::SingleInstanceGuard;
use crate::profiles::{
    DataDirProfile, DataDirProfileManager, DesktopSettings, ExternalGisEndpoints, WindowState,
};
use crate::protocol::{
    EngineHandshake, EngineLifecycleEvent, EngineState, FileDialogFilter, LanSharingConfig,
    LocalEngineSession, RemoteInstanceProfile, TrayEngineStatus,
};
use crate::supervisor::{EngineSupervisor, SupervisorConfig};
use crate::updater::{
    verify_offline_update_bundle, TrustedSigningKey, UpdateSignatureAlgorithm,
    UpdateVerificationPolicy, VerifiedUpdateReport,
};
use gs_kernel::{GsError, GsResult};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::broadcast;

/// Central desktop shell state shared across Tauri IPC commands, system tray handlers,
/// and headless integration tests.
#[derive(Debug)]
pub struct DesktopShellController {
    state_dir: PathBuf,
    supervisor: Arc<EngineSupervisor>,
    remote_profiles: RemoteProfileStore,
    credentials: Box<dyn CredentialBackend>,
    data_dirs: Mutex<DataDirProfileManager>,
    settings: Mutex<DesktopSettings>,
    window_state: Mutex<WindowState>,
    dialogs: Box<dyn NativeDialogProvider>,
    _instance_lock: Option<SingleInstanceGuard>,
}

impl DesktopShellController {
    /// Initialize a full desktop shell controller rooted at `state_dir`.
    ///
    /// When `acquire_single_instance_lock` is `true`, acquires `<state_dir>/desktop-shell.lock`
    /// (`DSK-12`) to prevent duplicate desktop GUI shells from colliding.
    pub fn initialize(
        state_dir: impl Into<PathBuf>,
        mut supervisor_config: SupervisorConfig,
        acquire_single_instance_lock: bool,
        use_os_keyring: bool,
    ) -> GsResult<Self> {
        let state_dir = state_dir.into();
        std::fs::create_dir_all(&state_dir).map_err(|e| GsError::Config {
            message: format!(
                "failed to create desktop state directory '{}': {e}",
                state_dir.display()
            ),
        })?;

        let instance_lock = if acquire_single_instance_lock {
            Some(SingleInstanceGuard::acquire(&state_dir)?)
        } else {
            None
        };

        let settings = DesktopSettings::load(&state_dir);
        let window_state = WindowState::load(&state_dir);
        let data_dirs =
            DataDirProfileManager::load_or_init(&state_dir, &supervisor_config.data_dir)?;

        // Sync persisted desktop preferences onto the supervisor configuration.
        if let Some(active) = data_dirs.active() {
            supervisor_config.data_dir = active.path.clone();
        }
        supervisor_config.keep_running_on_close = settings.keep_running_on_close;
        supervisor_config.lan_sharing_enabled = settings.lan_sharing.enabled;
        supervisor_config.lan_bind_address = settings.lan_sharing.bind_address.clone();
        if let Some(tls) = settings.lan_sharing.enable_tls {
            supervisor_config.lan_tls_enabled = tls;
        }

        let supervisor = Arc::new(EngineSupervisor::new(supervisor_config)?);
        let remote_profiles = RemoteProfileStore::load_or_init(&state_dir)?;
        let credentials: Box<dyn CredentialBackend> = if use_os_keyring {
            Box::new(ChainedCredentialStore::open_default(&state_dir)?)
        } else {
            Box::new(ChainedCredentialStore::open_encrypted_fallback_only(
                &state_dir,
            )?)
        };

        Ok(Self {
            state_dir,
            supervisor,
            remote_profiles,
            credentials,
            data_dirs: Mutex::new(data_dirs),
            settings: Mutex::new(settings),
            window_state: Mutex::new(window_state),
            dialogs: Box::new(OsNativeDialogProvider),
            _instance_lock: instance_lock,
        })
    }

    /// Replace the dialog provider (used by unit/integration tests for headless dialog simulation).
    pub fn with_dialog_provider(mut self, provider: Box<dyn NativeDialogProvider>) -> Self {
        self.dialogs = provider;
        self
    }

    /// Replace the credential backend (used for custom keyring or test injection).
    pub fn with_credential_backend(mut self, backend: Box<dyn CredentialBackend>) -> Self {
        self.credentials = backend;
        self
    }

    /// Borrow the supervised [`EngineSupervisor`].
    #[must_use]
    pub fn supervisor(&self) -> &Arc<EngineSupervisor> {
        &self.supervisor
    }

    /// Subscribe to engine lifecycle events (`engine:ready`, `engine:restarted`, `engine:crashed`, etc.).
    #[must_use]
    pub fn subscribe_engine_events(&self) -> broadcast::Receiver<EngineLifecycleEvent> {
        self.supervisor.subscribe()
    }

    /// IPC `get_engine_session`: return active local engine session token & URL (`B3`, `DSK-04`).
    #[must_use]
    pub fn get_engine_session(&self) -> Option<LocalEngineSession> {
        self.supervisor.current_session()
    }

    /// Start the supervised local engine (or attach to an already-running compatible engine).
    pub async fn start_engine(&self) -> GsResult<LocalEngineSession> {
        let _hs = self.supervisor.start_async().await?;
        self.supervisor
            .current_session()
            .ok_or_else(|| GsError::internal("engine started but session snapshot is unavailable"))
    }

    /// Stop the local sidecar engine cleanly.
    pub async fn stop_engine(&self) -> GsResult<()> {
        self.supervisor.stop_async().await
    }

    /// IPC `restart_engine(safeMode, dataDir)`: restart engine, optionally in safe mode or a new data dir.
    pub async fn restart_engine(
        &self,
        safe_mode: bool,
        data_dir: Option<String>,
    ) -> GsResult<LocalEngineSession> {
        let dir_override = data_dir
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let _hs: EngineHandshake = self
            .supervisor
            .restart_async(safe_mode, dir_override)
            .await?;
        self.supervisor.current_session().ok_or_else(|| {
            GsError::internal("engine restarted but session snapshot is unavailable")
        })
    }

    /// IPC `get_engine_logs(tail)`: return the most recent engine log lines (secrets scrubbed).
    #[must_use]
    pub fn get_engine_logs(&self, tail: Option<usize>) -> Vec<String> {
        self.supervisor.get_logs(tail.unwrap_or(200))
    }

    /// IPC `pick_files(...)`: prompt for local files or a directory (`DSK-05`, `DSK-06`).
    pub fn pick_files(
        &self,
        title: Option<String>,
        multiple: Option<bool>,
        directory: Option<bool>,
        filters: Option<Vec<FileDialogFilter>>,
    ) -> GsResult<Option<Vec<String>>> {
        let req = PickFilesRequest {
            title,
            multiple: multiple.unwrap_or(true),
            directory: directory.unwrap_or(false),
            filters: filters.unwrap_or_default(),
        };
        let selected = self.dialogs.pick_files(&req)?;
        Ok(selected.map(|paths| {
            paths
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        }))
    }

    /// IPC `save_file(defaultFileName, content, filters)`: prompt destination and save atomically (`DSK-06`).
    pub fn save_file(
        &self,
        default_file_name: String,
        content: Vec<u8>,
        filters: Option<Vec<FileDialogFilter>>,
    ) -> GsResult<bool> {
        let req = SaveFileRequest {
            default_file_name,
            filters: filters.unwrap_or_default(),
        };
        let Some(dest) = self.dialogs.pick_save_path(&req)? else {
            return Ok(false);
        };
        save_bytes_atomically(&dest, &content)?;
        Ok(true)
    }

    /// IPC `list_remote_profiles`: list saved remote GeoServer-RS instances (`SYNC-01`).
    #[must_use]
    pub fn list_remote_profiles(&self) -> Vec<RemoteInstanceProfile> {
        self.remote_profiles.list()
    }

    /// IPC `save_remote_profile(profile)`: persist non-secret remote instance metadata.
    pub fn save_remote_profile(&self, profile: RemoteInstanceProfile) -> GsResult<()> {
        self.remote_profiles.save(profile)
    }

    /// IPC `delete_remote_profile(id)`: delete remote instance metadata.
    pub fn delete_remote_profile(&self, id: &str) -> GsResult<()> {
        let _ = self.remote_profiles.delete(id)?;
        Ok(())
    }

    /// IPC `keyring_set(service, account, secret)`: securely store a remote instance credential (`DSK-10`).
    pub fn keyring_set(&self, service: &str, account: &str, secret: &str) -> GsResult<()> {
        self.credentials.set_secret(service, account, secret)
    }

    /// IPC `keyring_get(service, account)`: securely retrieve a remote instance credential (`DSK-10`).
    pub fn keyring_get(&self, service: &str, account: &str) -> GsResult<Option<String>> {
        Ok(self
            .credentials
            .get_secret(service, account)?
            .map(|s| s.expose_secret().clone()))
    }

    /// IPC `keyring_delete(service, account)`: delete a stored credential (`DSK-10`).
    pub fn keyring_delete(&self, service: &str, account: &str) -> GsResult<()> {
        self.credentials.delete_secret(service, account)
    }

    /// IPC `get_tray_status`: query running state, port, background mode, and LAN sharing (`DSK-07`, `DSK-11`).
    #[must_use]
    pub fn get_tray_status(&self) -> TrayEngineStatus {
        let state = self.supervisor.state();
        let session = self.supervisor.current_session();
        let settings = self.settings.lock().clone();
        TrayEngineStatus {
            supported: true,
            running: matches!(state, EngineState::Running | EngineState::SafeMode),
            port: session.map(|s| s.port),
            keep_running_on_close: settings.keep_running_on_close,
            lan_sharing_enabled: settings.lan_sharing.enabled,
            lan_bind_address: settings.lan_sharing.bind_address,
            service_installed: Some(settings.service_installed),
        }
    }

    /// IPC `set_keep_running_on_close(enabled)`: persist & apply background-service close behavior (`DSK-26`).
    pub fn set_keep_running_on_close(&self, enabled: bool) -> GsResult<()> {
        self.supervisor.set_keep_running_on_close(enabled);
        let mut settings = self.settings.lock();
        settings.keep_running_on_close = enabled;
        settings.save(&self.state_dir)
    }

    /// IPC `set_lan_sharing(config)`: persist LAN sharing policy and restart engine if running (`DSK-11`).
    pub async fn set_lan_sharing(&self, config: LanSharingConfig) -> GsResult<()> {
        self.supervisor
            .set_lan_sharing_async(config.clone())
            .await?;
        let mut settings = self.settings.lock();
        settings.lan_sharing = config;
        settings.save(&self.state_dir)
    }

    /// Read current desktop settings (`DSK-08`).
    #[must_use]
    pub fn settings(&self) -> DesktopSettings {
        self.settings.lock().clone()
    }

    /// Read current persisted window state (`DSK-14`).
    #[must_use]
    pub fn window_state(&self) -> WindowState {
        self.window_state.lock().clone()
    }

    /// Update and persist main window geometry (`DSK-14`).
    pub fn save_window_state(&self, state: WindowState) -> GsResult<()> {
        let sanitized = state.sanitized();
        sanitized.save(&self.state_dir)?;
        *self.window_state.lock() = sanitized;
        Ok(())
    }

    /// List all configured multi-data-directory profiles (`DSK-09`).
    #[must_use]
    pub fn list_data_dir_profiles(&self) -> Vec<DataDirProfile> {
        self.data_dirs.lock().list().to_vec()
    }

    /// Create or update a multi-data-directory profile (`DSK-09`).
    pub fn save_data_dir_profile(&self, profile: DataDirProfile) -> GsResult<DataDirProfile> {
        self.data_dirs.lock().upsert(profile)
    }

    /// Switch active data directory profile and restart the supervised local engine (`DSK-09`).
    pub async fn switch_data_dir_profile(&self, profile_id: &str) -> GsResult<LocalEngineSession> {
        let target = self.data_dirs.lock().switch_active(profile_id)?;
        let dir_str = target.path.to_string_lossy().into_owned();
        self.restart_engine(target.read_only, Some(dir_str)).await
    }

    /// Return standard local OGC endpoint URLs (for tray copy-URL & QGIS integration) (`DSK-07`, `DSK-22`).
    #[must_use]
    pub fn local_ogc_endpoints(&self) -> Option<ExternalGisEndpoints> {
        let session = self.supervisor.current_session()?;
        Some(ExternalGisEndpoints::from_base_url(&session.base_url))
    }

    /// Generate a minimal QGIS `.qgs` XML project referencing the active local WMS service (`DSK-22`).
    pub fn export_qgis_project_xml(
        &self,
        project_title: &str,
        layer_name: &str,
        crs: &str,
    ) -> GsResult<String> {
        let endpoints = self
            .local_ogc_endpoints()
            .ok_or_else(|| GsError::Conflict {
                message: "local engine is not running; cannot export QGIS project".to_owned(),
            })?;
        Ok(endpoints.render_qgis_project_xml(project_title, layer_name, crs))
    }

    /// Verify a signed air-gapped offline update `.zip` bundle against a trusted Ed25519 public key (`DSK-17`).
    pub fn verify_offline_update(
        &self,
        bundle_zip_path: &Path,
        key_id: &str,
        public_key_pem: &str,
        target_triple: &str,
    ) -> GsResult<VerifiedUpdateReport> {
        let policy = UpdateVerificationPolicy {
            expected_product: "geoserver-rs-studio".to_owned(),
            expected_target: target_triple.to_owned(),
            current_version: env!("CARGO_PKG_VERSION").to_owned(),
            allow_downgrade: false,
            trusted_keys: vec![TrustedSigningKey {
                key_id: key_id.to_owned(),
                algorithm: UpdateSignatureAlgorithm::Ed25519,
                public_key_pem: public_key_pem.to_owned(),
            }],
        };
        verify_offline_update_bundle(bundle_zip_path, &policy)
    }

    /// Handle graceful app exit (`DSK-25`, `DSK-26`): detaches engine if `keep_running_on_close`
    /// is enabled, otherwise shuts down the engine cleanly.
    pub async fn shutdown_on_app_exit(&self) -> GsResult<()> {
        self.supervisor.shutdown_for_app_close_async().await
    }
}
