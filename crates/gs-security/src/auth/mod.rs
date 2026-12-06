//! Dual-posture authentication subsystem (`AUTH-01`..`AUTH-16`, `B3`, `R14`).
//!
//! Combines:
//! - `DesktopLocal` mode: CSPRNG session token passed via stdin/IPC (header-only, NEVER URL query)
//!   + strict `Host`/`Origin` anti-CSRF & anti-DNS-rebinding guard + read-only OGC loopback access.
//! - `ServerHeadless` mode: Zero-trust configurable `AuthChain` over Argon2id local users,
//!   JWT Bearer (with key rotation, refresh rotation, revocation), scoped API Keys,
//!   HTTP Basic, OIDC PKCE + JWKS Bearer, and trusted reverse-proxy headers.

pub mod apikey;
pub mod basic;
pub mod desktop_guard;
pub mod jwt;
pub mod oidc;
pub mod password;
pub mod proxy;
pub mod users;

pub use apikey::{
    ApiKeyAuthProvider, ApiKeyRecord, ApiKeyStore, CreateApiKeyRequest, API_KEY_HEADER,
    URL_AUTHKEY_PARAM,
};
pub use basic::HttpBasicAuthProvider;
pub use desktop_guard::{
    classify_endpoint, EndpointKind, HostOriginConfig, HostOriginGuard, HostOriginLayer,
    HostOriginService, HostOriginVerdict, OgcCorsConfig,
};
pub use jwt::{
    CookieSameSite, CsrfTokenManager, JwtBearerAuthProvider, JwtClaims, JwtConfig, JwtKeyEntry,
    JwtKeyRing, JwtService, JwtTokenType, SessionCookiePolicy, TokenPair, TokenRevocationList,
};
pub use oidc::{
    compute_pkce_s256, JwksCache, OidcBearerAuthProvider, OidcConfig, OidcPkceFlow, PkceAuthRequest,
};
pub use password::{
    generate_bootstrap_admin_password, generate_default_bootstrap_admin_password,
    is_known_weak_password, PasswordHasher, PasswordPolicy, DEFAULT_BOOTSTRAP_PASSWORD_LEN,
    MIN_BOOTSTRAP_PASSWORD_LEN,
};
pub use proxy::{TrustedProxyAuthProvider, TrustedProxyConfig};
pub use users::{
    BootstrapAdminResult, BruteForceConfig, BruteForceProtector, BruteForceStatus, LocalUserStore,
    UserRecord,
};

use crate::auth::desktop_guard::error_to_problem_response;
use crate::auth::jwt::extract_bearer_token;
use crate::AuthProvider;
use async_trait::async_trait;
use axum::body::Body;
use axum::response::{IntoResponse, Response};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use futures::future::BoxFuture;
use gs_kernel::{GsError, GsResult, RuntimeMode, SecretString, SecurityPrincipal};
use http::{HeaderMap, Method, Request, Uri};
use rand::rngs::OsRng;
use rand::RngCore;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::task::{Context, Poll};
use subtle::ConstantTimeEq;
use tower::{Layer, Service};

/// Dedicated header for Desktop session tokens (in addition to `Authorization: Bearer <token>`).
pub const DESKTOP_SESSION_HEADER: &str = "x-gs-session-token";

/// Generate a 256-bit cryptographically random DesktopLocal session token (`AUTH-13`, `B3`).
#[must_use]
pub fn generate_desktop_session_token() -> SecretString {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    SecretString::new(format!("gs_dt_{}", URL_SAFE_NO_PAD.encode(bytes)))
}

/// [`AuthProvider`] validating the `DesktopLocal` session token (`B3`, `AUTH-13`).
///
/// Security invariants:
/// - Reads the session token **exclusively** from `Authorization: Bearer <token>` or `X-GS-Session-Token`.
/// - **NEVER** accepts tokens from URL query parameters; explicitly errors if the session token
///   or a `token`/`session_token` query parameter is passed in the URL!
/// - Constant-time equality comparison via `subtle::ConstantTimeEq`.
#[derive(Debug, Clone)]
pub struct DesktopSessionAuthProvider {
    expected_token: SecretString,
    /// When LAN sharing (`0.0.0.0`) is enabled, desktop session bypass can be disabled (`DSK-11`).
    enabled: bool,
}

impl DesktopSessionAuthProvider {
    #[must_use]
    pub fn new(expected_token: SecretString) -> Self {
        Self {
            expected_token,
            enabled: true,
        }
    }

    /// Create a provider whose status tracks whether LAN sharing has disabled local-session auth.
    #[must_use]
    pub fn with_enabled(expected_token: SecretString, enabled: bool) -> Self {
        Self {
            expected_token,
            enabled,
        }
    }
}

