//! Air-gapped offline signed update bundle verifier (`B4`, `DSK-17`, `PKG-03`).
//!
//! Offline update bundles are standard `.zip` archives containing:
//! - `manifest.json`: [`UpdateBundleManifest`] describing version, target triple, and every
//!   bundled artifact with exact byte length and SHA-256 digest.
//! - `manifest.sig`: JWS compact signature (`EdDSA` / Ed25519, or `RS256`/`ES256`) over
//!   [`UpdateManifestSignatureClaims`], binding the SHA-256 hash of `manifest.json` to an
//!   offline-pinned release signing public key.
//! - All payload artifacts referenced by `manifest.artifacts` (safe relative paths only;
//!   path traversal and zip-bomb sizes are strictly rejected).

use crate::protocol::parse_semver_triplet;
use chrono::{DateTime, Utc};
use gs_kernel::{validate_safe_relative_path, GsError, GsResult};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use subtle::ConstantTimeEq;
use zip::ZipArchive;

/// Current offline update manifest schema version.
pub const UPDATE_MANIFEST_SCHEMA_VERSION: u32 = 1;

/// Maximum permitted manifest JSON size (1 MiB) to defend against zip bombs.
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

/// Maximum cumulative uncompressed artifact bytes (2 GiB) accepted during verification.
pub const MAX_BUNDLE_UNCOMPRESSED_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Entry describing a single file packaged inside an offline update `.zip` bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateArtifactEntry {
    /// Safe relative path inside the `.zip` archive (e.g., `"binaries/gs-server.exe"`).
    pub path: String,
    /// Exact uncompressed byte count.
    pub size_bytes: u64,
    /// Lowercase 64-character hex SHA-256 digest of the artifact bytes.
    pub sha256: String,
}

/// Offline update bundle manifest (`manifest.json`) (`DSK-17`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateBundleManifest {
    pub schema_version: u32,
    pub product: String,
    pub version: String,
    pub target: String,
    pub released_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_compatible_version: Option<String>,
    pub artifacts: Vec<UpdateArtifactEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_notes: Option<String>,
}

/// Signed JWS claims payload stored in `manifest.sig` binding `manifest.json` via SHA-256.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateManifestSignatureClaims {
    /// Key ID matching a trusted offline signing key.
    pub kid: String,
    /// Product identifier (must match `manifest.product`).
    pub product: String,
    /// Release version (must match `manifest.version`).
    pub version: String,
    /// Lowercase hex SHA-256 digest of the exact raw `manifest.json` bytes.
    pub manifest_sha256: String,
    /// Signature issuance UNIX timestamp.
    pub iat: i64,
    /// Signature expiration UNIX timestamp (distant future for air-gapped archive support).
    pub exp: i64,
}

/// Supported cryptographic signature algorithms for offline update bundles (`DSK-17`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpdateSignatureAlgorithm {
    /// Ed25519 (`EdDSA` via RFC 8032 / JWS RFC 8037).
    Ed25519,
    /// RSA PKCS#1 v1.5 SHA-256 (`RS256`).
    Rs256,
    /// ECDSA P-256 SHA-256 (`ES256`).
    Es256,
}

impl UpdateSignatureAlgorithm {
    #[must_use]
    const fn to_jwt_alg(self) -> Algorithm {
        match self {
            Self::Ed25519 => Algorithm::EdDSA,
            Self::Rs256 => Algorithm::RS256,
            Self::Es256 => Algorithm::ES256,
        }
    }
}

/// Trusted offline release signing public key pinned in the desktop distribution (`DSK-17`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustedSigningKey {
    pub key_id: String,
    pub algorithm: UpdateSignatureAlgorithm,
    /// SubjectPublicKeyInfo PEM-encoded public key.
    pub public_key_pem: String,
}

/// Verification policy applied when inspecting an offline update bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateVerificationPolicy {
    pub expected_product: String,
    pub expected_target: String,
    pub current_version: String,
    /// Reject downgrades or identical versions unless explicitly allowed.
    pub allow_downgrade: bool,
    pub trusted_keys: Vec<TrustedSigningKey>,
}

/// Detailed verification summary returned after every cryptographic & integrity check passes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedUpdateReport {
    pub product: String,
    pub version: String,
    pub target: String,
    pub signed_by_key_id: String,
    pub manifest_sha256: String,
    pub verified_artifacts: usize,
    pub total_verified_bytes: u64,
    pub released_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_notes: Option<String>,
}

