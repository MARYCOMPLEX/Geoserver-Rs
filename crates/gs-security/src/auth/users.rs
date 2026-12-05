//! Local Argon2id user store and brute-force lockout protection (`AUTH-02`, `AUTH-03`, `AUTH-14`).

use crate::auth::password::{
    generate_bootstrap_admin_password, PasswordHasher, PasswordPolicy,
    DEFAULT_BOOTSTRAP_PASSWORD_LEN,
};
use chrono::{DateTime, Duration, Utc};
use dashmap::DashMap;
use gs_kernel::{
    AuthMethod, GsError, GsResult, SecretString, SecurityPrincipal, UserId, WorkspaceId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::time::Duration as StdDuration;

/// Stored local user account record (`AUTH-02`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserRecord {
    pub id: UserId,
    pub username: String,
    /// PHC-encoded Argon2id hash (never serialized verbatim; redacted by `SecretString`).
    pub password_hash: SecretString,
    pub roles: BTreeSet<String>,
    pub groups: BTreeSet<String>,
    pub workspace_admin_of: BTreeSet<WorkspaceId>,
    pub enabled: bool,
    pub must_change_password: bool,
    pub password_changed_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, Value>,
}

impl UserRecord {
    /// Convert this user account into a [`SecurityPrincipal`] for the given [`AuthMethod`].
    #[must_use]
    pub fn to_principal(&self, auth_method: AuthMethod) -> SecurityPrincipal {
        let mut roles = self.roles.clone();
        roles.insert(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());
        SecurityPrincipal {
            user_id: Some(self.id),
            username: self.username.clone(),
            roles,
            groups: self.groups.clone(),
            workspace_admin_of: self.workspace_admin_of.clone(),
            attributes: self.attributes.clone(),
            auth_method,
        }
    }
}

/// Result returned once on first-boot admin initialization (`AUTH-03`).
#[derive(Debug, Clone)]
pub struct BootstrapAdminResult {
    pub user: UserRecord,
    /// One-time high-entropy initial password to print once to startup log or bootstrap channel.
    pub initial_password: SecretString,
}

/// Configuration for brute-force login protection (`AUTH-14`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BruteForceConfig {
    /// Maximum consecutive failures before temporary lockout.
    pub max_failures: u32,
    /// Sliding failure window in seconds.
    pub window_secs: i64,
    /// Lockout duration in seconds once `max_failures` is reached.
    pub lockout_secs: i64,
    /// Base progressive delay in milliseconds after a failed attempt.
    pub base_delay_ms: u64,
    /// Cap for progressive delay in milliseconds.
    pub max_delay_ms: u64,
}

impl Default for BruteForceConfig {
    fn default() -> Self {
        Self {
            max_failures: 5,
            window_secs: 900,
            lockout_secs: 900,
            base_delay_ms: 250,
            max_delay_ms: 5_000,
        }
    }
}

/// Current lockout check status for a user/IP key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BruteForceStatus {
    Allowed,
    LockedOut {
        retry_after_secs: u64,
        failures: u32,
    },
}

#[derive(Debug, Clone)]
struct FailureBucket {
    failures: u32,
    window_start: DateTime<Utc>,
    locked_until: Option<DateTime<Utc>>,
}

/// In-memory brute-force failure tracker with progressive backoff & lockout (`AUTH-14`).
#[derive(Debug)]
pub struct BruteForceProtector {
    config: BruteForceConfig,
    buckets: DashMap<String, FailureBucket>,
}

impl Default for BruteForceProtector {
    fn default() -> Self {
        Self::new(BruteForceConfig::default())
    }
}

impl BruteForceProtector {
    #[must_use]
    pub fn new(config: BruteForceConfig) -> Self {
        Self {
            config,
            buckets: DashMap::new(),
        }
    }

    #[must_use]
    pub fn config(&self) -> &BruteForceConfig {
        &self.config
    }

