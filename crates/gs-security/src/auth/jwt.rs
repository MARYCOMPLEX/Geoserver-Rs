//! JWT issuance, verification, refresh rotation, key rotation, revocation,
//! and cookie/CSRF helpers (`AUTH-05`, `AUTH-06`, `AUTH-15`).
//!
//! Clean-room implementation based on RFC 7519 (JWT) and RFC 6750 (Bearer Token Usage).

use crate::AuthProvider;
use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, Duration, Utc};
use dashmap::DashMap;
use gs_kernel::{
    AuthMethod, GsError, GsResult, SecretBytes, SecretString, SecurityPrincipal, UserId,
    WorkspaceId,
};
use http::HeaderMap;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use parking_lot::RwLock;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;
use subtle::ConstantTimeEq;
use uuid::Uuid;

/// Token purpose discriminator preventing refresh tokens from being used as access tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JwtTokenType {
    Access,
    Refresh,
}

/// Standard and GeoServer-RS JWT claims payload (`AUTH-06`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JwtClaims {
    pub sub: String,
    pub jti: String,
    pub iss: String,
    pub aud: String,
    pub iat: i64,
    pub nbf: i64,
    pub exp: i64,
    pub token_type: JwtTokenType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<UserId>,
    pub username: String,
    #[serde(default)]
    pub roles: BTreeSet<String>,
    #[serde(default)]
    pub groups: BTreeSet<String>,
    #[serde(default)]
    pub workspace_admin_of: BTreeSet<WorkspaceId>,
}

/// Issued access + refresh JWT pair (`AUTH-06`).
#[derive(Debug, Clone)]
pub struct TokenPair {
    pub access_token: SecretString,
    pub refresh_token: SecretString,
    pub access_jti: String,
    pub refresh_jti: String,
    pub access_expires_at: DateTime<Utc>,
    pub refresh_expires_at: DateTime<Utc>,
}

/// Configuration for [`JwtService`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JwtConfig {
    pub issuer: String,
    pub audience: String,
    /// Access token lifetime in seconds (default: 15 minutes).
    pub access_ttl_secs: i64,
    /// Refresh token lifetime in seconds (default: 7 days).
    pub refresh_ttl_secs: i64,
    /// Clock skew leeway in seconds (default: 30 seconds).
    pub leeway_secs: u64,
}

impl Default for JwtConfig {
    fn default() -> Self {
        Self {
            issuer: "geoserver-rs".to_owned(),
            audience: "geoserver-rs-api".to_owned(),
            access_ttl_secs: 900,
            refresh_ttl_secs: 604_800,
            leeway_secs: 30,
        }
    }
}

/// Single key entry in [`JwtKeyRing`], redacting raw key material in `Debug`.
#[derive(Clone)]
pub struct JwtKeyEntry {
    pub kid: String,
    pub algorithm: Algorithm,
    encoding: Option<EncodingKey>,
    decoding: DecodingKey,
}

impl fmt::Debug for JwtKeyEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JwtKeyEntry")
            .field("kid", &self.kid)
            .field("algorithm", &self.algorithm)
            .field("can_sign", &self.encoding.is_some())
            .finish()
    }
}

impl JwtKeyEntry {
    /// Construct an HS256 symmetric signing & verification key (requires >= 32 bytes).
    pub fn hs256(kid: impl Into<String>, secret: &SecretBytes) -> GsResult<Self> {
        let bytes = secret.expose_secret();
        if bytes.len() < 32 {
            return Err(GsError::Config {
                message: "HS256 JWT signing secret must be at least 32 bytes (256 bits)".to_owned(),
            });
        }
        Ok(Self {
            kid: kid.into(),
            algorithm: Algorithm::HS256,
            encoding: Some(EncodingKey::from_secret(bytes)),
            decoding: DecodingKey::from_secret(bytes),
        })
    }

