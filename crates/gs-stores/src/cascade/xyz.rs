//! Remote XYZ / TMS / TileJSON pre-tiled source implementing [`TileSource`] (`CAS-04`).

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
use serde_json::Value;
use std::sync::Arc;
use std::time::Instant;
use url::Url;

/// Remote XYZ / TMS / TileJSON [`TileSource`] with SSRF guard & circuit breaker (`CAS-04`).
#[derive(Debug)]
pub struct RemoteXyzTileSource {
    url_template: String,
    subdomains: Vec<String>,
    http: GuardedHttpClient,
    metadata: TileSourceMetadata,
}

impl RemoteXyzTileSource {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name: impl Into<String>,
        url_template: impl Into<String>,
        format: TileFormat,
        min_zoom: u8,
        max_zoom: u8,
        subdomains: Vec<String>,
        guard: Arc<dyn OutboundUrlGuard>,
        auth: &CascadeAuth,
        key_ring: Option<&KeyRing>,
        opts: CascadeHttpOptions,
    ) -> GsResult<Self> {
        let tmpl = url_template.into();
        let probe_str = expand_template(&tmpl, &subdomains, TileCoord::new(0, 0, 0));
        let probe_url = Url::parse(&probe_str).map_err(|e| {
            GsError::invalid_param(
                "url_template",
                format!("invalid XYZ URL template '{tmpl}': {e}"),
            )
        })?;
        guard.validate_url(&probe_url)?;

        let http = GuardedHttpClient::new(guard, auth, key_ring, opts)?;
        let metadata = TileSourceMetadata {
            name: name.into(),
            format,
            min_zoom,
            max_zoom,
            bounds: BBox2D::world_wgs84(),
            center: None,
            tile_size: if format == TileFormat::Mvt { 512 } else { 256 },
            attribution: None,
            vector_layers: None,
        };
        Ok(Self {
            url_template: tmpl,
            subdomains,
            http,
            metadata,
        })
    }

    /// Resolve a concrete tile URL for `coord` (supporting `{z}`, `{x}`, `{y}`, `{-y}`, `{s}`).
    pub fn resolve_tile_url(&self, coord: TileCoord) -> GsResult<Url> {
        let s = expand_template(&self.url_template, &self.subdomains, coord);
        Url::parse(&s).map_err(|e| {
            GsError::invalid_param(
                "url_template",
                format!("failed to parse expanded tile URL: {e}"),
            )
        })
    }
}

fn expand_template(tmpl: &str, subdomains: &[String], coord: TileCoord) -> String {
    let tms = coord.flip_y();
    let sub = if subdomains.is_empty() {
        "a"
    } else {
        let idx = ((coord.x as usize) + (coord.y as usize)) % subdomains.len();
        subdomains[idx].as_str()
    };
    tmpl.replace("{z}", &coord.z.to_string())
        .replace("{x}", &coord.x.to_string())
        .replace("{y}", &coord.y.to_string())
        .replace("{-y}", &tms.y.to_string())
        .replace("{s}", sub)
}

#[async_trait]
impl TileSource for RemoteXyzTileSource {
    fn metadata(&self) -> &TileSourceMetadata {
        &self.metadata
    }

    async fn get_tile(&self, ctx: &RequestContext, coord: TileCoord) -> GsResult<Option<Bytes>> {
        let url = self.resolve_tile_url(coord)?;
        let (status, _, bytes) = self.http.get_bytes(ctx, &url).await?;
        if status == http::StatusCode::NOT_FOUND || status == http::StatusCode::NO_CONTENT {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(GsError::ExternalService {
                message: format!("remote XYZ tile request returned HTTP {status}"),
            });
        }
        Ok(Some(bytes))
    }
}

/// Factory for [`RemoteXyzTileSource`].
#[derive(Debug, Default, Clone, Copy)]
pub struct RemoteXyzStoreFactory;

#[async_trait]
impl StoreFactory for RemoteXyzStoreFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("Remote XYZ / TileJSON")
            .field(ParamFieldDescriptor {
                name: "url_template".to_owned(),
                title: "Tile URL Template".to_owned(),
                description: "HTTP/HTTPS tile template containing {z}/{x}/{y} or {-y}".to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "name".to_owned(),
                title: "Source Name".to_owned(),
                description: "Display name for this XYZ tile source".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::String("remote_xyz".to_owned())),
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "format".to_owned(),
                title: "Tile Format".to_owned(),
                description: "Expected tile wire encoding".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::String("png".to_owned())),
                enum_values: vec![
                    Value::String("png".to_owned()),
                    Value::String("jpeg".to_owned()),
                    Value::String("webp".to_owned()),
                    Value::String("mvt".to_owned()),
                ],
            })
            .field(ParamFieldDescriptor {
                name: "api_key".to_owned(),
                title: "API Key".to_owned(),
                description: "Optional header API key (encrypted at rest)".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: true,
                default_value: None,
                enum_values: Vec::new(),
            })
            .build();
        StoreFactoryDescriptor {
            type_id: store_types::REMOTE_XYZ.to_owned(),
            display_name: "Remote XYZ / TileJSON".to_owned(),
            description:
                "SSRF-guarded remote XYZ/TMS tile template proxy with auth & circuit breaker"
                    .to_owned(),
            kind: StoreKind::Tile,
            capabilities: StoreCapabilities::default(),
            param_schema,
            secret_fields,
            file_extensions: Vec::new(),
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let tmpl = params
            .get("url_template")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                GsError::missing_param("url_template", "XYZ 'url_template' is required")
            })?;
        let probe = expand_template(tmpl, &["a".to_owned()], TileCoord::new(0, 0, 0));
        let url = Url::parse(&probe).map_err(|e| {
            GsError::invalid_param("url_template", format!("invalid XYZ URL template: {e}"))
        })?;
        DefaultOutboundUrlGuard::strict().validate_url(&url)?;
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        let tmpl = params
            .get("url_template")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("url_template", "missing url_template"))?;
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("remote_xyz");
        let fmt = match params
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("png")
        {
            "jpeg" | "jpg" => TileFormat::Jpeg,
            "webp" => TileFormat::Webp,
            "mvt" | "pbf" => TileFormat::Mvt,
            _ => TileFormat::Png,
        };
        let auth = auth_from_params(params);
        let guard: Arc<dyn OutboundUrlGuard> = Arc::new(DefaultOutboundUrlGuard::strict());
        let src = RemoteXyzTileSource::new(
            name,
            tmpl,
            fmt,
            0,
            19,
            vec!["a".to_owned(), "b".to_owned(), "c".to_owned()],
            guard,
            &auth,
            None,
            CascadeHttpOptions::default(),
        )?;
        Ok(StoreHandle::Tile(Arc::new(src)))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        let start = Instant::now();
        match self.open(ctx, params).await? {
            StoreHandle::Tile(t) => {
                let _ = t.get_tile(ctx, TileCoord::new(0, 0, 0)).await?;
                Ok(ConnectionTestResult {
                    ok: true,
                    latency_ms: start.elapsed().as_millis() as u64,
                    server_version: Some("XYZ-1.0".to_owned()),
                    message: format!("Remote XYZ tile source '{}' reachable", t.metadata().name),
                    native_layer_count: Some(1),
                })
            }
            _ => Err(GsError::internal("unexpected store handle kind")),
        }
    }
}
