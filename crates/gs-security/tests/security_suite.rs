//! Comprehensive security test suite for `gs-security`.
//!
//! Covers:
//! - B3 DesktopLocal anti-CSRF / anti-DNS-rebinding (`Host`, `Origin`, forbidden CORS on `/api/v1/*`,
//!   header-only session tokens never accepted in URL query, read-only OGC on valid local Host)
//! - Server zero-trust auth (Argon2id users, high-entropy bootstrap password, password policy,
//!   brute-force lockout, JWT issue/verify/key-rotation/refresh-rotation/revocation, scoped API keys
//!   with URL `authkey` opt-in/disable, HTTP Basic, OIDC PKCE + JWKS Bearer role mapping, trusted proxy)
//! - GeoFence-grade streaming spatial ACL (`RoleHierarchy`, `WorkspaceAdmin`, `AdminPathAcl`,
//!   `CatalogMode`, CQL2 row filter, attribute projection whitelist, WKT/GeoJSON `AllowedArea`
//!   vector clip, WFS-T write validation, CRS reprojection, raster alpha masking, ACL rule tester)
//! - Web hardening (`OutboundUrlGuard` SSRF + redirect hop check, `SecurityHeadersLayer`,
//!   anchored `SqlViewParamValidator`, `LogRedactor`, `LocalPathGuard`, parser limits)
//! - QoS Tower layers (global concurrency cap, isolated pools, token buckets, IP allow/deny, 429/503)
//! - Structured `AuditLogger` & `AuditRecord` redaction, sampling, query, and retention purge.

use axum::body::Body;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;
use chrono::{Duration as ChronoDuration, Utc};
use geo_types::{Coord, Geometry, LineString, Point, Polygon};
use gs_cql2::{BinaryOp, Expr, Literal};
use gs_crs::CrsRef;
use gs_kernel::{
    AuthMethod, BBox2D, GsError, RequestContext, RuleId, RuntimeMode, SecretBytes,
    SecurityPrincipal, WorkspaceId, REDACTED_MARKER,
};
use gs_security::{
    classify_qos_pool, compute_acl_cache_key, decision_to_access_error,
    generate_bootstrap_admin_password, generate_desktop_session_token, is_forbidden_ip,
    is_known_weak_password, parse_allowed_area, validate_json_depth, validate_upload_metadata,
    validate_xml_payload_safe, visible_in_capabilities, AccessMode, AclDecision, AclEffect,
    AclEngine, AclRule, AclTarget, AdminPathAcl, AnonymousPolicy, ApiKeyAuthProvider, ApiKeyStore,
    AuditCategory, AuditLogger, AuditOutcome, AuditQueryFilter, AuditRetentionPolicy, AuthChain,
    AuthChainConfig, AuthChainLayer, AuthProvider, BruteForceConfig, BruteForceProtector,
    BruteForceStatus, CatalogMode, ClientPeerIp, CompiledAclIndex, CookieSameSite,
    CreateApiKeyRequest, CsrfTokenManager, DefaultAclEngine, DefaultOutboundUrlGuard,
    DesktopSessionAuthProvider, GroupDefinition, HostOriginConfig, HostOriginGuard,
    HostOriginLayer, HstsConfig, HttpBasicAuthProvider, InMemoryAuditSink, IpAccessList, JwksCache,
    JwtBearerAuthProvider, JwtConfig, JwtKeyEntry, JwtKeyRing, JwtService, LocalPathGuard,
    LocalPathGuardConfig, LocalUserStore, LogRedactor, OgcCorsConfig, OidcBearerAuthProvider,
    OidcConfig, OidcPkceFlow, OutboundUrlGuard, ParserLimitsConfig, PasswordHasher, PasswordPolicy,
    QosConfig, QosGovernor, QosLayer, QosPool, QueryRewriter, RoleDefinition, RoleHierarchy,
    SecurityHeadersConfig, SecurityHeadersLayer, SessionCookiePolicy, SqlViewParamSpec,
    SqlViewParamValidator, SsrfConfig, TokenBucketConfig, TokenBucketLimiter, TokenRevocationList,
    TrustedProxyAuthProvider, TrustedProxyConfig, API_KEY_HEADER, DESKTOP_SESSION_HEADER,
};
use gs_store_api::{
    DimensionSlice, Feature, OverviewPolicy, PropertyValue, RasterReadPlan, RasterSampleData,
    RasterTileBuffer, ResamplingMethod, VectorQuery,
};
use http::header::{
    ACCESS_CONTROL_ALLOW_ORIGIN, AUTHORIZATION, CONTENT_SECURITY_POLICY, HOST, ORIGIN, REFERER,
    REFERRER_POLICY, RETRY_AFTER, STRICT_TRANSPORT_SECURITY, X_CONTENT_TYPE_OPTIONS,
    X_FRAME_OPTIONS,
};
use http::{HeaderMap, HeaderValue, Method, Request, StatusCode, Uri};
use ipnet::IpNet;
use jsonwebtoken::jwk::{
    AlgorithmParameters, CommonParameters, Jwk, JwkSet, OctetKeyParameters, OctetKeyType,
};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;
use url::Url;

fn ok_router() -> Router {
    Router::new()
        .route(
            "/api/v1/workspaces",
            get(|| async { "ok-admin" }).post(|| async { "created" }),
        )
        .route(
            "/api/v1/leaky-cors",
            get(|| async {
                let mut resp = "ok".into_response();
                resp.headers_mut().insert(
                    ACCESS_CONTROL_ALLOW_ORIGIN,
                    HeaderValue::from_static("https://evil.example"),
                );
                resp
            }),
        )
        .route("/geoserver/wms", get(|| async { "wms-map" }))
        .route(
            "/geoserver/wfs",
            get(|| async { "wfs-get" }).post(|| async { "wfs-tx" }),
        )
        .route("/tiles/layer/0/0/0.pbf", get(|| async { "tile-ok" }))
        .route("/geoserver/wcs", get(|| async { "wcs-ok" }))
        .route("/healthz", get(|| async { "healthy" }))
}

fn make_rule(priority: i32, effect: AclEffect, mode: AccessMode) -> AclRule {
    AclRule {
        id: RuleId::new(),
        priority,
        effect,
        role_match: None,
        user_match: None,
        ip_range: None,
        workspace_match: None,
        layer_match: None,
        service_match: None,
        operation_match: None,
        access_mode: mode,
        catalog_mode: CatalogMode::Hide,
        cql2_filter: None,
        allowed_attributes: None,
        allowed_area: None,
        allowed_area_crs: None,
    }
}

fn square_poly(x0: f64, y0: f64, x1: f64, y1: f64) -> Polygon<f64> {
    Polygon::new(
        LineString::new(vec![
            Coord { x: x0, y: y0 },
            Coord { x: x1, y: y0 },
            Coord { x: x1, y: y1 },
            Coord { x: x0, y: y1 },
            Coord { x: x0, y: y0 },
        ]),
        vec![],
    )
}

// ============================================================================
// 1. B3 DesktopLocal Anti-CSRF / Anti-DNS-Rebinding / Header-Only Session Tests
// ============================================================================

