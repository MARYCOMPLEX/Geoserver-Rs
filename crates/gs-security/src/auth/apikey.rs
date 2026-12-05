//! Scoped, expiring API Key management & authentication provider (`AUTH-07`, `R14`).
//!
//! Raw API key secrets are returned once upon creation and never stored in plaintext;
//! only SHA-256 digests are persisted and verified in constant time. Per-key and global
//! switches allow disabling legacy URL `?authkey=` transport (`R14`).

use crate::AuthProvider;
use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use dashmap::DashMap;
use gs_kernel::{
    ApiKeyId, AuthMethod, GsError, GsResult, SecretString, SecurityPrincipal, UserId, WorkspaceId,
};
use http::HeaderMap;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use subtle::ConstantTimeEq;

/// HTTP header carrying an API key (`AUTH-07`).
pub const API_KEY_HEADER: &str = "x-api-key";

/// Legacy OGC URL query parameter for GIS clients incapable of custom headers (`R14`).
pub const URL_AUTHKEY_PARAM: &str = "authkey";

/// Persisted API Key metadata (never stores the raw secret).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKeyRecord {
    pub id: ApiKeyId,
    pub name: String,
    /// Non-secret lookup prefix displayed in management UIs (e.g. `gs_ak_a1b2c3d4`).
    pub key_prefix: String,
    /// Hex-encoded SHA-256 hash of the full raw API key.
    #[serde(skip_serializing)]
    pub key_hash_hex: String,
    pub owner_user_id: Option<UserId>,
    pub owner_username: String,
    pub roles: BTreeSet<String>,
    pub workspace_admin_of: BTreeSet<WorkspaceId>,
    /// Optional fine-grained scopes (e.g. `"ogc:read"`, `"wfs:write"`, `"admin:read"`).
    /// Empty means unrestricted within the key's roles.
    pub scopes: BTreeSet<String>,
    pub expires_at: Option<DateTime<Utc>>,
    /// Per-key control for URL `?authkey=` transport (`R14`).
    pub allow_url_param: bool,
    pub revoked: bool,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
}

/// Request payload for minting a new API key.
#[derive(Debug, Clone)]
pub struct CreateApiKeyRequest {
    pub name: String,
    pub owner_user_id: Option<UserId>,
    pub owner_username: String,
    pub roles: BTreeSet<String>,
    pub workspace_admin_of: BTreeSet<WorkspaceId>,
    pub scopes: BTreeSet<String>,
    pub expires_at: Option<DateTime<Utc>>,
    /// Whether this specific key is permitted over `?authkey=` (still requires global opt-in).
    pub allow_url_param: bool,
}

/// Thread-safe in-memory API key store (`AUTH-07`).
#[derive(Debug, Default)]
pub struct ApiKeyStore {
    by_id: DashMap<ApiKeyId, ApiKeyRecord>,
    by_prefix: DashMap<String, ApiKeyId>,
}