    /// Construct an RS256 asymmetric key pair from PEM documents.
    pub fn rs256_pem(
        kid: impl Into<String>,
        private_pem: &[u8],
        public_pem: &[u8],
    ) -> GsResult<Self> {
        let encoding = EncodingKey::from_rsa_pem(private_pem).map_err(|e| GsError::Crypto {
            message: format!("invalid RS256 private PEM: {e}"),
        })?;
        let decoding = DecodingKey::from_rsa_pem(public_pem).map_err(|e| GsError::Crypto {
            message: format!("invalid RS256 public PEM: {e}"),
        })?;
        Ok(Self {
            kid: kid.into(),
            algorithm: Algorithm::RS256,
            encoding: Some(encoding),
            decoding,
        })
    }

    /// Construct an ES256 asymmetric key pair from PEM documents.
    pub fn es256_pem(
        kid: impl Into<String>,
        private_pem: &[u8],
        public_pem: &[u8],
    ) -> GsResult<Self> {
        let encoding = EncodingKey::from_ec_pem(private_pem).map_err(|e| GsError::Crypto {
            message: format!("invalid ES256 private PEM: {e}"),
        })?;
        let decoding = DecodingKey::from_ec_pem(public_pem).map_err(|e| GsError::Crypto {
            message: format!("invalid ES256 public PEM: {e}"),
        })?;
        Ok(Self {
            kid: kid.into(),
            algorithm: Algorithm::ES256,
            encoding: Some(encoding),
            decoding,
        })
    }

    /// Construct a verification-only RS256 key from a public PEM.
    pub fn rs256_verify_only(kid: impl Into<String>, public_pem: &[u8]) -> GsResult<Self> {
        let decoding = DecodingKey::from_rsa_pem(public_pem).map_err(|e| GsError::Crypto {
            message: format!("invalid RS256 public PEM: {e}"),
        })?;
        Ok(Self {
            kid: kid.into(),
            algorithm: Algorithm::RS256,
            encoding: None,
            decoding,
        })
    }
}

/// Key ring supporting seamless JWT signing key rotation (`AUTH-06`).
#[derive(Debug)]
pub struct JwtKeyRing {
    inner: RwLock<JwtKeyRingState>,
}

#[derive(Debug)]
struct JwtKeyRingState {
    active_kid: String,
    keys: HashMap<String, JwtKeyEntry>,
}

impl JwtKeyRing {
    /// Create a key ring with a single initial active signing key.
    pub fn new(active: JwtKeyEntry) -> GsResult<Self> {
        if active.encoding.is_none() {
            return Err(GsError::Config {
                message: "active JWT key must have signing capability".to_owned(),
            });
        }
        let kid = active.kid.clone();
        let mut keys = HashMap::new();
        keys.insert(kid.clone(), active);
        Ok(Self {
            inner: RwLock::new(JwtKeyRingState {
                active_kid: kid,
                keys,
            }),
        })
    }

    /// Generate an ephemeral 256-bit HS256 key ring (useful for single-node dev/tests).
    #[must_use]
    pub fn generate_ephemeral_hs256(kid: impl Into<String>) -> Self {
        let mut raw = vec![0u8; 32];
        OsRng.fill_bytes(&mut raw);
        let entry = JwtKeyEntry::hs256(kid, &SecretBytes::new(raw))
            .expect("32-byte key is valid for HS256");
        Self::new(entry).expect("HS256 entry always has encoding key")
    }

    /// Rotate the active signing key while keeping previous keys available for verification.
    pub fn rotate_active_key(&self, next_key: JwtKeyEntry) -> GsResult<()> {
        if next_key.encoding.is_none() {
            return Err(GsError::Config {
                message: "new active JWT key must have signing capability".to_owned(),
            });
        }
        let mut state = self.inner.write();
        let kid = next_key.kid.clone();
        state.keys.insert(kid.clone(), next_key);
        state.active_kid = kid;
        Ok(())
    }

    /// Add an additional verification-only key.
    pub fn add_key(&self, key: JwtKeyEntry) {
        let mut state = self.inner.write();
        state.keys.insert(key.kid.clone(), key);
    }