#[tokio::test]
async fn b3_blocks_unauthorized_host_dns_rebinding_on_admin_and_ogc() {
    let token = generate_desktop_session_token();
    let guard = Arc::new(HostOriginGuard::new(HostOriginConfig::desktop_local(18080)));
    let chain = Arc::new(AuthChain::desktop_local(token.clone()));
    let app = ok_router().layer(AuthChainLayer::new(guard, chain));

    // DNS rebinding attempt against OGC read-only endpoint must fail with 403.
    let rebind_ogc = Request::builder()
        .uri("/geoserver/wms?service=WMS&request=GetMap")
        .header(HOST, "attacker.evil.com:18080")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(rebind_ogc).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // DNS rebinding spoofed subdomain 127.0.0.1.evil.com must fail with 403.
    let spoof_host = Request::builder()
        .uri("/api/v1/workspaces")
        .header(HOST, "127.0.0.1.evil.com:18080")
        .header(AUTHORIZATION, format!("Bearer {}", token.expose_secret()))
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(spoof_host).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // Wrong port must fail.
    let wrong_port = Request::builder()
        .uri("/geoserver/wms?service=WMS&request=GetCapabilities")
        .header(HOST, "127.0.0.1:9999")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(wrong_port).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // Missing Host header must fail.
    let missing_host = Request::builder()
        .uri("/geoserver/wms")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(missing_host).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // Duplicate Host headers must fail.
    let mut dup_req = Request::builder()
        .uri("/geoserver/wms")
        .header(HOST, "127.0.0.1:18080")
        .body(Body::empty())
        .unwrap();
    dup_req
        .headers_mut()
        .append(HOST, HeaderValue::from_static("evil.com"));
    let resp = app.oneshot(dup_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn b3_blocks_cross_origin_csrf_and_forbids_cors_on_admin_api() {
    let token = generate_desktop_session_token();
    let mut cfg = HostOriginConfig::desktop_local(18080);
    // Even if OGC CORS is enabled globally, /api/v1/* MUST forbid CORS!
    cfg.ogc_cors = OgcCorsConfig {
        enabled: true,
        allowed_origins: vec!["https://gis-viewer.example".to_owned()],
        allow_credentials: false,
        max_age_secs: 600,
    };
    let guard = Arc::new(HostOriginGuard::new(cfg));
    let chain = Arc::new(AuthChain::desktop_local(token.clone()));
    let app = ok_router().layer(AuthChainLayer::new(guard, chain));

    // Malicious Origin on /api/v1/* blocked even with valid Host and valid token!
    let evil_origin = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/workspaces")
        .header(HOST, "127.0.0.1:18080")
        .header(ORIGIN, "https://evil-page.example")
        .header(AUTHORIZATION, format!("Bearer {}", token.expose_secret()))
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(evil_origin).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // Origin: null blocked!
    let null_origin = Request::builder()
        .uri("/api/v1/workspaces")
        .header(HOST, "127.0.0.1:18080")
        .header(ORIGIN, "null")
        .header(AUTHORIZATION, format!("Bearer {}", token.expose_secret()))
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(null_origin).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // Malicious Referer blocked!
    let evil_referer = Request::builder()
        .uri("/api/v1/workspaces")
        .header(HOST, "127.0.0.1:18080")
        .header(REFERER, "https://evil.example/csrf.html")
        .header(AUTHORIZATION, format!("Bearer {}", token.expose_secret()))
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(evil_referer).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // Sec-Fetch-Site: cross-site blocked!
    let cross_site = Request::builder()
        .uri("/api/v1/workspaces")
        .header(HOST, "127.0.0.1:18080")
        .header("sec-fetch-site", "cross-site")
        .header(AUTHORIZATION, format!("Bearer {}", token.expose_secret()))
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(cross_site).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // OPTIONS CORS preflight on /api/v1/* MUST be rejected with 403 and NO ACAO header.
    let admin_preflight = Request::builder()
        .method(Method::OPTIONS)
        .uri("/api/v1/workspaces")
        .header(HOST, "127.0.0.1:18080")
        .header(ORIGIN, "https://gis-viewer.example")
        .header("access-control-request-method", "POST")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(admin_preflight).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    assert!(resp.headers().get(ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

    // Even if an inner admin route erroneously sets Access-Control-Allow-Origin, middleware strips it!
    let leaky = Request::builder()
        .uri("/api/v1/leaky-cors")
        .header(HOST, "127.0.0.1:18080")
        .header(ORIGIN, "tauri://localhost")
        .header(AUTHORIZATION, format!("Bearer {}", token.expose_secret()))
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(leaky).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers().get(ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

    // Meanwhile, OGC CORS preflight & GET succeed with ACAO on allowed OGC origin!
    let ogc_preflight = Request::builder()
        .method(Method::OPTIONS)
        .uri("/geoserver/wms")
        .header(HOST, "127.0.0.1:18080")
        .header(ORIGIN, "https://gis-viewer.example")
        .header("access-control-request-method", "GET")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(ogc_preflight).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        resp.headers()
            .get(ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some("https://gis-viewer.example")
    );
}

#[tokio::test]
async fn b3_desktop_session_token_header_only_never_url_query_and_readonly_ogc() {
    let token = generate_desktop_session_token();
    let guard = Arc::new(HostOriginGuard::new(HostOriginConfig::desktop_local(18080)));
    let chain = Arc::new(AuthChain::desktop_local(token.clone()));
    let app = ok_router().layer(AuthChainLayer::new(guard, chain));

    // Unauthenticated admin API MUST fail with 401!
    let unauth_admin = Request::builder()
        .uri("/api/v1/workspaces")
        .header(HOST, "127.0.0.1:18080")
        .header(ORIGIN, "tauri://localhost")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(unauth_admin).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // Passing desktop session token in URL query string MUST be forbidden (403)!
    let url_token = Request::builder()
        .uri(format!(
            "/api/v1/workspaces?token={}",
            token.expose_secret()
        ))
        .header(HOST, "127.0.0.1:18080")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(url_token).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // Even smuggling the exact session token under an arbitrary query param name is rejected by DesktopSessionAuthProvider!
    let smuggled_provider = DesktopSessionAuthProvider::new(token.clone());
    let smuggled_res = smuggled_provider
        .authenticate(
            &HeaderMap::new(),
            Some(&format!("x={}", token.expose_secret())),
        )
        .await;
    assert!(matches!(smuggled_res, Err(GsError::Security { .. })));

    // Valid header-only Bearer token + Tauri origin succeeds!
    let valid_bearer = Request::builder()
        .uri("/api/v1/workspaces")
        .header(HOST, "localhost:18080")
        .header(ORIGIN, "tauri://localhost")
        .header(AUTHORIZATION, format!("Bearer {}", token.expose_secret()))
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(valid_bearer).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // Valid X-GS-Session-Token header also succeeds!
    let valid_custom_hdr = Request::builder()
        .uri("/api/v1/workspaces")
        .header(HOST, "127.0.0.1:18080")
        .header(DESKTOP_SESSION_HEADER, token.expose_secret())
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(valid_custom_hdr).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // Read-only OGC GET allowed unauthenticated on valid local Host!
    let readonly_ogc = Request::builder()
        .uri("/geoserver/wms?service=WMS&request=GetMap")
        .header(HOST, "127.0.0.1:18080")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(readonly_ogc).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // Mutating WFS-T POST requires authentication even on localhost!
    let wfst_unauth = Request::builder()
        .method(Method::POST)
        .uri("/geoserver/wfs")
        .header(HOST, "127.0.0.1:18080")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(wfst_unauth).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // LAN sharing enabled disables loopback unauthenticated OGC convenience (`DSK-11`).
    let mut lan_cfg = AuthChainConfig::desktop_local();
    lan_cfg.lan_sharing_enabled = true;
    let lan_chain = AuthChain::new(lan_cfg);
    let lan_res = lan_chain
        .authenticate_request(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            &Method::GET,
            &Uri::from_static("/geoserver/wms?service=WMS&request=GetMap"),
            &HeaderMap::new(),
        )
        .await;
    assert!(matches!(lan_res, Err(GsError::Unauthorized { .. })));

    // Standalone HostOriginLayer also enforces Host/Origin cleanly.
    let host_only_app = ok_router().layer(HostOriginLayer::new(Arc::new(HostOriginGuard::new(
        HostOriginConfig::desktop_local(18080),
    ))));
    let bad = Request::builder()
        .uri("/geoserver/wms")
        .header(HOST, "evil.rebind:18080")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        host_only_app.oneshot(bad).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
}

// ============================================================================
// 2. Server Zero-Trust Auth Tests (Argon2id, Password Policy, Brute Force, JWT, API Key, Basic, OIDC, Proxy)
// ============================================================================

#[test]
fn auth_bootstrap_admin_argon2_password_policy_and_brute_force_lockout() {
    let store = LocalUserStore::for_tests();
    let boot = store.bootstrap_admin("admin", None).unwrap();
    let raw_pw = boot.initial_password.expose_secret();

    // High entropy, >= 24 chars, all character classes, never weak default, Argon2id PHC format.
    assert!(raw_pw.len() >= 24);
    assert!(!is_known_weak_password(raw_pw));
    assert!(is_known_weak_password("geoserver"));
    assert!(is_known_weak_password("Admin"));
    assert!(boot
        .user
        .password_hash
        .expose_secret()
        .starts_with("$argon2id$"));

    // Two generated bootstrap passwords must differ.
    let pw2 = generate_bootstrap_admin_password(24).unwrap();
    assert_ne!(raw_pw, pw2.expose_secret());

    // Duplicate admin bootstrap is rejected.
    assert!(matches!(
        store.bootstrap_admin("admin2", None),
        Err(GsError::Conflict { .. })
    ));

    // Password policy rejects weak/short/username-containing passwords.
    let policy = PasswordPolicy::default();
    assert!(policy.validate(Some("alice"), "geoserver").is_err());
    assert!(policy.validate(Some("alice"), "Short1!").is_err());
    assert!(policy.validate(Some("alice"), "alllowercase123!").is_err());
    assert!(policy.validate(Some("alice"), "NoSymbolsHere123").is_err());
    assert!(policy.validate(Some("alice"), "MyAliceSecret99!").is_err());
    assert!(policy.validate(Some("alice"), "Str0ng!GeoPass#42").is_ok());

    // Expiration check works.
    let expiring = PasswordPolicy {
        max_age_days: Some(90),
        ..PasswordPolicy::default()
    };
    let now = Utc::now();
    assert!(!expiring.is_expired(now - ChronoDuration::days(10), now));
    assert!(expiring.is_expired(now - ChronoDuration::days(91), now));

    // Brute-force lockout after 3 failures.
    let bf = BruteForceProtector::new(BruteForceConfig {
        max_failures: 3,
        window_secs: 600,
        lockout_secs: 300,
        base_delay_ms: 100,
        max_delay_ms: 1000,
    });
    let ip = Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 10)));

    for _ in 0..3 {
        let err = store
            .authenticate(
                "admin",
                "WrongPassword!99",
                ip,
                AuthMethod::HttpBasic,
                Some(&bf),
            )
            .unwrap_err();
        assert!(matches!(err, GsError::Unauthorized { .. }));
    }

    // 4th attempt is locked out even with the CORRECT password!
    let locked = store
        .authenticate("admin", raw_pw, ip, AuthMethod::HttpBasic, Some(&bf))
        .unwrap_err();
    assert!(matches!(locked, GsError::RateLimited { .. }));

    let key = BruteForceProtector::key_for("admin", ip);
    assert!(matches!(
        bf.check_allowed(&key, Utc::now()),
        BruteForceStatus::LockedOut { failures: 3, .. }
    ));

    // Admin unlock restores login.
    assert!(bf.unlock(&key));
    let principal = store
        .authenticate("admin", raw_pw, ip, AuthMethod::HttpBasic, Some(&bf))
        .unwrap();
    assert!(principal.is_admin());
    assert_eq!(principal.username, "admin");

    // PasswordHasher rejects tampered hash safely without panic.
    let hasher = PasswordHasher::fast_for_tests();
    assert!(hasher
        .verify_password("anything", "not-a-phc-hash")
        .is_err());
}

#[tokio::test]
async fn auth_jwt_issue_verify_key_rotation_refresh_rotation_revocation_and_csrf() {
    let key_v1 = JwtKeyEntry::hs256("k-v1", &SecretBytes::new(vec![0x11; 32])).unwrap();
    let key_v2 = JwtKeyEntry::hs256("k-v2", &SecretBytes::new(vec![0x22; 32])).unwrap();
    let keyring = Arc::new(JwtKeyRing::new(key_v1).unwrap());
    let revocations = Arc::new(TokenRevocationList::new());
    let jwt_svc = Arc::new(JwtService::new(
        JwtConfig::default(),
        Arc::clone(&keyring),
        Arc::clone(&revocations),
    ));

    let mut principal = SecurityPrincipal::system();
    principal.user_id = Some(gs_kernel::UserId::new());
    principal.username = "operator".to_owned();

    // Issue pair signed with k-v1.
    let pair1 = jwt_svc.issue_token_pair(&principal).unwrap();
    let (verified, claims) = jwt_svc
        .verify_access_token(pair1.access_token.expose_secret())
        .unwrap();
    assert_eq!(verified.username, "operator");
    assert_eq!(claims.jti, pair1.access_jti);

    // Refresh token MUST NOT be accepted as an access token!
    assert!(jwt_svc
        .verify_access_token(pair1.refresh_token.expose_secret())
        .is_err());

    // Key rotation to k-v2: k-v1 access token STILL verifies while new tokens sign under k-v2.
    keyring.rotate_active_key(key_v2).unwrap();
    assert!(jwt_svc
        .verify_access_token(pair1.access_token.expose_secret())
        .is_ok());

    // Refresh rotation issues pair2 and revokes pair1.refresh_jti (replay rejected!).
    let (pair2, _) = jwt_svc
        .refresh_tokens(pair1.refresh_token.expose_secret())
        .unwrap();
    assert!(jwt_svc
        .refresh_tokens(pair1.refresh_token.expose_secret())
        .is_err());

    // Retiring old key k-v1 rejects tokens signed with k-v1, while k-v2 pair2 stays valid!
    keyring.remove_key("k-v1").unwrap();
    assert!(jwt_svc
        .verify_access_token(pair1.access_token.expose_secret())
        .is_err());
    assert!(jwt_svc
        .verify_access_token(pair2.access_token.expose_secret())
        .is_ok());

    // Logout revokes pair2 access token immediately.
    jwt_svc
        .logout_token(pair2.access_token.expose_secret())
        .unwrap();
    assert!(jwt_svc
        .verify_access_token(pair2.access_token.expose_secret())
        .is_err());

    // Provider authenticates fresh Bearer JWT.
    let pair3 = jwt_svc.issue_token_pair(&principal).unwrap();
    let provider = JwtBearerAuthProvider::new(Arc::clone(&jwt_svc));
    let mut headers = HeaderMap::new();
    headers.insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {}", pair3.access_token.expose_secret())).unwrap(),
    );
    let p = provider
        .authenticate(&headers, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(p.auth_method, AuthMethod::JwtBearer);

    // Revoking all sessions for user invalidates pair3.
    revocations.revoke_user_before(
        principal.user_id.unwrap(),
        Utc::now() + ChronoDuration::seconds(5),
    );
    assert!(provider.authenticate(&headers, None).await.is_err());

    // Session cookie & CSRF token manager checks.
    let cookie_policy = SessionCookiePolicy {
        same_site: CookieSameSite::Strict,
        secure: true,
        ..SessionCookiePolicy::default()
    };
    let set_cookie = cookie_policy.format_set_cookie("opaque-val");
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Strict"));
    assert!(set_cookie.contains("Secure"));

    let csrf = CsrfTokenManager::generate_ephemeral();
    let tok = csrf.issue("sess-123");
    assert!(csrf.verify("sess-123", &tok));
    assert!(!csrf.verify("sess-other", &tok));
    assert!(!csrf.verify("sess-123", "tampered.token"));
}

#[tokio::test]
async fn auth_api_key_scopes_expiry_revocation_and_url_authkey_controls() {
    let store = Arc::new(ApiKeyStore::new());
    let mut roles = BTreeSet::new();
    roles.insert("ROLE_VIEWER".to_owned());
    let mut scopes = BTreeSet::new();
    scopes.insert("ogc:read".to_owned());

    // Key A allows URL param; Key B explicitly disables URL param (`R14`).
    let (rec_a, secret_a) = store
        .create_key(CreateApiKeyRequest {
            name: "qgis-legacy".to_owned(),
            owner_user_id: None,
            owner_username: "gis_bot".to_owned(),
            roles: roles.clone(),
            workspace_admin_of: BTreeSet::new(),
            scopes: scopes.clone(),
            expires_at: Some(Utc::now() + ChronoDuration::hours(1)),
            allow_url_param: true,
        })
        .unwrap();

    let (_rec_b, secret_b) = store
        .create_key(CreateApiKeyRequest {
            name: "header-only-ci".to_owned(),
            owner_user_id: None,
            owner_username: "ci_bot".to_owned(),
            roles: roles.clone(),
            workspace_admin_of: BTreeSet::new(),
            scopes,
            expires_at: None,
            allow_url_param: false,
        })
        .unwrap();

    // Global URL authkey DISABLED by default: Key A works in header, fails in URL!
    let strict_provider = ApiKeyAuthProvider::new(Arc::clone(&store), false);
    let mut hdr = HeaderMap::new();
    hdr.insert(
        API_KEY_HEADER,
        HeaderValue::from_str(secret_a.expose_secret()).unwrap(),
    );
    let p_hdr = strict_provider
        .authenticate(&hdr, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(p_hdr.auth_method, AuthMethod::ApiKeyHeader);
    assert!(ApiKeyStore::principal_has_scope(&p_hdr, "ogc:read"));
    assert!(!ApiKeyStore::principal_has_scope(&p_hdr, "wfs:write"));
    assert!(store.get_key(rec_a.id).unwrap().last_used_at.is_some());

    let url_q_a = format!("service=WMS&authkey={}", secret_a.expose_secret());
    assert!(strict_provider
        .authenticate(&HeaderMap::new(), Some(&url_q_a))
        .await
        .is_err());

    // Global URL authkey ENABLED: Key A works in URL, Key B STILL rejected in URL!
    let legacy_provider = ApiKeyAuthProvider::new(Arc::clone(&store), true);
    let p_url = legacy_provider
        .authenticate(&HeaderMap::new(), Some(&url_q_a))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(p_url.auth_method, AuthMethod::ApiKeyQuery);

    let url_q_b = format!("service=WMS&authkey={}", secret_b.expose_secret());
    assert!(legacy_provider
        .authenticate(&HeaderMap::new(), Some(&url_q_b))
        .await
        .is_err());

    // Expired key rejected.
    let (_rec_exp, secret_exp) = store
        .create_key(CreateApiKeyRequest {
            name: "expired".to_owned(),
            owner_user_id: None,
            owner_username: "old_bot".to_owned(),
            roles,
            workspace_admin_of: BTreeSet::new(),
            scopes: BTreeSet::new(),
            expires_at: Some(Utc::now() - ChronoDuration::seconds(5)),
            allow_url_param: false,
        })
        .unwrap();
    assert!(store
        .verify_key(secret_exp.expose_secret(), false, false)
        .is_err());

    // Revoking Key A immediately invalidates it.
    store.revoke_key(rec_a.id).unwrap();
    assert!(strict_provider.authenticate(&hdr, None).await.is_err());
}

#[tokio::test]
async fn auth_http_basic_oidc_pkce_jwks_and_trusted_proxy_chain() {
    // 1. HTTP Basic provider
    let users = Arc::new(LocalUserStore::for_tests());
    let mut roles = BTreeSet::new();
    roles.insert("ROLE_EDITOR".to_owned());
    users
        .create_user(
            "editor1",
            "Ed1tor!Pass#99",
            roles,
            BTreeSet::new(),
            BTreeSet::new(),
        )
        .unwrap();
    let basic_provider = Arc::new(HttpBasicAuthProvider::new(Arc::clone(&users), None));
    let mut basic_hdrs = HeaderMap::new();
    basic_hdrs.insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!(
            "Basic {}",
            STANDARD.encode("editor1:Ed1tor!Pass#99")
        ))
        .unwrap(),
    );
    let p_basic = basic_provider
        .authenticate(&basic_hdrs, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(p_basic.auth_method, AuthMethod::HttpBasic);
    assert!(p_basic.has_role("ROLE_EDITOR"));

    // 2. OIDC PKCE S256 + JWKS Bearer verifier with nested role mapping
    let mut role_mapping = BTreeMap::new();
    role_mapping.insert(
        "idp_gis_admin".to_owned(),
        SecurityPrincipal::ROLE_ADMIN.to_owned(),
    );
    let oidc_cfg = OidcConfig {
        issuer: "https://idp.example.internal/realms/gis".to_owned(),
        client_id: "geoserver-rs".to_owned(),
        redirect_uri: "https://gis.example.internal/api/v1/auth/oidc/callback".to_owned(),
        authorization_endpoint:
            "https://idp.example.internal/realms/gis/protocol/openid-connect/auth".to_owned(),
        token_endpoint: "https://idp.example.internal/realms/gis/protocol/openid-connect/token"
            .to_owned(),
        jwks_uri: "https://idp.example.internal/realms/gis/protocol/openid-connect/certs"
            .to_owned(),
        scopes: vec!["openid".to_owned(), "profile".to_owned()],
        allowed_audiences: vec!["geoserver-rs".to_owned()],
        allowed_algorithms: vec!["HS256".to_owned()],
        role_claim_path: "realm_access.roles".to_owned(),
        groups_claim_path: Some("groups".to_owned()),
        username_claim: "preferred_username".to_owned(),
        role_mapping,
        jwks_cache_ttl_secs: 300,
        leeway_secs: 30,
    };

    let pkce = OidcPkceFlow::new(oidc_cfg.clone());
    let auth_req = pkce.create_authorization_request().unwrap();
    assert!(auth_req
        .authorization_url
        .as_str()
        .contains("code_challenge_method=S256"));
    assert!(OidcPkceFlow::verify_pkce_s256(
        auth_req.code_verifier.expose_secret(),
        &auth_req.code_challenge
    ));
    assert!(!OidcPkceFlow::verify_pkce_s256(
        "wrong-verifier-of-sufficient-length-12345678901234567890",
        &auth_req.code_challenge
    ));
    assert!(OidcPkceFlow::verify_callback_state(&auth_req.state, &auth_req.state).is_ok());
    assert!(OidcPkceFlow::verify_callback_state(&auth_req.state, "forged").is_err());

    let shared_secret = b"oidc-test-jwk-secret-key-at-least-32-bytes!";
    let jwk = Jwk {
        common: CommonParameters {
            key_id: Some("idp-k1".to_owned()),
            ..CommonParameters::default()
        },
        algorithm: AlgorithmParameters::OctetKey(OctetKeyParameters {
            key_type: OctetKeyType::Octet,
            value: URL_SAFE_NO_PAD.encode(shared_secret),
        }),
    };
    let jwks = Arc::new(JwksCache::from_static(JwkSet { keys: vec![jwk] }));
    let oidc_provider = Arc::new(OidcBearerAuthProvider::new(oidc_cfg, jwks));

    let now = Utc::now().timestamp();
    let mut hdr = Header::new(Algorithm::HS256);
    hdr.kid = Some("idp-k1".to_owned());
    let oidc_jwt = jsonwebtoken::encode(
        &hdr,
        &json!({
            "sub": "user-999",
            "preferred_username": "sso_alice",
            "iss": "https://idp.example.internal/realms/gis",
            "aud": "geoserver-rs",
            "iat": now,
            "nbf": now,
            "exp": now + 600,
            "realm_access": { "roles": ["idp_gis_admin", "ROLE_VIEWER"] },
            "groups": ["cartography"]
        }),
        &EncodingKey::from_secret(shared_secret),
    )
    .unwrap();

    let mut oidc_hdrs = HeaderMap::new();
    oidc_hdrs.insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {oidc_jwt}")).unwrap(),
    );
    let p_oidc = oidc_provider
        .authenticate(&oidc_hdrs, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(p_oidc.username, "sso_alice");
    assert_eq!(p_oidc.auth_method, AuthMethod::Oidc);
    assert!(p_oidc.is_admin()); // mapped from idp_gis_admin
    assert!(p_oidc.groups.contains("cartography"));

    // 3. Trusted Proxy Auth strictly honors peer CIDR!
    let proxy = TrustedProxyAuthProvider::new(TrustedProxyConfig {
        trusted_proxies: vec!["10.0.0.0/24".parse::<IpNet>().unwrap()],
        user_header: "x-remote-user".to_owned(),
        roles_header: Some("x-remote-roles".to_owned()),
        ..TrustedProxyConfig::default()
    });
    let mut proxy_hdrs = HeaderMap::new();
    proxy_hdrs.insert("x-remote-user", HeaderValue::from_static("proxied_bob"));
    proxy_hdrs.insert("x-remote-roles", HeaderValue::from_static("ROLE_EDITOR"));

    // Untrusted peer spoofing proxy headers MUST be ignored (Ok(None)).
    let spoofed = proxy
        .authenticate_from_peer(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 5)), &proxy_hdrs)
        .unwrap();
    assert!(spoofed.is_none());

    // Trusted proxy peer authenticates cleanly.
    let trusted = proxy
        .authenticate_from_peer(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 42)), &proxy_hdrs)
        .unwrap()
        .unwrap();
    assert_eq!(trusted.username, "proxied_bob");
    assert_eq!(trusted.auth_method, AuthMethod::ProxyHeader);
    assert!(trusted.has_role("ROLE_EDITOR"));

    // AuthChain integrates TrustedProxy + OIDC + Basic in order.
    let chain = AuthChain::new(AuthChainConfig::server_headless(false))
        .with_trusted_proxy(proxy)
        .with_provider(oidc_provider)
        .with_provider(basic_provider);
    let res = chain
        .authenticate_request(
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 5)),
            &Method::GET,
            &Uri::from_static("/api/v1/workspaces"),
            &oidc_hdrs,
        )
        .await
        .unwrap();
    assert_eq!(res.username, "sso_alice");
}

