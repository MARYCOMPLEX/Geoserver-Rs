//! Remote GeoServer-RS instance profile registry and secure credential storage
//! (`DSK-10`, `SYNC-01`, `SEC-12`).
//!
//! Architecture:
//! - [`RemoteProfileStore`] persists non-secret instance metadata (`remote-profiles.json`).
//! - [`CredentialBackend`] abstracts secret storage behind:
//!   1. [`OsKeyringBackend`]: integrates with the platform native keyring
//!      (macOS Keychain via `security`, Linux Secret Service via `secret-tool`,
//!      Windows Credential Manager / DPAPI via PowerShell/.NET ProtectedData),
//!   2. [`EncryptedFileCredentialStore`]: AES-256-GCM encrypted local vault using
//!      `gs_kernel::MasterKey` for air-gapped/headless environments without an unlocked OS daemon,
//!   3. [`ChainedCredentialStore`]: tries the OS keyring first and transparently falls back
//!      to the AES-256-GCM encrypted local vault on failure or headless CI.

use crate::profiles::write_json_atomic;
use crate::protocol::RemoteInstanceProfile;
use gs_kernel::{GsError, GsResult, MasterKey, SecretString};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const REMOTE_PROFILES_FILENAME: &str = "remote-profiles.json";
const ENCRYPTED_VAULT_FILENAME: &str = "credentials.vault.json";
const VAULT_MASTER_KEY_FILENAME: &str = "vault.master.key";

/// Persistent store for non-secret remote GeoServer-RS instance profiles (`SYNC-01`).
#[derive(Debug)]
pub struct RemoteProfileStore {
    path: PathBuf,
    profiles: Mutex<Vec<RemoteInstanceProfile>>,
}

impl RemoteProfileStore {
    /// Load or initialize `<state_dir>/remote-profiles.json`.
    pub fn load_or_init(state_dir: &Path) -> GsResult<Self> {
        fs::create_dir_all(state_dir).map_err(|e| GsError::Config {
            message: format!(
                "failed to create remote profile directory '{}': {e}",
                state_dir.display()
            ),
        })?;
        let path = state_dir.join(REMOTE_PROFILES_FILENAME);
        let profiles = if path.exists() {
            let raw = fs::read_to_string(&path).map_err(|e| GsError::Config {
                message: format!("failed to read remote profiles '{}': {e}", path.display()),
            })?;
            serde_json::from_str::<Vec<RemoteInstanceProfile>>(&raw).map_err(|e| {
                GsError::Config {
                    message: format!("failed to parse remote profiles '{}': {e}", path.display()),
                }
            })?
        } else {
            Vec::new()
        };
        Ok(Self {
            path,
            profiles: Mutex::new(profiles),
        })
    }

    /// Return all stored remote instance profiles.
    #[must_use]
    pub fn list(&self) -> Vec<RemoteInstanceProfile> {
        self.profiles.lock().clone()
    }

    /// Insert or update a remote instance profile after validating its URL and identifier.
    pub fn save(&self, profile: RemoteInstanceProfile) -> GsResult<()> {
        validate_remote_profile(&profile)?;
        let snapshot = {
            let mut guard = self.profiles.lock();
            guard.retain(|p| p.id != profile.id);
            guard.push(profile);
            guard.clone()
        };
        write_json_atomic(&self.path, &snapshot)
    }

    /// Remove a remote instance profile by ID.
    pub fn delete(&self, id: &str) -> GsResult<bool> {
        let (removed, snapshot) = {
            let mut guard = self.profiles.lock();
            let before = guard.len();
            guard.retain(|p| p.id != id);
            (guard.len() != before, guard.clone())
        };
        if removed {
            write_json_atomic(&self.path, &snapshot)?;
        }
        Ok(removed)
    }
}

