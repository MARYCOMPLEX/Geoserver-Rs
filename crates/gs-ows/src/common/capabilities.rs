//! Shared OWS Capabilities helpers: ServiceIdentification, ServiceProvider, OperationsMetadata,
//! `updateSequence` / ETag / 304 caching, i18n title/abstract selection, and catalog/ACL filtering
//! (`OWS-07`, `OWS-08`, `WMS-03`, `CAT-17`).

use crate::state::{OwsAppState, OwsServiceConfig, ServiceProviderMetadata};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use gs_catalog::{CatalogSnapshot, LayerInfo, WorkspaceInfo};
use gs_kernel::{xml_escape, GsError, GsResult, RequestContext, VirtualServiceScope};
use gs_security::{AccessMode, AclDecision, AclTarget, CatalogMode};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Resolve preferred language from KVP `LANGUAGE` or HTTP `Accept-Language` (`WMS-03`).
#[must_use]
pub fn resolve_preferred_language(kvp_lang: Option<&str>, ctx: &RequestContext) -> Option<String> {
    if let Some(l) = kvp_lang.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(l.to_owned());
    }
    ctx.accept_language.as_deref().and_then(|al| {
        al.split(',')
            .next()
            .map(|part| part.split(';').next().unwrap_or(part).trim())
            .filter(|s| !s.is_empty() && *s != "*")
            .map(ToOwned::to_owned)
    })
}

/// Select localized text by exact tag (`zh-CN`), primary subtag (`zh`), or fallback default (`CAT-13`).
#[must_use]
pub fn select_localized<'a>(
    localized: &'a BTreeMap<String, String>,
    default_text: &'a str,
    preferred_lang: Option<&str>,
) -> &'a str {
    let Some(lang) = preferred_lang else {
        return default_text;
    };
    if let Some(exact) = localized
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(lang))
        .map(|(_, v)| v.as_str())
    {
        return exact;
    }
    if let Some((primary, _)) = lang.split_once('-') {
        if let Some(matched) = localized
            .iter()
            .find(|(k, _)| {
                k.eq_ignore_ascii_case(primary)
                    || k.split_once('-')
                        .is_some_and(|(kp, _)| kp.eq_ignore_ascii_case(primary))
            })
            .map(|(_, v)| v.as_str())
        {
            return matched;
        }
    }
    default_text
}

/// Validate `updateSequence` per OGC OWS Common §7.4.2 (`OWS-08`).
pub fn check_update_sequence(requested: Option<&str>, current_revision: u64) -> GsResult<()> {
    let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let parsed = raw.parse::<u64>().map_err(|_| GsError::InvalidParameter {
        locator: "UPDATESEQUENCE".to_owned(),
        message: format!("InvalidUpdateSequence: '{raw}' is not a valid revision integer"),
    })?;
    if parsed == current_revision {
        return Err(GsError::InvalidParameter {
            locator: "UPDATESEQUENCE".to_owned(),
            message: format!("CurrentUpdateSequence: revision {current_revision} is current"),
        });
    }
    if parsed > current_revision {
        return Err(GsError::InvalidParameter {
            locator: "UPDATESEQUENCE".to_owned(),
            message: format!(
                "InvalidUpdateSequence: requested {parsed} exceeds current revision {current_revision}"
            ),
        });
    }
    Ok(())
}

/// Build a Capabilities XML HTTP response with deterministic `ETag`, `Cache-Control`,
/// `If-None-Match` -> `304 Not Modified`, and `X-Request-Id` (`OWS-08`, `OWS-11`).
#[must_use]
pub fn capabilities_xml_response(
    headers: &HeaderMap,
    xml: String,
    content_type: &'static str,
    etag: &str,
    ctx: &RequestContext,
) -> Response {
    if let Some(inm) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
    {
        if inm
            .split(',')
            .any(|tag| tag.trim() == etag || tag.trim() == "*")
        {
            let mut resp = StatusCode::NOT_MODIFIED.into_response();
            if let Ok(hv) = HeaderValue::from_str(etag) {
                resp.headers_mut().insert(header::ETAG, hv);
            }
            if let Ok(hv) = HeaderValue::from_str(&ctx.request_id.to_string()) {
                resp.headers_mut().insert("x-request-id", hv);
            }
            return resp;
        }
    }
    let mut resp = (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        xml,
    )
        .into_response();
    if let Ok(hv) = HeaderValue::from_str(etag) {
        resp.headers_mut().insert(header::ETAG, hv);
    }
    if let Ok(hv) = HeaderValue::from_str(&ctx.request_id.to_string()) {
        resp.headers_mut().insert("x-request-id", hv);
    }
    resp
}