    /// Compose a canonical tracking key for a username + optional client IP.
    #[must_use]
    pub fn key_for(username: &str, client_ip: Option<IpAddr>) -> String {
        let user_norm = username.trim().to_ascii_lowercase();
        match client_ip {
            Some(ip) => format!("{user_norm}@{ip}"),
            None => user_norm,
        }
    }

    /// Check whether authentication attempts are currently allowed for `key`.
    #[must_use]
    pub fn check_allowed(&self, key: &str, now: DateTime<Utc>) -> BruteForceStatus {
        let Some(entry) = self.buckets.get(key) else {
            return BruteForceStatus::Allowed;
        };
        if let Some(until) = entry.locked_until.filter(|&u| now < u) {
            let remaining = until.signed_duration_since(now).num_seconds().max(1) as u64;
            return BruteForceStatus::LockedOut {
                retry_after_secs: remaining,
                failures: entry.failures,
            };
        }
        BruteForceStatus::Allowed
    }

    /// Record a failed login attempt, returning updated lockout status and recommended delay.
    pub fn record_failure(
        &self,
        key: &str,
        now: DateTime<Utc>,
    ) -> (BruteForceStatus, StdDuration) {
        let window = Duration::seconds(self.config.window_secs.max(1));
        let lockout = Duration::seconds(self.config.lockout_secs.max(1));

        let mut bucket = self
            .buckets
            .entry(key.to_owned())
            .or_insert_with(|| FailureBucket {
                failures: 0,
                window_start: now,
                locked_until: None,
            });

        // Reset expired lockout or sliding window.
        let lockout_expired = bucket.locked_until.is_some_and(|until| now >= until);
        let window_expired = now.signed_duration_since(bucket.window_start) > window;
        if lockout_expired || window_expired {
            bucket.failures = 0;
            bucket.window_start = now;
            bucket.locked_until = None;
        }

        bucket.failures = bucket.failures.saturating_add(1);

        let exp_shift = bucket.failures.saturating_sub(1).min(10);
        let delay_ms = self
            .config
            .base_delay_ms
            .saturating_mul(1u64 << exp_shift)
            .min(self.config.max_delay_ms);

        let status = if bucket.failures >= self.config.max_failures.max(1) {
            let until = now + lockout;
            bucket.locked_until = Some(until);
            BruteForceStatus::LockedOut {
                retry_after_secs: self.config.lockout_secs.max(1) as u64,
                failures: bucket.failures,
            }
        } else {
            BruteForceStatus::Allowed
        };

        (status, StdDuration::from_millis(delay_ms))
    }

    /// Clear failure history after a successful authentication.
    pub fn record_success(&self, key: &str) {
        self.buckets.remove(key);
    }

    /// Manually unlock a locked account/IP key (admin action).
    pub fn unlock(&self, key: &str) -> bool {
        self.buckets.remove(key).is_some()
    }

    /// Evict expired entries to keep memory bounded.
    pub fn prune_expired(&self, now: DateTime<Utc>) {
        let window = Duration::seconds(self.config.window_secs.max(1));
        self.buckets.retain(|_, bucket| {
            if let Some(until) = bucket.locked_until {
                return now < until;
            }
            now.signed_duration_since(bucket.window_start) <= window
        });
    }
}

/// Thread-safe local Argon2id user store (`AUTH-02`, `AUTH-03`).
#[derive(Debug)]
pub struct LocalUserStore {
    hasher: PasswordHasher,
    policy: PasswordPolicy,
    users_by_id: DashMap<UserId, UserRecord>,
    id_by_username: DashMap<String, UserId>,
    /// Pre-hashed dummy secret verified on unknown usernames to prevent timing enumeration.
    dummy_hash: SecretString,
}

impl Default for LocalUserStore {
    fn default() -> Self {
        Self::new(PasswordHasher::default(), PasswordPolicy::default())
    }
}