fn validate_remote_profile(profile: &RemoteInstanceProfile) -> GsResult<()> {
    if profile.id.trim().is_empty() {
        return Err(GsError::invalid_param("id", "profile id must not be empty"));
    }
    if profile.name.trim().is_empty() {
        return Err(GsError::invalid_param(
            "name",
            "profile name must not be empty",
        ));
    }
    let parsed = url::Url::parse(&profile.base_url).map_err(|e| {
        GsError::invalid_param("baseUrl", format!("invalid remote instance URL: {e}"))
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(GsError::invalid_param(
            "baseUrl",
            "remote instance URL scheme must be http or https",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(GsError::Security {
            message: "credentials must not be embedded in baseUrl; store them in keyring"
                .to_owned(),
        });
    }
    Ok(())
}

/// Abstract secret storage backend for remote instance tokens, API keys, and passwords (`DSK-10`).
pub trait CredentialBackend: Send + Sync + std::fmt::Debug {
    /// Human-readable backend identifier (e.g., `"os-keyring"`, `"aes256gcm-file-vault"`).
    fn backend_name(&self) -> &'static str;

    /// Store or overwrite a secret for `(service, account)`.
    fn set_secret(&self, service: &str, account: &str, secret: &str) -> GsResult<()>;

    /// Retrieve the stored secret for `(service, account)`, or `Ok(None)` if absent.
    fn get_secret(&self, service: &str, account: &str) -> GsResult<Option<SecretString>>;

    /// Delete the stored secret for `(service, account)` if present.
    fn delete_secret(&self, service: &str, account: &str) -> GsResult<()>;
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct EncryptedVaultFile {
    version: u32,
    /// Map of `<service>::<account>` -> `enc:v1:<base64(nonce || ciphertext+tag)>`.
    entries: BTreeMap<String, String>,
}

/// AES-256-GCM encrypted local credential vault powered by `gs_kernel::MasterKey` (`DSK-10`).
///
/// Serves as a cryptographically authenticated local fallback when an OS keyring daemon
/// is unavailable (headless Linux, CI, air-gapped locked-down Windows profiles).
#[derive(Debug)]
pub struct EncryptedFileCredentialStore {
    vault_path: PathBuf,
    master_key: MasterKey,
    lock: Mutex<()>,
}

impl EncryptedFileCredentialStore {
    /// Open or create an encrypted vault under `state_dir`, automatically generating and
    /// persisting a 256-bit `MasterKey` if none exists yet.
    pub fn open(state_dir: &Path) -> GsResult<Self> {
        fs::create_dir_all(state_dir).map_err(|e| GsError::Config {
            message: format!(
                "failed to create credential vault directory '{}': {e}",
                state_dir.display()
            ),
        })?;
        let key_path = state_dir.join(VAULT_MASTER_KEY_FILENAME);
        let master_key = if key_path.exists() {
            MasterKey::load_from_file(&key_path)?
        } else {
            let generated = MasterKey::generate("desktop-vault-v1");
            fs::write(&key_path, generated.to_hex().expose_secret()).map_err(|e| {
                GsError::Crypto {
                    message: format!(
                        "failed to write vault master key '{}': {e}",
                        key_path.display()
                    ),
                }
            })?;
            restrict_file_permissions(&key_path);
            generated
        };

        Ok(Self {
            vault_path: state_dir.join(ENCRYPTED_VAULT_FILENAME),
            master_key,
            lock: Mutex::new(()),
        })
    }

    /// Construct with an explicit caller-supplied [`MasterKey`] (e.g., for testing or key rotation).
    #[must_use]
    pub fn with_key(vault_path: PathBuf, master_key: MasterKey) -> Self {
        Self {
            vault_path,
            master_key,
            lock: Mutex::new(()),
        }
    }

    fn read_vault(&self) -> GsResult<EncryptedVaultFile> {
        if !self.vault_path.exists() {
            return Ok(EncryptedVaultFile {
                version: 1,
                entries: BTreeMap::new(),
            });
        }
        let raw = fs::read_to_string(&self.vault_path).map_err(|e| GsError::Crypto {
            message: format!(
                "failed to read encrypted credential vault '{}': {e}",
                self.vault_path.display()
            ),
        })?;
        serde_json::from_str(&raw).map_err(|e| GsError::Crypto {
            message: format!(
                "corrupt encrypted credential vault '{}': {e}",
                self.vault_path.display()
            ),
        })
    }

    fn composite_key(service: &str, account: &str) -> GsResult<String> {
        if service.trim().is_empty() || account.trim().is_empty() {
            return Err(GsError::invalid_param(
                "service/account",
                "keyring service and account must not be empty",
            ));
        }
        Ok(format!("{service}::{account}"))
    }
}

impl CredentialBackend for EncryptedFileCredentialStore {
    fn backend_name(&self) -> &'static str {
        "aes256gcm-file-vault"
    }

    fn set_secret(&self, service: &str, account: &str, secret: &str) -> GsResult<()> {
        let key = Self::composite_key(service, account)?;
        let _guard = self.lock.lock();
        let mut vault = self.read_vault()?;
        let ciphertext = self.master_key.encrypt_str(secret)?;
        vault.version = 1;
        vault.entries.insert(key, ciphertext);
        write_json_atomic(&self.vault_path, &vault)?;
        restrict_file_permissions(&self.vault_path);
        Ok(())
    }

    fn get_secret(&self, service: &str, account: &str) -> GsResult<Option<SecretString>> {
        let key = Self::composite_key(service, account)?;
        let _guard = self.lock.lock();
        let vault = self.read_vault()?;
        match vault.entries.get(&key) {
            Some(ct) => Ok(Some(self.master_key.decrypt_str(ct)?)),
            None => Ok(None),
        }
    }

    fn delete_secret(&self, service: &str, account: &str) -> GsResult<()> {
        let key = Self::composite_key(service, account)?;
        let _guard = self.lock.lock();
        let mut vault = self.read_vault()?;
        if vault.entries.remove(&key).is_some() {
            write_json_atomic(&self.vault_path, &vault)?;
        }
        Ok(())
    }
}

/// Native OS Keyring integration backend (`DSK-10`):
/// - **macOS**: Keychain via `/usr/bin/security` (`add-generic-password`, `find-generic-password`, `delete-generic-password`).
/// - **Linux**: FreeDesktop Secret Service via `secret-tool`.
/// - **Windows**: Current-user DPAPI-protected credential store via Windows `System.Security.Cryptography.ProtectedData` (user-scoped hardware/account entropy, never plaintext).
#[derive(Debug, Default)]
pub struct OsKeyringBackend {
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    dpapi_dir: Option<PathBuf>,
}

impl OsKeyringBackend {
    /// Construct an OS keyring backend (passing `state_dir` for Windows DPAPI blob storage).
    #[must_use]
    pub fn new(state_dir: Option<PathBuf>) -> Self {
        Self {
            dpapi_dir: state_dir.map(|d| d.join("os-dpapi-creds")),
        }
    }

    #[cfg(target_os = "windows")]
    fn dpapi_blob_path(&self, service: &str, account: &str) -> GsResult<PathBuf> {
        use sha2::{Digest, Sha256};
        let dir = self.dpapi_dir.as_ref().ok_or_else(|| GsError::Config {
            message: "Windows DPAPI keyring directory not configured".to_owned(),
        })?;
        fs::create_dir_all(dir).map_err(|e| GsError::Crypto {
            message: format!(
                "failed to create DPAPI credential dir '{}': {e}",
                dir.display()
            ),
        })?;
        let mut hasher = Sha256::new();
        hasher.update(service.as_bytes());
        hasher.update(b"::");
        hasher.update(account.as_bytes());
        let name = hex::encode(hasher.finalize());
        Ok(dir.join(format!("{name}.dpapi")))
    }
}

impl CredentialBackend for OsKeyringBackend {
    fn backend_name(&self) -> &'static str {
        #[cfg(target_os = "windows")]
        {
            "windows-dpapi-keyring"
        }
        #[cfg(target_os = "macos")]
        {
            "macos-keychain"
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            "linux-secret-service"
        }
        #[cfg(not(any(windows, unix)))]
        {
            "unsupported-os-keyring"
        }
    }

    fn set_secret(&self, service: &str, account: &str, secret: &str) -> GsResult<()> {
        if service.trim().is_empty() || account.trim().is_empty() {
            return Err(GsError::invalid_param(
                "service/account",
                "keyring service and account must not be empty",
            ));
        }

        #[cfg(target_os = "macos")]
        {
            let status = Command::new("/usr/bin/security")
                .args([
                    "add-generic-password",
                    "-U",
                    "-s",
                    service,
                    "-a",
                    account,
                    "-w",
                    secret,
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(|e| GsError::Crypto {
                    message: format!("macOS Keychain CLI unavailable: {e}"),
                })?;
            if status.success() {
                Ok(())
            } else {
                Err(GsError::Crypto {
                    message: format!("macOS Keychain write failed with status {status}"),
                })
            }
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            use std::io::Write;
            let mut child = Command::new("secret-tool")
                .args([
                    "store",
                    "--label",
                    &format!("GeoServer-RS ({account})"),
                    "service",
                    service,
                    "account",
                    account,
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| GsError::Crypto {
                    message: format!("Linux secret-tool unavailable: {e}"),
                })?;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(secret.as_bytes());
            }
            let status = child.wait().map_err(|e| GsError::Crypto {
                message: format!("secret-tool wait error: {e}"),
            })?;
            if status.success() {
                Ok(())
            } else {
                Err(GsError::Crypto {
                    message: format!("Linux Secret Service store failed with status {status}"),
                })
            }
        }

        #[cfg(target_os = "windows")]
        {
            use std::io::Write;
            let blob_path = self.dpapi_blob_path(service, account)?;
            // Pass secret via stdin (NEVER command line args) to PowerShell DPAPI CurrentUser protector.
            let script = r#"
Add-Type -AssemblyName System.Security
$plain = [Console]::In.ReadToEnd()
$bytes = [System.Text.Encoding]::UTF8.GetBytes($plain)
$enc = [System.Security.Cryptography.ProtectedData]::Protect($bytes, $null, [System.Security.Cryptography.DataProtectionScope]::CurrentUser)
[System.IO.File]::WriteAllBytes($env:GS_DPAPI_PATH, $enc)
"#;
            let mut child = Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", script])
                .env("GS_DPAPI_PATH", &blob_path)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| GsError::Crypto {
                    message: format!("Windows DPAPI helper unavailable: {e}"),
                })?;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(secret.as_bytes());
            }
            let status = child.wait().map_err(|e| GsError::Crypto {
                message: format!("Windows DPAPI helper failed: {e}"),
            })?;
            if status.success() {
                Ok(())
            } else {
                Err(GsError::Crypto {
                    message: format!("Windows DPAPI store failed with status {status}"),
                })
            }
        }

        #[cfg(not(any(windows, unix)))]
        {
            let _ = (service, account, secret);
            Err(GsError::UnsupportedOperation {
                operation: "os_keyring_set".to_owned(),
                message: "OS keyring unsupported on this platform".to_owned(),
            })
        }
    }

    fn get_secret(&self, service: &str, account: &str) -> GsResult<Option<SecretString>> {
        if service.trim().is_empty() || account.trim().is_empty() {
            return Err(GsError::invalid_param(
                "service/account",
                "keyring service and account must not be empty",
            ));
        }

        #[cfg(target_os = "macos")]
        {
            let out = Command::new("/usr/bin/security")
                .args(["find-generic-password", "-s", service, "-a", account, "-w"])
                .stderr(Stdio::null())
                .output()
                .map_err(|e| GsError::Crypto {
                    message: format!("macOS Keychain CLI unavailable: {e}"),
                })?;
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout)
                    .trim_end_matches(['\r', '\n'])
                    .to_owned();
                Ok(Some(SecretString::new(text)))
            } else {
                Ok(None)
            }
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let out = Command::new("secret-tool")
                .args(["lookup", "service", service, "account", account])
                .stderr(Stdio::null())
                .output()
                .map_err(|e| GsError::Crypto {
                    message: format!("Linux secret-tool unavailable: {e}"),
                })?;
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout)
                    .trim_end_matches(['\r', '\n'])
                    .to_owned();
                if text.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(SecretString::new(text)))
                }
            } else {
                Ok(None)
            }
        }

        #[cfg(target_os = "windows")]
        {
            let blob_path = self.dpapi_blob_path(service, account)?;
            if !blob_path.exists() {
                return Ok(None);
            }
            let script = r#"
Add-Type -AssemblyName System.Security
$enc = [System.IO.File]::ReadAllBytes($env:GS_DPAPI_PATH)
$plain = [System.Security.Cryptography.ProtectedData]::Unprotect($enc, $null, [System.Security.Cryptography.DataProtectionScope]::CurrentUser)
[Console]::Out.Write([System.Text.Encoding]::UTF8.GetString($plain))
"#;
            let out = Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", script])
                .env("GS_DPAPI_PATH", &blob_path)
                .stderr(Stdio::null())
                .output()
                .map_err(|e| GsError::Crypto {
                    message: format!("Windows DPAPI helper unavailable: {e}"),
                })?;
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).into_owned();
                Ok(Some(SecretString::new(text)))
            } else {
                Err(GsError::Crypto {
                    message: format!("Windows DPAPI read failed with status {}", out.status),
                })
            }
        }

        #[cfg(not(any(windows, unix)))]
        {
            let _ = (service, account);
            Err(GsError::UnsupportedOperation {
                operation: "os_keyring_get".to_owned(),
                message: "OS keyring unsupported on this platform".to_owned(),
            })
        }
    }

    fn delete_secret(&self, service: &str, account: &str) -> GsResult<()> {
        #[cfg(target_os = "macos")]
        {
            let _ = Command::new("/usr/bin/security")
                .args(["delete-generic-password", "-s", service, "-a", account])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            Ok(())
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let _ = Command::new("secret-tool")
                .args(["clear", "service", service, "account", account])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            Ok(())
        }

        #[cfg(target_os = "windows")]
        {
            let blob_path = self.dpapi_blob_path(service, account)?;
            if blob_path.exists() {
                let _ = fs::remove_file(blob_path);
            }
            Ok(())
        }

        #[cfg(not(any(windows, unix)))]
        {
            let _ = (service, account);
            Ok(())
        }
    }
}

