//! Public proxy URL & virtual service endpoint URL builder (`OWS-09`, `CFG-07`).

use crate::state::OwsGlobalConfig;
use axum::http::HeaderMap;
use gs_catalog::CatalogSnapshot;
use gs_kernel::VirtualServiceScope;

/// Resolved public base URL and virtual-service path prefix for emitting Capabilities links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicUrlBuilder {
    /// Base URL without trailing slash, e.g. `https://maps.example.com/geoserver`.
    pub geoserver_base: String,
    /// Optional virtual service prefix relative to `/geoserver`, e.g. `""`, `"/topp"`, or `"/topp/states"`.
    pub scope_prefix: String,
}

impl PublicUrlBuilder {
    /// Derive the public base URL from `proxy_base_url`, trusted `Forwarded`/`X-Forwarded-*` headers,
    /// or `Host` header, combined with the active [`VirtualServiceScope`].
    #[must_use]
    pub fn from_request(
        config: &OwsGlobalConfig,
        headers: &HeaderMap,
        scope: VirtualServiceScope,
        snapshot: &CatalogSnapshot,
    ) -> Self {
        let base = if let Some(ref configured) = config.proxy_base_url {
            let trimmed = configured.trim().trim_end_matches('/');
            if trimmed.ends_with("/geoserver") {
                trimmed.to_owned()
            } else {
                format!("{trimmed}/geoserver")
            }
        } else {
            let (scheme, host, prefix) =
                derive_origin_from_headers(headers, config.trust_forwarded_headers);
            let p = prefix.trim_end_matches('/');
            if p.ends_with("/geoserver") {
                format!("{scheme}://{host}{p}")
            } else {
                format!("{scheme}://{host}{p}/geoserver")
            }
        };

        let scope_prefix = match scope {
            VirtualServiceScope::Global => String::new(),
            VirtualServiceScope::Workspace { workspace_id } => snapshot
                .workspaces_by_id
                .get(&workspace_id)
                .map(|ws| format!("/{}", ws.name))
                .unwrap_or_default(),
            VirtualServiceScope::Layer {
                workspace_id,
                layer_id,
            } => {
                let ws_name = snapshot
                    .workspaces_by_id
                    .get(&workspace_id)
                    .map(|ws| ws.name.as_str())
                    .unwrap_or_default();
                let lyr_name = snapshot
                    .layers_by_id
                    .get(&layer_id)
                    .map(|l| l.name.as_str())
                    .unwrap_or_default();
                if !ws_name.is_empty() && !lyr_name.is_empty() {
                    format!("/{ws_name}/{lyr_name}")
                } else {
                    String::new()
                }
            }
        };

        Self {
            geoserver_base: base,
            scope_prefix,
        }
    }

    /// Build a service endpoint URL such as `https://host/geoserver/ws/wms`.
    #[must_use]
    pub fn service_url(&self, service_path: &str) -> String {
        let clean = service_path.trim_start_matches('/');
        format!("{}{}/{clean}", self.geoserver_base, self.scope_prefix)
    }

    /// Build a global (non-scoped) endpoint URL such as `https://host/geoserver/schemas/...`.
    #[must_use]
    pub fn global_url(&self, relative_path: &str) -> String {
        let clean = relative_path.trim_start_matches('/');
        format!("{}/{clean}", self.geoserver_base)
    }
}

fn derive_origin_from_headers(
    headers: &HeaderMap,
    trust_forwarded: bool,
) -> (String, String, String) {
    let mut scheme = "http".to_owned();
    let mut host = headers
        .get("host")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("localhost:8080")
        .to_owned();
    let mut prefix = String::new();

    if trust_forwarded {
        if let Some(fwd) = headers.get("forwarded").and_then(|v| v.to_str().ok()) {
            let first = fwd.split(',').next().unwrap_or(fwd);
            for part in first.split(';') {
                if let Some((k, v)) = part.split_once('=') {
                    let val = v.trim().trim_matches('"');
                    if k.trim().eq_ignore_ascii_case("proto") && !val.is_empty() {
                        scheme = val.to_owned();
                    } else if k.trim().eq_ignore_ascii_case("host") && !val.is_empty() {
                        host = val.to_owned();
                    }
                }
            }
        }
        if let Some(proto) = headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            scheme = proto.to_owned();
        }
        if let Some(fwd_host) = headers
            .get("x-forwarded-host")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            host = fwd_host.to_owned();
        }
        if let Some(fwd_prefix) = headers
            .get("x-forwarded-prefix")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            prefix = fwd_prefix.to_owned();
        }
    }

    (scheme, host, prefix)
}
