//! Explicit immutable [`RequestContext`] replacing ThreadLocal state (`KRN-01`..`KRN-05`).
//!
//! Includes `CancellationToken` + `DropGuard` integration so dropping a client HTTP
//! response future automatically cancels downstream SQL queries and Rayon render tasks.

use crate::error::{GsError, GsResult};
use crate::ids::{LayerId, UserId, WorkspaceId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use tokio_util::sync::{CancellationToken, DropGuard};
use uuid::Uuid;

/// Runtime topology mode (`KRN-02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeMode {
    /// Local engine supervised as a child process by the Tauri desktop shell.
    /// OGC read-only endpoints may be unauthenticated on loopback (with Host check);
    /// management APIs ALWAYS require the session bearer token handed over stdin.
    DesktopLocal,
    /// Headless standalone server or horizontally scaled cluster node.
    ServerHeadless,
}

impl Default for RuntimeMode {
    fn default() -> Self {
        Self::ServerHeadless
    }
}

/// OGC virtual service routing scope extracted by `VirtualServiceMiddleware` (`KRN-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VirtualServiceScope {
    /// Global service endpoint (`/geoserver/wms`, `/geoserver/ogc/...`).
    #[default]
    Global,
    /// Workspace-scoped virtual service (`/geoserver/{workspace}/wms`).
    Workspace { workspace_id: WorkspaceId },
    /// Layer-scoped virtual service (`/geoserver/{workspace}/{layer}/wms`).
    Layer {
        workspace_id: WorkspaceId,
        layer_id: LayerId,
    },
}

impl VirtualServiceScope {
    /// Return the scoped [`WorkspaceId`], if any.
    #[must_use]
    pub const fn workspace_id(&self) -> Option<WorkspaceId> {
        match *self {
            Self::Global => None,
            Self::Workspace { workspace_id } | Self::Layer { workspace_id, .. } => {
                Some(workspace_id)
            }
        }
    }

    /// Return the scoped [`LayerId`], if any.
    #[must_use]
    pub const fn layer_id(&self) -> Option<LayerId> {
        match *self {
            Self::Layer { layer_id, .. } => Some(layer_id),
            _ => None,
        }
    }
}

/// Authentication mechanism used to establish a [`SecurityPrincipal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    #[default]
    Anonymous,
    DesktopSessionToken,
    JwtBearer,
    ApiKeyHeader,
    ApiKeyQuery,
    HttpBasic,
    Oidc,
    ProxyHeader,
    SystemInternal,
}

/// Authenticated (or anonymous) caller identity, roles, and attributes (`KRN-04`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecurityPrincipal {
    pub user_id: Option<UserId>,
    pub username: String,
    pub roles: BTreeSet<String>,
    pub groups: BTreeSet<String>,
    pub workspace_admin_of: BTreeSet<WorkspaceId>,
    pub attributes: BTreeMap<String, Value>,
    pub auth_method: AuthMethod,
}

impl SecurityPrincipal {
    /// Standard system administrator role name.
    pub const ROLE_ADMIN: &'static str = "ROLE_ADMINISTRATOR";
    /// Standard anonymous caller role name.
    pub const ROLE_ANONYMOUS: &'static str = "ROLE_ANONYMOUS";
    /// Standard authenticated caller role name.
    pub const ROLE_AUTHENTICATED: &'static str = "ROLE_AUTHENTICATED";

    /// Construct an unauthenticated anonymous principal.
    #[must_use]
    pub fn anonymous() -> Self {
        let mut roles = BTreeSet::new();
        roles.insert(Self::ROLE_ANONYMOUS.to_owned());
        Self {
            user_id: None,
            username: "anonymous".to_owned(),
            roles,
            groups: BTreeSet::new(),
            workspace_admin_of: BTreeSet::new(),
            attributes: BTreeMap::new(),
            auth_method: AuthMethod::Anonymous,
        }
    }

