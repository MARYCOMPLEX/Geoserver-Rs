//! Trusted reverse-proxy header authentication (`AUTH-12`).
//!
//! Strictly ignores proxy identity headers unless the direct TCP peer IP address
//! falls inside `trusted_proxies`, preventing header-spoofing attacks.

use gs_kernel::{AuthMethod, GsError, GsResult, SecurityPrincipal};
use http::HeaderMap;
use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

/// Configuration for reverse-proxy identity header authentication (`AUTH-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedProxyConfig {
    /// CIDR blocks of reverse proxies allowed to assert user identity headers.
    /// Empty list disables proxy header auth completely (fail-closed).
    pub trusted_proxies: Vec<IpNet>,
    /// Header carrying the authenticated username (e.g. `"x-remote-user"`).
    pub user_header: String,
    /// Optional header carrying comma/semicolon-separated roles (e.g. `"x-remote-roles"`).
    pub roles_header: Option<String>,
    /// Optional header carrying group memberships (e.g. `"x-remote-groups"`).
    pub groups_header: Option<String>,
    /// Delimiter used to split multi-valued role/group headers.
    pub value_delimiter: char,
    /// Default roles granted to proxy-authenticated users when none are supplied.
    #[serde(default)]
    pub default_roles: Vec<String>,
    /// Optional mapping from upstream proxy role names to internal GeoServer-RS role names.
    #[serde(default)]
    pub role_mapping: BTreeMap<String, String>,
}

impl Default for TrustedProxyConfig {
    fn default() -> Self {
        Self {
            trusted_proxies: Vec::new(),
            user_header: "x-remote-user".to_owned(),
            roles_header: Some("x-remote-roles".to_owned()),
            groups_header: None,
            value_delimiter: ',',
            default_roles: Vec::new(),
            role_mapping: BTreeMap::new(),
        }
    }
}

/// Authenticates callers using reverse-proxy headers ONLY when the TCP peer is trusted (`AUTH-12`).
#[derive(Debug, Clone)]
pub struct TrustedProxyAuthProvider {
    config: TrustedProxyConfig,
}

impl TrustedProxyAuthProvider {
    #[must_use]
    pub fn new(config: TrustedProxyConfig) -> Self {
        Self { config }
    }

    #[must_use]
    pub fn config(&self) -> &TrustedProxyConfig {
        &self.config
    }

    /// Returns `true` if `peer_ip` belongs to a configured trusted proxy CIDR.
    #[must_use]
    pub fn is_trusted_peer(&self, peer_ip: IpAddr) -> bool {
        let normalized = normalize_ip(peer_ip);
        self.config
            .trusted_proxies
            .iter()
            .any(|cidr| cidr.contains(&normalized))
    }

    /// Authenticate request headers using the verified direct TCP `peer_ip`.
    ///
    /// Returns `Ok(None)` when `peer_ip` is NOT trusted (headers are strictly ignored)
    /// or when the configured user header is absent.
    pub fn authenticate_from_peer(
        &self,
        peer_ip: IpAddr,
        headers: &HeaderMap,
    ) -> GsResult<Option<SecurityPrincipal>> {
        if !self.is_trusted_peer(peer_ip) {
            return Ok(None);
        }

        let Some(raw_user) = headers.get(&self.config.user_header) else {
            return Ok(None);
        };
        let user_str = raw_user
            .to_str()
            .map_err(|_| GsError::Unauthorized {
                message: "trusted proxy user header contains invalid UTF-8".to_owned(),
            })?
            .trim();

        if user_str.is_empty() {
            return Ok(None);
        }
        if user_str.len() > 128 || user_str.chars().any(char::is_control) {
            return Err(GsError::Security {
                message: "trusted proxy user header contains invalid control characters".to_owned(),
            });
        }

        let mut roles = BTreeSet::new();
        roles.insert(SecurityPrincipal::ROLE_AUTHENTICATED.to_owned());

        let mut parsed_any_role = false;
        if let Some(raw_roles) = self
            .config
            .roles_header
            .as_deref()
            .and_then(|hdr| headers.get(hdr))
        {
            let roles_str = raw_roles.to_str().map_err(|_| GsError::Unauthorized {
                message: "trusted proxy roles header contains invalid UTF-8".to_owned(),
            })?;
            for item in roles_str
                .split(self.config.value_delimiter)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if item.chars().any(char::is_control) {
                    return Err(GsError::Security {
                        message: "trusted proxy roles header contains control characters"
                            .to_owned(),
                    });
                }
                parsed_any_role = true;
                if let Some(mapped) = self.config.role_mapping.get(item) {
                    roles.insert(mapped.clone());
                } else {
                    roles.insert(item.to_owned());
                }
            }
        }

        if !parsed_any_role {
            for r in &self.config.default_roles {
                roles.insert(r.clone());
            }
        }

        let mut groups = BTreeSet::new();
        if let Some(raw_groups) = self
            .config
            .groups_header
            .as_deref()
            .and_then(|hdr| headers.get(hdr))
        {
            let groups_str = raw_groups.to_str().map_err(|_| GsError::Unauthorized {
                message: "trusted proxy groups header contains invalid UTF-8".to_owned(),
            })?;
            for item in groups_str
                .split(self.config.value_delimiter)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                groups.insert(item.to_owned());
            }
        }

        let mut attributes = BTreeMap::new();
        attributes.insert(
            "trusted_proxy_ip".to_owned(),
            serde_json::Value::String(peer_ip.to_string()),
        );

        Ok(Some(SecurityPrincipal {
            user_id: None,
            username: user_str.to_owned(),
            roles,
            groups,
            workspace_admin_of: BTreeSet::new(),
            attributes,
            auth_method: AuthMethod::ProxyHeader,
        }))
    }
}

fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        other => other,
    }
}