impl ApiKeyStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a new API key, returning the stored metadata record and the one-time raw secret.
    pub fn create_key(&self, req: CreateApiKeyRequest) -> GsResult<(ApiKeyRecord, SecretString)> {
        if req.name.trim().is_empty() {
            return Err(GsError::Validation {
                message: "API key name must not be empty".to_owned(),
                locator: Some("name".to_owned()),
            });
        }
        if req.owner_username.trim().is_empty() {
            return Err(GsError::Validation {
                message: "API key owner_username must not be empty".to_owned(),
                locator: Some("owner_username".to_owned()),
            });
        }

        let mut prefix_bytes = [0u8; 4];
        let mut secret_bytes = [0u8; 32];
        OsRng.fill_bytes(&mut prefix_bytes);
        OsRng.fill_bytes(&mut secret_bytes);

        let key_prefix = format!("gs_ak_{}", hex::encode(prefix_bytes));
        let raw_key = format!("{key_prefix}_{}", URL_SAFE_NO_PAD.encode(secret_bytes));
        let key_hash_hex = sha256_hex(raw_key.as_bytes());

        let record = ApiKeyRecord {
            id: ApiKeyId::new(),
            name: req.name.trim().to_owned(),
            key_prefix: key_prefix.clone(),
            key_hash_hex,
            owner_user_id: req.owner_user_id,
            owner_username: req.owner_username,
            roles: req.roles,
            workspace_admin_of: req.workspace_admin_of,
            scopes: req.scopes,
            expires_at: req.expires_at,
            allow_url_param: req.allow_url_param,
            revoked: false,
            created_at: Utc::now(),
            last_used_at: None,
        };

        self.by_prefix.insert(key_prefix, record.id);
        self.by_id.insert(record.id, record.clone());
        Ok((record, SecretString::new(raw_key)))
    }

    /// Verify a raw API key, honoring revocation, expiration, and URL transport policy (`R14`).
    pub fn verify_key(
        &self,
        raw_key: &str,
        via_url_param: bool,
        global_allow_url_param: bool,
    ) -> GsResult<(SecurityPrincipal, ApiKeyRecord)> {
        let trimmed = raw_key.trim();
        let prefix = extract_key_prefix(trimmed).ok_or_else(|| GsError::Unauthorized {
            message: "invalid API key format".to_owned(),
        })?;

        let id = *self
            .by_prefix
            .get(&prefix)
            .ok_or_else(|| GsError::Unauthorized {
                message: "invalid API key".to_owned(),
            })?;

        let mut entry = self
            .by_id
            .get_mut(&id)
            .ok_or_else(|| GsError::Unauthorized {
                message: "invalid API key".to_owned(),
            })?;

        let candidate_hash = sha256_hex(trimmed.as_bytes());
        let matches: bool = candidate_hash
            .as_bytes()
            .ct_eq(entry.key_hash_hex.as_bytes())
            .into();
        if !matches {
            return Err(GsError::Unauthorized {
                message: "invalid API key".to_owned(),
            });
        }

        if entry.revoked {
            return Err(GsError::Unauthorized {
                message: "API key has been revoked".to_owned(),
            });
        }

        let now = Utc::now();
        if entry.expires_at.is_some_and(|exp| now >= exp) {
            return Err(GsError::Unauthorized {
                message: "API key has expired".to_owned(),
            });
        }

        if via_url_param && (!global_allow_url_param || !entry.allow_url_param) {
            return Err(GsError::Unauthorized {
                message: "URL authkey query transport is disabled for this API key".to_owned(),
            });
        }

        entry.last_used_at = Some(now);
        let record_snapshot = entry.clone();
        drop(entry);

        let mut roles = record_snapshot.roles.clone();
        roles.insert(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());

        let mut attributes = BTreeMap::new();
        attributes.insert(
            "api_key_id".to_owned(),
            serde_json::Value::String(record_snapshot.id.to_string()),
        );
        attributes.insert(
            "api_key_scopes".to_owned(),
            serde_json::Value::Array(
                record_snapshot
                    .scopes
                    .iter()
                    .map(|s| serde_json::Value::String(s.clone()))
                    .collect(),
            ),
        );

        let principal = SecurityPrincipal {
            user_id: record_snapshot.owner_user_id,
            username: record_snapshot.owner_username.clone(),
            roles,
            groups: BTreeSet::new(),
            workspace_admin_of: record_snapshot.workspace_admin_of.clone(),
            attributes,
            auth_method: if via_url_param {
                AuthMethod::ApiKeyQuery
            } else {
                AuthMethod::ApiKeyHeader
            },
        };

        Ok((principal, record_snapshot))
    }

    /// Revoke an API key by ID.
    pub fn revoke_key(&self, id: ApiKeyId) -> GsResult<()> {
        let mut entry = self
            .by_id
            .get_mut(&id)
            .ok_or_else(|| GsError::not_found("api_key", id.to_string()))?;
        entry.revoked = true;
        Ok(())
    }

    /// Toggle whether an existing API key permits `?authkey=` URL transport.
    pub fn set_allow_url_param(&self, id: ApiKeyId, allow: bool) -> GsResult<()> {
        let mut entry = self
            .by_id
            .get_mut(&id)
            .ok_or_else(|| GsError::not_found("api_key", id.to_string()))?;
        entry.allow_url_param = allow;
        Ok(())
    }

    /// Retrieve API key metadata by ID.
    #[must_use]
    pub fn get_key(&self, id: ApiKeyId) -> Option<ApiKeyRecord> {
        self.by_id.get(&id).map(|k| k.clone())
    }

    /// List all API keys (secrets are never stored).
    #[must_use]
    pub fn list_keys(&self) -> Vec<ApiKeyRecord> {
        self.by_id.iter().map(|k| k.clone()).collect()
    }

    /// Check whether an authenticated API-key principal holds `required_scope`.
    ///
    /// Non-API-key principals and keys with an empty scope set are treated as unscoped (allowed).
    #[must_use]
    pub fn principal_has_scope(principal: &SecurityPrincipal, required_scope: &str) -> bool {
        if !matches!(
            principal.auth_method,
            AuthMethod::ApiKeyHeader | AuthMethod::ApiKeyQuery
        ) {
            return true;
        }
        let Some(serde_json::Value::Array(scopes)) = principal.attributes.get("api_key_scopes")
        else {
            return true;
        };
        if scopes.is_empty() {
            return true;
        }
        scopes
            .iter()
            .any(|v| v.as_str().is_some_and(|s| s == "*" || s == required_scope))
    }
}