    /// Construct an internal system superuser principal (for background jobs / startup / migrations).
    #[must_use]
    pub fn system() -> Self {
        let mut roles = BTreeSet::new();
        roles.insert(Self::ROLE_ADMIN.to_owned());
        roles.insert(Self::ROLE_AUTHENTICATED.to_owned());
        Self {
            user_id: None,
            username: "system".to_owned(),
            roles,
            groups: BTreeSet::new(),
            workspace_admin_of: BTreeSet::new(),
            attributes: BTreeMap::new(),
            auth_method: AuthMethod::SystemInternal,
        }
    }

    /// Construct an authenticated desktop local session principal.
    #[must_use]
    pub fn desktop_local() -> Self {
        let mut roles = BTreeSet::new();
        roles.insert(Self::ROLE_ADMIN.to_owned());
        roles.insert(Self::ROLE_AUTHENTICATED.to_owned());
        Self {
            user_id: None,
            username: "desktop-local".to_owned(),
            roles,
            groups: BTreeSet::new(),
            workspace_admin_of: BTreeSet::new(),
            attributes: BTreeMap::new(),
            auth_method: AuthMethod::DesktopSessionToken,
        }
    }

    /// Returns true if the caller is anonymous.
    #[must_use]
    pub fn is_anonymous(&self) -> bool {
        self.auth_method == AuthMethod::Anonymous
    }

    /// Returns true if the caller holds the global administrator role.
    #[must_use]
    pub fn is_admin(&self) -> bool {
        self.roles.contains(Self::ROLE_ADMIN)
    }

    /// Returns true if the caller holds the given role name.
    #[must_use]
    pub fn has_role(&self, role: &str) -> bool {
        self.roles.contains(role)
    }

    /// Returns true if the caller can administer the specified workspace.
    #[must_use]
    pub fn is_workspace_admin(&self, workspace_id: WorkspaceId) -> bool {
        self.is_admin() || self.workspace_admin_of.contains(&workspace_id)
    }
}

impl Default for SecurityPrincipal {
    fn default() -> Self {
        Self::anonymous()
    }
}

/// RAII cancellation pair tying an HTTP request future's lifetime to a [`CancellationToken`] (`KRN-05`).
///
/// Hold the [`DropGuard`] inside the top-level HTTP request handler future. If the client
/// disconnects and Hyper drops the future, the guard immediately cancels the token,
/// allowing Rayon render pipelines and async streams to abort work promptly.
#[derive(Debug)]
pub struct RequestCancelPair {
    pub token: CancellationToken,
    pub guard: DropGuard,
}

impl RequestCancelPair {
    /// Create a new root cancellation token and its matching drop guard.
    #[must_use]
    pub fn new() -> Self {
        let token = CancellationToken::new();
        let guard = token.clone().drop_guard();
        Self { token, guard }
    }

    /// Create a child cancellation token linked to a parent (e.g., server shutdown token).
    #[must_use]
    pub fn child_of(parent: &CancellationToken) -> Self {
        let token = parent.child_token();
        let guard = token.clone().drop_guard();
        Self { token, guard }
    }
}

impl Default for RequestCancelPair {
    fn default() -> Self {
        Self::new()
    }
}

/// Immutable per-request execution context passed explicitly through every async
/// and compute boundary (`KRN-01`).
#[derive(Debug, Clone)]
pub struct RequestContext {
    pub request_id: Uuid,
    pub mode: RuntimeMode,
    pub virtual_scope: VirtualServiceScope,
    pub principal: Arc<SecurityPrincipal>,
    /// Dynamic style/expression variables (e.g. WMS `env=k:v`).
    pub env_vars: Arc<HashMap<String, Value>>,
    pub client_ip: IpAddr,
    /// Optional preferred response language tag (e.g. `zh-CN`, `en-US`).
    pub accept_language: Option<String>,
    /// Optional public base URL derived from `proxy_base_url` or trusted forwarding headers.
    pub base_url: Option<String>,
    /// Cooperative cancellation token triggered on client disconnect, timeout, or shutdown.
    pub cancel_token: CancellationToken,
    pub created_at: DateTime<Utc>,
}

