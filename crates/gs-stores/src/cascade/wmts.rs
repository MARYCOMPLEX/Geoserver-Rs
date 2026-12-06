//! Cascading remote OGC WMTS 1.0.0 store implementing [`TileSource`] (`CAS-02`).

use crate::cascade::{auth_from_params, CascadeAuth, CascadeHttpOptions, GuardedHttpClient};
use crate::common::DefaultOutboundUrlGuard;
use crate::store_types;
use async_trait::async_trait;
use bytes::Bytes;
use gs_kernel::{BBox2D, GsError, GsResult, KeyRing, RequestContext};
use gs_security::OutboundUrlGuard;
use gs_store_api::{
    ConnectionTestResult, JsonSchemaParamBuilder, ParamFieldDescriptor, StoreCapabilities,
    StoreFactory, StoreFactoryDescriptor, StoreHandle, StoreKind, TileCoord, TileFormat,
    TileSource, TileSourceMetadata,
};
use quick_xml::events::Event;
use quick_xml::Reader as XmlReader;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use std::time::Instant;
use url::Url;

/// Layer summary parsed from WMTS 1.0.0 `GetCapabilities` XML (`CAS-02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WmtsLayerMeta {
    pub identifier: String,
    pub title: Option<String>,
    pub formats: Vec<String>,
    pub tile_matrix_sets: Vec<String>,
    pub resource_url_template: Option<String>,
}

/// Parse WMTS 1.0.0 `GetCapabilities` XML into [`WmtsLayerMeta`] descriptors.
pub fn parse_wmts_capabilities(xml: &str) -> GsResult<Vec<WmtsLayerMeta>> {
    let mut reader = XmlReader::from_str(xml);
    let mut out = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut current: Option<WmtsLayerMeta> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let local = local_name(e.name().as_ref());
                if local == "Layer" {
                    current = Some(WmtsLayerMeta {
                        identifier: String::new(),
                        title: None,
                        formats: Vec::new(),
                        tile_matrix_sets: Vec::new(),
                        resource_url_template: None,
                    });
                } else if local == "ResourceURL" {
                    if let Some(cur) = current.as_mut() {
                        let mut is_tile = false;
                        let mut tmpl = None;
                        for a in e.attributes().flatten() {
                            let k = local_name(a.key.as_ref());
                            let v = a.value.into_owned();
                            if k == "resourceType" && v == "tile" {
                                is_tile = true;
                            } else if k == "template" {
                                tmpl = Some(v);
                            }
                        }
                        if is_tile && tmpl.is_some() {
                            cur.resource_url_template = tmpl;
                        }
                    }
                }
                stack.push(local);
            }
            Ok(Event::Empty(e)) => {
                let local = local_name(e.name().as_ref());
                if local == "ResourceURL" {
                    if let Some(cur) = current.as_mut() {
                        let mut is_tile = false;
                        let mut tmpl = None;
                        for a in e.attributes().flatten() {
                            let k = local_name(a.key.as_ref());
                            let v = a.value.into_owned();
                            if k == "resourceType" && v == "tile" {
                                is_tile = true;
                            } else if k == "template" {
                                tmpl = Some(v);
                            }
                        }
                        if is_tile && tmpl.is_some() {
                            cur.resource_url_template = tmpl;
                        }
                    }
                }
            }
            Ok(Event::Text(t)) => {
                let txt = t.as_ref().trim().to_owned();
                if txt.is_empty() {
                    continue;
                }
                if let (Some(tag), Some(cur)) = (stack.last(), current.as_mut()) {
                    let parent = stack.len().checked_sub(2).and_then(|i| stack.get(i));
                    if parent.is_some_and(|p| p == "Layer") {
                        match tag.as_str() {
                            "Identifier" if cur.identifier.is_empty() => cur.identifier = txt,
                            "Title" if cur.title.is_none() => cur.title = Some(txt),
                            "Format" => cur.formats.push(txt),
                            _ => {}
                        }
                    } else if parent.is_some_and(|p| p == "TileMatrixSetLink")
                        && tag == "TileMatrixSet"
                    {
                        cur.tile_matrix_sets.push(txt);
                    }
                }
            }
            Ok(Event::End(e)) => {
                let local = local_name(e.name().as_ref());
                if local == "Layer" {
                    if let Some(cur) = current.take() {
                        if !cur.identifier.is_empty() {
                            out.push(cur);
                        }
                    }
                }
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(GsError::ExternalService {
                    message: format!("failed to parse WMTS Capabilities XML: {e}"),
                })
            }
            _ => {}
        }
    }
    Ok(out)
}