/// Composite credential store that attempts the native OS keyring first and automatically
/// falls back to the AES-256-GCM encrypted local file vault if the OS keyring is unavailable (`DSK-10`).
#[derive(Debug)]
pub struct ChainedCredentialStore {
    primary: Option<Box<dyn CredentialBackend>>,
    fallback: Box<dyn CredentialBackend>,
}

impl ChainedCredentialStore {
    /// Construct a chained credential store with optional primary OS keyring and mandatory encrypted fallback.
    #[must_use]
    pub fn new(
        primary: Option<Box<dyn CredentialBackend>>,
        fallback: Box<dyn CredentialBackend>,
    ) -> Self {
        Self { primary, fallback }
    }

    /// Construct the default desktop credential store for `state_dir`.
    pub fn open_default(state_dir: &Path) -> GsResult<Self> {
        let fallback = EncryptedFileCredentialStore::open(state_dir)?;
        let primary = OsKeyringBackend::new(Some(state_dir.to_path_buf()));
        Ok(Self::new(Some(Box::new(primary)), Box::new(fallback)))
    }

    /// Construct a fallback-only AES-256-GCM credential store (ideal for deterministic headless tests).
    pub fn open_encrypted_fallback_only(state_dir: &Path) -> GsResult<Self> {
        let fallback = EncryptedFileCredentialStore::open(state_dir)?;
        Ok(Self::new(None, Box::new(fallback)))
    }
}

