//! Comprehensive Axum `oneshot` integration tests for `gs-admin-api`.

use crate::pagination::sha256_hex;
use crate::{build_admin_router, AdminConfig, AdminState};
use axum::body::{to_bytes, Body};
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use gs_kernel::{MasterKey, RuntimeMode, SecretString, REDACTED_MARKER};
use serde_json::{json, Value};
use std::io::{Cursor, Write};
use std::sync::Arc;
use tempfile::TempDir;
use tower::ServiceExt;

const TEST_SESSION_TOKEN: &str = "test-desktop-session-token-256bit-secret-value";

struct TestHarness {
    _tmp: TempDir,
    state: Arc<AdminState>,
    router: Router,
    allowed_dir: std::path::PathBuf,
}

impl TestHarness {
    fn new(mode: RuntimeMode) -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let data_dir = tmp.path().join("data_dir");
        let allowed_dir = tmp.path().join("allowed_local");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&allowed_dir).unwrap();

        let cfg = AdminConfig {
            mode,
            data_dir,
            allowed_local_roots: vec![allowed_dir.clone()],
            desktop_session_token: Some(SecretString::new(TEST_SESSION_TOKEN.to_owned())),
            max_login_failures: 3,
            ..AdminConfig::default()
        };
        let state = AdminState::new(cfg);
        state
            .seed_admin_user("admin", "StrongPass!2026")
            .expect("seed admin");
        state
            .seed_user(
                "viewer",
                "ViewerPass!2026",
                vec!["ROLE_AUTHENTICATED".to_owned()],
            )
            .expect("seed viewer");
        let router = build_admin_router(Arc::clone(&state));
        Self {
            _tmp: tmp,
            state,
            router,
            allowed_dir,
        }
    }

    async fn send(&self, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let resp = self
            .router
            .clone()
            .oneshot(req)
            .await
            .expect("oneshot response");
        let status = resp.status();
        let headers = resp.headers().clone();
        let body = to_bytes(resp.into_body(), 16 * 1024 * 1024)
            .await
            .expect("body bytes")
            .to_vec();
        (status, headers, body)
    }

    async fn auth_json(
        &self,
        method: Method,
        uri: &str,
        payload: Option<Value>,
        extra_headers: &[(&str, &str)],
    ) -> (StatusCode, axum::http::HeaderMap, Value) {
        let mut builder = Request::builder().method(method).uri(uri).header(
            header::AUTHORIZATION,
            format!("Bearer {TEST_SESSION_TOKEN}"),
        );
        for (k, v) in extra_headers {
            builder = builder.header(*k, *v);
        }
        let body = if let Some(val) = payload {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(&val).unwrap())
        } else {
            Body::empty()
        };
        let (status, headers, bytes) = self.send(builder.body(body).unwrap()).await;
        let json_val = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        };
        (status, headers, json_val)
    }
}

/* -------------------------------------------------------------------------- */
/* 1. Strict Security Enforcement (B3, SEC-01, SEC-03, SEC-04, AUTH-05..15)   */
/* -------------------------------------------------------------------------- */