fn local_name(raw: &str) -> String {
    raw.rsplit(':').next().unwrap_or(raw).to_owned()
}

/// Cascading remote WMTS 1.0.0 [`TileSource`] (`CAS-02`).
#[derive(Debug)]
pub struct CascadingWmtsStore {
    base_url: Url,
    layer: String,
    tile_matrix_set: String,
    style: String,
    restful_template: Option<String>,
    http: GuardedHttpClient,
    metadata: TileSourceMetadata,
}

impl CascadingWmtsStore {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        base_url: &str,
        layer: impl Into<String>,
        tile_matrix_set: impl Into<String>,
        format: TileFormat,
        restful_template: Option<String>,
        guard: Arc<dyn OutboundUrlGuard>,
        auth: &CascadeAuth,
        key_ring: Option<&KeyRing>,
        opts: CascadeHttpOptions,
    ) -> GsResult<Self> {
        let url = Url::parse(base_url).map_err(|e| {
            GsError::invalid_param("url", format!("invalid WMTS URL '{base_url}': {e}"))
        })?;
        guard.validate_url(&url)?;
        let http = GuardedHttpClient::new(guard, auth, key_ring, opts)?;
        let layer_s = layer.into();
        let metadata = TileSourceMetadata {
            name: layer_s.clone(),
            format,
            min_zoom: 0,
            max_zoom: 18,
            bounds: BBox2D::world_wgs84(),
            center: None,
            tile_size: 256,
            attribution: None,
            vector_layers: None,
        };
        Ok(Self {
            base_url: url,
            layer: layer_s,
            tile_matrix_set: tile_matrix_set.into(),
            style: "default".to_owned(),
            restful_template,
            http,
            metadata,
        })
    }

    pub async fn fetch_capabilities(&self, ctx: &RequestContext) -> GsResult<Vec<WmtsLayerMeta>> {
        let mut url = self.base_url.clone();
        url.query_pairs_mut()
            .append_pair("SERVICE", "WMTS")
            .append_pair("REQUEST", "GetCapabilities")
            .append_pair("VERSION", "1.0.0");
        let (status, _, body) = self.http.get_bytes(ctx, &url).await?;
        if !status.is_success() {
            return Err(GsError::ExternalService {
                message: format!("remote WMTS GetCapabilities returned HTTP {status}"),
            });
        }
        parse_wmts_capabilities(&String::from_utf8_lossy(&body))
    }

    /// Build the upstream KVP or RESTful WMTS tile URL for `coord`.
    pub fn build_tile_url(&self, coord: TileCoord) -> GsResult<Url> {
        if let Some(tmpl) = &self.restful_template {
            let expanded = tmpl
                .replace("{TileMatrixSet}", &self.tile_matrix_set)
                .replace("{TileMatrix}", &coord.z.to_string())
                .replace("{TileCol}", &coord.x.to_string())
                .replace("{TileRow}", &coord.y.to_string())
                .replace("{Style}", &self.style);
            return Url::parse(&expanded).map_err(|e| {
                GsError::invalid_param("template", format!("invalid expanded WMTS URL: {e}"))
            });
        }
        let mut url = self.base_url.clone();
        url.query_pairs_mut()
            .append_pair("SERVICE", "WMTS")
            .append_pair("REQUEST", "GetTile")
            .append_pair("VERSION", "1.0.0")
            .append_pair("LAYER", &self.layer)
            .append_pair("STYLE", &self.style)
            .append_pair("TILEMATRIXSET", &self.tile_matrix_set)
            .append_pair("TILEMATRIX", &coord.z.to_string())
            .append_pair("TILECOL", &coord.x.to_string())
            .append_pair("TILEROW", &coord.y.to_string())
            .append_pair("FORMAT", self.metadata.format.mime_type());
        Ok(url)
    }
}

