//! Outbound URL SSRF guard with private/loopback/link-local/metadata IP blocking,
//! IPv4-mapped IPv6 defense, DNS resolution verification, and per-hop redirect checking (`SEC-05`).

use crate::OutboundUrlGuard;
use gs_kernel::{GsError, GsResult};
use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use url::Url;

/// Configuration for [`DefaultOutboundUrlGuard`] (`SEC-05`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsrfConfig {
    /// Allowed URL schemes (default: `["http", "https"]`).
    pub allowed_schemes: Vec<String>,
    /// Explicit host allowlist (exact lowercase host or `*.suffix`) permitted to bypass private IP blocks.
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    /// Explicit CIDR allowlist permitted to bypass private IP blocks.
    #[serde(default)]
    pub allowed_cidrs: Vec<IpNet>,
    /// Optional port whitelist (e.g. `[80, 443]`). `None` permits any non-zero port.
    pub allowed_ports: Option<Vec<u16>>,
    /// Maximum HTTP 3xx redirect hops allowed (every hop is re-validated).
    pub max_redirects: usize,
    /// Block URLs containing embedded `user:pass@` authority credentials.
    pub block_embedded_credentials: bool,
    /// Block loopback, RFC 1918 private, link-local, CGNAT, and cloud metadata IPs (default: `true`).
    pub block_private_ips: bool,
}

impl Default for SsrfConfig {
    fn default() -> Self {
        Self {
            allowed_schemes: vec!["http".to_owned(), "https".to_owned()],
            allowed_hosts: Vec::new(),
            allowed_cidrs: Vec::new(),
            allowed_ports: None,
            max_redirects: 5,
            block_embedded_credentials: true,
            block_private_ips: true,
        }
    }
}

/// Hardened SSRF guard validating URLs, resolved DNS IPs, and every redirect hop (`SEC-05`).
#[derive(Debug, Clone)]
pub struct DefaultOutboundUrlGuard {
    config: SsrfConfig,
}

impl Default for DefaultOutboundUrlGuard {
    fn default() -> Self {
        Self::new(SsrfConfig::default())
    }
}

impl DefaultOutboundUrlGuard {
    #[must_use]
    pub fn new(config: SsrfConfig) -> Self {
        Self { config }
    }

    #[must_use]
    pub fn config(&self) -> &SsrfConfig {
        &self.config
    }

    /// Check whether `host` matches an explicit administrator-configured allowlist entry.
    #[must_use]
    pub fn is_host_allowlisted(&self, host: &str) -> bool {
        let norm = normalize_hostname(host);
        self.config.allowed_hosts.iter().any(|entry| {
            let pat = normalize_hostname(entry);
            if let Some(suffix) = pat.strip_prefix("*.") {
                norm.ends_with(&format!(".{suffix}")) && norm.len() > suffix.len() + 1
            } else {
                norm == pat
            }
        })
    }

    /// Check whether `ip` matches an explicit administrator-configured CIDR allowlist entry.
    #[must_use]
    pub fn is_ip_allowlisted(&self, ip: IpAddr) -> bool {
        let norm = unwrap_ipv4_mapped(ip);
        self.config
            .allowed_cidrs
            .iter()
            .any(|cidr| cidr.contains(&norm) || cidr.contains(&ip))
    }

    /// Validate a single resolved IP address against the SSRF blocklist and CIDR allowlist.
    pub fn validate_ip(&self, ip: IpAddr) -> GsResult<()> {
        if !self.config.block_private_ips || self.is_ip_allowlisted(ip) {
            return Ok(());
        }
        if is_forbidden_ip(ip) {
            return Err(GsError::Security {
                message: format!(
                    "outbound request to non-public/reserved IP address '{ip}' blocked by SSRF guard"
                ),
            });
        }
        Ok(())
    }

    /// Perform full asynchronous validation including DNS resolution and per-IP SSRF checks.
    ///
    /// Returns the validated socket addresses so callers can pin connections safely.
    pub async fn validate_url_with_dns(&self, url: &Url) -> GsResult<Vec<SocketAddr>> {
        self.validate_url(url)?;
        let host = url.host_str().ok_or_else(|| GsError::Security {
            message: "outbound URL missing host".to_owned(),
        })?;
        let port = url.port_or_known_default().unwrap_or(80);

        // If the host is explicitly allowlisted, still resolve DNS but bypass private IP rejection.
        let bypass_private = self.is_host_allowlisted(host);

        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| GsError::ExternalService {
                message: format!("DNS resolution failed for '{host}': {e}"),
            })?
            .collect();

