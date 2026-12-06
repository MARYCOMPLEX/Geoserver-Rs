//! AES-256-GCM MasterKey cryptography & key rotation (`KRN-14`, `KRN-15`).
//!
//! Ciphertext format:
//! - Default (`v1`): `enc:v1:<base64_standard(12-byte nonce || ciphertext+16-byte tag)>`
//! - Key-ring (`v2`): `enc:v2:<key_id>:<base64_standard(12-byte nonce || ciphertext+16-byte tag)>`

use crate::error::{GsError, GsResult};
use crate::secret::{SecretBytes, SecretString};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::Path;
use zeroize::Zeroize;

/// Prefix for single-key AES-256-GCM envelopes.
pub const ENC_V1_PREFIX: &str = "enc:v1:";
/// Prefix for multi-key (rotatable) AES-256-GCM envelopes.
pub const ENC_V2_PREFIX: &str = "enc:v2:";

/// Length of an AES-256 key in bytes.
pub const MASTER_KEY_LEN: usize = 32;
/// Length of an AES-GCM nonce in bytes (96-bit standard nonce).
pub const GCM_NONCE_LEN: usize = 12;

/// Source specification for loading a [`MasterKey`].
#[derive(Debug, Clone)]
pub enum MasterKeySource {
    /// Load hex or base64-encoded 32-byte key from an environment variable.
    EnvVar(String),
    /// Load hex or base64-encoded 32-byte key from a file (trimmed).
    File(std::path::PathBuf),
    /// Derive a 32-byte key via SHA-256 from a passphrase (with domain separation).
    Passphrase(SecretString),
    /// Generate an ephemeral cryptographically secure random key.
    EphemeralRandom,
}

/// 256-bit AES-GCM master encryption key zeroized on drop.
#[derive(Clone)]
pub struct MasterKey {
    key_id: String,
    key_bytes: [u8; MASTER_KEY_LEN],
}

impl Drop for MasterKey {
    fn drop(&mut self) {
        self.key_bytes.zeroize();
    }
}

impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MasterKey")
            .field("key_id", &self.key_id)
            .field("key_bytes", &"[REDACTED]")
            .finish()
    }
}

impl MasterKey {
    /// Construct from raw 32-byte key material.
    #[must_use]
    pub fn from_bytes(key_id: impl Into<String>, bytes: [u8; MASTER_KEY_LEN]) -> Self {
        Self {
            key_id: key_id.into(),
            key_bytes: bytes,
        }
    }

    /// Generate a fresh cryptographically secure random 256-bit key.
    #[must_use]
    pub fn generate(key_id: impl Into<String>) -> Self {
        let mut bytes = [0u8; MASTER_KEY_LEN];
        OsRng.fill_bytes(&mut bytes);
        Self {
            key_id: key_id.into(),
            key_bytes: bytes,
        }
    }

    /// Parse a 32-byte key from either 64-char hex or standard base64 string.
    pub fn parse_encoded(key_id: impl Into<String>, encoded: &str) -> GsResult<Self> {
        let trimmed = encoded.trim();
        let raw = if trimmed.len() == MASTER_KEY_LEN * 2
            && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
        {
            hex::decode(trimmed).map_err(|e| GsError::Crypto {
                message: format!("invalid hex master key: {e}"),
            })?
        } else {
            BASE64.decode(trimmed).map_err(|e| GsError::Crypto {
                message: format!("invalid base64 master key: {e}"),
            })?
        };
        if raw.len() != MASTER_KEY_LEN {
            return Err(GsError::Crypto {
                message: format!(
                    "master key must decode to {MASTER_KEY_LEN} bytes, got {}",
                    raw.len()
                ),
            });
        }
        let mut arr = [0u8; MASTER_KEY_LEN];
        arr.copy_from_slice(&raw);
        Ok(Self::from_bytes(key_id, arr))
    }