#[async_trait]
impl TileSource for CascadingWmtsStore {
    fn metadata(&self) -> &TileSourceMetadata {
        &self.metadata
    }

    async fn get_tile(&self, ctx: &RequestContext, coord: TileCoord) -> GsResult<Option<Bytes>> {
        let url = self.build_tile_url(coord)?;
        let (status, _, bytes) = self.http.get_bytes(ctx, &url).await?;
        if status == http::StatusCode::NOT_FOUND || status == http::StatusCode::NO_CONTENT {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(GsError::ExternalService {
                message: format!("remote WMTS GetTile returned HTTP {status}"),
            });
        }
        Ok(Some(bytes))
    }
}

/// Factory for [`CascadingWmtsStore`].
#[derive(Debug, Default, Clone, Copy)]
pub struct CascadingWmtsFactory;

#[async_trait]
impl StoreFactory for CascadingWmtsFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("Cascading Remote WMTS")
            .field(ParamFieldDescriptor {
                name: "url".to_owned(),
                title: "WMTS Endpoint URL".to_owned(),
                description: "Base HTTP/HTTPS URL of the upstream WMTS 1.0.0 server".to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "layer".to_owned(),
                title: "Layer Identifier".to_owned(),
                description: "Upstream WMTS layer identifier".to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "tile_matrix_set".to_owned(),
                title: "TileMatrixSet".to_owned(),
                description: "Upstream TileMatrixSet identifier (e.g. WebMercatorQuad)".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::String("WebMercatorQuad".to_owned())),
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "auth_token".to_owned(),
                title: "Bearer Token".to_owned(),
                description: "Optional Bearer token (encrypted at rest)".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: true,
                default_value: None,
                enum_values: Vec::new(),
            })
            .build();
        StoreFactoryDescriptor {
            type_id: store_types::REMOTE_WMTS.to_owned(),
            display_name: "Cascading Remote WMTS".to_owned(),
            description: "SSRF-guarded OGC WMTS 1.0.0 KVP/RESTful tile proxy store".to_owned(),
            kind: StoreKind::CascadingWmts,
            capabilities: StoreCapabilities::default(),
            param_schema,
            secret_fields,
            file_extensions: Vec::new(),
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let url_str = params
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("url", "WMTS 'url' is required"))?;
        let url = Url::parse(url_str)
            .map_err(|e| GsError::invalid_param("url", format!("invalid WMTS URL: {e}")))?;
        DefaultOutboundUrlGuard::strict().validate_url(&url)?;
        if params
            .get("layer")
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty())
        {
            return Err(GsError::missing_param("layer", "WMTS 'layer' is required"));
        }
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        let url = params
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("url", "missing url"))?;
        let layer = params
            .get("layer")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("layer", "missing layer"))?;
        let tms = params
            .get("tile_matrix_set")
            .and_then(Value::as_str)
            .unwrap_or("WebMercatorQuad");
        let auth = auth_from_params(params);
        let guard: Arc<dyn OutboundUrlGuard> = Arc::new(DefaultOutboundUrlGuard::strict());
        let store = CascadingWmtsStore::new(
            url,
            layer,
            tms,
            TileFormat::Png,
            None,
            guard,
            &auth,
            None,
            CascadeHttpOptions::default(),
        )?;
        Ok(StoreHandle::Tile(Arc::new(store)))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        self.validate_params(params)?;
        let start = Instant::now();
        let url = params
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("url", "missing url"))?;
        let layer = params
            .get("layer")
            .and_then(Value::as_str)
            .unwrap_or("");
        let auth = auth_from_params(params);
        let guard: Arc<dyn OutboundUrlGuard> = Arc::new(DefaultOutboundUrlGuard::strict());
        let store = CascadingWmtsStore::new(
            url,
            layer,
            "WebMercatorQuad",
            TileFormat::Png,
            None,
            guard,
            &auth,
            None,
            CascadeHttpOptions::default(),
        )?;
        let layers = store.fetch_capabilities(ctx).await?;
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: start.elapsed().as_millis() as u64,
            server_version: Some("WMTS-1.0.0".to_owned()),
            message: format!("Remote WMTS returned {} layer(s)", layers.len()),
            native_layer_count: Some(layers.len()),
        })
    }
}