/// [`AuthProvider`] authenticating `X-API-Key` headers and optional `?authkey=` (`AUTH-07`, `R14`).
#[derive(Debug, Clone)]
pub struct ApiKeyAuthProvider {
    store: Arc<ApiKeyStore>,
    /// Global switch for legacy URL `?authkey=` transport (defaults to `false` per `R14`).
    allow_url_authkey: bool,
}

impl ApiKeyAuthProvider {
    #[must_use]
    pub fn new(store: Arc<ApiKeyStore>, allow_url_authkey: bool) -> Self {
        Self {
            store,
            allow_url_authkey,
        }
    }

    #[must_use]
    pub const fn allows_url_authkey(&self) -> bool {
        self.allow_url_authkey
    }
}

#[async_trait]
impl AuthProvider for ApiKeyAuthProvider {
    fn name(&self) -> &'static str {
        "api_key"
    }

    async fn authenticate(
        &self,
        headers: &HeaderMap,
        query_string: Option<&str>,
    ) -> GsResult<Option<SecurityPrincipal>> {
        if let Some(header_val) = headers.get(API_KEY_HEADER) {
            let raw = header_val.to_str().map_err(|_| GsError::Unauthorized {
                message: "invalid X-API-Key header encoding".to_owned(),
            })?;
            let (principal, _) = self.store.verify_key(raw, false, self.allow_url_authkey)?;
            return Ok(Some(principal));
        }

        if let Some(raw_q) = extract_query_param(query_string, URL_AUTHKEY_PARAM) {
            let (principal, _) = self
                .store
                .verify_key(&raw_q, true, self.allow_url_authkey)?;
            return Ok(Some(principal));
        }

        Ok(None)
    }
}

fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

fn extract_key_prefix(raw_key: &str) -> Option<String> {
    // Expected format: gs_ak_<8-hex>_<secret>
    let rest = raw_key.strip_prefix("gs_ak_")?;
    let (prefix_hex, secret) = rest.split_once('_')?;
    if prefix_hex.len() == 8
        && prefix_hex.chars().all(|c| c.is_ascii_hexdigit())
        && !secret.is_empty()
    {
        Some(format!("gs_ak_{prefix_hex}"))
    } else {
        None
    }
}

pub(crate) fn extract_query_param(query: Option<&str>, key_name: &str) -> Option<String> {
    let q = query?;
    for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
        if k.eq_ignore_ascii_case(key_name) && !v.is_empty() {
            return Some(v.into_owned());
        }
    }
    None
}