impl LocalUserStore {
    /// Construct a new empty local user store with the specified hasher and password policy.
    #[must_use]
    pub fn new(hasher: PasswordHasher, policy: PasswordPolicy) -> Self {
        let dummy_hash = hasher
            .hash_password("DummyTimingProtection!9#xQ")
            .unwrap_or_else(|_| {
                SecretString::new(
                    "$argon2id$v=19$m=256,t=1,p=1$c2FsdHNhbHRzYWx0$0000000000000000000000000000000000000000000"
                        .to_owned(),
                )
            });
        Self {
            hasher,
            policy,
            users_by_id: DashMap::new(),
            id_by_username: DashMap::new(),
            dummy_hash,
        }
    }

    /// Construct a user store configured with fast Argon2id parameters for unit testing.
    #[must_use]
    pub fn for_tests() -> Self {
        Self::new(PasswordHasher::fast_for_tests(), PasswordPolicy::default())
    }

    #[must_use]
    pub fn policy(&self) -> &PasswordPolicy {
        &self.policy
    }

    /// Bootstrap the initial administrator account with a CSPRNG high-entropy password (`AUTH-03`).
    ///
    /// Fails with `GsError::Conflict` if any administrator already exists.
    pub fn bootstrap_admin(
        &self,
        username: &str,
        password_len: Option<usize>,
    ) -> GsResult<BootstrapAdminResult> {
        let already_has_admin = self
            .users_by_id
            .iter()
            .any(|u| u.roles.contains(SecurityPrincipal::ROLE_ADMIN));
        if already_has_admin {
            return Err(GsError::Conflict {
                message: "an administrator account already exists".to_owned(),
            });
        }

        let len = password_len.unwrap_or(DEFAULT_BOOTSTRAP_PASSWORD_LEN);
        let initial_password = generate_bootstrap_admin_password(len)?;
        let mut roles = BTreeSet::new();
        roles.insert(SecurityPrincipal::ROLE_ADMIN.to_owned());

        let user = self.create_user_internal(
            username,
            initial_password.expose_secret(),
            roles,
            BTreeSet::new(),
            BTreeSet::new(),
            true,
        )?;
        Ok(BootstrapAdminResult {
            user,
            initial_password,
        })
    }

    /// Create a new local user, validating the plaintext password against [`PasswordPolicy`].
    pub fn create_user(
        &self,
        username: &str,
        password: &str,
        roles: BTreeSet<String>,
        groups: BTreeSet<String>,
        workspace_admin_of: BTreeSet<WorkspaceId>,
    ) -> GsResult<UserRecord> {
        self.create_user_internal(username, password, roles, groups, workspace_admin_of, false)
    }

    fn create_user_internal(
        &self,
        username: &str,
        password: &str,
        roles: BTreeSet<String>,
        groups: BTreeSet<String>,
        workspace_admin_of: BTreeSet<WorkspaceId>,
        must_change_password: bool,
    ) -> GsResult<UserRecord> {
        let norm_user = normalize_username(username)?;
        if self.id_by_username.contains_key(&norm_user) {
            return Err(GsError::Conflict {
                message: format!("user '{norm_user}' already exists"),
            });
        }
        self.policy.validate(Some(&norm_user), password)?;
        let password_hash = self.hasher.hash_password(password)?;
        let now = Utc::now();
        let record = UserRecord {
            id: UserId::new(),
            username: norm_user.clone(),
            password_hash,
            roles,
            groups,
            workspace_admin_of,
            enabled: true,
            must_change_password,
            password_changed_at: now,
            created_at: now,
            attributes: BTreeMap::new(),
        };
        self.id_by_username.insert(norm_user, record.id);
        self.users_by_id.insert(record.id, record.clone());
        Ok(record)
    }

    /// Look up a user by username.
    #[must_use]
    pub fn get_by_username(&self, username: &str) -> Option<UserRecord> {
        let norm = username.trim().to_ascii_lowercase();
        let id = *self.id_by_username.get(&norm)?;
        self.users_by_id.get(&id).map(|u| u.clone())
    }

    /// Look up a user by ID.
    #[must_use]
    pub fn get_by_id(&self, id: UserId) -> Option<UserRecord> {
        self.users_by_id.get(&id).map(|u| u.clone())
    }