/// Compute lowercase hex SHA-256 digest of a byte slice.
#[must_use]
pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

/// Sign raw `manifest.json` bytes into a compact JWS signature (`manifest.sig`) using an
/// Ed25519 (PKCS#8 PEM) or RSA/ECDSA private key. Useful for release tooling and tests.
pub fn sign_manifest_bytes(
    manifest_bytes: &[u8],
    manifest: &UpdateBundleManifest,
    key_id: &str,
    algorithm: UpdateSignatureAlgorithm,
    private_key_pem: &[u8],
) -> GsResult<String> {
    let encoding_key = match algorithm {
        UpdateSignatureAlgorithm::Ed25519 => EncodingKey::from_ed_pem(private_key_pem),
        UpdateSignatureAlgorithm::Rs256 => EncodingKey::from_rsa_pem(private_key_pem),
        UpdateSignatureAlgorithm::Es256 => EncodingKey::from_ec_pem(private_key_pem),
    }
    .map_err(|e| GsError::Crypto {
        message: format!("invalid update signing private key PEM: {e}"),
    })?;

    let now = Utc::now().timestamp();
    let claims = UpdateManifestSignatureClaims {
        kid: key_id.to_owned(),
        product: manifest.product.clone(),
        version: manifest.version.clone(),
        manifest_sha256: sha256_hex(manifest_bytes),
        iat: now,
        // Offline bundles remain verifiable for up to 10 years in air-gapped archives.
        exp: now + 10 * 365 * 24 * 3600,
    };
    let mut header = Header::new(algorithm.to_jwt_alg());
    header.kid = Some(key_id.to_owned());

    jsonwebtoken::encode(&header, &claims, &encoding_key).map_err(|e| GsError::Crypto {
        message: format!("failed to sign update manifest: {e}"),
    })
}

