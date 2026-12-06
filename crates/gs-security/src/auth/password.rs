//! Argon2id password hashing, password complexity policy, and CSPRNG first-boot
//! administrator password generation (`AUTH-02`, `AUTH-03`, `AUTH-04`).
//!
//! Clean-room implementation following OWASP Password Storage Cheat Sheet and RFC 9106 (Argon2).

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher as _, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use chrono::{DateTime, Duration, Utc};
use gs_kernel::{GsError, GsResult, SecretString};
use rand::Rng;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

/// Default length of the CSPRNG first-boot administrator password (`AUTH-03`).
pub const DEFAULT_BOOTSTRAP_PASSWORD_LEN: usize = 24;

/// Minimum length permitted for generated bootstrap passwords.
pub const MIN_BOOTSTRAP_PASSWORD_LEN: usize = 16;

/// Known weak or historical default credentials that are unconditionally rejected (`AUTH-03`).
const FORBIDDEN_WEAK_PASSWORDS: &[&str] = &[
    "geoserver",
    "admin",
    "administrator",
    "password",
    "password123",
    "123456",
    "12345678",
    "1234567890",
    "qwerty",
    "root",
    "changeme",
    "default",
    "secret",
];

/// Password complexity and expiration policy (`AUTH-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordPolicy {
    pub min_length: usize,
    pub max_length: usize,
    pub require_uppercase: bool,
    pub require_lowercase: bool,
    pub require_digit: bool,
    pub require_symbol: bool,
    pub forbid_username_substring: bool,
    /// Optional password expiration period in days.
    pub max_age_days: Option<u32>,
}

impl Default for PasswordPolicy {
    fn default() -> Self {
        Self {
            min_length: 12,
            max_length: 128,
            require_uppercase: true,
            require_lowercase: true,
            require_digit: true,
            require_symbol: true,
            forbid_username_substring: true,
            max_age_days: None,
        }
    }
}

impl PasswordPolicy {
    /// Validate a candidate plaintext password against this policy.
    pub fn validate(&self, username: Option<&str>, password: &str) -> GsResult<()> {
        if password.contains('\0') {
            return Err(GsError::Validation {
                message: "password must not contain NUL characters".to_owned(),
                locator: Some("password".to_owned()),
            });
        }
        let char_count = password.chars().count();
        if char_count < self.min_length {
            return Err(GsError::Validation {
                message: format!(
                    "password must be at least {} characters long",
                    self.min_length
                ),
                locator: Some("password".to_owned()),
            });
        }
        if char_count > self.max_length {
            return Err(GsError::Validation {
                message: format!(
                    "password must be at most {} characters long",
                    self.max_length
                ),
                locator: Some("password".to_owned()),
            });
        }
        if is_known_weak_password(password) {
            return Err(GsError::Validation {
                message: "password matches a forbidden weak or default credential".to_owned(),
                locator: Some("password".to_owned()),
            });
        }
        if self.require_uppercase && !password.chars().any(char::is_uppercase) {
            return Err(GsError::Validation {
                message: "password must include at least one uppercase letter".to_owned(),
                locator: Some("password".to_owned()),
            });
        }
        if self.require_lowercase && !password.chars().any(char::is_lowercase) {
            return Err(GsError::Validation {
                message: "password must include at least one lowercase letter".to_owned(),
                locator: Some("password".to_owned()),
            });
        }
        if self.require_digit && !password.chars().any(|c| c.is_ascii_digit()) {
            return Err(GsError::Validation {
                message: "password must include at least one numeric digit".to_owned(),
                locator: Some("password".to_owned()),
            });
        }
        if self.require_symbol
            && !password
                .chars()
                .any(|c| !c.is_alphanumeric() && !c.is_whitespace())
        {
            return Err(GsError::Validation {
                message: "password must include at least one symbol character".to_owned(),
                locator: Some("password".to_owned()),
            });
        }
        if let Some(user) = username.filter(|_| self.forbid_username_substring) {
            let u_lower = user.trim().to_ascii_lowercase();
            if u_lower.len() >= 3 && password.to_ascii_lowercase().contains(&u_lower) {
                return Err(GsError::Validation {
                    message: "password must not contain the username".to_owned(),
                    locator: Some("password".to_owned()),
                });
            }
        }
        Ok(())
    }

    /// Return `true` if a password last changed at `changed_at` has exceeded `max_age_days`.
    #[must_use]
    pub fn is_expired(&self, changed_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
        match self.max_age_days {
            Some(days) if days > 0 => {
                now.signed_duration_since(changed_at) > Duration::days(i64::from(days))
            }
            _ => false,
        }
    }
}

/// Returns `true` if `password` matches a well-known weak or default password (`AUTH-03`).
#[must_use]
pub fn is_known_weak_password(password: &str) -> bool {
    let lower = password.trim().to_ascii_lowercase();
    FORBIDDEN_WEAK_PASSWORDS.contains(&lower.as_str())
}

/// Configurable Argon2id password hasher (`AUTH-02`).
#[derive(Debug, Clone)]
pub struct PasswordHasher {
    memory_kib: u32,
    iterations: u32,
    parallelism: u32,
}