/// Write standard `<ows:ServiceIdentification>` block (`OWS-07`).
pub fn write_ows_service_identification(
    out: &mut String,
    service_type: &str,
    versions: &[&str],
    profiles: &[&str],
    svc_cfg: &OwsServiceConfig,
    provider: &ServiceProviderMetadata,
    preferred_lang: Option<&str>,
) {
    let title = select_localized(&svc_cfg.localized_titles, &svc_cfg.title, preferred_lang);
    let abs = select_localized(
        &svc_cfg.localized_abstracts,
        &svc_cfg.abstract_text,
        preferred_lang,
    );
    let _ = writeln!(out, "  <ows:ServiceIdentification>");
    let _ = writeln!(out, "    <ows:Title>{}</ows:Title>", xml_escape(title));
    let _ = writeln!(out, "    <ows:Abstract>{}</ows:Abstract>", xml_escape(abs));
    if !svc_cfg.keywords.is_empty() {
        let _ = writeln!(out, "    <ows:Keywords>");
        for kw in &svc_cfg.keywords {
            let _ = writeln!(out, "      <ows:Keyword>{}</ows:Keyword>", xml_escape(kw));
        }
        let _ = writeln!(out, "    </ows:Keywords>");
    }
    let _ = writeln!(
        out,
        "    <ows:ServiceType>{}</ows:ServiceType>",
        xml_escape(service_type)
    );
    for ver in versions {
        let _ = writeln!(
            out,
            "    <ows:ServiceTypeVersion>{}</ows:ServiceTypeVersion>",
            xml_escape(ver)
        );
    }
    for prof in profiles {
        let _ = writeln!(out, "    <ows:Profile>{}</ows:Profile>", xml_escape(prof));
    }
    let _ = writeln!(
        out,
        "    <ows:Fees>{}</ows:Fees>",
        xml_escape(&provider.fees)
    );
    let _ = writeln!(
        out,
        "    <ows:AccessConstraints>{}</ows:AccessConstraints>",
        xml_escape(&provider.access_constraints)
    );
    let _ = writeln!(out, "  </ows:ServiceIdentification>");
}

/// Write standard `<ows:ServiceProvider>` block (`OWS-07`).
pub fn write_ows_service_provider(out: &mut String, provider: &ServiceProviderMetadata) {
    let _ = writeln!(out, "  <ows:ServiceProvider>");
    let _ = writeln!(
        out,
        "    <ows:ProviderName>{}</ows:ProviderName>",
        xml_escape(&provider.provider_name)
    );
    let _ = writeln!(
        out,
        "    <ows:ProviderSite xlink:href=\"{}\"/>",
        xml_escape(&provider.provider_site)
    );
    let _ = writeln!(out, "    <ows:ServiceContact>");
    if let Some(ref person) = provider.contact_person {
        let _ = writeln!(
            out,
            "      <ows:IndividualName>{}</ows:IndividualName>",
            xml_escape(person)
        );
    }
    if let Some(ref pos) = provider.contact_position {
        let _ = writeln!(
            out,
            "      <ows:PositionName>{}</ows:PositionName>",
            xml_escape(pos)
        );
    }
    if let Some(ref email) = provider.contact_email {
        let _ = writeln!(out, "      <ows:ContactInfo><ows:Address>");
        let _ = writeln!(
            out,
            "        <ows:ElectronicMailAddress>{}</ows:ElectronicMailAddress>",
            xml_escape(email)
        );
        let _ = writeln!(out, "      </ows:Address></ows:ContactInfo>");
    }
    let _ = writeln!(out, "    </ows:ServiceContact>");
    let _ = writeln!(out, "  </ows:ServiceProvider>");
}

/// Write an `<ows:Operation>` entry inside `<ows:OperationsMetadata>` (`OWS-07`).
pub fn write_ows_operation(
    out: &mut String,
    name: &str,
    endpoint_url: &str,
    supports_get: bool,
    supports_post: bool,
    parameters: &[(&str, &[&str])],
) {
    let escaped_url = xml_escape(endpoint_url);
    let _ = writeln!(out, "    <ows:Operation name=\"{}\">", xml_escape(name));
    let _ = writeln!(out, "      <ows:DCP><ows:HTTP>");
    if supports_get {
        let _ = writeln!(out, "        <ows:Get xlink:href=\"{escaped_url}\"/>");
    }
    if supports_post {
        let _ = writeln!(out, "        <ows:Post xlink:href=\"{escaped_url}\"/>");
    }
    let _ = writeln!(out, "      </ows:HTTP></ows:DCP>");
    for (param_name, values) in parameters {
        let _ = writeln!(
            out,
            "      <ows:Parameter name=\"{}\"><ows:AllowedValues>",
            xml_escape(param_name)
        );
        for val in *values {
            let _ = writeln!(out, "        <ows:Value>{}</ows:Value>", xml_escape(val));
        }
        let _ = writeln!(out, "      </ows:AllowedValues></ows:Parameter>");
    }
    let _ = writeln!(out, "    </ows:Operation>");
}

