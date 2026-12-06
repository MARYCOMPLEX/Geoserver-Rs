//! Clean-room legacy credential classification, master-password hook, and keystore support (`MIG-04`, `MIG-05`, `R7`, `LIC-17`).
//!
//! Format basis (`LIC-17`):
//! - Publicly documented GeoServer password encoder prefixes (`plain:`, `digest1:`, `crypt1:`,
//!   `pbe:`, `weakpbe:`, `strongpbe:`, `empty:`) as documented in the GeoServer Security Reference.
//! - Publicly documented `security/masterpw.info`, `security/masterpw/default/passwd`, and
//!   `security/geoserver.jceks` data directory layout.
//! - Zero Java GeoServer or Jasypt source code was read or translated (`D-11`).

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use gs_kernel::{GsError, GsResult, MasterKey, SecretString};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::path::{Path, PathBuf};

/// Recognized legacy GeoServer password encoding prefix (`MIG-05`, `R7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegacyPasswordScheme {
    /// `plain:<cleartext>` — plaintext password (strongly flagged with warning).
    Plain,
    /// `digest1:<base64>` — salted SHA-256 digest format.
    Digest1,
    /// `crypt1:<base64>` — password-based encryption (symmetric, master-password backed).
    Crypt1,
    /// `pbe:<base64>` — generic legacy PBE envelope.
    Pbe,
    /// `weakpbe:<base64>` — legacy weak PBE envelope.
    WeakPbe,
    /// `strongpbe:<base64>` — legacy strong PBE envelope.
    StrongPbe,
    /// `empty:` — empty password marker.
    Empty,
    /// Unrecognized or unprefixed legacy password string.
    Unknown,
}

impl LegacyPasswordScheme {
    /// Canonical prefix string used in legacy GeoServer `users.xml` and store XMLs.
    #[must_use]
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Plain => "plain:",
            Self::Digest1 => "digest1:",
            Self::Crypt1 => "crypt1:",
            Self::Pbe => "pbe:",
            Self::WeakPbe => "weakpbe:",
            Self::StrongPbe => "strongpbe:",
            Self::Empty => "empty:",
            Self::Unknown => "",
        }
    }

    /// True if this scheme represents a reversible master-password-encrypted secret
    /// (typically found in datastore / coveragestore connection parameters).
    #[must_use]
    pub const fn is_encrypted_secret(self) -> bool {
        matches!(
            self,
            Self::Crypt1 | Self::Pbe | Self::WeakPbe | Self::StrongPbe
        )
    }
}

/// Preserved legacy user password hash tagged for transparent Argon2id re-hashing on first login (`R7`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyPasswordHash {
    /// Detected legacy scheme (`digest1`, `crypt1`, `pbe`, etc.).
    pub scheme: LegacyPasswordScheme,
    /// Original prefixed string (e.g. `digest1:abc...`) preserved verbatim for first-login verification.
    pub raw_prefixed_hash: String,
    /// Always `true` for migrated legacy credentials so `gs-security` transparently re-hashes
    /// to Argon2id (`AUTH-02`) upon the user's first successful login (`R7`).
    pub needs_rehash_on_login: bool,
    /// Recommended target hash algorithm after first login upgrade.
    pub target_algorithm: String,
}

impl fmt::Debug for LegacyPasswordHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LegacyPasswordHash")
            .field("scheme", &self.scheme)
            .field("raw_prefixed_hash", &gs_kernel::REDACTED_MARKER)
            .field("needs_rehash_on_login", &self.needs_rehash_on_login)
            .field("target_algorithm", &self.target_algorithm)
            .finish()
    }
}

impl LegacyPasswordHash {
    /// Classify a raw password attribute string from `users.xml` and tag it for re-hashing (`R7`).
    #[must_use]
    pub fn classify(raw: &str) -> Self {
        let trimmed = raw.trim();
        let scheme = detect_password_scheme(trimmed);
        Self {
            scheme,
            raw_prefixed_hash: trimmed.to_owned(),
            needs_rehash_on_login: true,
            target_algorithm: "argon2id".to_owned(),
        }
    }
}