// ============================================================================
// 3. GeoFence-Grade Stream-Level ACL & QueryRewriter Tests
// ============================================================================

#[test]
fn acl_role_hierarchy_cycle_detection_workspace_admin_and_admin_path() {
    let mut hierarchy = RoleHierarchy::with_builtins();
    hierarchy
        .add_role(RoleDefinition::new(
            "ROLE_SENIOR_EDITOR",
            Some("ROLE_EDITOR".to_owned()),
        ))
        .unwrap();
    hierarchy
        .add_group(GroupDefinition::new(
            "provincial_editors",
            vec!["ROLE_SENIOR_EDITOR".to_owned()],
        ))
        .unwrap();

    // Direct and transitive cycles are rejected!
    assert!(hierarchy
        .add_role(RoleDefinition::new(
            "ROLE_VIEWER",
            Some("ROLE_SENIOR_EDITOR".to_owned())
        ))
        .is_err());

    let ws_owned = WorkspaceId::new();
    let ws_other = WorkspaceId::new();
    let mut principal = SecurityPrincipal::anonymous();
    principal.auth_method = AuthMethod::JwtBearer;
    principal.username = "ws_mgr".to_owned();
    principal.roles = BTreeSet::new();
    principal.groups.insert("provincial_editors".to_owned());
    principal.workspace_admin_of.insert(ws_owned);

    let eff = hierarchy.effective_roles(&principal);
    assert!(eff.contains("ROLE_SENIOR_EDITOR"));
    assert!(eff.contains("ROLE_EDITOR"));
    assert!(eff.contains("ROLE_VIEWER"));

    let engine = DefaultAclEngine::new(Arc::new(hierarchy))
        .with_admin_path_acl(AdminPathAcl::default_hardened())
        .with_workspace_id("henan", ws_owned)
        .with_workspace_id("secret_ws", ws_other);

    // WorkspaceAdmin gets full access to own workspace, denied on other workspace.
    let index = CompiledAclIndex::compile(vec![], false, CatalogMode::Hide);
    let ctx = RequestContext::new(RuntimeMode::ServerHeadless, principal.clone());
    let own_target = AclTarget {
        workspace: "henan".to_owned(),
        layer: "parcels".to_owned(),
        service: "WFS".to_owned(),
        operation: "Transaction".to_owned(),
    };
    let report = engine
        .evaluate_with_explanation(&index, &ctx, &own_target, AccessMode::Write)
        .unwrap();
    assert!(report.decision.allowed);
    assert!(report.bypassed_as_workspace_admin);

    let other_target = AclTarget {
        workspace: "secret_ws".to_owned(),
        layer: "parcels".to_owned(),
        service: "WFS".to_owned(),
        operation: "GetFeature".to_owned(),
    };
    let other_dec = engine
        .evaluate(&index, &ctx, &other_target, AccessMode::Read)
        .unwrap();
    assert!(!other_dec.allowed);

    // Admin path ACL: WorkspaceAdmin can manage own workspace, denied on /api/v1/security/users!
    assert!(
        engine
            .evaluate_admin_path(
                &principal,
                "PUT",
                "/api/v1/workspaces/henan",
                Some(ws_owned)
            )
            .allowed
    );
    assert!(
        !engine
            .evaluate_admin_path(
                &principal,
                "PUT",
                "/api/v1/workspaces/secret_ws",
                Some(ws_other)
            )
            .allowed
    );
    assert!(
        !engine
            .evaluate_admin_path(&principal, "POST", "/api/v1/security/users", None)
            .allowed
    );
}