        if addrs.is_empty() {
            return Err(GsError::ExternalService {
                message: format!("DNS resolution returned zero addresses for '{host}'"),
            });
        }

        if !bypass_private {
            for addr in &addrs {
                self.validate_ip(addr.ip())?;
            }
        }
        Ok(addrs)
    }

    /// Validate a single HTTP 3xx redirect hop (`SEC-05`).
    ///
    /// Resolves relative `Location` targets against `current_url`, checks hop limit,
    /// and validates the next target URL through [`OutboundUrlGuard::validate_url`].
    pub fn validate_redirect_hop(
        &self,
        current_url: &Url,
        location_header: &str,
        hop_index: usize,
    ) -> GsResult<Url> {
        if hop_index >= self.config.max_redirects {
            return Err(GsError::Security {
                message: format!(
                    "outbound HTTP request exceeded maximum redirect hops ({})",
                    self.config.max_redirects
                ),
            });
        }
        let next_url = current_url
            .join(location_header.trim())
            .map_err(|e| GsError::Security {
                message: format!("malformed redirect Location '{location_header}': {e}"),
            })?;
        self.validate_url(&next_url)?;
        Ok(next_url)
    }

    /// Build a [`reqwest::Client`] wired with a custom per-hop SSRF redirect policy (`SEC-05`).
    pub fn build_reqwest_client(&self, timeout: Duration) -> GsResult<reqwest::Client> {
        let guard = Arc::new(self.clone());
        let max_hops = self.config.max_redirects;
        let policy = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= max_hops {
                return attempt.error(format!("too many redirects (limit {max_hops})"));
            }
            if let Err(err) = guard.validate_url(attempt.url()) {
                return attempt.error(err.to_string());
            }
            attempt.follow()
        });

        reqwest::Client::builder()
            .timeout(timeout)
            .redirect(policy)
            .build()
            .map_err(|e| GsError::ExternalService {
                message: format!("failed to construct SSRF-guarded HTTP client: {e}"),
            })
    }
}

impl OutboundUrlGuard for DefaultOutboundUrlGuard {
    fn validate_url(&self, url: &Url) -> GsResult<()> {
        let scheme = url.scheme().to_ascii_lowercase();
        if !self
            .config
            .allowed_schemes
            .iter()
            .any(|s| s.eq_ignore_ascii_case(&scheme))
        {
            return Err(GsError::Security {
                message: format!("outbound URL scheme '{scheme}' is forbidden by SSRF guard"),
            });
        }

        if self.config.block_embedded_credentials
            && (!url.username().is_empty() || url.password().is_some())
        {
            return Err(GsError::Security {
                message: "embedded credentials in outbound URL are forbidden".to_owned(),
            });
        }

        if let Some(ref ports) = self.config.allowed_ports {
            let port = url.port_or_known_default().unwrap_or(0);
            if !ports.contains(&port) {
                return Err(GsError::Security {
                    message: format!("outbound URL port {port} is not in allowed_ports"),
                });
            }
        }

        let host_str = url.host_str().ok_or_else(|| GsError::Security {
            message: "outbound URL must specify a host".to_owned(),
        })?;
        let norm_host = normalize_hostname(host_str);
        if norm_host.is_empty() {
            return Err(GsError::Security {
                message: "outbound URL host must not be empty".to_owned(),
            });
        }

        // Explicit host allowlist bypasses private-network / metadata blocks.
        if self.is_host_allowlisted(&norm_host) {
            return Ok(());
        }

        // Check literal IPv4 / IPv6 addresses (url crate already canonicalizes octal/decimal/hex IPv4 forms!).
        if let Some(host_parsed) = url.host() {
            match host_parsed {
                url::Host::Ipv4(v4) => {
                    self.validate_ip(IpAddr::V4(v4))?;
                    return Ok(());
                }
                url::Host::Ipv6(v6) => {
                    self.validate_ip(IpAddr::V6(v6))?;
                    return Ok(());
                }
                url::Host::Domain(dom) => {
                    if let Ok(parsed_ip) = dom.trim_matches(['[', ']']).parse::<IpAddr>() {
                        self.validate_ip(parsed_ip)?;
                        return Ok(());
                    }
                }
            }
        }

        if self.config.block_private_ips && is_forbidden_hostname(&norm_host) {
            return Err(GsError::Security {
                message: format!(
                    "outbound request to forbidden internal/metadata host '{host_str}' blocked by SSRF guard"
                ),
            });
        }

        Ok(())
    }
}