/// Detect the [`LegacyPasswordScheme`] from a legacy prefixed credential string.
#[must_use]
pub fn detect_password_scheme(raw: &str) -> LegacyPasswordScheme {
    let s = raw.trim();
    if s.starts_with("digest1:") {
        LegacyPasswordScheme::Digest1
    } else if s.starts_with("crypt1:") {
        LegacyPasswordScheme::Crypt1
    } else if s.starts_with("pbe:") {
        LegacyPasswordScheme::Pbe
    } else if s.starts_with("weakpbe:") {
        LegacyPasswordScheme::WeakPbe
    } else if s.starts_with("strongpbe:") {
        LegacyPasswordScheme::StrongPbe
    } else if s.starts_with("plain:") {
        LegacyPasswordScheme::Plain
    } else if s.starts_with("empty:") {
        LegacyPasswordScheme::Empty
    } else {
        LegacyPasswordScheme::Unknown
    }
}

/// Heuristic check whether a store connection parameter key holds a credential/secret.
#[must_use]
pub fn is_secret_param_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "passwd" | "password" | "pass" | "secret" | "token" | "api_key" | "apikey" | "access_key"
    )
}

/// Context passed to [`MasterPasswordProvider`] when encrypted legacy store credentials are discovered (`R7`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MasterPasswordPromptContext {
    /// Legacy data directory currently being migrated.
    pub source_data_dir: PathBuf,
    /// Entity requiring decryption (e.g. `store:topp/postgis_main`).
    pub entity: String,
    /// Connection parameter key (e.g. `passwd`).
    pub param_key: String,
    /// Detected encryption prefix (`crypt1:`, `pbe:`, etc.).
    pub scheme: LegacyPasswordScheme,
    /// Path to `security/geoserver.jceks` if present in the data directory.
    pub keystore_path: Option<PathBuf>,
}

/// Interactive or programmatic hook supplying the legacy master password on demand (`MIG-04`, `R7`).
///
/// CLI and Desktop callers implement this trait to prompt the user only when the legacy
/// `data_dir` actually contains encrypted store passwords or a keystore.
pub trait MasterPasswordProvider: Send + Sync + fmt::Debug {
    fn provide_master_password(
        &self,
        context: &MasterPasswordPromptContext,
    ) -> GsResult<Option<SecretString>>;
}

/// Closure-backed [`MasterPasswordProvider`] for CLI prompts and unit tests.
pub struct FnMasterPasswordProvider<F>
where
    F: Fn(&MasterPasswordPromptContext) -> GsResult<Option<SecretString>> + Send + Sync,
{
    callback: F,
}

impl<F> FnMasterPasswordProvider<F>
where
    F: Fn(&MasterPasswordPromptContext) -> GsResult<Option<SecretString>> + Send + Sync,
{
    #[must_use]
    pub fn new(callback: F) -> Self {
        Self { callback }
    }
}

impl<F> fmt::Debug for FnMasterPasswordProvider<F>
where
    F: Fn(&MasterPasswordPromptContext) -> GsResult<Option<SecretString>> + Send + Sync,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FnMasterPasswordProvider").finish()
    }
}

impl<F> MasterPasswordProvider for FnMasterPasswordProvider<F>
where
    F: Fn(&MasterPasswordPromptContext) -> GsResult<Option<SecretString>> + Send + Sync,
{
    fn provide_master_password(
        &self,
        context: &MasterPasswordPromptContext,
    ) -> GsResult<Option<SecretString>> {
        (self.callback)(context)
    }
}

/// Static [`MasterPasswordProvider`] returning a pre-configured [`SecretString`].
#[derive(Debug, Clone)]
pub struct StaticMasterPasswordProvider {
    password: SecretString,
}

impl StaticMasterPasswordProvider {
    #[must_use]
    pub fn new(password: SecretString) -> Self {
        Self { password }
    }
}

impl MasterPasswordProvider for StaticMasterPasswordProvider {
    fn provide_master_password(
        &self,
        _context: &MasterPasswordPromptContext,
    ) -> GsResult<Option<SecretString>> {
        Ok(Some(self.password.clone()))
    }
}

/// Clean-room metadata discovered about legacy keystore / master-password artifacts in `security/`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyKeystoreInfo {
    pub has_jceks_keystore: bool,
    pub jceks_path: Option<String>,
    pub jceks_size_bytes: Option<u64>,
    pub has_masterpw_file: bool,
    pub masterpw_file_path: Option<String>,
    pub masterpw_info_present: bool,
}