impl Default for PasswordHasher {
    fn default() -> Self {
        Self::owasp_default()
    }
}

impl PasswordHasher {
    /// OWASP recommended Argon2id baseline (19 MiB memory, 2 iterations, 1 lane).
    #[must_use]
    pub const fn owasp_default() -> Self {
        Self {
            memory_kib: 19_456,
            iterations: 2,
            parallelism: 1,
        }
    }

    /// Fast Argon2id parameters intended strictly for unit tests.
    #[must_use]
    pub const fn fast_for_tests() -> Self {
        Self {
            memory_kib: 256,
            iterations: 1,
            parallelism: 1,
        }
    }

    /// Custom Argon2id parameters with validation.
    pub fn with_params(memory_kib: u32, iterations: u32, parallelism: u32) -> GsResult<Self> {
        let _ = Params::new(memory_kib, iterations, parallelism, Some(32)).map_err(|e| {
            GsError::Config {
                message: format!("invalid Argon2id parameters: {e}"),
            }
        })?;
        Ok(Self {
            memory_kib,
            iterations,
            parallelism,
        })
    }

    fn build_argon2(&self) -> GsResult<Argon2<'static>> {
        let params = Params::new(self.memory_kib, self.iterations, self.parallelism, Some(32))
            .map_err(|e| GsError::Crypto {
                message: format!("failed to construct Argon2id params: {e}"),
            })?;
        Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
    }

    /// Hash a plaintext password into a PHC-encoded Argon2id string.
    pub fn hash_password(&self, password: &str) -> GsResult<SecretString> {
        let argon2 = self.build_argon2()?;
        let salt = SaltString::generate(&mut OsRng);
        let hash = argon2
            .hash_password(password.as_bytes(), &salt)
            .map_err(|e| GsError::Crypto {
                message: format!("Argon2id password hashing failed: {e}"),
            })?;
        Ok(SecretString::new(hash.to_string()))
    }

    /// Verify a plaintext password against a stored PHC-encoded Argon2id hash.
    ///
    /// Returns `Ok(false)` on mismatch and never panics on malformed hashes.
    pub fn verify_password(&self, password: &str, phc_hash: &str) -> GsResult<bool> {
        let parsed = PasswordHash::new(phc_hash).map_err(|e| GsError::Crypto {
            message: format!("invalid stored PHC password hash: {e}"),
        })?;
        if parsed.algorithm.as_str() != "argon2id" {
            return Err(GsError::Crypto {
                message: format!(
                    "unsupported password hash algorithm '{}'; expected argon2id",
                    parsed.algorithm
                ),
            });
        }
        let argon2 = Argon2::default();
        Ok(argon2.verify_password(password.as_bytes(), &parsed).is_ok())
    }
}

/// Generate a cryptographically random, high-entropy first-boot administrator password (`AUTH-03`).
///
/// Uses the OS CSPRNG (`OsRng`), guarantees uppercase, lowercase, numeric, and symbol
/// character classes, and shuffles positions uniformly.
pub fn generate_bootstrap_admin_password(length: usize) -> GsResult<SecretString> {
    if length < MIN_BOOTSTRAP_PASSWORD_LEN {
        return Err(GsError::Config {
            message: format!(
                "bootstrap admin password length must be at least {MIN_BOOTSTRAP_PASSWORD_LEN} characters"
            ),
        });
    }

    // Unambiguous high-entropy ASCII character sets (excluding confusing 0/O/l/1 and shell quotes).
    const UPPER: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    const LOWER: &[u8] = b"abcdefghijkmnopqrstuvwxyz";
    const DIGIT: &[u8] = b"23456789";
    const SYMBOL: &[u8] = b"!@#%^&*()-_=+[]{}?";
    const ALL: &[u8] =
        b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#%^&*()-_=+[]{}?";

    let mut rng = OsRng;
    let mut buf = Vec::with_capacity(length);
    buf.push(UPPER[rng.gen_range(0..UPPER.len())]);
    buf.push(LOWER[rng.gen_range(0..LOWER.len())]);
    buf.push(DIGIT[rng.gen_range(0..DIGIT.len())]);
    buf.push(SYMBOL[rng.gen_range(0..SYMBOL.len())]);

    while buf.len() < length {
        buf.push(ALL[rng.gen_range(0..ALL.len())]);
    }

    // Fisher-Yates shuffle using OS CSPRNG.
    for i in (1..buf.len()).rev() {
        let j = rng.gen_range(0..=i);
        buf.swap(i, j);
    }

    let password = String::from_utf8(buf.clone()).map_err(|e| GsError::Crypto {
        message: format!("generated password was not valid UTF-8: {e}"),
    })?;
    buf.zeroize();
    Ok(SecretString::new(password))
}

/// Generate a 24-character CSPRNG bootstrap administrator password (`AUTH-03`).
#[must_use]
pub fn generate_default_bootstrap_admin_password() -> SecretString {
    generate_bootstrap_admin_password(DEFAULT_BOOTSTRAP_PASSWORD_LEN)
        .expect("DEFAULT_BOOTSTRAP_PASSWORD_LEN >= MIN_BOOTSTRAP_PASSWORD_LEN")
}