    /// Retire a non-active key from verification.
    pub fn remove_key(&self, kid: &str) -> GsResult<()> {
        let mut state = self.inner.write();
        if state.active_kid == kid {
            return Err(GsError::Conflict {
                message: format!("cannot remove active JWT signing key '{kid}'"),
            });
        }
        state.keys.remove(kid);
        Ok(())
    }

    fn active_key(&self) -> GsResult<JwtKeyEntry> {
        let state = self.inner.read();
        state
            .keys
            .get(&state.active_kid)
            .cloned()
            .ok_or_else(|| GsError::Crypto {
                message: "active JWT signing key is missing".to_owned(),
            })
    }

    fn lookup_key(&self, kid: Option<&str>) -> GsResult<JwtKeyEntry> {
        let state = self.inner.read();
        let key_id = kid.unwrap_or(&state.active_kid);
        state
            .keys
            .get(key_id)
            .cloned()
            .ok_or_else(|| GsError::Unauthorized {
                message: format!("unknown JWT signing key id '{key_id}'"),
            })
    }
}

/// Revocation registry for logged-out JWTs and per-user session invalidation (`AUTH-15`).
#[derive(Debug, Default)]
pub struct TokenRevocationList {
    revoked_jtis: DashMap<String, DateTime<Utc>>,
    user_revoked_before: DashMap<UserId, DateTime<Utc>>,
}

impl TokenRevocationList {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Revoke an individual token ID (`jti`) until its expiration timestamp.
    pub fn revoke_jti(&self, jti: impl Into<String>, expires_at: DateTime<Utc>) {
        self.revoked_jtis.insert(jti.into(), expires_at);
    }

    /// Revoke all tokens issued for `user_id` before `cutoff` (logout all sessions).
    pub fn revoke_user_before(&self, user_id: UserId, cutoff: DateTime<Utc>) {
        self.user_revoked_before.insert(user_id, cutoff);
    }

    /// Returns `true` if `jti` or its owning `user_id` has been revoked.
    #[must_use]
    pub fn is_revoked(&self, jti: &str, user_id: Option<UserId>, issued_at: i64) -> bool {
        if self.revoked_jtis.contains_key(jti) {
            return true;
        }
        if user_id
            .and_then(|uid| self.user_revoked_before.get(&uid))
            .is_some_and(|cutoff| issued_at < cutoff.timestamp())
        {
            return true;
        }
        false
    }

    /// Remove expired `jti` entries to bound memory growth.
    pub fn prune_expired(&self, now: DateTime<Utc>) {
        self.revoked_jtis.retain(|_, exp| *exp > now);
    }
}

/// End-to-end JWT service supporting signing, verification, refresh rotation, and revocation (`AUTH-06`, `AUTH-15`).
#[derive(Debug)]
pub struct JwtService {
    config: JwtConfig,
    keyring: Arc<JwtKeyRing>,
    revocations: Arc<TokenRevocationList>,
}

impl JwtService {
    #[must_use]
    pub fn new(
        config: JwtConfig,
        keyring: Arc<JwtKeyRing>,
        revocations: Arc<TokenRevocationList>,
    ) -> Self {
        Self {
            config,
            keyring,
            revocations,
        }
    }

    #[must_use]
    pub fn config(&self) -> &JwtConfig {
        &self.config
    }

    #[must_use]
    pub fn revocations(&self) -> &Arc<TokenRevocationList> {
        &self.revocations
    }

