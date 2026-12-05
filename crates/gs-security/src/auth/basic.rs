//! HTTP Basic authentication provider (`AUTH-08`, RFC 7617).

use crate::auth::users::{BruteForceProtector, LocalUserStore};
use crate::AuthProvider;
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use gs_kernel::{AuthMethod, GsError, GsResult, SecurityPrincipal};
use http::HeaderMap;
use std::net::IpAddr;
use std::sync::Arc;
use zeroize::Zeroize;

/// [`AuthProvider`] implementing RFC 7617 HTTP Basic authentication against [`LocalUserStore`].
#[derive(Debug, Clone)]
pub struct HttpBasicAuthProvider {
    users: Arc<LocalUserStore>,
    brute_force: Option<Arc<BruteForceProtector>>,
}

impl HttpBasicAuthProvider {
    #[must_use]
    pub fn new(
        users: Arc<LocalUserStore>,
        brute_force: Option<Arc<BruteForceProtector>>,
    ) -> Self {
        Self { users, brute_force }
    }

    /// Authenticate an `Authorization: Basic ...` header with an explicit client IP for lockout tracking.
    pub fn authenticate_with_ip(
        &self,
        headers: &HeaderMap,
        client_ip: Option<IpAddr>,
    ) -> GsResult<Option<SecurityPrincipal>> {
        let Some(raw_header) = headers.get(http::header::AUTHORIZATION) else {
            return Ok(None);
        };
        let raw_str = raw_header.to_str().map_err(|_| GsError::Unauthorized {
            message: "invalid Authorization header encoding".to_owned(),
        })?;
        let trimmed = raw_str.trim();
        let Some(prefix) = trimmed.get(..6) else {
            return Ok(None);
        };
        if !prefix.eq_ignore_ascii_case("basic ") {
            return Ok(None);
        }
        let encoded = trimmed[6..].trim();
        if encoded.is_empty() {
            return Err(GsError::Unauthorized {
                message: "empty HTTP Basic credentials".to_owned(),
            });
        }

        let mut decoded_bytes = STANDARD
            .decode(encoded)
            .map_err(|_| GsError::Unauthorized {
                message: "malformed base64 in HTTP Basic Authorization header".to_owned(),
            })?;
        let decoded_str = match String::from_utf8(decoded_bytes.clone()) {
            Ok(s) => {
                decoded_bytes.zeroize();
                s
            }
            Err(_) => {
                decoded_bytes.zeroize();
                return Err(GsError::Unauthorized {
                    message: "HTTP Basic credentials are not valid UTF-8".to_owned(),
                });
            }
        };

        let mut creds = decoded_str;
        let result = match creds.split_once(':') {
            Some((username, password)) => self
                .users
                .authenticate(
                    username,
                    password,
                    client_ip,
                    AuthMethod::HttpBasic,
                    self.brute_force.as_deref(),
                )
                .map(Some),
            None => Err(GsError::Unauthorized {
                message: "malformed HTTP Basic credentials (expected username:password)".to_owned(),
            }),
        };
        creds.zeroize();
        result
    }
}

#[async_trait]
impl AuthProvider for HttpBasicAuthProvider {
    fn name(&self) -> &'static str {
        "http_basic"
    }

    async fn authenticate(
        &self,
        headers: &HeaderMap,
        _query_string: Option<&str>,
    ) -> GsResult<Option<SecurityPrincipal>> {
        self.authenticate_with_ip(headers, None)
    }
}