    /// List all local users (password hashes remain redacted on serialization/debug).
    #[must_use]
    pub fn list_users(&self) -> Vec<UserRecord> {
        self.users_by_id.iter().map(|u| u.clone()).collect()
    }

    /// Enable or disable an account.
    pub fn set_enabled(&self, id: UserId, enabled: bool) -> GsResult<()> {
        let mut entry = self
            .users_by_id
            .get_mut(&id)
            .ok_or_else(|| GsError::not_found("user", id.to_string()))?;
        entry.enabled = enabled;
        Ok(())
    }

    /// Change a user's password after checking the [`PasswordPolicy`].
    pub fn change_password(&self, id: UserId, new_password: &str) -> GsResult<()> {
        let username = self
            .users_by_id
            .get(&id)
            .map(|u| u.username.clone())
            .ok_or_else(|| GsError::not_found("user", id.to_string()))?;
        self.policy.validate(Some(&username), new_password)?;
        let new_hash = self.hasher.hash_password(new_password)?;
        if let Some(mut entry) = self.users_by_id.get_mut(&id) {
            entry.password_hash = new_hash;
            entry.password_changed_at = Utc::now();
            entry.must_change_password = false;
        }
        Ok(())
    }

    /// Delete a user account.
    pub fn delete_user(&self, id: UserId) -> GsResult<()> {
        let (_, removed) = self
            .users_by_id
            .remove(&id)
            .ok_or_else(|| GsError::not_found("user", id.to_string()))?;
        self.id_by_username.remove(&removed.username);
        Ok(())
    }

    /// Authenticate username + password with optional brute-force protection.
    pub fn authenticate(
        &self,
        username: &str,
        password: &str,
        client_ip: Option<IpAddr>,
        auth_method: AuthMethod,
        brute_force: Option<&BruteForceProtector>,
    ) -> GsResult<SecurityPrincipal> {
        let now = Utc::now();
        let bf_key = BruteForceProtector::key_for(username, client_ip);
        if let Some(bf) = brute_force {
            if let BruteForceStatus::LockedOut {
                retry_after_secs, ..
            } = bf.check_allowed(&bf_key, now)
            {
                return Err(GsError::RateLimited {
                    message: format!(
                        "too many failed authentication attempts; retry after {retry_after_secs}s"
                    ),
                });
            }
        }

        let Some(user) = self.get_by_username(username) else {
            // Perform dummy verification to prevent timing-based user enumeration.
            let _ = self
                .hasher
                .verify_password(password, self.dummy_hash.expose_secret());
            if let Some(bf) = brute_force {
                let _ = bf.record_failure(&bf_key, now);
            }
            return Err(GsError::Unauthorized {
                message: "invalid username or password".to_owned(),
            });
        };

        if !user.enabled {
            if let Some(bf) = brute_force {
                let _ = bf.record_failure(&bf_key, now);
            }
            return Err(GsError::Unauthorized {
                message: "user account is disabled".to_owned(),
            });
        }

        let valid = self
            .hasher
            .verify_password(password, user.password_hash.expose_secret())
            .unwrap_or(false);

        if !valid {
            if let Some(bf) = brute_force {
                let _ = bf.record_failure(&bf_key, now);
            }
            return Err(GsError::Unauthorized {
                message: "invalid username or password".to_owned(),
            });
        }

        if self.policy.is_expired(user.password_changed_at, now) {
            return Err(GsError::Unauthorized {
                message: "password has expired and must be changed".to_owned(),
            });
        }

        if let Some(bf) = brute_force {
            bf.record_success(&bf_key);
        }

        Ok(user.to_principal(auth_method))
    }
}

fn normalize_username(raw: &str) -> GsResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(GsError::Validation {
            message: "username must be between 1 and 64 characters".to_owned(),
            locator: Some("username".to_owned()),
        });
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '@'))
    {
        return Err(GsError::Validation {
            message: "username contains invalid characters".to_owned(),
            locator: Some("username".to_owned()),
        });
    }
    Ok(trimmed.to_ascii_lowercase())
}