impl RequestContext {
    /// Create a new `RequestContext` with sensible defaults and a fresh UUID v7 request ID.
    #[must_use]
    pub fn new(mode: RuntimeMode, principal: SecurityPrincipal) -> Self {
        Self {
            request_id: Uuid::now_v7(),
            mode,
            virtual_scope: VirtualServiceScope::Global,
            principal: Arc::new(principal),
            env_vars: Arc::new(HashMap::new()),
            client_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            accept_language: None,
            base_url: None,
            cancel_token: CancellationToken::new(),
            created_at: Utc::now(),
        }
    }

    /// Create a context for internal background or system operations.
    #[must_use]
    pub fn system(mode: RuntimeMode) -> Self {
        Self::new(mode, SecurityPrincipal::system())
    }

    /// Create an anonymous context (e.g. unit tests or unauthenticated OGC requests).
    #[must_use]
    pub fn anonymous(mode: RuntimeMode) -> Self {
        Self::new(mode, SecurityPrincipal::anonymous())
    }

    /// Attach a [`VirtualServiceScope`] returning an updated context.
    #[must_use]
    pub fn with_virtual_scope(mut self, scope: VirtualServiceScope) -> Self {
        self.virtual_scope = scope;
        self
    }

    /// Attach a [`CancellationToken`] returning an updated context.
    #[must_use]
    pub fn with_cancel_token(mut self, token: CancellationToken) -> Self {
        self.cancel_token = token;
        self
    }

    /// Attach dynamic `env` variables.
    #[must_use]
    pub fn with_env_vars(mut self, env_vars: HashMap<String, Value>) -> Self {
        self.env_vars = Arc::new(env_vars);
        self
    }

    /// Attach client IP address.
    #[must_use]
    pub fn with_client_ip(mut self, ip: IpAddr) -> Self {
        self.client_ip = ip;
        self
    }

    /// Attach preferred language.
    #[must_use]
    pub fn with_language(mut self, language: impl Into<String>) -> Self {
        self.accept_language = Some(language.into());
        self
    }

    /// Attach resolved external base URL.
    #[must_use]
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = Some(base_url.into());
        self
    }

    /// Check whether this request has been cancelled.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel_token.is_cancelled()
    }

    /// Return `Err(GsError::Cancelled)` if the cancellation token has fired.
    ///
    /// Call this at loop boundaries (between layers, feature batches, raster strips).
    pub fn check_cancelled(&self) -> GsResult<()> {
        if self.cancel_token.is_cancelled() {
            Err(GsError::Cancelled)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_guard_cancels_request_context() {
        let pair = RequestCancelPair::new();
        let ctx = RequestContext::anonymous(RuntimeMode::ServerHeadless)
            .with_cancel_token(pair.token.clone());
        assert!(!ctx.is_cancelled());
        assert!(ctx.check_cancelled().is_ok());

        drop(pair.guard);
        assert!(ctx.is_cancelled());
        assert!(matches!(ctx.check_cancelled(), Err(GsError::Cancelled)));
    }

    #[test]
    fn parent_cancellation_propagates_to_child_context() {
        let shutdown = CancellationToken::new();
        let pair = RequestCancelPair::child_of(&shutdown);
        let ctx = RequestContext::system(RuntimeMode::DesktopLocal)
            .with_cancel_token(pair.token.clone());
        assert!(!ctx.is_cancelled());

        shutdown.cancel();
        assert!(ctx.is_cancelled());
        drop(pair.guard);
    }

    #[test]
    fn principal_role_checks() {
        let anon = SecurityPrincipal::anonymous();
        assert!(anon.is_anonymous());
        assert!(!anon.is_admin());

        let sys = SecurityPrincipal::system();
        assert!(!sys.is_anonymous());
        assert!(sys.is_admin());
        assert!(sys.is_workspace_admin(WorkspaceId::new()));
    }
}