    /// Issue a fresh access + refresh token pair for `principal`.
    pub fn issue_token_pair(&self, principal: &SecurityPrincipal) -> GsResult<TokenPair> {
        let key = self.keyring.active_key()?;
        let encoding = key.encoding.as_ref().ok_or_else(|| GsError::Crypto {
            message: "active JWT key lacks signing capability".to_owned(),
        })?;

        let now = Utc::now();
        let access_exp = now + Duration::seconds(self.config.access_ttl_secs.max(60));
        let refresh_exp = now + Duration::seconds(self.config.refresh_ttl_secs.max(300));
        let access_jti = Uuid::now_v7().to_string();
        let refresh_jti = Uuid::now_v7().to_string();
        let subject = principal
            .user_id
            .map_or_else(|| principal.username.clone(), |id| id.to_string());

        let mut roles = principal.roles.clone();
        roles.insert(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());

        let access_claims = JwtClaims {
            sub: subject.clone(),
            jti: access_jti.clone(),
            iss: self.config.issuer.clone(),
            aud: self.config.audience.clone(),
            iat: now.timestamp(),
            nbf: now.timestamp(),
            exp: access_exp.timestamp(),
            token_type: JwtTokenType::Access,
            user_id: principal.user_id,
            username: principal.username.clone(),
            roles: roles.clone(),
            groups: principal.groups.clone(),
            workspace_admin_of: principal.workspace_admin_of.clone(),
        };

        let refresh_claims = JwtClaims {
            sub: subject,
            jti: refresh_jti.clone(),
            iss: self.config.issuer.clone(),
            aud: self.config.audience.clone(),
            iat: now.timestamp(),
            nbf: now.timestamp(),
            exp: refresh_exp.timestamp(),
            token_type: JwtTokenType::Refresh,
            user_id: principal.user_id,
            username: principal.username.clone(),
            roles,
            groups: principal.groups.clone(),
            workspace_admin_of: principal.workspace_admin_of.clone(),
        };

        let mut header = Header::new(key.algorithm);
        header.kid = Some(key.kid);

        let access_jwt = jsonwebtoken::encode(&header, &access_claims, encoding).map_err(|e| {
            GsError::Crypto {
                message: format!("failed to sign access JWT: {e}"),
            }
        })?;
        let refresh_jwt =
            jsonwebtoken::encode(&header, &refresh_claims, encoding).map_err(|e| {
                GsError::Crypto {
                    message: format!("failed to sign refresh JWT: {e}"),
                }
            })?;

        Ok(TokenPair {
            access_token: SecretString::new(access_jwt),
            refresh_token: SecretString::new(refresh_jwt),
            access_jti,
            refresh_jti,
            access_expires_at: access_exp,
            refresh_expires_at: refresh_exp,
        })
    }

    /// Verify an access token and return the authenticated [`SecurityPrincipal`] and [`JwtClaims`].
    pub fn verify_access_token(&self, raw_token: &str) -> GsResult<(SecurityPrincipal, JwtClaims)> {
        let claims = self.decode_and_verify(raw_token, JwtTokenType::Access)?;
        let principal = claims_to_principal(&claims);
        Ok((principal, claims))
    }

    /// Rotate a refresh token: validates the refresh token, revokes its `jti` immediately
    /// (preventing replay), and issues a brand-new [`TokenPair`].
    pub fn refresh_tokens(
        &self,
        raw_refresh_token: &str,
    ) -> GsResult<(TokenPair, SecurityPrincipal)> {
        let claims = self.decode_and_verify(raw_refresh_token, JwtTokenType::Refresh)?;
        let exp_dt = DateTime::from_timestamp(claims.exp, 0).unwrap_or_else(Utc::now);
        // Single-use refresh token rotation.
        self.revocations.revoke_jti(&claims.jti, exp_dt);
        let principal = claims_to_principal(&claims);
        let pair = self.issue_token_pair(&principal)?;
        Ok((pair, principal))
    }

    /// Revoke a raw token (either access or refresh) on logout (`AUTH-15`).
    pub fn logout_token(&self, raw_token: &str) -> GsResult<()> {
        let header = jsonwebtoken::decode_header(raw_token).map_err(|e| GsError::Unauthorized {
            message: format!("malformed JWT header: {e}"),
        })?;
        let key = self.keyring.lookup_key(header.kid.as_deref())?;
        let mut validation = Validation::new(key.algorithm);
        validation.set_issuer(&[&self.config.issuer]);
        validation.set_audience(&[&self.config.audience]);
        validation.validate_exp = false;
        let data = jsonwebtoken::decode::<JwtClaims>(raw_token, &key.decoding, &validation)
            .map_err(|e| GsError::Unauthorized {
                message: format!("invalid JWT for logout: {e}"),
            })?;
        let exp_dt = DateTime::from_timestamp(data.claims.exp, 0).unwrap_or_else(Utc::now);
        self.revocations.revoke_jti(data.claims.jti, exp_dt);
        Ok(())
    }