impl CredentialBackend for ChainedCredentialStore {
    fn backend_name(&self) -> &'static str {
        if let Some(ref primary) = self.primary {
            primary.backend_name()
        } else {
            self.fallback.backend_name()
        }
    }

    fn set_secret(&self, service: &str, account: &str, secret: &str) -> GsResult<()> {
        if let Some(ref primary) = self.primary {
            if primary.set_secret(service, account, secret).is_ok() {
                // Clean any stale fallback entry so secrets are not duplicated unnecessarily.
                let _ = self.fallback.delete_secret(service, account);
                return Ok(());
            }
        }
        self.fallback.set_secret(service, account, secret)
    }

    fn get_secret(&self, service: &str, account: &str) -> GsResult<Option<SecretString>> {
        if let Some(ref primary) = self.primary {
            if let Ok(Some(secret)) = primary.get_secret(service, account) {
                return Ok(Some(secret));
            }
        }
        self.fallback.get_secret(service, account)
    }

    fn delete_secret(&self, service: &str, account: &str) -> GsResult<()> {
        let mut last_err = None;
        if let Some(ref primary) = self.primary {
            if let Err(e) = primary.delete_secret(service, account) {
                last_err = Some(e);
            }
        }
        if let Err(e) = self.fallback.delete_secret(service, account) {
            last_err = Some(e);
        }
        if let Some(err) = last_err {
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(unix)]
fn restrict_file_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict_file_permissions(_path: &Path) {}