    /// Derive a deterministic 32-byte key from a passphrase using domain-separated SHA-256.
    #[must_use]
    pub fn derive_from_passphrase(key_id: impl Into<String>, passphrase: &str) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"geoserver-rs:master-key:v1:");
        hasher.update(passphrase.as_bytes());
        let digest = hasher.finalize();
        let mut arr = [0u8; MASTER_KEY_LEN];
        arr.copy_from_slice(&digest);
        Self::from_bytes(key_id, arr)
    }

    /// Load a [`MasterKey`] from a [`MasterKeySource`].
    pub fn load(source: &MasterKeySource) -> GsResult<Self> {
        match source {
            MasterKeySource::EnvVar(var) => {
                let val = std::env::var(var).map_err(|_| GsError::Crypto {
                    message: format!("master key environment variable '{var}' is not set"),
                })?;
                Self::parse_encoded("env", &val)
            }
            MasterKeySource::File(path) => Self::load_from_file(path),
            MasterKeySource::Passphrase(pass) => Ok(Self::derive_from_passphrase(
                "passphrase",
                pass.expose_secret(),
            )),
            MasterKeySource::EphemeralRandom => Ok(Self::generate("ephemeral")),
        }
    }

    /// Load a key from a file on disk.
    pub fn load_from_file(path: &Path) -> GsResult<Self> {
        let content = fs::read_to_string(path).map_err(|e| GsError::Crypto {
            message: format!("failed to read master key file '{}': {e}", path.display()),
        })?;
        Self::parse_encoded("file", &content)
    }

    /// Return the logical key identifier.
    #[must_use]
    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// Export the key as lowercase hex wrapped in a [`SecretString`].
    #[must_use]
    pub fn to_hex(&self) -> SecretString {
        SecretString::new(hex::encode(self.key_bytes))
    }

    /// Encrypt arbitrary plaintext bytes into an authenticated `enc:v1:...` string.
    pub fn encrypt(&self, plaintext: &[u8]) -> GsResult<String> {
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&self.key_bytes));
        let mut nonce_bytes = [0u8; GCM_NONCE_LEN];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(nonce, plaintext)
            .map_err(|e| GsError::Crypto {
                message: format!("AES-256-GCM encryption failed: {e}"),
            })?;

        let mut combined = Vec::with_capacity(GCM_NONCE_LEN + ciphertext.len());
        combined.extend_from_slice(&nonce_bytes);
        combined.extend_from_slice(&ciphertext);
        Ok(format!("{ENC_V1_PREFIX}{}", BASE64.encode(combined)))
    }

    /// Encrypt UTF-8 text into `enc:v1:...`.
    pub fn encrypt_str(&self, plaintext: &str) -> GsResult<String> {
        self.encrypt(plaintext.as_bytes())
    }

    /// Decrypt an `enc:v1:...` (or matching `enc:v2:<kid>:...`) payload into [`SecretBytes`].
    pub fn decrypt(&self, encoded: &str) -> GsResult<SecretBytes> {
        let payload_b64 = if let Some(rest) = encoded.strip_prefix(ENC_V1_PREFIX) {
            rest
        } else if let Some(rest) = encoded.strip_prefix(ENC_V2_PREFIX) {
            let (kid, b64) = rest.split_once(':').ok_or_else(|| GsError::Crypto {
                message: "malformed enc:v2 ciphertext envelope".to_owned(),
            })?;
            if kid != self.key_id {
                return Err(GsError::Crypto {
                    message: format!(
                        "ciphertext key id '{kid}' does not match master key '{}'",
                        self.key_id
                    ),
                });
            }
            b64
        } else {
            return Err(GsError::Crypto {
                message: "ciphertext missing recognized 'enc:v1:' or 'enc:v2:' prefix".to_owned(),
            });
        };

        let raw = BASE64.decode(payload_b64).map_err(|e| GsError::Crypto {
            message: format!("invalid base64 ciphertext payload: {e}"),
        })?;
        if raw.len() <= GCM_NONCE_LEN {
            return Err(GsError::Crypto {
                message: "ciphertext payload too short".to_owned(),
            });
        }
        let (nonce_bytes, ct) = raw.split_at(GCM_NONCE_LEN);
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&self.key_bytes));
        let plaintext = cipher
            .decrypt(Nonce::from_slice(nonce_bytes), ct)
            .map_err(|_| GsError::Crypto {
                message: "AES-256-GCM decryption failed (wrong key or tampered ciphertext)"
                    .to_owned(),
            })?;
        Ok(SecretBytes::new(plaintext))
    }

    /// Decrypt into a UTF-8 [`SecretString`].
    pub fn decrypt_str(&self, encoded: &str) -> GsResult<SecretString> {
        let bytes = self.decrypt(encoded)?;
        let s = String::from_utf8(bytes.expose_secret().clone()).map_err(|e| GsError::Crypto {
            message: format!("decrypted plaintext is not valid UTF-8: {e}"),
        })?;
        Ok(SecretString::new(s))
    }

    /// Check whether a string looks like an encrypted envelope.
    #[must_use]
    pub fn is_encrypted(value: &str) -> bool {
        value.starts_with(ENC_V1_PREFIX) || value.starts_with(ENC_V2_PREFIX)
    }
}

/// Multi-key ring supporting seamless master key rotation (`KRN-15`).
#[derive(Debug, Clone)]
pub struct KeyRing {
    primary_id: String,
    keys: HashMap<String, MasterKey>,
}

impl KeyRing {
    /// Construct a ring initialized with a single primary key.
    #[must_use]
    pub fn new(primary: MasterKey) -> Self {
        let id = primary.key_id().to_owned();
        let mut keys = HashMap::new();
        keys.insert(id.clone(), primary);
        Self {
            primary_id: id,
            keys,
        }
    }