/// Determine whether a layer is within the active [`VirtualServiceScope`] and respects
/// isolated workspace semantics (`CAT-17`).
#[must_use]
pub fn layer_in_scope(scope: VirtualServiceScope, ws: &WorkspaceInfo, layer: &LayerInfo) -> bool {
    match scope {
        VirtualServiceScope::Global => !ws.isolated,
        VirtualServiceScope::Workspace { workspace_id } => layer.workspace_id == workspace_id,
        VirtualServiceScope::Layer {
            workspace_id,
            layer_id,
        } => layer.workspace_id == workspace_id && layer.id == layer_id,
    }
}

/// Format a layer's published name for the active virtual scope:
/// - Global: `"ws:layer"`
/// - Workspace / Layer virtual service: local `"layer"`
#[must_use]
pub fn scoped_layer_name(
    scope: VirtualServiceScope,
    ws: &WorkspaceInfo,
    layer: &LayerInfo,
) -> String {
    match scope {
        VirtualServiceScope::Global => format!("{}:{}", ws.name, layer.name),
        VirtualServiceScope::Workspace { .. } | VirtualServiceScope::Layer { .. } => {
            layer.name.clone()
        }
    }
}

/// Check whether a layer should appear in `GetCapabilities` for `ctx` (respecting `enabled`,
/// `advertised`, virtual scope, isolated workspaces, and ACL `Hide`/`Mixed` rules).
#[must_use]
pub fn layer_visible_in_capabilities(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    ws: &WorkspaceInfo,
    layer: &LayerInfo,
    service: &str,
) -> bool {
    if !layer.enabled || !layer.advertised {
        return false;
    }
    if !layer_in_scope(ctx.virtual_scope, ws, layer) {
        return false;
    }
    let target = AclTarget {
        workspace: ws.name.clone(),
        layer: layer.name.clone(),
        service: service.to_owned(),
        operation: "GetCapabilities".to_owned(),
    };
    match state
        .acl_engine
        .evaluate(&snapshot.acl_index, ctx, &target, AccessMode::Read)
    {
        Ok(dec) if dec.allowed => true,
        Ok(dec) => matches!(dec.catalog_mode, CatalogMode::Challenge),
        Err(_) => false,
    }
}

/// Evaluate ACL on a concrete layer operation and translate denials according to [`CatalogMode`].
#[allow(clippy::too_many_arguments)]
pub fn enforce_layer_acl(
    state: &OwsAppState,
    snapshot: &CatalogSnapshot,
    ctx: &RequestContext,
    ws: &WorkspaceInfo,
    layer: &LayerInfo,
    service: &str,
    operation: &str,
    mode: AccessMode,
) -> GsResult<AclDecision> {
    if !layer_in_scope(ctx.virtual_scope, ws, layer) {
        return Err(GsError::not_found("Layer", &layer.name));
    }
    if !layer.enabled {
        return Err(GsError::not_found("Layer", &layer.name));
    }
    let target = AclTarget {
        workspace: ws.name.clone(),
        layer: layer.name.clone(),
        service: service.to_owned(),
        operation: operation.to_owned(),
    };
    let decision = state
        .acl_engine
        .evaluate(&snapshot.acl_index, ctx, &target, mode)?;
    if decision.allowed {
        return Ok(decision);
    }
    match decision.catalog_mode {
        CatalogMode::Hide => Err(GsError::not_found(
            "Layer",
            format!("{}:{}", ws.name, layer.name),
        )),
        CatalogMode::Mixed | CatalogMode::Challenge => {
            if ctx.principal.is_anonymous() {
                Err(GsError::Unauthorized {
                    message: format!(
                        "authentication required to access layer '{}:{}'",
                        ws.name, layer.name
                    ),
                })
            } else {
                Err(GsError::Forbidden {
                    message: format!(
                        "access denied for layer '{}:{}' ({service} {operation})",
                        ws.name, layer.name
                    ),
                })
            }
        }
    }
}