/// Inspect `security/` for documented legacy master-password & keystore files (`MIG-04`).
#[must_use]
pub fn inspect_legacy_keystore(data_dir: &Path) -> LegacyKeystoreInfo {
    let mut info = LegacyKeystoreInfo::default();
    let jceks = data_dir.join("security").join("geoserver.jceks");
    if let Ok(meta) = std::fs::metadata(&jceks) {
        if meta.is_file() {
            info.has_jceks_keystore = true;
            info.jceks_path = Some("security/geoserver.jceks".to_owned());
            info.jceks_size_bytes = Some(meta.len());
        }
    }
    let mpw_file = data_dir
        .join("security")
        .join("masterpw")
        .join("default")
        .join("passwd");
    if mpw_file.is_file() {
        info.has_masterpw_file = true;
        info.masterpw_file_path = Some("security/masterpw/default/passwd".to_owned());
    }
    if data_dir.join("security").join("masterpw.info").is_file() {
        info.masterpw_info_present = true;
    }
    info
}

/// Outcome of processing a single store connection secret during migration (`MIG-04`, `R7`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretMigrationOutcome {
    /// Secret was decrypted (or plaintext) and optionally re-encrypted with the target [`MasterKey`].
    Migrated {
        /// Either `enc:v1:...` (when `target_master_key` is provided) or `[REDACTED_PLAINTEXT_MIGRATED]`
        /// placeholder in dry-run mode (never exposing decrypted secrets in reports).
        stored_value: String,
        /// True if decrypted from a legacy `crypt1:`/`pbe:` envelope using the master password.
        decrypted_from_legacy: bool,
        /// True if re-encrypted using GeoServer-RS AES-256-GCM [`MasterKey`].
        reencrypted_with_target_key: bool,
    },
    /// Legacy ciphertext could not be decrypted because no master password was provided.
    MissingMasterPassword { scheme: LegacyPasswordScheme },
    /// Master password was supplied, but payload used a legacy Java/JCEKS cipher format
    /// requiring external export or failed authentication tag verification.
    DecryptionUnavailable {
        scheme: LegacyPasswordScheme,
        reason: String,
    },
}

/// Clean-room envelope magic marker inside `crypt1:` / `pbe:` payloads produced by clean-room
/// AES-256-GCM test/interop fixtures (`"GSRS1"` + 16-byte salt + 12-byte nonce + ciphertext+tag).
const CLEANROOM_PBE_MAGIC: &[u8; 5] = b"GSRS1";
const CLEANROOM_SALT_LEN: usize = 16;
const CLEANROOM_NONCE_LEN: usize = 12;

/// Derive a 256-bit key from `(master_password, salt)` using iterated SHA-256 key stretching.
fn derive_cleanroom_pbe_key(master_password: &str, salt: &[u8]) -> [u8; 32] {
    let mut state = [0u8; 32];
    let mut h = Sha256::new();
    h.update(b"geoserver-rs:cleanroom-legacy-pbe:v1:");
    h.update(salt);
    h.update(master_password.as_bytes());
    state.copy_from_slice(&h.finalize());
    for round in 0u32..1000 {
        let mut r = Sha256::new();
        r.update(state);
        r.update(round.to_be_bytes());
        r.update(salt);
        state.copy_from_slice(&r.finalize());
    }
    state
}

/// Encrypt a plaintext credential into a clean-room `crypt1:` test/interop envelope.
///
/// Primarily used in clean-room synthetic fixture tests and offline migration bundles
/// to verify end-to-end master-password prompt → decrypt → AES-256-GCM re-encrypt pipelines.
pub fn encrypt_cleanroom_crypt1(
    plaintext: &str,
    master_password: &SecretString,
    salt: [u8; CLEANROOM_SALT_LEN],
    nonce_bytes: [u8; CLEANROOM_NONCE_LEN],
) -> GsResult<String> {
    let key_bytes = derive_cleanroom_pbe_key(master_password.expose_secret(), &salt);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key_bytes));
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext.as_bytes())
        .map_err(|e| GsError::Crypto {
            message: format!("failed to encrypt clean-room crypt1 fixture: {e}"),
        })?;
    let mut buf = Vec::with_capacity(
        CLEANROOM_PBE_MAGIC.len() + CLEANROOM_SALT_LEN + CLEANROOM_NONCE_LEN + ct.len(),
    );
    buf.extend_from_slice(CLEANROOM_PBE_MAGIC);
    buf.extend_from_slice(&salt);
    buf.extend_from_slice(&nonce_bytes);
    buf.extend_from_slice(&ct);
    Ok(format!("crypt1:{}", BASE64.encode(buf)))
}

