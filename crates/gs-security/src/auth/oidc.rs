//! OIDC Authorization Code + PKCE (S256) flow and external JWKS Bearer JWT verifier
//! (`AUTH-09`, `AUTH-10`).
//!
//! Clean-room implementation based on OpenID Connect Core 1.0, RFC 7636 (PKCE),
//! RFC 7517 (JWK / JWKS), and RFC 6750 (Bearer Token Usage).

use crate::auth::jwt::extract_bearer_token;
use crate::{AuthProvider, OutboundUrlGuard};
use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use gs_kernel::{AuthMethod, GsError, GsResult, SecretString, SecurityPrincipal};
use http::HeaderMap;
use jsonwebtoken::jwk::{Jwk, JwkSet};
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use moka::future::Cache;
use parking_lot::RwLock;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;
use subtle::ConstantTimeEq;
use url::Url;

/// OIDC / OAuth2 Resource Server & PKCE client configuration (`AUTH-09`, `AUTH-10`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OidcConfig {
    pub issuer: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub jwks_uri: String,
    #[serde(default = "default_oidc_scopes")]
    pub scopes: Vec<String>,
    /// Expected `aud` claim(s) for Bearer resource-server validation.
    pub allowed_audiences: Vec<String>,
    /// Allowed JWT signature algorithms (must NEVER include `none`).
    #[serde(default = "default_allowed_algs")]
    pub allowed_algorithms: Vec<String>,
    /// Dotted claim path for roles (e.g. `"realm_access.roles"`, `"roles"`, `"groups"`).
    #[serde(default = "default_role_claim_path")]
    pub role_claim_path: String,
    /// Optional dotted claim path for groups.
    pub groups_claim_path: Option<String>,
    /// Claim key for username (falls back to `"email"` then `"sub"`).
    #[serde(default = "default_username_claim")]
    pub username_claim: String,
    /// Mapping from external IdP role/group names to internal GeoServer-RS role names.
    #[serde(default)]
    pub role_mapping: BTreeMap<String, String>,
    /// JWKS cache TTL in seconds.
    #[serde(default = "default_jwks_ttl")]
    pub jwks_cache_ttl_secs: u64,
    /// Clock skew leeway in seconds.
    #[serde(default = "default_leeway")]
    pub leeway_secs: u64,
}

fn default_oidc_scopes() -> Vec<String> {
    vec![
        "openid".to_owned(),
        "profile".to_owned(),
        "email".to_owned(),
    ]
}

fn default_allowed_algs() -> Vec<String> {
    vec![
        "RS256".to_owned(),
        "RS384".to_owned(),
        "RS512".to_owned(),
        "ES256".to_owned(),
        "ES384".to_owned(),
    ]
}

fn default_role_claim_path() -> String {
    "roles".to_owned()
}

fn default_username_claim() -> String {
    "preferred_username".to_owned()
}

const fn default_jwks_ttl() -> u64 {
    300
}

const fn default_leeway() -> u64 {
    30
}

/// Generated OIDC Authorization Code + PKCE (S256) request parameters (`AUTH-09`).
#[derive(Debug, Clone)]
pub struct PkceAuthRequest {
    pub authorization_url: Url,
    pub state: String,
    pub nonce: String,
    pub code_verifier: SecretString,
    pub code_challenge: String,
}

/// OIDC Authorization Code + PKCE helper (`AUTH-09`, RFC 7636).
#[derive(Debug, Clone)]
pub struct OidcPkceFlow {
    config: OidcConfig,
}

impl OidcPkceFlow {
    #[must_use]
    pub fn new(config: OidcConfig) -> Self {
        Self { config }
    }

    /// Generate a fresh PKCE `S256` challenge, CSRF `state`, OIDC `nonce`, and authorization URL.
    pub fn create_authorization_request(&self) -> GsResult<PkceAuthRequest> {
        let mut verifier_raw = [0u8; 32];
        let mut state_raw = [0u8; 24];
        let mut nonce_raw = [0u8; 24];
        OsRng.fill_bytes(&mut verifier_raw);
        OsRng.fill_bytes(&mut state_raw);
        OsRng.fill_bytes(&mut nonce_raw);

        let code_verifier = URL_SAFE_NO_PAD.encode(verifier_raw);
        let code_challenge = compute_pkce_s256(&code_verifier);
        let state = URL_SAFE_NO_PAD.encode(state_raw);
        let nonce = URL_SAFE_NO_PAD.encode(nonce_raw);

        let mut url =
            Url::parse(&self.config.authorization_endpoint).map_err(|e| GsError::Config {
                message: format!("invalid OIDC authorization_endpoint: {e}"),
            })?;
        let scope_str = self.config.scopes.join(" ");
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.config.client_id)
            .append_pair("redirect_uri", &self.config.redirect_uri)
            .append_pair("scope", &scope_str)
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .append_pair("code_challenge", &code_challenge)
            .append_pair("code_challenge_method", "S256");