#[test]
fn acl_geofence_row_col_spatial_clip_write_validation_raster_mask_and_tester() {
    let hierarchy = Arc::new(RoleHierarchy::with_builtins());
    let engine =
        DefaultAclEngine::new(hierarchy).with_anonymous_policy(AnonymousPolicy::EvaluateRules);

    // Rule 10 (priority 10): Deny WFS Transaction for ROLE_VIEWER with CatalogMode::Challenge.
    let mut r_deny_write = make_rule(10, AclEffect::Deny, AccessMode::Write);
    r_deny_write.role_match = Some("ROLE_VIEWER".to_owned());
    r_deny_write.service_match = Some("WFS".to_owned());
    r_deny_write.operation_match = Some("Transaction".to_owned());
    r_deny_write.catalog_mode = CatalogMode::Challenge;

    // Rule 20 (priority 20): Allow ROLE_VIEWER on workspace "cn" from 10.0.0.0/8 with
    // row CQL2 filter, column whitelist, and WKT AllowedArea polygon [110..115, 32..36].
    let mut r_allow_cn = make_rule(20, AclEffect::Allow, AccessMode::Read);
    r_allow_cn.role_match = Some("ROLE_VIEWER".to_owned());
    r_allow_cn.ip_range = Some("10.0.0.0/8".parse().unwrap());
    r_allow_cn.workspace_match = Some("cn".to_owned());
    r_allow_cn.layer_match = Some("cities*".to_owned());
    r_allow_cn.cql2_filter = Some("region = 'henan' AND classification <> 'top_secret'".to_owned());
    r_allow_cn.allowed_attributes = Some(vec!["id".to_owned(), "name".to_owned()]);
    r_allow_cn.allowed_area =
        Some(parse_allowed_area("POLYGON ((110 32, 115 32, 115 36, 110 36, 110 32))").unwrap());
    r_allow_cn.allowed_area_crs = Some(CrsRef::epsg(4326));

    // Rule 30 (priority 30): Allow ROLE_EDITOR to write inside GeoJSON AllowedArea [111..114, 33..35]
    // with write CQL2 filter and writable attribute whitelist.
    let mut r_editor_write = make_rule(5, AclEffect::Allow, AccessMode::Write);
    r_editor_write.role_match = Some("ROLE_EDITOR".to_owned());
    r_editor_write.workspace_match = Some("cn".to_owned());
    r_editor_write.layer_match = Some("cities*".to_owned());
    r_editor_write.cql2_filter = Some("region = 'henan'".to_owned());
    r_editor_write.allowed_attributes = Some(vec!["name".to_owned(), "region".to_owned()]);
    let geojson_fence = r#"{
        "type": "Feature",
        "properties": {},
        "geometry": {
            "type": "Polygon",
            "coordinates": [[[111.0, 33.0], [114.0, 33.0], [114.0, 35.0], [111.0, 35.0], [111.0, 33.0]]]
        }
    }"#;
    r_editor_write.allowed_area = Some(parse_allowed_area(geojson_fence).unwrap());
    r_editor_write.allowed_area_crs = Some(CrsRef::epsg(4326));

    // Rule 40 (priority 40): Deny secret_layer with CatalogMode::Mixed.
    let mut r_secret_mixed = make_rule(40, AclEffect::Deny, AccessMode::Read);
    r_secret_mixed.layer_match = Some("secret_layer".to_owned());
    r_secret_mixed.catalog_mode = CatalogMode::Mixed;

    let index = CompiledAclIndex::compile(
        vec![
            r_deny_write,
            r_allow_cn.clone(),
            r_editor_write,
            r_secret_mixed,
        ],
        false,
        CatalogMode::Hide,
    );

    // Caller with ROLE_EDITOR (inherits ROLE_VIEWER!) from 10.1.2.3
    let mut editor = SecurityPrincipal::anonymous();
    editor.auth_method = AuthMethod::JwtBearer;
    editor.username = "alice".to_owned();
    editor.roles = BTreeSet::from(["ROLE_EDITOR".to_owned()]);
    let ctx = RequestContext::new(RuntimeMode::ServerHeadless, editor.clone())
        .with_client_ip(IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3)));

    let target = AclTarget {
        workspace: "cn".to_owned(),
        layer: "cities_2026".to_owned(),
        service: "WFS".to_owned(),
        operation: "GetFeature".to_owned(),
    };

    // Evaluate with ACL Rule Tester explanation!
    let report = engine
        .evaluate_with_explanation(&index, &ctx, &target, AccessMode::Read)
        .unwrap();
    assert!(report.decision.allowed);
    assert_eq!(report.decision.matched_rule_id, Some(r_allow_cn.id));
    assert!(report.effective_roles.contains("ROLE_VIEWER"));
    assert!(!report.trace.is_empty());
    // Cache isolation hash differs from unrestricted.
    assert_ne!(report.cache_key_hash, "unrestricted");
    assert_eq!(
        compute_acl_cache_key(&AclDecision::allow_all()),
        "unrestricted"
    );

    // Rewrite VectorQuery: row CQL2 conjoined via AND, columns intersected, BBOX shrunk, clip_geometry attached.
    let mut query = VectorQuery::new("cities_2026")
        .with_bbox(
            BBox2D::new(108.0, 30.0, 114.0, 35.0).unwrap(),
            Some(CrsRef::epsg(4326)),
        )
        .with_filter(Expr::Binary {
            op: BinaryOp::Gt,
            left: Box::new(Expr::Property("pop".into())),
            right: Box::new(Expr::Literal(Literal::Int(10_000))),
        });
    query.properties = Some(vec!["name".to_owned(), "secret_salary".to_owned()]);

    let keep = engine
        .rewrite_vector_query(&report.decision, &mut query)
        .unwrap();
    assert!(keep);
    assert!(matches!(
        query.filter,
        Some(Expr::Binary {
            op: BinaryOp::And,
            ..
        })
    ));
    assert_eq!(query.properties, Some(vec!["name".to_owned()]));
    assert_eq!(query.bbox, BBox2D::new(110.0, 32.0, 114.0, 35.0));
    assert!(query.clip_geometry.is_some());

    // Disjoint VectorQuery BBOX short-circuits to Ok(false).
    let mut disjoint_q = VectorQuery::new("cities_2026").with_bbox(
        BBox2D::new(0.0, 0.0, 10.0, 10.0).unwrap(),
        Some(CrsRef::epsg(4326)),
    );
    assert!(!engine
        .rewrite_vector_query(&report.decision, &mut disjoint_q)
        .unwrap());

    // Stream-level feature clipping & attribute projection!
    let rewriter = QueryRewriter::default();
    let mut feat = Feature {
        id: "f1".to_owned(),
        geometry: Some(Geometry::Polygon(square_poly(108.0, 33.0, 112.0, 35.0))),
        properties: BTreeMap::from([
            ("id".to_owned(), PropertyValue::Int(1)),
            (
                "name".to_owned(),
                PropertyValue::String("Zhengzhou".to_owned()),
            ),
            ("secret_salary".to_owned(), PropertyValue::Int(999999)),
        ]),
    };
    assert!(rewriter
        .filter_and_clip_feature(&report.decision, &mut feat, Some(&CrsRef::epsg(4326)))
        .unwrap());
    assert!(!feat.properties.contains_key("secret_salary"));
    assert_eq!(feat.properties.len(), 2);
    let clipped_bbox = gs_geo::geometry_bbox(feat.geometry.as_ref().unwrap()).unwrap();
    assert!((clipped_bbox.min_x - 110.0).abs() < 1e-6);
    assert!((clipped_bbox.max_x - 112.0).abs() < 1e-6);

    // Feature completely outside AllowedArea is dropped.
    let mut outside_feat = Feature {
        id: "f2".to_owned(),
        geometry: Some(Geometry::Point(Point::new(120.0, 40.0))),
        properties: BTreeMap::new(),
    };
    assert!(!rewriter
        .filter_and_clip_feature(
            &report.decision,
            &mut outside_feat,
            Some(&CrsRef::epsg(4326))
        )
        .unwrap());

    // Write-ACL validation (WFS-T): inside fence + valid write CQL2 + allowed attrs succeeds!
    let write_target = AclTarget {
        workspace: "cn".to_owned(),
        layer: "cities_2026".to_owned(),
        service: "WFS".to_owned(),
        operation: "Transaction".to_owned(),
    };
    let write_dec = engine
        .evaluate(&index, &ctx, &write_target, AccessMode::Write)
        .unwrap();
    assert!(write_dec.allowed);
    let ok_props = BTreeMap::from([
        (
            "name".to_owned(),
            PropertyValue::String("Luoyang".to_owned()),
        ),
        (
            "region".to_owned(),
            PropertyValue::String("henan".to_owned()),
        ),
    ]);
    assert!(rewriter
        .validate_write_feature(
            &write_dec,
            &ok_props,
            Some(&Geometry::Point(Point::new(112.5, 34.0))),
            Some(&CrsRef::epsg(4326))
        )
        .is_ok());
    // Outside write fence rejected!
    assert!(rewriter
        .validate_write_feature(
            &write_dec,
            &ok_props,
            Some(&Geometry::Point(Point::new(114.9, 34.0))),
            Some(&CrsRef::epsg(4326))
        )
        .is_err());
    // Wrong write CQL2 filter rejected!
    let bad_region = BTreeMap::from([
        (
            "name".to_owned(),
            PropertyValue::String("Beijing".to_owned()),
        ),
        (
            "region".to_owned(),
            PropertyValue::String("beijing".to_owned()),
        ),
    ]);
    assert!(rewriter
        .validate_write_feature(
            &write_dec,
            &bad_region,
            Some(&Geometry::Point(Point::new(112.5, 34.0))),
            Some(&CrsRef::epsg(4326))
        )
        .is_err());
    // Unauthorized writable column rejected!
    let bad_col = BTreeMap::from([
        (
            "region".to_owned(),
            PropertyValue::String("henan".to_owned()),
        ),
        (
            "classification".to_owned(),
            PropertyValue::String("public".to_owned()),
        ),
    ]);
    assert!(rewriter
        .validate_write_feature(
            &write_dec,
            &bad_col,
            Some(&Geometry::Point(Point::new(112.5, 34.0))),
            Some(&CrsRef::epsg(4326))
        )
        .is_err());

    // RasterReadPlan rewrite with EPSG:4326 -> EPSG:3857 automatic CRS reconciliation & Alpha mask!
    let mut rplan = RasterReadPlan {
        bbox: BBox2D::new(12_000_000.0, 3_500_000.0, 13_000_000.0, 4_500_000.0).unwrap(),
        target_crs: Some(CrsRef::epsg(3857)),
        out_width: 4,
        out_height: 4,
        bands: None,
        overview_policy: OverviewPolicy::Auto,
        resampling: ResamplingMethod::Bilinear,
        dimensions: DimensionSlice::default(),
        acl_clip_geometry: None,
    };
    assert!(engine
        .rewrite_raster_plan(&report.decision, &mut rplan)
        .unwrap());
    assert!(rplan.acl_clip_geometry.is_some());
    assert!(rplan.bbox.min_x > 12_200_000.0); // ~110 deg in 3857 is ~12.245M m!

    // Raster alpha mask masks pixels outside AllowedArea to 0 (sample_as_f64 -> None) and keeps inside pixels 255!
    let mut rbuf = RasterTileBuffer {
        width: 4,
        height: 4,
        band_count: 1,
        bounds: BBox2D::new(108.0, 30.0, 116.0, 38.0).unwrap(), // 2 deg per pixel
        crs: CrsRef::epsg(4326),
        nodata: vec![None],
        data: RasterSampleData::F32(vec![42.0; 16]),
        alpha_mask: None,
    };
    rewriter
        .apply_raster_mask(&report.decision, &mut rbuf)
        .unwrap();
    // Pixel (0, 0) center is (109, 37) -> outside [110..115, 32..36] -> masked!
    assert_eq!(rbuf.sample_as_f64(0, 0, 0), None);
    // Pixel (1, 1) center is (111, 35) -> inside [110..115, 32..36] -> visible!
    assert_eq!(rbuf.sample_as_f64(0, 1, 1), Some(42.0));

    // CatalogMode error & capabilities visibility checks: HIDE vs MIXED vs CHALLENGE.
    let hide_dec = AclDecision::deny(CatalogMode::Hide, None);
    assert!(!visible_in_capabilities(&hide_dec));
    assert!(matches!(
        decision_to_access_error(&hide_dec, &editor, "cn:hidden"),
        GsError::NotFound { .. }
    ));

    let mixed_dec = engine
        .evaluate(
            &index,
            &ctx,
            &AclTarget {
                workspace: "cn".to_owned(),
                layer: "secret_layer".to_owned(),
                service: "WMS".to_owned(),
                operation: "GetMap".to_owned(),
            },
            AccessMode::Read,
        )
        .unwrap();
    assert!(!mixed_dec.allowed);
    assert!(!visible_in_capabilities(&mixed_dec));
    assert!(matches!(
        decision_to_access_error(&mixed_dec, &editor, "cn:secret_layer"),
        GsError::Forbidden { .. }
    ));
    assert!(matches!(
        decision_to_access_error(
            &mixed_dec,
            &SecurityPrincipal::anonymous(),
            "cn:secret_layer"
        ),
        GsError::Unauthorized { .. }
    ));

    let chal_dec = AclDecision::deny(CatalogMode::Challenge, None);
    assert!(visible_in_capabilities(&chal_dec));
}

