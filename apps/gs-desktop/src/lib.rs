//! GeoServer-RS Tauri v2 Desktop Workstation Shell (`gs-desktop`, Decision D-13).
//!
//! Clean-room Rust desktop shell (`Apache-2.0 OR MIT`) supervising `gs-server` as an
//! isolated sidecar child process so engine or native library crashes never terminate
//! the desktop UI (`DSK-01`..`DSK-33`, Spec §2.2/§2.3/§9.2, Review B3/B4/R12).
//!
//! Default features build the complete platform-independent sidecar supervisor, OS
//! process-binding helpers, lockfiles, rolling logs, credential vault, multi-profile
//! state managers, and offline signed update verifier with zero WebView2 dependency.
//! Enable the `tauri-app` feature to compile the full Tauri v2 native GUI runtime.

pub mod app_state;
pub mod credentials;
pub mod dialogs;
pub mod locks;
pub mod logs;
pub mod process_binding;
pub mod profiles;
pub mod protocol;
pub mod supervisor;
#[cfg(feature = "tauri-app")]
pub mod tauri_shell;
pub mod updater;

pub use app_state::DesktopShellController;
pub use credentials::{
    ChainedCredentialStore, CredentialBackend, EncryptedFileCredentialStore, OsKeyringBackend,
    RemoteProfileStore,
};
pub use dialogs::{
    format_windows_dialog_filter, save_bytes_atomically, NativeDialogProvider,
    OsNativeDialogProvider, PickFilesRequest, SaveFileRequest,
};
pub use locks::{
    engine_lock_path, inspect_running_engine, probe_local_port, read_engine_lock,
    remove_engine_lock, write_engine_lock_atomic, EngineLockProbe, SingleInstanceGuard,
    SingleInstanceLockRecord, ENGINE_LOCK_FILENAME, SINGLE_INSTANCE_LOCK_FILENAME,
};
pub use logs::{CrashReport, LogStream, RollingLogStore};
pub use process_binding::{
    configure_command_lifecycle, focus_existing_window_by_title, is_pid_alive, terminate_pid,
    ChildLifecycleGuard,
};
pub use profiles::{
    DataDirProfile, DataDirProfileManager, DesktopSettings, ExternalGisEndpoints, WindowState,
};
pub use protocol::{
    check_engine_compatibility, generate_session_token, parse_semver_triplet, token_fingerprint,
    DropPosition, EngineEventKind, EngineHandshake, EngineLifecycleEvent, EngineLifecycleState,
    EngineLockFile, EngineState, FileDialogFilter, LanSharingConfig, LocalEngineConnectionInfo,
    LocalEngineSession, NativeFileDropPayload, ProtocolCompatibility, RemoteAuthKind,
    RemoteEnvironment, RemoteInstanceProfile, TrayEngineStatus, ENGINE_PROTOCOL_VERSION,
    ENGINE_STATUS_EVENT, SESSION_TOKEN_BYTES,
};
pub use supervisor::{EngineSupervisor, SidecarSupervisor, SupervisorConfig};
pub use updater::{
    sha256_hex, sign_manifest_bytes, verify_offline_update_bundle, TrustedSigningKey,
    UpdateArtifactEntry, UpdateBundleManifest, UpdateManifestSignatureClaims,
    UpdateSignatureAlgorithm, UpdateVerificationPolicy, VerifiedUpdateReport,
    MAX_BUNDLE_UNCOMPRESSED_BYTES, MAX_MANIFEST_BYTES, UPDATE_MANIFEST_SCHEMA_VERSION,
};