/// Verify a signed offline update `.zip` bundle completely offline (`B4`, `DSK-17`).
///
/// Verification sequence:
/// 1. Validates archive structure and safely extracts `manifest.json` and `manifest.sig`.
/// 2. Cryptographically verifies `manifest.sig` against `policy.trusted_keys` (Ed25519/RSA/ECDSA).
/// 3. Verifies constant-time SHA-256 match between signed claims and exact `manifest.json` bytes.
/// 4. Validates schema version, product ID, target triple, and SemVer anti-downgrade policy.
/// 5. Verifies every artifact in `manifest.artifacts` exists in the zip with safe relative path,
///    exact byte size, and constant-time SHA-256 match (within zip-bomb caps).
pub fn verify_offline_update_bundle(
    bundle_zip_path: &Path,
    policy: &UpdateVerificationPolicy,
) -> GsResult<VerifiedUpdateReport> {
    if policy.trusted_keys.is_empty() {
        return Err(GsError::Security {
            message: "no trusted signing public keys configured for update verification".to_owned(),
        });
    }

    let file = File::open(bundle_zip_path).map_err(|e| GsError::Config {
        message: format!(
            "failed to open offline update bundle '{}': {e}",
            bundle_zip_path.display()
        ),
    })?;
    let mut archive = ZipArchive::new(file).map_err(|e| GsError::Validation {
        message: format!("invalid zip update bundle: {e}"),
        locator: Some("bundle".to_owned()),
    })?;

    let manifest_bytes = read_zip_entry_bounded(&mut archive, "manifest.json", MAX_MANIFEST_BYTES)?;
    let sig_bytes = read_zip_entry_bounded(&mut archive, "manifest.sig", 64 * 1024)?;
    let sig_str = std::str::from_utf8(&sig_bytes)
        .map_err(|e| GsError::Security {
            message: format!("manifest.sig is not valid UTF-8: {e}"),
        })?
        .trim();

    let manifest: UpdateBundleManifest =
        serde_json::from_slice(&manifest_bytes).map_err(|e| GsError::Validation {
            message: format!("malformed manifest.json in update bundle: {e}"),
            locator: Some("manifest.json".to_owned()),
        })?;

    if manifest.schema_version != UPDATE_MANIFEST_SCHEMA_VERSION {
        return Err(GsError::Validation {
            message: format!(
                "unsupported update manifest schema version {} (expected {})",
                manifest.schema_version, UPDATE_MANIFEST_SCHEMA_VERSION
            ),
            locator: Some("schemaVersion".to_owned()),
        });
    }

    let computed_manifest_hash = sha256_hex(&manifest_bytes);
    let verified_claims = verify_signature_against_keys(sig_str, &policy.trusted_keys)?;

    if !constant_time_hex_eq(&verified_claims.manifest_sha256, &computed_manifest_hash) {
        return Err(GsError::Security {
            message: "manifest.json SHA-256 digest does not match signed manifest.sig claims"
                .to_owned(),
        });
    }
    if verified_claims.product != manifest.product || verified_claims.version != manifest.version {
        return Err(GsError::Security {
            message: "manifest.sig claims do not match manifest.json product/version".to_owned(),
        });
    }
    if manifest.product != policy.expected_product {
        return Err(GsError::Security {
            message: format!(
                "update bundle product '{}' does not match expected '{}'",
                manifest.product, policy.expected_product
            ),
        });
    }
    if manifest.target != policy.expected_target {
        return Err(GsError::Validation {
            message: format!(
                "update bundle target '{}' does not match host target '{}'",
                manifest.target, policy.expected_target
            ),
            locator: Some("target".to_owned()),
        });
    }

    let bundle_ver =
        parse_semver_triplet(&manifest.version).ok_or_else(|| GsError::Validation {
            message: format!("invalid bundle SemVer '{}'", manifest.version),
            locator: Some("version".to_owned()),
        })?;
    let current_ver =
        parse_semver_triplet(&policy.current_version).ok_or_else(|| GsError::Validation {
            message: format!("invalid current SemVer '{}'", policy.current_version),
            locator: Some("current_version".to_owned()),
        })?;
    if !policy.allow_downgrade && bundle_ver <= current_ver {
        return Err(GsError::Security {
            message: format!(
                "update bundle version {} is not newer than installed version {}",
                manifest.version, policy.current_version
            ),
        });
    }
    if let Some(ref min_ver_str) = manifest.min_compatible_version {
        let min_ver = parse_semver_triplet(min_ver_str).ok_or_else(|| GsError::Validation {
            message: format!("invalid minCompatibleVersion '{min_ver_str}'"),
            locator: Some("minCompatibleVersion".to_owned()),
        })?;
        if current_ver < min_ver {
            return Err(GsError::Validation {
                message: format!(
                    "installed version {} is below minimum upgrade version {min_ver_str}",
                    policy.current_version
                ),
                locator: Some("minCompatibleVersion".to_owned()),
            });
        }
    }

    if manifest.artifacts.is_empty() {
        return Err(GsError::Validation {
            message: "update manifest contains zero artifacts".to_owned(),
            locator: Some("artifacts".to_owned()),
        });
    }

    let mut seen_paths = HashSet::new();
    let mut total_bytes: u64 = 0;

    for artifact in &manifest.artifacts {
        validate_safe_relative_path(&artifact.path)?;
        if !seen_paths.insert(artifact.path.as_str()) {
            return Err(GsError::Validation {
                message: format!("duplicate artifact entry '{}' in manifest", artifact.path),
                locator: Some("artifacts".to_owned()),
            });
        }
        if artifact.sha256.len() != 64 || !artifact.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(GsError::Validation {
                message: format!(
                    "invalid SHA-256 hex digest for artifact '{}'",
                    artifact.path
                ),
                locator: Some("sha256".to_owned()),
            });
        }

        let remaining_cap = MAX_BUNDLE_UNCOMPRESSED_BYTES.saturating_sub(total_bytes);
        let (actual_size, actual_sha256) =
            hash_zip_entry_streaming(&mut archive, &artifact.path, remaining_cap)?;

        if actual_size != artifact.size_bytes {
            return Err(GsError::Security {
                message: format!(
                    "artifact '{}' size mismatch: expected {} bytes, got {}",
                    artifact.path, artifact.size_bytes, actual_size
                ),
            });
        }
        if !constant_time_hex_eq(&artifact.sha256.to_ascii_lowercase(), &actual_sha256) {
            return Err(GsError::Security {
                message: format!(
                    "artifact '{}' SHA-256 checksum mismatch (tampered or corrupted bundle)",
                    artifact.path
                ),
            });
        }
        total_bytes = total_bytes.saturating_add(actual_size);
    }

    Ok(VerifiedUpdateReport {
        product: manifest.product,
        version: manifest.version,
        target: manifest.target,
        signed_by_key_id: verified_claims.kid,
        manifest_sha256: computed_manifest_hash,
        verified_artifacts: manifest.artifacts.len(),
        total_verified_bytes: total_bytes,
        released_at: manifest.released_at,
        release_notes: manifest.release_notes,
    })
}