        Ok(PkceAuthRequest {
            authorization_url: url,
            state,
            nonce,
            code_verifier: SecretString::new(code_verifier),
            code_challenge,
        })
    }

    /// Verify a PKCE `S256` code_verifier against its stored code_challenge in constant time.
    #[must_use]
    pub fn verify_pkce_s256(code_verifier: &str, expected_challenge: &str) -> bool {
        if code_verifier.len() < 43 || code_verifier.len() > 128 {
            return false;
        }
        let actual = compute_pkce_s256(code_verifier);
        actual
            .as_bytes()
            .ct_eq(expected_challenge.as_bytes())
            .into()
    }

    /// Constant-time check of the OAuth2 callback `state` parameter against the expected session state.
    pub fn verify_callback_state(expected_state: &str, received_state: &str) -> GsResult<()> {
        let eq: bool = expected_state
            .as_bytes()
            .ct_eq(received_state.as_bytes())
            .into();
        if eq && !expected_state.is_empty() {
            Ok(())
        } else {
            Err(GsError::Security {
                message: "OIDC callback state mismatch (possible CSRF)".to_owned(),
            })
        }
    }
}

/// Compute RFC 7636 `S256` code challenge (`BASE64URL(SHA256(ASCII(verifier)))`).
#[must_use]
pub fn compute_pkce_s256(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

/// TTL-cached JWKS key set supporting both remote SSRF-guarded fetch and offline static JWKS (`AUTH-10`).
#[derive(Debug)]
pub struct JwksCache {
    jwks_uri: String,
    cache: Cache<String, Arc<JwkSet>>,
    static_override: RwLock<Option<Arc<JwkSet>>>,
}

impl JwksCache {
    /// Create a JWKS cache backed by a remote `jwks_uri` with TTL eviction.
    #[must_use]
    pub fn new(jwks_uri: impl Into<String>, ttl: Duration) -> Self {
        let cache = Cache::builder()
            .max_capacity(4)
            .time_to_live(ttl.max(Duration::from_secs(10)))
            .build();
        Self {
            jwks_uri: jwks_uri.into(),
            cache,
            static_override: RwLock::new(None),
        }
    }

    /// Create an offline/static JWKS cache (for air-gapped deployments or deterministic tests).
    #[must_use]
    pub fn from_static(jwks: JwkSet) -> Self {
        let instance = Self::new("static://jwks", Duration::from_secs(3600));
        *instance.static_override.write() = Some(Arc::new(jwks));
        instance
    }

    /// Replace the static/cached JWKSet directly (e.g. from local config or test harness).
    pub fn set_static_jwks(&self, jwks: JwkSet) {
        *self.static_override.write() = Some(Arc::new(jwks));
    }

    /// Return the currently cached or static JWKSet without performing network I/O.
    pub async fn get_cached(&self) -> Option<Arc<JwkSet>> {
        if let Some(static_set) = self.static_override.read().clone() {
            return Some(static_set);
        }
        self.cache.get(&self.jwks_uri).await
    }

    /// Fetch and cache the remote JWKS document after validating `jwks_uri` with `OutboundUrlGuard`.
    pub async fn refresh_remote(
        &self,
        client: &reqwest::Client,
        url_guard: &dyn OutboundUrlGuard,
    ) -> GsResult<Arc<JwkSet>> {
        let parsed = Url::parse(&self.jwks_uri).map_err(|e| GsError::Config {
            message: format!("invalid jwks_uri '{}': {e}", self.jwks_uri),
        })?;
        url_guard.validate_url(&parsed)?;

        let resp = client
            .get(parsed)
            .send()
            .await
            .map_err(|e| GsError::ExternalService {
                message: format!("failed to fetch JWKS: {e}"),
            })?;
        if !resp.status().is_success() {
            return Err(GsError::ExternalService {
                message: format!("JWKS endpoint returned HTTP {}", resp.status()),
            });
        }
        let body = resp.text().await.map_err(|e| GsError::ExternalService {
            message: format!("failed to read JWKS response body: {e}"),
        })?;
        let jwks: JwkSet = serde_json::from_str(&body).map_err(|e| GsError::ExternalService {
            message: format!("invalid JWKS JSON document: {e}"),
        })?;
        let arc = Arc::new(jwks);
        self.cache
            .insert(self.jwks_uri.clone(), Arc::clone(&arc))
            .await;
        Ok(arc)
    }

    /// Locate a [`Jwk`] matching `kid` (or single unambiguous key when `kid` is absent) and convert to [`DecodingKey`].
    pub async fn decoding_key_for(&self, kid: Option<&str>) -> GsResult<DecodingKey> {
        let jwks = self
            .get_cached()
            .await
            .ok_or_else(|| GsError::Unauthorized {
                message: "OIDC JWKS key set is not loaded".to_owned(),
            })?;
        let jwk = select_jwk(&jwks, kid)?;
        DecodingKey::from_jwk(jwk).map_err(|e| GsError::Unauthorized {
            message: format!("failed to construct decoding key from JWK: {e}"),
        })
    }
}

fn select_jwk<'a>(jwks: &'a JwkSet, kid: Option<&str>) -> GsResult<&'a Jwk> {
    if let Some(target_kid) = kid {
        jwks.find(target_kid).ok_or_else(|| GsError::Unauthorized {
            message: format!("no JWK found for kid '{target_kid}'"),
        })
    } else if jwks.keys.len() == 1 {
        Ok(&jwks.keys[0])
    } else {
        Err(GsError::Unauthorized {
            message: "JWT header missing 'kid' and JWKS contains multiple keys".to_owned(),
        })
    }
}