    fn decode_and_verify(
        &self,
        raw_token: &str,
        expected_type: JwtTokenType,
    ) -> GsResult<JwtClaims> {
        let header = jsonwebtoken::decode_header(raw_token).map_err(|e| GsError::Unauthorized {
            message: format!("invalid JWT header: {e}"),
        })?;
        let key = self.keyring.lookup_key(header.kid.as_deref())?;
        if header.alg != key.algorithm {
            return Err(GsError::Unauthorized {
                message: "JWT algorithm mismatch with configured key".to_owned(),
            });
        }

        let mut validation = Validation::new(key.algorithm);
        validation.set_issuer(&[&self.config.issuer]);
        validation.set_audience(&[&self.config.audience]);
        validation.validate_exp = true;
        validation.validate_nbf = true;
        validation.leeway = self.config.leeway_secs;

        let token_data = jsonwebtoken::decode::<JwtClaims>(raw_token, &key.decoding, &validation)
            .map_err(|e| GsError::Unauthorized {
            message: format!("JWT verification failed: {e}"),
        })?;

        let claims = token_data.claims;
        if claims.token_type != expected_type {
            return Err(GsError::Unauthorized {
                message: "unexpected JWT token type".to_owned(),
            });
        }
        if self
            .revocations
            .is_revoked(&claims.jti, claims.user_id, claims.iat)
        {
            return Err(GsError::Unauthorized {
                message: "JWT has been revoked".to_owned(),
            });
        }
        Ok(claims)
    }
}

fn claims_to_principal(claims: &JwtClaims) -> SecurityPrincipal {
    let mut roles = claims.roles.clone();
    roles.insert(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());
    let mut attributes = BTreeMap::new();
    attributes.insert(
        "jwt_jti".to_owned(),
        serde_json::Value::String(claims.jti.clone()),
    );
    SecurityPrincipal {
        user_id: claims.user_id,
        username: claims.username.clone(),
        roles,
        groups: claims.groups.clone(),
        workspace_admin_of: claims.workspace_admin_of.clone(),
        attributes,
        auth_method: AuthMethod::JwtBearer,
    }
}

/// [`AuthProvider`] verifying local `Authorization: Bearer <jwt>` tokens (`AUTH-06`).
#[derive(Debug, Clone)]
pub struct JwtBearerAuthProvider {
    service: Arc<JwtService>,
}

impl JwtBearerAuthProvider {
    #[must_use]
    pub fn new(service: Arc<JwtService>) -> Self {
        Self { service }
    }
}

#[async_trait]
impl AuthProvider for JwtBearerAuthProvider {
    fn name(&self) -> &'static str {
        "jwt_bearer"
    }

    async fn authenticate(
        &self,
        headers: &HeaderMap,
        _query_string: Option<&str>,
    ) -> GsResult<Option<SecurityPrincipal>> {
        let Some(token) = extract_bearer_token(headers) else {
            return Ok(None);
        };
        // Only handle tokens formatted as 3-part JWS (`header.payload.sig`).
        // Opaque desktop session tokens do not have two dots.
        if token.matches('.').count() != 2 {
            return Ok(None);
        }
        let (principal, _) = self.service.verify_access_token(token)?;
        Ok(Some(principal))
    }
}

/// Extract the token portion from `Authorization: Bearer <token>`.
pub(crate) fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    let raw = headers.get(http::header::AUTHORIZATION)?.to_str().ok()?;
    let trimmed = raw.trim();
    let prefix = trimmed.get(..7)?;
    if !prefix.eq_ignore_ascii_case("bearer ") {
        return None;
    }
    let token = trimmed[7..].trim();
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