#[tokio::test]
async fn admin_security_blocks_unauth_cors_query_token_and_bad_origin_host() {
    let h = TestHarness::new(RuntimeMode::DesktopLocal);

    // Unauthenticated request rejected with 401 RFC 7807 problem+json
    let (status, headers, body) = h
        .send(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/workspaces")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json"
    );
    assert!(headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());
    assert!(headers.get("x-request-id").is_some());
    let prob: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(prob["status"], 401);

    // Token in URL query param strictly forbidden even if value matches token
    let (status, _, _) = h
        .send(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/workspaces?token={TEST_SESSION_TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // CORS preflight OPTIONS strictly forbidden and emits NO CORS headers
    let (status, headers, _) = h
        .send(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/api/v1/workspaces")
                .header(header::ORIGIN, "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

    // Evil Origin header blocked even with valid bearer token
    let (status, _, _) = h
        .send(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/workspaces")
                .header(header::HOST, "127.0.0.1:18080")
                .header(header::ORIGIN, "https://attacker.example")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // DNS rebinding Host header blocked in DesktopLocal mode
    let (status, _, _) = h
        .send(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/workspaces")
                .header(header::HOST, "rebind.attacker.example:18080")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Valid loopback + Tauri origin + session token succeeds with strict security headers
    let (status, headers, _) = h
        .send(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/workspaces")
                .header(header::HOST, "127.0.0.1:18080")
                .header(header::ORIGIN, "tauri://localhost")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());
    assert_eq!(
        headers.get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );
    assert_eq!(headers.get(header::X_FRAME_OPTIONS).unwrap(), "DENY");
}

#[tokio::test]
async fn auth_login_jwt_refresh_logout_lockout_and_api_key_lifecycle() {
    let h = TestHarness::new(RuntimeMode::ServerHeadless);

    // Login with seeded admin credentials
    let (status, _, login_body) = h
        .send(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "admin", "password": "StrongPass!2026" }).to_string(),
                ))
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let login_json: Value = serde_json::from_slice(&login_body).unwrap();
    let jwt = login_json["access_token"].as_str().unwrap().to_owned();

    // /auth/me with JWT
    let (status, _, me_bytes) = h
        .send(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/auth/me")
                .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let me_json: Value = serde_json::from_slice(&me_bytes).unwrap();
    assert_eq!(me_json["username"], "admin");
    assert_eq!(me_json["is_admin"], true);

    // Logout revokes JWT immediately
    let (status, _, _) = h
        .send(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/logout")
                .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Reusing logged-out JWT fails with 401
    let (status, _, _) = h
        .send(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/auth/me")
                .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Create API Key -> plaintext returned ONCE, works via X-API-Key, omitted on GET, revoked on DELETE
    let (status, _, created_key) = h
        .auth_json(
            Method::POST,
            "/api/v1/security/api-keys",
            Some(json!({ "name": "ci-sync-key", "scopes": ["admin"] })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let key_id = created_key["id"].as_str().unwrap().to_owned();
    let plaintext = created_key["plaintext_key"].as_str().unwrap().to_owned();
    assert!(plaintext.starts_with("gsrs_"));

    let (status, _, key_list) = h
        .auth_json(Method::GET, "/api/v1/security/api-keys", None, &[])
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(key_list[0].get("plaintext_key").is_none());

    let (status, _, _) = h
        .send(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/auth/me")
                .header("x-api-key", &plaintext)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _, _) = h
        .auth_json(
            Method::DELETE,
            &format!("/api/v1/security/api-keys/{key_id}"),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _, _) = h
        .send(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/auth/me")
                .header("x-api-key", &plaintext)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Brute-force lockout after 3 failed login attempts
    for _ in 0..3 {
        let (st, _, _) = h
            .send(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({ "username": "viewer", "password": "WrongPassword!" }).to_string(),
                    ))
                    .unwrap(),
            )
            .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }
    let (st, _, _) = h
        .send(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "viewer", "password": "ViewerPass!2026" }).to_string(),
                ))
                .unwrap(),
        )
        .await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
}

/* -------------------------------------------------------------------------- */
/* 2. Catalog CRUD, ETag Conflict, Secret Redaction, Idempotency & Styles     */
/* -------------------------------------------------------------------------- */

#[tokio::test]
async fn workspace_store_layer_style_crud_etag_conflict_and_secret_redaction() {
    let h = TestHarness::new(RuntimeMode::ServerHeadless);

    // 1. Create workspace with Idempotency-Key
    let ws_payload = json!({
        "name": "natural_earth",
        "namespace_uri": "https://naturalearthdata.com/ns",
        "is_default": true,
        "description": "Natural Earth vector datasets"
    });
    let (status, headers, ws) = h
        .auth_json(
            Method::POST,
            "/api/v1/workspaces",
            Some(ws_payload.clone()),
            &[("Idempotency-Key", "idem-ws-1")],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let ws_id = ws["id"].as_str().unwrap().to_owned();
    let ws_etag = headers
        .get(header::ETAG)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(ws["etag"].as_str().unwrap(), ws_etag);

    // Replay same Idempotency-Key returns same workspace with Idempotency-Replayed: true
    let (status, headers, ws_replay) = h
        .auth_json(
            Method::POST,
            "/api/v1/workspaces",
            Some(ws_payload),
            &[("Idempotency-Key", "idem-ws-1")],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(headers.get("idempotency-replayed").unwrap(), "true");
    assert_eq!(ws_replay["id"], ws["id"]);

    // Stale ETag update -> 412 Precondition Failed
    let (status, _, _) = h
        .auth_json(
            Method::PATCH,
            &format!("/api/v1/workspaces/{ws_id}"),
            Some(json!({ "description": "stale update" })),
            &[("If-Match", "\"v999-wrong\"")],
        )
        .await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED);

    // Matching ETag update -> 200 OK with bumped ETag
    let (status, headers, ws_updated) = h
        .auth_json(
            Method::PATCH,
            &format!("/api/v1/workspaces/{ws_id}"),
            Some(json!({ "description": "updated description" })),
            &[("If-Match", &ws_etag)],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let ws_etag2 = headers
        .get(header::ETAG)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert_ne!(ws_etag, ws_etag2);
    assert_eq!(ws_updated["description"], "updated description");

    // 2. Create PostGIS store with secret password -> NEVER returned in plaintext!
    let (status, _, store) = h
        .auth_json(
            Method::POST,
            "/api/v1/stores",
            Some(json!({
                "workspace_id": ws_id,
                "name": "postgis_main",
                "kind": "POSTGIS",
                "connection_params": {
                    "host": "127.0.0.1",
                    "port": 5432,
                    "database": "gis",
                    "user": "geoserver",
                    "password": "TopSecretDbPassword!"
                }
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let store_id = store["id"].as_str().unwrap().to_owned();
    assert_eq!(store["connection_params"]["password"], REDACTED_MARKER);
    assert!(!store.to_string().contains("TopSecretDbPassword!"));

    // Verify stored ciphertext in catalog_meta is AES-256-GCM encrypted
    {
        let meta = h.state.catalog_meta.read();
        let st_uuid = gs_kernel::StoreId::parse_str(&store_id).unwrap();
        let enc_pw = meta.stores[&st_uuid].encrypted_params["password"]
            .as_str()
            .unwrap();
        assert!(MasterKey::is_encrypted(enc_pw));
        assert!(!enc_pw.contains("TopSecretDbPassword!"));
    }

    // Store types & test connection endpoints
    let (status, _, store_types) = h
        .auth_json(Method::GET, "/api/v1/stores/types", None, &[])
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(store_types.as_array().unwrap().len() >= 15);

    let (status, _, conn_res) = h
        .auth_json(
            Method::POST,
            "/api/v1/stores/test-connection",
            Some(json!({ "kind": "MEMORY", "connection_params": { "name": "test_mem" } })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(conn_res["ok"], true);

    // 3. Create style, validate, convert, preview PNG, update & rollback
    let mb_style = json!({
        "version": 8,
        "name": "roads_blue",
        "sources": {},
        "layers": [{
            "id": "roads",
            "type": "line",
            "paint": { "line-color": "#2563eb", "line-width": 2 }
        }]
    })
    .to_string();

    let (status, _, val_res) = h
        .auth_json(
            Method::POST,
            "/api/v1/styles/validate",
            Some(json!({ "source_format": "MAPLIBRE_JSON", "raw_content": mb_style })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(val_res["valid"], true);

    // XXE DOCTYPE strictly blocked in SLD validation
    let (status, _, xxe_res) = h
        .auth_json(
            Method::POST,
            "/api/v1/styles/validate",
            Some(json!({
                "source_format": "SLD_10",
                "raw_content": "<!DOCTYPE foo [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]><StyledLayerDescriptor/>"
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(xxe_res["valid"], false);

    // Style conversion MapLibre -> SLD 1.0 returns lossy report
    let (status, _, conv_res) = h
        .auth_json(
            Method::POST,
            "/api/v1/styles/convert",
            Some(json!({
                "source_format": "MAPLIBRE_JSON",
                "target_format": "SLD_10",
                "raw_content": mb_style
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(conv_res["output_content"]
        .as_str()
        .unwrap()
        .contains("StyledLayerDescriptor"));
    assert_eq!(conv_res["lossy"], true);

    let (status, _, style) = h
        .auth_json(
            Method::POST,
            "/api/v1/styles",
            Some(json!({
                "workspace_id": ws_id,
                "name": "roads_blue",
                "source_format": "MAPLIBRE_JSON",
                "raw_content": mb_style
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let style_id = style["id"].as_str().unwrap().to_owned();

    // Update style to v2, then rollback to v1
    let (status, _, style_v2) = h
        .auth_json(
            Method::PATCH,
            &format!("/api/v1/styles/{style_id}"),
            Some(json!({ "raw_content": "{\"version\":8,\"layers\":[]}", "comment": "clear layers" })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(style_v2["version"], 2);

    let (status, _, versions) = h
        .auth_json(
            Method::GET,
            &format!("/api/v1/styles/{style_id}/versions"),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(versions.as_array().unwrap().len(), 2);

    let (status, _, rolled) = h
        .auth_json(
            Method::POST,
            &format!("/api/v1/styles/{style_id}/rollback"),
            Some(json!({ "version": 1 })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rolled["version"], 3);
    assert!(rolled["raw_content"].as_str().unwrap().contains("#2563eb"));

    // Preview PNG returns valid PNG magic header
    let (status, headers, png_bytes) = h
        .send(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/v1/styles/{style_id}/preview"))
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "image/png");
    assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");

    // 4. One-step layer publish + batch publish + compute bounds + field selection
    let (status, _, layer) = h
        .auth_json(
            Method::POST,
            "/api/v1/layers",
            Some(json!({
                "workspace_id": ws_id,
                "store_id": store_id,
                "native_name": "roads",
                "title": "National Roads",
                "declared_srs": "EPSG:4326",
                "default_style_id": style_id
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let layer_id = layer["id"].as_str().unwrap().to_owned();
    assert_eq!(layer["qualified_name"], "natural_earth:roads");

    let (status, _, batch) = h
        .auth_json(
            Method::POST,
            &format!("/api/v1/stores/{store_id}/batch-publish"),
            Some(json!({
                "layers": [
                    { "workspace_id": ws_id, "store_id": store_id, "native_name": "cities" },
                    { "workspace_id": ws_id, "store_id": store_id, "native_name": "rivers" }
                ]
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(batch["published"].as_array().unwrap().len(), 2);

    // List layers with field projection & search
    let (status, _, listed) = h
        .auth_json(
            Method::GET,
            "/api/v1/layers?q=roads&fields=id,qualified_name",
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["total"], 1);
    assert_eq!(listed["items"][0]["qualified_name"], "natural_earth:roads");
    assert!(listed["items"][0].get("store_id").is_none());

    // LayerGroup cycle detection
    let (status, _, g1) = h
        .auth_json(
            Method::POST,
            "/api/v1/layer-groups",
            Some(json!({
                "workspace_id": ws_id,
                "name": "group_a",
                "mode": "NAMED",
                "items": [{ "target_kind": "LAYER", "target_id": layer_id, "sort_order": 0 }]
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let g1_id = g1["id"].as_str().unwrap().to_owned();

    let (status, _, g2) = h
        .auth_json(
            Method::POST,
            "/api/v1/layer-groups",
            Some(json!({
                "workspace_id": ws_id,
                "name": "group_b",
                "mode": "NAMED",
                "items": [{ "target_kind": "GROUP", "target_id": g1_id, "sort_order": 0 }]
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let g2_id = g2["id"].as_str().unwrap().to_owned();

    // Updating group_a to include group_b must fail with 400 (cycle!)
    let (status, _, _) = h
        .auth_json(
            Method::PATCH,
            &format!("/api/v1/layer-groups/{g1_id}"),
            Some(json!({
                "items": [{ "target_kind": "GROUP", "target_id": g2_id, "sort_order": 0 }]
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Non-empty workspace delete without cascade -> 409 Conflict; with cascade=true -> 204
    let (status, _, _) = h
        .auth_json(
            Method::DELETE,
            &format!("/api/v1/workspaces/{ws_id}"),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, _, _) = h
        .auth_json(
            Method::DELETE,
            &format!("/api/v1/workspaces/{ws_id}?cascade=true"),
            None,
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Audit log recorded all mutations
    let (status, _, audit) = h.auth_json(Method::GET, "/api/v1/audit", None, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(audit["total"].as_u64().unwrap() >= 6);
}

/* -------------------------------------------------------------------------- */
/* 3. Spatial ACL Rules & Live ACL Tester (`API-12`)                          */
/* -------------------------------------------------------------------------- */

#[tokio::test]
async fn acl_rules_and_acl_tester_return_matched_rule_explanation() {
    let h = TestHarness::new(RuntimeMode::ServerHeadless);

    // Priority 10: Deny external IP on classified layer
    let (status, _, deny_rule) = h
        .auth_json(
            Method::POST,
            "/api/v1/security/acl-rules",
            Some(json!({
                "priority": 10,
                "enabled": true,
                "description": "Block untrusted subnet from secret_bases",
                "ip_cidr": "203.0.113.0/24",
                "workspace_match": "defense",
                "layer_match": "secret_*",
                "access_mode": "DENY",
                "catalog_mode": "HIDE"
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let deny_id = deny_rule["id"].as_str().unwrap().to_owned();

    // Priority 20: Limit analyst role with CQL2 row filter, attribute whitelist & spatial fence
    let (status, _, limit_rule) = h
        .auth_json(
            Method::POST,
            "/api/v1/security/acl",
            Some(json!({
                "priority": 20,
                "enabled": true,
                "description": "Analyst Beijing fence",
                "role_match": "ROLE_ANALYST",
                "service_match": "WFS",
                "workspace_match": "public",
                "layer_match": "parcels",
                "access_mode": "LIMIT",
                "catalog_mode": "MIXED",
                "cql2_filter": "status = 'APPROVED'",
                "allowed_attributes": ["id", "name", "geom"],
                "allowed_area_wkt": "POLYGON((116 39, 117 39, 117 40, 116 40, 116 39))",
                "allowed_area_crs": "EPSG:4326"
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let limit_id = limit_rule["id"].as_str().unwrap().to_owned();

    // Test DENY match via /api/v1/security/acl-test
    let (status, _, res_deny) = h
        .auth_json(
            Method::POST,
            "/api/v1/security/acl-test",
            Some(json!({
                "username": "guest",
                "roles": ["ROLE_ANONYMOUS"],
                "client_ip": "203.0.113.42",
                "service": "WMS",
                "operation": "GetMap",
                "workspace": "defense",
                "layer": "secret_bases"
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(res_deny["decision"], "DENY");
    assert_eq!(res_deny["catalog_mode"], "HIDE");
    assert_eq!(res_deny["matched_rule_id"], deny_id);
    assert!(res_deny["reason"]
        .as_str()
        .unwrap()
        .contains("Block untrusted subnet"));

    // Test LIMIT match via UI path /api/v1/security/acl/test
    let (status, _, res_limit) = h
        .auth_json(
            Method::POST,
            "/api/v1/security/acl/test",
            Some(json!({
                "username": "alice",
                "roles": ["ROLE_ANALYST"],
                "client_ip": "10.0.0.5",
                "service": "WFS",
                "operation": "GetFeature",
                "workspace": "public",
                "layer": "parcels"
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(res_limit["decision"], "LIMIT");
    assert_eq!(res_limit["matched_rule_id"], limit_id);
    assert_eq!(res_limit["effective_cql2_filter"], "status = 'APPROVED'");
    assert_eq!(
        res_limit["effective_attributes"],
        json!(["id", "name", "geom"])
    );
    assert!(res_limit["effective_area_wkt"]
        .as_str()
        .unwrap()
        .starts_with("POLYGON"));
}

/* -------------------------------------------------------------------------- */
/* 4. Zero-Copy Local Registration, Chunked Upload, Checksum & Zip Security   */
/* -------------------------------------------------------------------------- */

#[tokio::test]
async fn zero_copy_local_register_and_chunked_resumable_upload_with_zip_guards() {
    let h = TestHarness::new(RuntimeMode::DesktopLocal);

    // Create workspace
    let (_, _, ws) = h
        .auth_json(
            Method::POST,
            "/api/v1/workspaces",
            Some(json!({ "name": "imports", "namespace_uri": "https://imports.local/ns" })),
            &[],
        )
        .await;
    let ws_id = ws["id"].as_str().unwrap().to_owned();

    // 1. Zero-copy local register: reject path outside allowed_local_roots
    let outside_file = h._tmp.path().join("outside.geojson");
    std::fs::write(
        &outside_file,
        r#"{"type":"FeatureCollection","features":[]}"#,
    )
    .unwrap();
    let (status, _, _) = h
        .auth_json(
            Method::POST,
            "/api/v1/import/register-local",
            Some(json!({
                "paths": [outside_file.to_string_lossy()],
                "workspace_id": ws_id
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Inside allowed_local_roots -> succeeds zero-copy and auto-publishes
    let inside_file = h.allowed_dir.join("cities.geojson");
    std::fs::write(
        &inside_file,
        r#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"Point","coordinates":[116.4,39.9]},"properties":{"name":"Beijing"}}]}"#,
    )
    .unwrap();
    let (status, _, rep) = h
        .auth_json(
            Method::POST,
            "/api/v1/import/local-register",
            Some(json!({
                "paths": [inside_file.to_string_lossy()],
                "workspace_id": ws_id,
                "auto_publish": true
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rep["imported_stores"], json!(["cities"]));
    assert_eq!(rep["published_layers"], json!(["imports:cities"]));

    // 2. Chunked resumable upload (2 chunks) with SHA-256 verification
    let geojson_bytes =
        br#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":null,"properties":{"id":1}}]}"#
            .repeat(30); // ~3 KB
    let total_size = geojson_bytes.len() as u64;
    let file_sha = sha256_hex(&geojson_bytes);
    let chunk_size: u64 = 1500;

    let (status, _, init) = h
        .auth_json(
            Method::POST,
            "/api/v1/import/uploads",
            Some(json!({
                "filename": "uploaded_points.geojson",
                "size_bytes": total_size,
                "sha256": file_sha,
                "chunk_size_bytes": chunk_size,
                "workspace_id": ws_id
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let upload_id = init["upload_id"].as_str().unwrap().to_owned();

    // Upload chunks
    for (idx, chunk) in geojson_bytes.chunks(chunk_size as usize).enumerate() {
        let (st, _, _) = h
            .send(
                Request::builder()
                    .method(Method::PUT)
                    .uri(format!("/api/v1/import/uploads/{upload_id}/chunks/{idx}"))
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {TEST_SESSION_TOKEN}"),
                    )
                    .header("x-chunk-sha256", sha256_hex(chunk))
                    .body(Body::from(chunk.to_vec()))
                    .unwrap(),
            )
            .await;
        assert_eq!(st, StatusCode::OK);
    }

    // Complete upload -> verified and published
    let (status, _, comp) = h
        .auth_json(
            Method::POST,
            &format!("/api/v1/import/uploads/{upload_id}/complete"),
            Some(json!({ "workspace_id": ws_id, "auto_publish": true })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(comp["imported_stores"], json!(["uploaded_points"]));

    // 3. Malicious ZIP containing path traversal (`../../evil.txt`) must be blocked!
    let mut bad_zip_buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut bad_zip_buf);
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("../../evil.geojson", opts).unwrap();
        zw.write_all(b"{}").unwrap();
        zw.finish().unwrap();
    }
    let bad_zip = bad_zip_buf.into_inner();
    let bad_sha = sha256_hex(&bad_zip);
    let (_, _, bad_init) = h
        .auth_json(
            Method::POST,
            "/api/v1/import/uploads",
            Some(json!({
                "filename": "evil.zip",
                "size_bytes": bad_zip.len(),
                "sha256": bad_sha,
                "chunk_size_bytes": 4096,
                "workspace_id": ws_id
            })),
            &[],
        )
        .await;
    let bad_uid = bad_init["upload_id"].as_str().unwrap();
    let (st, _, _) = h
        .send(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/v1/import/uploads/{bad_uid}/chunks/0"))
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::from(bad_zip))
                .unwrap(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (status, _, _) = h
        .auth_json(
            Method::POST,
            &format!("/api/v1/import/uploads/{bad_uid}/complete"),
            Some(json!({ "workspace_id": ws_id })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/* -------------------------------------------------------------------------- */
/* 5. Atomic Local-to-Remote Sync Protocol (`SYNC-02`..`SYNC-13`, `R15`)      */
/* -------------------------------------------------------------------------- */

#[tokio::test]
async fn sync_diff_staging_base_revision_conflict_atomic_commit_gc_and_offline_bundle() {
    let h = TestHarness::new(RuntimeMode::ServerHeadless);

    // Seed initial workspace on remote -> bumps revision to 1
    let (status, _, _) = h
        .auth_json(
            Method::POST,
            "/api/v1/workspaces",
            Some(json!({ "name": "prod_ws", "namespace_uri": "https://prod.example/ns" })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);

    // 1. POST /api/v1/sync/diff
    let (status, _, diff) = h
        .auth_json(
            Method::POST,
            "/api/v1/sync/diff",
            Some(json!({
                "entities": [
                    { "entity_type": "workspace", "qualified_name": "prod_ws", "fingerprint": "different-hash" },
                    { "entity_type": "workspace", "qualified_name": "staging_ws", "fingerprint": "new-hash" }
                ]
            })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let remote_rev = diff["remote_revision"].as_u64().unwrap();
    assert!(remote_rev >= 1);
    let items = diff["items"].as_array().unwrap();
    assert!(items
        .iter()
        .any(|i| i["qualified_name"] == "prod_ws" && i["action"] == "MODIFY"));
    assert!(items
        .iter()
        .any(|i| i["qualified_name"] == "staging_ws" && i["action"] == "ADD"));

    // 2. Stage a file in 2 chunks to /api/v1/sync/staging/upload
    let file_data = b"part-one-geodata-part-two-geodata".to_vec();
    let expected_sha = sha256_hex(&file_data);
    let stage_id = uuid::Uuid::now_v7();
    let mid = file_data.len() / 2;

    let (st0, _, r0) = h
        .send(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/api/v1/sync/staging/upload?upload_id={stage_id}&filename=roads.geojson&chunk_index=0&total_chunks=2&sha256={expected_sha}"
                ))
                .header(header::AUTHORIZATION, format!("Bearer {TEST_SESSION_TOKEN}"))
                .body(Body::from(file_data[..mid].to_vec()))
                .unwrap(),
        )
        .await;
    assert_eq!(st0, StatusCode::OK);
    let r0_json: Value = serde_json::from_slice(&r0).unwrap();
    assert_eq!(r0_json["completed"], false);

    let (st1, _, r1) = h
        .send(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/api/v1/sync/staging/upload?upload_id={stage_id}&filename=roads.geojson&chunk_index=1&total_chunks=2&sha256={expected_sha}"
                ))
                .header(header::AUTHORIZATION, format!("Bearer {TEST_SESSION_TOKEN}"))
                .body(Body::from(file_data[mid..].to_vec()))
                .unwrap(),
        )
        .await;
    assert_eq!(st1, StatusCode::OK);
    let r1_json: Value = serde_json::from_slice(&r1).unwrap();
    assert_eq!(r1_json["completed"], true);
    assert_eq!(r1_json["sha256"], expected_sha);

    // 3. Stale base_revision commit MUST fail with 409 Conflict without promoting staged file!
    let commit_payload = json!({
        "base_revision": remote_rev.saturating_sub(1),
        "staging_upload_ids": [stage_id],
        "conflict_policy": "ABORT",
        "snapshot_payload": {
            "workspaces": [{ "name": "synced_ws", "namespace_uri": "https://synced.example/ns" }],
            "stores": [{
                "workspace_name": "synced_ws",
                "name": "synced_pg",
                "kind": "POSTGIS",
                "connection_params": { "host": "db.internal", "database": "gis", "password": "PlainSyncPassword!" }
            }]
        }
    });
    let (status, _, conflict_body) = h
        .auth_json(
            Method::POST,
            "/api/v1/sync/commit",
            Some(commit_payload.clone()),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict_body["current_revision"], remote_rev);
    assert!(!h
        .state
        .catalog
        .snapshot()
        .workspaces_by_name
        .contains_key("synced_ws"));

    // 4. Matching base_revision commits atomically, promotes staged file, and re-encrypts secrets!
    let mut valid_commit = commit_payload;
    valid_commit["base_revision"] = json!(remote_rev);
    let (status, _, commit_res) = h
        .auth_json(Method::POST, "/api/v1/sync/commit", Some(valid_commit), &[])
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(commit_res["new_revision"].as_u64().unwrap() > remote_rev);
    assert_eq!(commit_res["promoted_uploads"], json!([stage_id]));

    // Verify synced store secret is encrypted at rest and redacted on API read
    let (status, _, stores_list) = h
        .auth_json(Method::GET, "/api/v1/stores?q=synced_pg", None, &[])
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        stores_list["items"][0]["connection_params"]["password"],
        REDACTED_MARKER
    );

    // Verify promoted file exists in resources/synced/<stage_id>/roads.geojson
    let promoted_path = h
        .state
        .config
        .data_dir
        .join("resources")
        .join("synced")
        .join(stage_id.to_string())
        .join("roads.geojson");
    assert!(promoted_path.is_file());

    // 5. Orphan staging GC removes unpromoted staged uploads
    let orphan_id = uuid::Uuid::now_v7();
    let (st_orph, _, _) = h
        .send(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/api/v1/sync/staging/upload?upload_id={orphan_id}&filename=orphan.bin"
                ))
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::from(b"abandoned staging bytes".to_vec()))
                .unwrap(),
        )
        .await;
    assert_eq!(st_orph, StatusCode::OK);

    let (status, _, gc_res) = h
        .auth_json(
            Method::POST,
            "/api/v1/sync/gc",
            Some(json!({ "max_age_secs": 0 })),
            &[],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(gc_res["removed_uploads"]
        .as_array()
        .unwrap()
        .contains(&json!(orphan_id)));

    // 6. Export air-gapped ZIP bundle and import into a brand-new remote instance
    let (status, headers, zip_bytes) = h
        .send(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/sync/export-bundle")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap(),
        "application/zip"
    );

    let target = TestHarness::new(RuntimeMode::ServerHeadless);
    let (status, _, import_bytes) = target
        .send(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/sync/import-bundle")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::from(zip_bytes))
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let imp_res: Value = serde_json::from_slice(&import_bytes).unwrap();
    assert!(imp_res["applied_count"].as_u64().unwrap() >= 2);
    assert!(target
        .state
        .catalog
        .snapshot()
        .workspaces_by_name
        .contains_key("synced_ws"));

    // Verify sync history recorded CONFLICT, PUSH, and OFFLINE_EXPORT
    let (status, _, hist) = h
        .auth_json(Method::GET, "/api/v1/sync/history", None, &[])
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(hist.as_array().unwrap().len() >= 3);
}

/* -------------------------------------------------------------------------- */
/* 6. Resources Traversal Guard, CRS, TileCache, Tasks, Snapshots, OpenAPI    */
/* -------------------------------------------------------------------------- */

#[tokio::test]
async fn crs_resources_tilecache_tasks_snapshots_probes_and_openapi_31_validity() {
    let h = TestHarness::new(RuntimeMode::ServerHeadless);

    // Health, Ready, Prometheus /metrics
    let (st, _, _) = h
        .send(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _, _) = h
        .send(
            Request::builder()
                .uri("/readyz")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, headers, metrics_bytes) = h
        .send(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(headers
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/plain"));
    let metrics_text = String::from_utf8(metrics_bytes).unwrap();
    assert!(metrics_text.contains("geoserver_rs_catalog_revision"));

    // CRS search & lookup
    let (st, _, crs_list) = h
        .auth_json(Method::GET, "/api/v1/crs?q=CGCS2000", None, &[])
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(crs_list
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["code"] == "EPSG:4490"));

    // Resources upload / download / traversal guard
    let (st, _, _) = h
        .send(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/v1/resources/upload?path=../../escape.txt")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::from(b"bad".to_vec()))
                .unwrap(),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec();
    let (st, _, res_meta) = h
        .send(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/v1/resources/upload?path=icons/marker.svg")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::from(svg.clone()))
                .unwrap(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let res_json: Value = serde_json::from_slice(&res_meta).unwrap();
    assert_eq!(res_json["category"], "icons");

    let (st, _, downloaded) = h
        .send(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/resources/icons/marker.svg")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(downloaded, svg);

    // TileCache GridSets + Seed Task + Task Logs
    let (_, _, ws) = h
        .auth_json(
            Method::POST,
            "/api/v1/workspaces",
            Some(json!({ "name": "tiles_ws", "namespace_uri": "https://tiles.local/ns" })),
            &[],
        )
        .await;
    let ws_id = ws["id"].as_str().unwrap();
    let (_, _, st_obj) = h
        .auth_json(
            Method::POST,
            "/api/v1/stores",
            Some(json!({ "workspace_id": ws_id, "name": "mem", "kind": "MEMORY", "connection_params": {} })),
            &[],
        )
        .await;
    let (_, _, ly) = h
        .auth_json(
            Method::POST,
            "/api/v1/layers",
            Some(json!({ "workspace_id": ws_id, "store_id": st_obj["id"], "native_name": "parcels" })),
            &[],
        )
        .await;

    let (st, _, gridsets) = h
        .auth_json(Method::GET, "/api/v1/tile-cache/gridsets", None, &[])
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(gridsets.as_array().unwrap().len() >= 3);

    let (st, _, task) = h
        .auth_json(
            Method::POST,
            "/api/v1/tile-cache/seed",
            Some(json!({
                "layer_id": ly["id"],
                "gridset": "WebMercatorQuad",
                "format": "image/png",
                "zoom_start": 0,
                "zoom_stop": 2
            })),
            &[],
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let task_id = task["id"].as_str().unwrap();

    // Wait briefly for spawned seed task to finish
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    let (st, _, task_detail) = h
        .auth_json(Method::GET, &format!("/api/v1/tasks/{task_id}"), None, &[])
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(task_detail["status"], "SUCCEEDED");

    let (st, _, logs) = h
        .auth_json(
            Method::GET,
            &format!("/api/v1/tasks/{task_id}/logs"),
            None,
            &[],
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!logs.as_array().unwrap().is_empty());

    // YAML Snapshot export + dry-run import
    let (st, _, yaml_bytes) = h
        .send(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/snapshots/export?format=yaml")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, imp_bytes) = h
        .send(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/snapshots/import?dry_run=true")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .header(header::CONTENT_TYPE, "application/yaml")
                .body(Body::from(yaml_bytes))
                .unwrap(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let snap_rep: Value = serde_json::from_slice(&imp_bytes).unwrap();
    assert_eq!(snap_rep["dry_run"], true);

    // OpenAPI 3.1 JSON validity & offline docs zero-external-link verification (API-02, OFF-10, OFF-11)
    let (st, _, spec) = h
        .auth_json(Method::GET, "/api/v1/openapi.json", None, &[])
        .await;
    assert_eq!(st, StatusCode::OK);
    let version = spec["openapi"].as_str().unwrap();
    assert!(
        version.starts_with("3.1"),
        "expected OpenAPI 3.1.x, got {version}"
    );
    let paths = spec["paths"].as_object().unwrap();
    assert!(paths.contains_key("/api/v1/workspaces"));
    assert!(paths.contains_key("/api/v1/sync/diff"));
    assert!(paths.contains_key("/api/v1/sync/commit"));
    assert!(paths.contains_key("/api/v1/security/acl-test"));
    assert!(spec["components"]["securitySchemes"]
        .as_object()
        .unwrap()
        .contains_key("bearerAuth"));

    let (st, headers, docs_bytes) = h
        .send(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/docs")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(headers
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/html"));
    let docs_html = String::from_utf8(docs_bytes).unwrap();
    assert!(docs_html.contains("GeoServer-RS Control Plane API"));
    // Verify zero external CDN links in offline HTML docs (OFF-11)
    assert!(!docs_html.contains("https://cdn"));
    assert!(!docs_html.contains("http://cdn"));
    assert!(!docs_html.contains("<script src="));
    assert!(!docs_html.contains("<link rel=\"stylesheet\" href=\"http"));

    // SSE headers verified on /api/v1/events/catalog and /api/v1/observability/live-stream
    let sse_resp = h
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/events/catalog")
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {TEST_SESSION_TOKEN}"),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), StatusCode::OK);
    assert!(sse_resp
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .contains("text/event-stream"));
}