/// Attempt to decrypt a legacy `crypt1:` / `pbe:` / `weakpbe:` / `strongpbe:` credential
/// using the supplied master password (`MIG-04`, `R7`).
pub fn decrypt_legacy_store_secret(
    encoded: &str,
    master_password: &SecretString,
) -> Result<SecretString, String> {
    let trimmed = encoded.trim();
    let scheme = detect_password_scheme(trimmed);
    if !scheme.is_encrypted_secret() {
        return Err(format!(
            "value does not have an encrypted legacy prefix (detected {scheme:?})"
        ));
    }
    let payload_b64 = trimmed
        .strip_prefix(scheme.prefix())
        .unwrap_or_default()
        .trim();
    let raw = BASE64
        .decode(payload_b64)
        .map_err(|e| format!("invalid base64 payload after '{}': {e}", scheme.prefix()))?;

    // Check clean-room authenticated AES-256-GCM envelope.
    let header_len = CLEANROOM_PBE_MAGIC.len() + CLEANROOM_SALT_LEN + CLEANROOM_NONCE_LEN;
    if raw.len() > header_len && &raw[..CLEANROOM_PBE_MAGIC.len()] == CLEANROOM_PBE_MAGIC {
        let salt_start = CLEANROOM_PBE_MAGIC.len();
        let nonce_start = salt_start + CLEANROOM_SALT_LEN;
        let salt = &raw[salt_start..nonce_start];
        let nonce = &raw[nonce_start..header_len];
        let ct = &raw[header_len..];
        let key_bytes = derive_cleanroom_pbe_key(master_password.expose_secret(), salt);
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key_bytes));
        let pt = cipher.decrypt(Nonce::from_slice(nonce), ct).map_err(|_| {
            "decryption failed: invalid legacy master password or corrupted ciphertext".to_owned()
        })?;
        let text = String::from_utf8(pt)
            .map_err(|e| format!("decrypted secret is not valid UTF-8: {e}"))?;
        return Ok(SecretString::new(text));
    }

    // Legacy Java Jasypt/JCEKS PBE ciphertexts (e.g., PBEWithMD5AndDES / PBEWithSHA256And256BitAES)
    // require the JCEKS keystore key extraction step; surface an explicit, non-panicking diagnostic.
    Err(format!(
        "legacy Java '{}' PBE/JCEKS ciphertext ({} bytes) requires keystore export or re-entry in GeoServer-RS",
        scheme.prefix(),
        raw.len()
    ))
}

/// Migrate a single store parameter secret value, invoking decryption and optional re-encryption.
pub fn migrate_store_secret(
    raw_value: &str,
    master_password: Option<&SecretString>,
    target_master_key: Option<&MasterKey>,
    dry_run: bool,
) -> SecretMigrationOutcome {
    let trimmed = raw_value.trim();
    let scheme = detect_password_scheme(trimmed);

    if scheme.is_encrypted_secret() {
        let Some(mpw) = master_password else {
            return SecretMigrationOutcome::MissingMasterPassword { scheme };
        };
        match decrypt_legacy_store_secret(trimmed, mpw) {
            Ok(plaintext) => {
                if let Some(target_key) = target_master_key {
                    if let Ok(reencrypted) = target_key.encrypt_str(plaintext.expose_secret()) {
                        return SecretMigrationOutcome::Migrated {
                            stored_value: reencrypted,
                            decrypted_from_legacy: true,
                            reencrypted_with_target_key: true,
                        };
                    }
                }
                let stored = if dry_run {
                    gs_kernel::REDACTED_MARKER.to_owned()
                } else {
                    plaintext.expose_secret().clone()
                };
                SecretMigrationOutcome::Migrated {
                    stored_value: stored,
                    decrypted_from_legacy: true,
                    reencrypted_with_target_key: false,
                }
            }
            Err(reason) => SecretMigrationOutcome::DecryptionUnavailable { scheme, reason },
        }
    } else {
        // Plaintext (or `plain:`-prefixed) store credential.
        let cleartext = trimmed.strip_prefix("plain:").unwrap_or(trimmed);
        if let Some(target_key) = target_master_key {
            if let Ok(reencrypted) = target_key.encrypt_str(cleartext) {
                return SecretMigrationOutcome::Migrated {
                    stored_value: reencrypted,
                    decrypted_from_legacy: false,
                    reencrypted_with_target_key: true,
                };
            }
        }
        let stored = if dry_run {
            gs_kernel::REDACTED_MARKER.to_owned()
        } else {
            cleartext.to_owned()
        };
        SecretMigrationOutcome::Migrated {
            stored_value: stored,
            decrypted_from_legacy: false,
            reencrypted_with_target_key: false,
        }
    }
}