#[async_trait]
impl AuthProvider for DesktopSessionAuthProvider {
    fn name(&self) -> &'static str {
        "desktop_session_token"
    }

    async fn authenticate(
        &self,
        headers: &HeaderMap,
        query_string: Option<&str>,
    ) -> GsResult<Option<SecurityPrincipal>> {
        // Hard B3 defense: reject any attempt to supply a desktop session token in the URL query!
        if let Some(q) = query_string {
            for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
                let eq_secret: bool = v
                    .as_bytes()
                    .ct_eq(self.expected_token.expose_secret().as_bytes())
                    .into();
                if eq_secret
                    || k.eq_ignore_ascii_case("token")
                    || k.eq_ignore_ascii_case("session_token")
                {
                    return Err(GsError::Security {
                        message: "desktop session token must NEVER be passed in URL query string; use Authorization or X-GS-Session-Token header".to_owned(),
                    });
                }
            }
        }

        if !self.enabled {
            return Ok(None);
        }

        let candidate = if let Some(hdr) = headers.get(DESKTOP_SESSION_HEADER) {
            let s = hdr.to_str().map_err(|_| GsError::Unauthorized {
                message: "invalid X-GS-Session-Token header encoding".to_owned(),
            })?;
            Some(s.trim())
        } else {
            // Do not hijack 3-part JWT tokens if another provider follows in the chain.
            extract_bearer_token(headers).filter(|&bearer| bearer.matches('.').count() != 2)
        };

        let Some(token) = candidate else {
            return Ok(None);
        };

        let expected = self.expected_token.expose_secret();
        let matched: bool = token.as_bytes().ct_eq(expected.as_bytes()).into();
        if matched && !expected.is_empty() {
            Ok(Some(SecurityPrincipal::desktop_local()))
        } else {
            Err(GsError::Unauthorized {
                message: "invalid desktop session token".to_owned(),
            })
        }
    }
}

/// Posture configuration for [`AuthChain`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthChainConfig {
    pub mode: RuntimeMode,
    /// When `true` in `DesktopLocal` (`0.0.0.0` binding), forces authentication even on read-only OGC (`DSK-11`).
    pub lan_sharing_enabled: bool,
    /// Whether unauthenticated OGC read-only requests are permitted in `ServerHeadless` mode.
    pub allow_anonymous_ogc_read: bool,
}

impl AuthChainConfig {
    #[must_use]
    pub const fn desktop_local() -> Self {
        Self {
            mode: RuntimeMode::DesktopLocal,
            lan_sharing_enabled: false,
            allow_anonymous_ogc_read: true,
        }
    }

    #[must_use]
    pub const fn server_headless(allow_anonymous_ogc_read: bool) -> Self {
        Self {
            mode: RuntimeMode::ServerHeadless,
            lan_sharing_enabled: false,
            allow_anonymous_ogc_read,
        }
    }
}

/// Configurable ordered authentication chain supporting dual-posture security (`AUTH-01`, `B3`).
pub struct AuthChain {
    config: AuthChainConfig,
    providers: Vec<Arc<dyn AuthProvider>>,
    trusted_proxy: Option<TrustedProxyAuthProvider>,
}

impl std::fmt::Debug for AuthChain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let provider_names: Vec<&'static str> = self.providers.iter().map(|p| p.name()).collect();
        f.debug_struct("AuthChain")
            .field("config", &self.config)
            .field("providers", &provider_names)
            .field("has_trusted_proxy", &self.trusted_proxy.is_some())
            .finish()
    }
}

impl AuthChain {
    #[must_use]
    pub fn new(config: AuthChainConfig) -> Self {
        Self {
            config,
            providers: Vec::new(),
            trusted_proxy: None,
        }
    }

    /// Append an [`AuthProvider`] to the ordered evaluation chain (`AUTH-01`).
    #[must_use]
    pub fn with_provider(mut self, provider: Arc<dyn AuthProvider>) -> Self {
        self.providers.push(provider);
        self
    }

    /// Configure an optional trusted reverse-proxy identity header provider (`AUTH-12`).
    #[must_use]
    pub fn with_trusted_proxy(mut self, proxy: TrustedProxyAuthProvider) -> Self {
        self.trusted_proxy = Some(proxy);
        self
    }

    /// Convenience constructor for `DesktopLocal` mode: header-only desktop session token.
    #[must_use]
    pub fn desktop_local(session_token: SecretString) -> Self {
        Self::new(AuthChainConfig::desktop_local())
            .with_provider(Arc::new(DesktopSessionAuthProvider::new(session_token)))
    }

    #[must_use]
    pub fn config(&self) -> &AuthChainConfig {
        &self.config
    }