// ============================================================================
// 4. Web Security Hardening Tests (SSRF, Headers, SQL View, Redaction, Path Guard, Limits)
// ============================================================================

#[test]
fn ssrf_blocks_private_loopback_metadata_ipv4_mapped_and_redirect_hops() {
    let guard = DefaultOutboundUrlGuard::default();

    let blocked_urls = [
        "http://127.0.0.1/admin",
        "http://127.10.20.30:8080/wms",
        "http://localhost/geoserver",
        "http://sub.localhost/geoserver",
        "http://0.0.0.0/",
        "http://10.0.0.1/internal",
        "http://172.16.5.4/internal",
        "http://192.168.1.100/router",
        "http://169.254.169.254/latest/meta-data/",
        "http://100.100.100.200/latest/meta-data/",
        "http://metadata.google.internal/computeMetadata/v1/",
        "http://[::1]/",
        "http://[::ffff:127.0.0.1]/",
        "http://[::ffff:169.254.169.254]/latest/meta-data/",
        "http://[fd00:ec2::254]/latest/meta-data/",
        "http://[fe80::1]/",
        "file:///etc/passwd",
        "gopher://127.0.0.1:6379/_INFO",
        "https://user:secret@maps.example.com/wms",
    ];
    for raw in blocked_urls {
        let u = Url::parse(raw).unwrap();
        assert!(
            guard.validate_url(&u).is_err(),
            "expected SSRF guard to block '{raw}'"
        );
    }

    assert!(is_forbidden_ip(IpAddr::V6(
        "::ffff:169.254.169.254".parse::<Ipv6Addr>().unwrap()
    )));
    assert!(!is_forbidden_ip(IpAddr::V4(Ipv4Addr::new(
        93, 184, 216, 34
    ))));

    // Public HTTPS URL allowed.
    let public = Url::parse("https://maps.example.com/wms?request=GetCapabilities").unwrap();
    assert!(guard.validate_url(&public).is_ok());

    // Redirect hop from public URL to cloud metadata MUST be blocked!
    assert!(guard
        .validate_redirect_hop(&public, "http://169.254.169.254/latest/meta-data/", 0)
        .is_err());

    // Redirect hop within public domain allowed up to max_redirects.
    let hopped = guard.validate_redirect_hop(&public, "/v2/wms", 0).unwrap();
    assert_eq!(hopped.as_str(), "https://maps.example.com/v2/wms");
    assert!(guard.validate_redirect_hop(&public, "/v2/wms", 5).is_err());

    // Explicit allowlist permits admin-approved internal WMS server.
    let allowlisted = DefaultOutboundUrlGuard::new(SsrfConfig {
        allowed_hosts: vec!["wms.corp.internal".to_owned(), "*.gis.lan".to_owned()],
        allowed_cidrs: vec!["10.20.30.0/24".parse().unwrap()],
        ..SsrfConfig::default()
    });
    assert!(allowlisted
        .validate_url(&Url::parse("https://wms.corp.internal/wms").unwrap())
        .is_ok());
    assert!(allowlisted
        .validate_url(&Url::parse("https://tile1.gis.lan/wmts").unwrap())
        .is_ok());
    assert!(allowlisted
        .validate_url(&Url::parse("http://10.20.30.5/wms").unwrap())
        .is_ok());
    // Unlisted internal IP still blocked!
    assert!(allowlisted
        .validate_url(&Url::parse("http://10.20.99.5/wms").unwrap())
        .is_err());
}