    /// Register a retired/secondary key for decryption of legacy payloads.
    pub fn add_key(&mut self, key: MasterKey) {
        self.keys.insert(key.key_id().to_owned(), key);
    }

    /// Promote a new key as the primary encryption key while keeping older keys readable.
    pub fn rotate_primary(&mut self, new_primary: MasterKey) {
        let id = new_primary.key_id().to_owned();
        self.keys.insert(id.clone(), new_primary);
        self.primary_id = id;
    }

    /// Borrow the active primary key.
    #[must_use]
    pub fn primary(&self) -> &MasterKey {
        self.keys
            .get(&self.primary_id)
            .expect("primary key always exists in KeyRing")
    }

    /// Encrypt using the active primary key into `enc:v2:<key_id>:<base64>`.
    pub fn encrypt(&self, plaintext: &[u8]) -> GsResult<String> {
        let primary = self.primary();
        let v1 = primary.encrypt(plaintext)?;
        let b64 = v1
            .strip_prefix(ENC_V1_PREFIX)
            .expect("v1 prefix just produced");
        Ok(format!("{ENC_V2_PREFIX}{}:{b64}", primary.key_id()))
    }

    /// Decrypt either `enc:v2:<kid>:...` (routed by key ID) or `enc:v1:...` (trying primary then fallbacks).
    pub fn decrypt(&self, encoded: &str) -> GsResult<SecretBytes> {
        if let Some(rest) = encoded.strip_prefix(ENC_V2_PREFIX) {
            let (kid, _) = rest.split_once(':').ok_or_else(|| GsError::Crypto {
                message: "malformed enc:v2 envelope".to_owned(),
            })?;
            let key = self.keys.get(kid).ok_or_else(|| GsError::Crypto {
                message: format!("unknown encryption key id '{kid}'"),
            })?;
            return key.decrypt(encoded);
        }
        if let Ok(pt) = self.primary().decrypt(encoded) {
            return Ok(pt);
        }
        for (kid, key) in &self.keys {
            if kid != &self.primary_id {
                if let Ok(pt) = key.decrypt(encoded) {
                    return Ok(pt);
                }
            }
        }
        Err(GsError::Crypto {
            message: "no key in KeyRing could decrypt payload".to_owned(),
        })
    }

    /// Re-encrypt an existing ciphertext under the current primary key (`KRN-15`).
    pub fn reencrypt(&self, encoded: &str) -> GsResult<String> {
        let plaintext = self.decrypt(encoded)?;
        self.encrypt(plaintext.expose_secret())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_key_encrypt_decrypt_and_tamper_detection() {
        let key = MasterKey::generate("k1");
        let ct = key
            .encrypt_str("postgres://user:pass@localhost/gis")
            .unwrap();
        assert!(MasterKey::is_encrypted(&ct));
        assert!(!ct.contains("pass"));

        let pt = key.decrypt_str(&ct).unwrap();
        assert_eq!(pt.expose_secret(), "postgres://user:pass@localhost/gis");

        // Tamper with last character
        let mut tampered = ct.clone();
        let replacement = if tampered.ends_with('A') { 'B' } else { 'A' };
        tampered.pop();
        tampered.push(replacement);
        assert!(key.decrypt_str(&tampered).is_err());
    }

    #[test]
    fn key_ring_rotation_and_reencryption() {
        let k1 = MasterKey::generate("k1");
        let k2 = MasterKey::generate("k2");
        let mut ring = KeyRing::new(k1);

        let ct1 = ring.encrypt(b"secret-dsn").unwrap();
        assert!(ct1.starts_with("enc:v2:k1:"));

        ring.rotate_primary(k2);
        // Old ciphertext still decrypts
        let pt1 = ring.decrypt(&ct1).unwrap();
        assert_eq!(pt1.expose_secret(), b"secret-dsn");

        // Re-encrypt migrates to k2
        let ct2 = ring.reencrypt(&ct1).unwrap();
        assert!(ct2.starts_with("enc:v2:k2:"));
        assert_eq!(ring.decrypt(&ct2).unwrap().expose_secret(), b"secret-dsn");
    }

    #[test]
    fn parse_hex_and_file_loading() {
        let k = MasterKey::generate("hex-test");
        let hex_key = k.to_hex();
        let parsed = MasterKey::parse_encoded("hex-test", hex_key.expose_secret()).unwrap();
        let ct = k.encrypt_str("hello").unwrap();
        assert_eq!(parsed.decrypt_str(&ct).unwrap().expose_secret(), "hello");

        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("master.key");
        std::fs::write(&file_path, hex_key.expose_secret()).unwrap();
        let loaded = MasterKey::load(&MasterKeySource::File(file_path)).unwrap();
        assert_eq!(loaded.decrypt_str(&ct).unwrap().expose_secret(), "hello");
    }
}