    /// Evaluate the ordered provider chain for a request and enforce endpoint auth posture.
    pub async fn authenticate_request(
        &self,
        peer_ip: IpAddr,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
    ) -> GsResult<SecurityPrincipal> {
        let endpoint = classify_endpoint(method, uri.path(), uri.query());
        let query = uri.query();

        // 1. Trusted proxy header authentication (strictly gated by peer IP CIDR).
        if let Some(ref proxy) = self.trusted_proxy {
            if let Some(principal) = proxy.authenticate_from_peer(peer_ip, headers)? {
                return Ok(principal);
            }
        }

        // 2. Ordered AuthProvider chain.
        for provider in &self.providers {
            if let Some(principal) = provider.authenticate(headers, query).await? {
                return Ok(principal);
            }
        }

        // 3. No credentials presented — apply dual-posture anonymous policy.
        match endpoint {
            EndpointKind::AdminApi => Err(GsError::Unauthorized {
                message: "authentication is always required for management API (/api/v1/*)"
                    .to_owned(),
            }),
            EndpointKind::OgcWrite => Err(GsError::Unauthorized {
                message: "authentication is required for mutating OGC operations".to_owned(),
            }),
            EndpointKind::OgcReadOnly => {
                let anon_allowed = match self.config.mode {
                    RuntimeMode::DesktopLocal => {
                        !self.config.lan_sharing_enabled && self.config.allow_anonymous_ogc_read
                    }
                    RuntimeMode::ServerHeadless => self.config.allow_anonymous_ogc_read,
                };
                if anon_allowed {
                    Ok(SecurityPrincipal::anonymous())
                } else {
                    Err(GsError::Unauthorized {
                        message: "anonymous OGC access is disabled".to_owned(),
                    })
                }
            }
            EndpointKind::HealthPublic | EndpointKind::StaticUi => {
                Ok(SecurityPrincipal::anonymous())
            }
        }
    }
}

/// Optional request extension used by callers/tests to supply the direct TCP peer IP address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientPeerIp(pub IpAddr);

/// Tower [`Layer`] combining [`HostOriginGuard`] and [`AuthChain`] (`B3`, `AUTH-01`).
///
/// Inserts `Arc<SecurityPrincipal>` and `HostOriginVerdict` into request extensions on success.
#[derive(Debug, Clone)]
pub struct AuthChainLayer {
    guard: Arc<HostOriginGuard>,
    chain: Arc<AuthChain>,
}

impl AuthChainLayer {
    #[must_use]
    pub fn new(guard: Arc<HostOriginGuard>, chain: Arc<AuthChain>) -> Self {
        Self { guard, chain }
    }
}

impl<S> Layer<S> for AuthChainLayer {
    type Service = AuthChainService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        AuthChainService {
            inner,
            guard: Arc::clone(&self.guard),
            chain: Arc::clone(&self.chain),
        }
    }
}

/// Tower [`Service`] enforcing [`HostOriginGuard`] followed by [`AuthChain`].
#[derive(Debug, Clone)]
pub struct AuthChainService<S> {
    inner: S,
    guard: Arc<HostOriginGuard>,
    chain: Arc<AuthChain>,
}

impl<S> Service<Request<Body>> for AuthChainService<S>
where
    S: Service<Request<Body>, Response = Response> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future = BoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut req: Request<Body>) -> Self::Future {
        let guard = Arc::clone(&self.guard);
        let chain = Arc::clone(&self.chain);
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);

        Box::pin(async move {
            let verdict = match guard.validate_request(req.method(), req.uri(), req.headers()) {
                Ok(v) => v,
                Err(err) => return Ok(error_to_problem_response(&err)),
            };

            // Handle allowed OGC CORS preflight without requiring credentials (browsers omit Authorization on preflight).
            if matches!(
                verdict.endpoint_kind,
                EndpointKind::OgcReadOnly | EndpointKind::OgcWrite
            ) && *req.method() == Method::OPTIONS
                && req.headers().contains_key("access-control-request-method")
            {
                let Some(allow_origin) = verdict.cors_allow_origin else {
                    return Ok(error_to_problem_response(&GsError::Security {
                        message: "CORS preflight rejected by OGC CORS policy".to_owned(),
                    }));
                };
                let mut resp = http::StatusCode::NO_CONTENT.into_response();
                desktop_guard::apply_ogc_cors_headers(
                    resp.headers_mut(),
                    &allow_origin,
                    &guard.config().ogc_cors,
                );
                return Ok(resp);
            }

            let peer_ip = req
                .extensions()
                .get::<ClientPeerIp>()
                .map(|c| c.0)
                .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));

            let principal = match chain
                .authenticate_request(peer_ip, req.method(), req.uri(), req.headers())
                .await
            {
                Ok(p) => p,
                Err(err) => return Ok(error_to_problem_response(&err)),
            };

            let endpoint_kind = verdict.endpoint_kind;
            let cors_origin = verdict.cors_allow_origin.clone();
            req.extensions_mut().insert(verdict);
            req.extensions_mut().insert(Arc::new(principal));

            let mut resp = inner.call(req).await?;
            if endpoint_kind == EndpointKind::AdminApi {
                resp.headers_mut()
                    .remove(http::header::ACCESS_CONTROL_ALLOW_ORIGIN);
                resp.headers_mut()
                    .remove(http::header::ACCESS_CONTROL_ALLOW_CREDENTIALS);
                resp.headers_mut()
                    .remove(http::header::ACCESS_CONTROL_ALLOW_METHODS);
                resp.headers_mut()
                    .remove(http::header::ACCESS_CONTROL_ALLOW_HEADERS);
            } else if let Some(ref origin) = cors_origin {
                desktop_guard::apply_ogc_cors_headers(
                    resp.headers_mut(),
                    origin,
                    &guard.config().ogc_cors,
                );
            }
            Ok(resp)
        })
    }
}