/// Resource-server [`AuthProvider`] validating external OIDC Bearer JWTs against [`JwksCache`] (`AUTH-10`).
#[derive(Clone)]
pub struct OidcBearerAuthProvider {
    config: OidcConfig,
    jwks: Arc<JwksCache>,
    http_client: Option<reqwest::Client>,
    url_guard: Option<Arc<dyn OutboundUrlGuard>>,
}

impl std::fmt::Debug for OidcBearerAuthProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OidcBearerAuthProvider")
            .field("issuer", &self.config.issuer)
            .field("jwks_uri", &self.config.jwks_uri)
            .field("has_remote_refresh", &self.http_client.is_some())
            .finish()
    }
}

impl OidcBearerAuthProvider {
    /// Construct an OIDC Bearer verifier with a JWKS cache.
    #[must_use]
    pub fn new(config: OidcConfig, jwks: Arc<JwksCache>) -> Self {
        Self {
            config,
            jwks,
            http_client: None,
            url_guard: None,
        }
    }

    /// Attach an HTTP client and [`OutboundUrlGuard`] so cache misses auto-refresh JWKS safely.
    #[must_use]
    pub fn with_remote_refresh(
        mut self,
        client: reqwest::Client,
        url_guard: Arc<dyn OutboundUrlGuard>,
    ) -> Self {
        self.http_client = Some(client);
        self.url_guard = Some(url_guard);
        self
    }