/// SameSite attribute for session cookies (`AUTH-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CookieSameSite {
    Strict,
    Lax,
}

/// Hardened session cookie builder (`AUTH-05`: `HttpOnly`, `SameSite`, optional `Secure`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionCookiePolicy {
    pub cookie_name: String,
    pub path: String,
    pub same_site: CookieSameSite,
    pub secure: bool,
    pub max_age_secs: i64,
}

impl Default for SessionCookiePolicy {
    fn default() -> Self {
        Self {
            cookie_name: "gs_session".to_owned(),
            path: "/api/v1".to_owned(),
            same_site: CookieSameSite::Strict,
            secure: true,
            max_age_secs: 900,
        }
    }
}

impl SessionCookiePolicy {
    /// Format a hardened `Set-Cookie` header value with `HttpOnly` and `SameSite`.
    #[must_use]
    pub fn format_set_cookie(&self, value: &str) -> String {
        let same_site = match self.same_site {
            CookieSameSite::Strict => "Strict",
            CookieSameSite::Lax => "Lax",
        };
        let secure_flag = if self.secure { "; Secure" } else { "" };
        format!(
            "{}={}; Path={}; Max-Age={}; HttpOnly; SameSite={}{}",
            self.cookie_name,
            value,
            self.path,
            self.max_age_secs.max(0),
            same_site,
            secure_flag
        )
    }

    /// Format a cookie clearing `Set-Cookie` header for logout.
    #[must_use]
    pub fn format_clear_cookie(&self) -> String {
        let same_site = match self.same_site {
            CookieSameSite::Strict => "Strict",
            CookieSameSite::Lax => "Lax",
        };
        let secure_flag = if self.secure { "; Secure" } else { "" };
        format!(
            "{}=; Path={}; Max-Age=0; HttpOnly; SameSite={}{}",
            self.cookie_name, self.path, same_site, secure_flag
        )
    }
}

/// Stateless session-bound CSRF token generator & constant-time verifier (`AUTH-05`).
#[derive(Debug, Clone)]
pub struct CsrfTokenManager {
    secret: SecretBytes,
}

impl CsrfTokenManager {
    /// Create a CSRF token manager with a >= 32-byte secret key.
    pub fn new(secret: SecretBytes) -> GsResult<Self> {
        if secret.expose_secret().len() < 32 {
            return Err(GsError::Config {
                message: "CSRF secret must be at least 32 bytes".to_owned(),
            });
        }
        Ok(Self { secret })
    }

    /// Generate an ephemeral 256-bit CSRF secret.
    #[must_use]
    pub fn generate_ephemeral() -> Self {
        let mut raw = vec![0u8; 32];
        OsRng.fill_bytes(&mut raw);
        Self {
            secret: SecretBytes::new(raw),
        }
    }

    /// Issue a CSRF token bound to `session_id`.
    #[must_use]
    pub fn issue(&self, session_id: &str) -> String {
        let mut nonce = [0u8; 16];
        OsRng.fill_bytes(&mut nonce);
        let nonce_b64 = URL_SAFE_NO_PAD.encode(nonce);
        let mac = self.compute_mac(session_id, &nonce_b64);
        format!("{nonce_b64}.{mac}")
    }

    /// Constant-time verify that `token` is valid for `session_id`.
    #[must_use]
    pub fn verify(&self, session_id: &str, token: &str) -> bool {
        let Some((nonce_b64, provided_mac)) = token.split_once('.') else {
            return false;
        };
        if nonce_b64.is_empty() || provided_mac.is_empty() {
            return false;
        }
        let expected_mac = self.compute_mac(session_id, nonce_b64);
        provided_mac
            .as_bytes()
            .ct_eq(expected_mac.as_bytes())
            .into()
    }

    fn compute_mac(&self, session_id: &str, nonce: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.secret.expose_secret());
        hasher.update(b":csrf:");
        hasher.update(session_id.as_bytes());
        hasher.update(b":");
        hasher.update(nonce.as_bytes());
        URL_SAFE_NO_PAD.encode(hasher.finalize())
    }
}