fn normalize_hostname(raw: &str) -> String {
    raw.trim()
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

fn is_forbidden_hostname(norm_host: &str) -> bool {
    const BLOCKED_EXACT: &[&str] = &[
        "localhost",
        "localhost.localdomain",
        "ip6-localhost",
        "ip6-loopback",
        "metadata",
        "metadata.google.internal",
        "metadata.goog",
        "instance-data",
        "instance-data.ec2.internal",
        "metadata.azure.com",
    ];
    if BLOCKED_EXACT.contains(&norm_host) {
        return true;
    }
    norm_host.ends_with(".localhost")
        || norm_host.ends_with(".local")
        || norm_host.ends_with(".internal")
}

/// Returns `true` if `ip` is loopback, private (RFC 1918 / ULA), link-local,
/// cloud metadata (`169.254.169.254`, `fd00:ec2::254`, `100.100.100.200`),
/// CGNAT, multicast, broadcast, unspecified, documentation, or an IPv4-mapped IPv6 bypass.
#[must_use]
pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_ipv4(v4),
        IpAddr::V6(v6) => is_forbidden_ipv6(v6),
    }
}

fn is_forbidden_ipv4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    v4.is_unspecified()                                     // 0.0.0.0/8 (and check o[0] == 0 below)
        || o[0] == 0                                        // 0.0.0.0/8 "this network"
        || v4.is_loopback()                                 // 127.0.0.0/8
        || v4.is_private()                                  // 10/8, 172.16/12, 192.168/16
        || v4.is_link_local()                               // 169.254.0.0/16 (AWS/GCP/Azure IMDS)
        || v4.is_broadcast()                                // 255.255.255.255
        || v4.is_multicast()                                // 224.0.0.0/4
        || v4.is_documentation()                            // 192.0.2/24, 198.51.100/24, 203.0.113/24
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64)      // 100.64.0.0/10 CGNAT (incl. Alibaba 100.100.100.200)
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)          // 192.0.0.0/24 IETF protocol assignments
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))      // 198.18.0.0/15 benchmarking
        || o[0] >= 240 // 240.0.0.0/4 reserved
}

fn is_forbidden_ipv6(v6: Ipv6Addr) -> bool {
    if v6.is_unspecified() || v6.is_loopback() || v6.is_multicast() {
        return true;
    }
    // IPv4-mapped (::ffff:a.b.c.d).
    if let Some(v4) = v6.to_ipv4_mapped() {
        return is_forbidden_ipv4(v4);
    }
    let segs = v6.segments();
    // Deprecated IPv4-compatible (::a.b.c.d).
    if segs[0] == 0 && segs[1] == 0 && segs[2] == 0 && segs[3] == 0 && segs[4] == 0 && segs[5] == 0
    {
        let embedded = Ipv4Addr::new(
            (segs[6] >> 8) as u8,
            (segs[6] & 0xff) as u8,
            (segs[7] >> 8) as u8,
            (segs[7] & 0xff) as u8,
        );
        return is_forbidden_ipv4(embedded);
    }
    // Unique Local Addresses fc00::/7 (includes AWS IPv6 IMDS fd00:ec2::254).
    if (segs[0] & 0xfe00) == 0xfc00 {
        return true;
    }
    // Link-local fe80::/10.
    if (segs[0] & 0xffc0) == 0xfe80 {
        return true;
    }
    // Site-local deprecated fec0::/10.
    if (segs[0] & 0xffc0) == 0xfec0 {
        return true;
    }
    // Documentation 2001:db8::/32.
    if segs[0] == 0x2001 && segs[1] == 0x0db8 {
        return true;
    }
    // NAT64 well-known prefix 64:ff9b::/96 -> check embedded IPv4!
    if segs[0] == 0x0064
        && segs[1] == 0xff9b
        && segs[2] == 0
        && segs[3] == 0
        && segs[4] == 0
        && segs[5] == 0
    {
        let embedded = Ipv4Addr::new(
            (segs[6] >> 8) as u8,
            (segs[6] & 0xff) as u8,
            (segs[7] >> 8) as u8,
            (segs[7] & 0xff) as u8,
        );
        return is_forbidden_ipv4(embedded);
    }
    false
}

fn unwrap_ipv4_mapped(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        other => other,
    }
}