#[tokio::test]
async fn security_headers_layer_injects_csp_nosniff_referrer_frame_and_hsts() {
    let cfg = SecurityHeadersConfig::default().with_hsts(HstsConfig::default());
    let app = ok_router().layer(SecurityHeadersLayer::new(cfg));

    let resp = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let csp = resp
        .headers()
        .get(CONTENT_SECURITY_POLICY)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(csp.contains("default-src 'self'"));
    assert!(csp.contains("frame-ancestors 'none'"));
    assert_eq!(
        resp.headers().get(X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );
    assert_eq!(resp.headers().get(REFERRER_POLICY).unwrap(), "no-referrer");
    assert_eq!(resp.headers().get(X_FRAME_OPTIONS).unwrap(), "DENY");
    assert!(resp
        .headers()
        .get(STRICT_TRANSPORT_SECURITY)
        .unwrap()
        .to_str()
        .unwrap()
        .contains("max-age=31536000"));
}

#[test]
fn sql_view_param_validator_enforces_anchored_regex_and_blocks_injection() {
    // Missing regex or invalid default fails closed at compile time!
    assert!(
        SqlViewParamValidator::compile(vec![SqlViewParamSpec::new("year", "2026", "")]).is_err()
    );
    assert!(SqlViewParamValidator::compile(vec![SqlViewParamSpec::new(
        "year",
        "not_a_year",
        r"[0-9]{4}"
    )])
    .is_err());

    let validator = SqlViewParamValidator::compile(vec![
        SqlViewParamSpec::new("year", "2026", r"[0-9]{4}"),
        SqlViewParamSpec::new("region", "CN", r"[A-Za-z0-9_\-]{1,16}"),
    ])
    .unwrap();

    // Valid KVP fills missing defaults.
    let ok = validator.parse_and_validate_kvp("year:2025").unwrap();
    assert_eq!(ok.get("year"), Some("2025"));
    assert_eq!(ok.get("region"), Some("CN"));

    // SQL injection attempts with valid prefixes or newlines MUST be rejected by \A(?:...)\z anchoring!
    assert!(validator
        .parse_and_validate_kvp("year:2025 OR 1=1")
        .is_err());
    assert!(validator
        .parse_and_validate_kvp("year:2025; DROP TABLE layers;--")
        .is_err());
    assert!(validator
        .parse_and_validate_kvp(r"year:2025\; DROP TABLE layers;--")
        .is_err());
    assert!(validator
        .parse_and_validate_kvp("year:2025\nUNION SELECT 1")
        .is_err());
    // Unknown parameter rejected!
    assert!(validator.parse_and_validate_kvp("evil:1").is_err());
}

#[test]
fn log_redactor_scrubs_authkey_passwords_bearer_basic_api_keys_and_json() {
    let redactor = LogRedactor::new();

    let url_scrubbed = redactor
        .redact_url("https://dbuser:SuperPass123@gis.example.com/geoserver/wms?service=WMS&authkey=gs_ak_12345678_secretval&layers=roads");
    assert!(!url_scrubbed.contains("SuperPass123"));
    assert!(!url_scrubbed.contains("gs_ak_12345678_secretval"));
    assert!(url_scrubbed.contains(&format!("authkey={REDACTED_MARKER}")));
    assert!(url_scrubbed.contains("layers=roads"));

    let text_scrubbed = redactor.redact_text(
        "failed auth Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.abc.def with token=gs_dt_topsecret and password=MyPassword!1",
    );
    assert!(!text_scrubbed.contains("eyJhbGciOiJIUzI1NiJ9"));
    assert!(!text_scrubbed.contains("gs_dt_topsecret"));
    assert!(!text_scrubbed.contains("MyPassword!1"));

    let mut hdrs = HeaderMap::new();
    hdrs.insert(AUTHORIZATION, HeaderValue::from_static("Bearer secret-jwt"));
    hdrs.insert(
        API_KEY_HEADER,
        HeaderValue::from_static("gs_ak_deadbeef_xxx"),
    );
    hdrs.insert(HOST, HeaderValue::from_static("gis.example.com"));
    let clean_hdrs = redactor.redact_headers(&hdrs);
    assert_eq!(
        clean_hdrs.get("authorization").map(String::as_str),
        Some(REDACTED_MARKER)
    );
    assert_eq!(
        clean_hdrs.get("x-api-key").map(String::as_str),
        Some(REDACTED_MARKER)
    );
    assert_eq!(
        clean_hdrs.get("host").map(String::as_str),
        Some("gis.example.com")
    );

    let clean_json = redactor.redact_json(&json!({
        "name": "pg_store",
        "db_password": "very-secret-db-password",
        "nested": { "api_key": "gs_ak_11223344_secret", "safe": "ok" }
    }));
    assert_eq!(clean_json["db_password"], REDACTED_MARKER);
    assert_eq!(clean_json["nested"]["api_key"], REDACTED_MARKER);
    assert_eq!(clean_json["nested"]["safe"], "ok");
}

#[test]
fn local_path_guard_and_parser_limits_enforce_boundaries() {
    let allowed_dir = tempfile::tempdir().unwrap();
    let outside_dir = tempfile::tempdir().unwrap();

    let ok_file = allowed_dir.path().join("cities.gpkg");
    std::fs::write(&ok_file, b"gpkg-data").unwrap();
    let bad_ext_file = allowed_dir.path().join("script.exe");
    std::fs::write(&bad_ext_file, b"mz").unwrap();
    let secret_file = outside_dir.path().join("secret.gpkg");
    std::fs::write(&secret_file, b"secret").unwrap();

    let guard = LocalPathGuard::new(LocalPathGuardConfig {
        allowed_roots: vec![allowed_dir.path().to_path_buf()],
        allow_symlinks: false,
        allowed_extensions: Some(BTreeSet::from(["gpkg".to_owned(), "tif".to_owned()])),
    })
    .unwrap();

    assert!(guard.validate_existing_path(&ok_file).is_ok());
    assert!(guard.validate_existing_path(&bad_ext_file).is_err());
    assert!(guard.validate_existing_path(&secret_file).is_err());
    assert!(guard
        .validate_existing_path(&allowed_dir.path().join("..").join("secret.gpkg"))
        .is_err());
    assert!(guard
        .validate_target_path(&allowed_dir.path().join("new_layer.tif"))
        .is_ok());

    // Parser limits: XXE DOCTYPE/ENTITY, deep JSON, forbidden upload ext.
    assert!(validate_xml_payload_safe(
        b"<!DOCTYPE foo [<!ENTITY xxe SYSTEM 'file:///etc/passwd'>]><a/>",
        1024
    )
    .is_err());
    assert!(validate_xml_payload_safe(b"<GetFeature/>", 1024).is_ok());

    let deep = json!([[[[[1]]]]]);
    assert!(validate_json_depth(&deep, 3).is_err());
    assert!(validate_json_depth(&deep, 6).is_ok());

    let limits = ParserLimitsConfig::default();
    assert!(validate_upload_metadata("roads.gpkg", 1024, &limits).is_ok());
    assert!(validate_upload_metadata("evil.sh", 1024, &limits).is_err());
    assert!(validate_upload_metadata("../escape.gpkg", 1024, &limits).is_err());
}

// ============================================================================
// 5. QoS Tower Layers Tests (Concurrency Isolation, Token Bucket, IP ACL, 429/503)
// ============================================================================

#[tokio::test]
async fn qos_isolates_pools_returns_503_on_queue_timeout_429_on_bucket_403_on_ip() {
    assert_eq!(classify_qos_pool("/api/v1/layers", None), QosPool::Admin);
    assert_eq!(
        classify_qos_pool("/tiles/a/0/0/0.pbf", None),
        QosPool::TileHit
    );
    assert_eq!(classify_qos_pool("/geoserver/wcs", None), QosPool::Wcs);
    assert_eq!(
        classify_qos_pool("/geoserver/wfs", None),
        QosPool::WfsExport
    );
    assert_eq!(
        classify_qos_pool("/geoserver/ogc/processes/v1/jobs", None),
        QosPool::Process
    );
    assert_eq!(
        classify_qos_pool("/geoserver/wms", Some("service=WMS&tiled=true")),
        QosPool::TileHit
    );

    // 1. Pool isolation & 503 queue timeout: WCS capped at 1, TileHit & Admin remain responsive!
    let mut pool_limits = BTreeMap::new();
    pool_limits.insert(QosPool::Wcs, 1);
    pool_limits.insert(QosPool::TileHit, 4);
    pool_limits.insert(QosPool::Admin, 4);
    let gov = Arc::new(QosGovernor::new(QosConfig {
        global_max_concurrency: 2,
        pool_limits,
        queue_timeout_ms: 40,
        pool_execution_timeouts_ms: BTreeMap::new(),
        per_ip_rate_limit: None,
        per_user_rate_limit: None,
        ip_access_list: IpAccessList {
            allow_list: vec![
                "10.0.0.0/8".parse().unwrap(),
                "127.0.0.1/32".parse().unwrap(),
            ],
            deny_list: vec!["10.99.0.0/16".parse().unwrap()],
        },
        admin_bypasses_global_cap: true,
    }));

    // Hold the single WCS slot.
    let held_wcs = gov
        .acquire(QosPool::Wcs, IpAddr::V4(Ipv4Addr::LOCALHOST), None)
        .await
        .unwrap();

    let app = ok_router().layer(QosLayer::new(Arc::clone(&gov)));

    // Second WCS request hits queue timeout -> 503 Service Unavailable + Retry-After!
    let wcs_req = Request::builder()
        .uri("/geoserver/wcs")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(wcs_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(resp.headers().get(RETRY_AFTER).is_some());

    // Meanwhile TileHit succeeds with 200 OK (isolated pool!).
    let tile_req = Request::builder()
        .uri("/tiles/layer/0/0/0.pbf")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(tile_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // Denied IP CIDR gets 403 Forbidden (deny overrides allow!).
    let mut denied_req = Request::builder()
        .uri("/tiles/layer/0/0/0.pbf")
        .body(Body::empty())
        .unwrap();
    denied_req
        .extensions_mut()
        .insert(ClientPeerIp(IpAddr::V4(Ipv4Addr::new(10, 99, 1, 5))));
    let resp = app.clone().oneshot(denied_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // Admin bypasses global concurrency cap even when global slots are full!
    let held_tile = gov
        .acquire(QosPool::TileHit, IpAddr::V4(Ipv4Addr::LOCALHOST), None)
        .await
        .unwrap();
    let admin_req = Request::builder()
        .uri("/api/v1/workspaces")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(admin_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    drop(held_wcs);
    drop(held_tile);
    assert_eq!(gov.metrics().active_requests, 0);

    // 2. Per-IP token bucket throttling -> 429 Too Many Requests + Retry-After!
    let rate_gov = Arc::new(QosGovernor::new(QosConfig {
        per_ip_rate_limit: Some(TokenBucketConfig {
            capacity: 2.0,
            refill_per_sec: 0.5,
            max_tracked_keys: 100,
        }),
        ..QosConfig::default()
    }));
    let rate_app = ok_router().layer(QosLayer::new(rate_gov));
    for expected in [
        StatusCode::OK,
        StatusCode::OK,
        StatusCode::TOO_MANY_REQUESTS,
    ] {
        let mut req = Request::builder()
            .uri("/tiles/layer/0/0/0.pbf")
            .body(Body::empty())
            .unwrap();
        req.extensions_mut()
            .insert(ClientPeerIp(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))));
        let resp: Response = rate_app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), expected);
        if expected == StatusCode::TOO_MANY_REQUESTS {
            assert!(resp.headers().get(RETRY_AFTER).is_some());
        }
    }

    // Direct TokenBucketLimiter deterministic refill check.
    let bucket = TokenBucketLimiter::new(TokenBucketConfig {
        capacity: 1.0,
        refill_per_sec: 10.0,
        max_tracked_keys: 10,
    });
    let t0 = Instant::now();
    assert!(bucket.try_acquire_at("u1", 1.0, t0).is_ok());
    assert!(bucket.try_acquire_at("u1", 1.0, t0).is_err());
    assert!(bucket
        .try_acquire_at("u1", 1.0, t0 + Duration::from_millis(120))
        .is_ok());
}

// ============================================================================
// 6. Structured AuditLogger Tests
// ============================================================================

#[tokio::test]
async fn audit_logger_redacts_secrets_samples_acl_denials_queries_and_purges() {
    let sink = Arc::new(InMemoryAuditSink::new(100));
    let logger = AuditLogger::new(
        vec![sink.clone()],
        AuditRetentionPolicy {
            retention_days: 30,
            acl_denial_sample_rate: 0.5, // record 1 of every 2 denials
        },
    );

    let ctx = RequestContext::system(RuntimeMode::ServerHeadless)
        .with_client_ip(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 7)));

    // Mutation with secrets in before/after JSON MUST be scrubbed before reaching sink!
    logger
        .log_mutation(
            &ctx,
            AuditCategory::CatalogMutation,
            "store.update",
            "store",
            "pg_main",
            Some(json!({ "host": "db1", "password": "old-secret-password" })),
            Some(json!({ "host": "db1", "password": "new-secret-password" })),
        )
        .await
        .unwrap();

    logger
        .log_login_failure(
            "mallory",
            AuthMethod::HttpBasic,
            IpAddr::V4(Ipv4Addr::new(198, 51, 100, 9)),
            "bad credentials Bearer leaked-jwt-token",
            Some(ctx.request_id),
        )
        .await
        .unwrap();

    // Sampled ACL denials: 4 calls at 0.5 rate -> 2 emitted.
    let mut emitted = 0;
    for _ in 0..4 {
        if logger
            .log_acl_denial(&ctx, "layer", "cn:secret", "WMS:GetMap", "denied by rule")
            .await
            .unwrap()
        {
            emitted += 1;
        }
    }
    assert_eq!(emitted, 2);
    assert_eq!(sink.len(), 4);

    // Verify zero secrets persisted in sink.
    let mutations = sink.query(&AuditQueryFilter {
        category: Some(AuditCategory::CatalogMutation),
        ..AuditQueryFilter::default()
    });
    assert_eq!(mutations.len(), 1);
    assert_eq!(
        mutations[0].after_state.as_ref().unwrap()["password"],
        REDACTED_MARKER
    );

    let failures = sink.query(&AuditQueryFilter {
        outcome: Some(AuditOutcome::Failure),
        ..AuditQueryFilter::default()
    });
    assert_eq!(failures.len(), 1);
    assert!(!failures[0]
        .detail
        .as_deref()
        .unwrap()
        .contains("leaked-jwt-token"));

    // NDJSON export produces valid JSON lines.
    let ndjson = sink.export_ndjson(&AuditQueryFilter::default());
    assert_eq!(ndjson.lines().count(), 4);
    for line in ndjson.lines() {
        let parsed: serde_json::Value = serde_json::from_str(line).unwrap();
        assert!(parsed.get("action").is_some());
    }

    // Retention purge removes records older than retention_days when `now` advances.
    let purged = sink.purge_expired(
        logger.retention_policy(),
        Utc::now() + ChronoDuration::days(31),
    );
    assert_eq!(purged, 4);
    assert!(sink.is_empty());
}