fn verify_signature_against_keys(
    sig_str: &str,
    trusted_keys: &[TrustedSigningKey],
) -> GsResult<UpdateManifestSignatureClaims> {
    let header = jsonwebtoken::decode_header(sig_str).map_err(|e| GsError::Security {
        message: format!("malformed manifest.sig JWS header: {e}"),
    })?;

    let matching_keys: Vec<&TrustedSigningKey> = match header.kid.as_deref() {
        Some(kid) => trusted_keys.iter().filter(|k| k.key_id == kid).collect(),
        None => trusted_keys.iter().collect(),
    };
    if matching_keys.is_empty() {
        return Err(GsError::Security {
            message: format!(
                "manifest.sig references untrusted signing key id {:?}",
                header.kid
            ),
        });
    }

    let mut last_error = String::from("signature verification failed");
    for key in matching_keys {
        let decoding_key = match key.algorithm {
            UpdateSignatureAlgorithm::Ed25519 => {
                DecodingKey::from_ed_pem(key.public_key_pem.as_bytes())
            }
            UpdateSignatureAlgorithm::Rs256 => {
                DecodingKey::from_rsa_pem(key.public_key_pem.as_bytes())
            }
            UpdateSignatureAlgorithm::Es256 => {
                DecodingKey::from_ec_pem(key.public_key_pem.as_bytes())
            }
        }
        .map_err(|e| GsError::Crypto {
            message: format!("invalid trusted public key PEM '{}': {e}", key.key_id),
        })?;

        let mut validation = Validation::new(key.algorithm.to_jwt_alg());
        validation.validate_exp = true;
        validation.required_spec_claims.clear();

        match jsonwebtoken::decode::<UpdateManifestSignatureClaims>(
            sig_str,
            &decoding_key,
            &validation,
        ) {
            Ok(token_data) => return Ok(token_data.claims),
            Err(e) => {
                last_error = format!("key '{}' rejected signature: {e}", key.key_id);
            }
        }
    }

    Err(GsError::Security {
        message: format!("offline update bundle signature verification failed: {last_error}"),
    })
}

fn read_zip_entry_bounded(
    archive: &mut ZipArchive<File>,
    name: &str,
    max_bytes: u64,
) -> GsResult<Vec<u8>> {
    let entry = archive.by_name(name).map_err(|e| GsError::Validation {
        message: format!("update bundle missing required entry '{name}': {e}"),
        locator: Some(name.to_owned()),
    })?;
    if entry.size() > max_bytes {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: max_bytes,
        });
    }
    let mut limited = entry.take(max_bytes.saturating_add(1));
    let mut buf = Vec::new();
    limited
        .read_to_end(&mut buf)
        .map_err(|e| GsError::Validation {
            message: format!("failed reading zip entry '{name}': {e}"),
            locator: Some(name.to_owned()),
        })?;
    if (buf.len() as u64) > max_bytes {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: max_bytes,
        });
    }
    Ok(buf)
}

fn hash_zip_entry_streaming(
    archive: &mut ZipArchive<File>,
    name: &str,
    max_bytes: u64,
) -> GsResult<(u64, String)> {
    let mut entry = archive.by_name(name).map_err(|e| GsError::Validation {
        message: format!("update bundle missing artifact '{name}': {e}"),
        locator: Some(name.to_owned()),
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;

    loop {
        let n = entry.read(&mut buf).map_err(|e| GsError::Validation {
            message: format!("error decompressing artifact '{name}': {e}"),
            locator: Some(name.to_owned()),
        })?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > max_bytes {
            return Err(GsError::PayloadTooLarge {
                limit_bytes: max_bytes,
            });
        }
        hasher.update(&buf[..n]);
    }
    Ok((total, hex::encode(hasher.finalize())))
}

fn constant_time_hex_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}