    /// Verify a raw OIDC Bearer JWT and extract mapped roles/groups into [`SecurityPrincipal`].
    pub async fn verify_bearer_jwt(&self, raw_jwt: &str) -> GsResult<SecurityPrincipal> {
        let header = jsonwebtoken::decode_header(raw_jwt).map_err(|e| GsError::Unauthorized {
            message: format!("invalid OIDC JWT header: {e}"),
        })?;

        let alg_str = algorithm_name(header.alg);
        if !self
            .config
            .allowed_algorithms
            .iter()
            .any(|a| a.eq_ignore_ascii_case(alg_str))
        {
            return Err(GsError::Unauthorized {
                message: format!("OIDC JWT algorithm '{alg_str}' is not permitted"),
            });
        }

        let decoding_key = match self.jwks.decoding_key_for(header.kid.as_deref()).await {
            Ok(k) => k,
            Err(first_err) => {
                if let (Some(client), Some(guard)) = (&self.http_client, &self.url_guard) {
                    let _ = self.jwks.refresh_remote(client, guard.as_ref()).await?;
                    self.jwks.decoding_key_for(header.kid.as_deref()).await?
                } else {
                    return Err(first_err);
                }
            }
        };

        let mut validation = Validation::new(header.alg);
        validation.set_issuer(&[&self.config.issuer]);
        if !self.config.allowed_audiences.is_empty() {
            validation.set_audience(&self.config.allowed_audiences);
        } else {
            validation.validate_aud = false;
        }
        validation.validate_exp = true;
        validation.validate_nbf = true;
        validation.leeway = self.config.leeway_secs;

        let token_data = jsonwebtoken::decode::<Value>(raw_jwt, &decoding_key, &validation)
            .map_err(|e| GsError::Unauthorized {
                message: format!("OIDC JWT validation failed: {e}"),
            })?;

        let claims = token_data.claims;
        let username = extract_string_claim(&claims, &self.config.username_claim)
            .or_else(|| extract_string_claim(&claims, "email"))
            .or_else(|| extract_string_claim(&claims, "sub"))
            .ok_or_else(|| GsError::Unauthorized {
                message: "OIDC JWT missing subject/username claim".to_owned(),
            })?;

        let mut roles = BTreeSet::new();
        roles.insert(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());
        for raw_role in extract_string_list_by_path(&claims, &self.config.role_claim_path) {
            if let Some(mapped) = self.config.role_mapping.get(&raw_role) {
                roles.insert(mapped.clone());
            } else {
                roles.insert(raw_role);
            }
        }

        let mut groups = BTreeSet::new();
        if let Some(group_path) = &self.config.groups_claim_path {
            for g in extract_string_list_by_path(&claims, group_path) {
                if let Some(mapped) = self.config.role_mapping.get(&g) {
                    roles.insert(mapped.clone());
                }
                groups.insert(g);
            }
        }

        let mut attributes = BTreeMap::new();
        if let Some(sub) = extract_string_claim(&claims, "sub") {
            attributes.insert("oidc_sub".to_owned(), Value::String(sub));
        }
        attributes.insert(
            "oidc_iss".to_owned(),
            Value::String(self.config.issuer.clone()),
        );

        Ok(SecurityPrincipal {
            user_id: None,
            username,
            roles,
            groups,
            workspace_admin_of: BTreeSet::new(),
            attributes,
            auth_method: AuthMethod::Oidc,
        })
    }
}

#[async_trait]
impl AuthProvider for OidcBearerAuthProvider {
    fn name(&self) -> &'static str {
        "oidc_bearer"
    }

    async fn authenticate(
        &self,
        headers: &HeaderMap,
        _query_string: Option<&str>,
    ) -> GsResult<Option<SecurityPrincipal>> {
        let Some(token) = extract_bearer_token(headers) else {
            return Ok(None);
        };
        if token.matches('.').count() != 2 {
            return Ok(None);
        }
        let principal = self.verify_bearer_jwt(token).await?;
        Ok(Some(principal))
    }
}

fn algorithm_name(alg: Algorithm) -> &'static str {
    match alg {
        Algorithm::HS256 => "HS256",
        Algorithm::HS384 => "HS384",
        Algorithm::HS512 => "HS512",
        Algorithm::ES256 => "ES256",
        Algorithm::ES384 => "ES384",
        Algorithm::RS256 => "RS256",
        Algorithm::RS384 => "RS384",
        Algorithm::RS512 => "RS512",
        Algorithm::PS256 => "PS256",
        Algorithm::PS384 => "PS384",
        Algorithm::PS512 => "PS512",
        Algorithm::EdDSA => "EdDSA",
    }
}

fn extract_string_claim(claims: &Value, key: &str) -> Option<String> {
    resolve_dotted_path(claims, key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn extract_string_list_by_path(claims: &Value, path: &str) -> Vec<String> {
    let Some(val) = resolve_dotted_path(claims, path) else {
        return Vec::new();
    };
    match val {
        Value::Array(items) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
            .map(ToOwned::to_owned)
            .collect(),
        Value::String(s) => s
            .split([',', ' '])
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

fn resolve_dotted_path<'a>(root: &'a Value, dotted: &str) -> Option<&'a Value> {
    let mut cur = root;
    for seg in dotted.split('.').filter(|s| !s.is_empty()) {
        cur = cur.get(seg)?;
    }
    Some(cur)
}
