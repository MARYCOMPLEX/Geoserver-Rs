//! Cascading remote OGC WFS 1.1.0 / 2.0.0 vector store implementing [`VectorStore`] (`CAS-03`).

use crate::cascade::{auth_from_params, CascadeAuth, CascadeHttpOptions, GuardedHttpClient};
use crate::common::query_eval::{apply_query_pipeline, features_to_stream};
use crate::common::{geojson_feature_to_gs, infer_schema_fields, DefaultOutboundUrlGuard};
use crate::store_types;
use async_trait::async_trait;
use geojson::GeoJson;
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsError, GsResult, KeyRing, RequestContext};
use gs_security::OutboundUrlGuard;
use gs_store_api::{
    ConnectionTestResult, Feature, FeatureSchema, FeatureStream, JsonSchemaParamBuilder,
    NativeLayerMeta, ParamFieldDescriptor, StoreCapabilities, StoreFactory, StoreFactoryDescriptor,
    StoreHandle, StoreKind, VectorQuery, VectorStore,
};
use quick_xml::events::Event;
use quick_xml::Reader as XmlReader;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use std::time::Instant;
use url::Url;

/// FeatureType metadata parsed from remote WFS `GetCapabilities` XML (`CAS-03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WfsFeatureTypeMeta {
    pub name: String,
    pub title: Option<String>,
    pub default_crs: Option<CrsRef>,
    pub wgs84_bbox: Option<BBox2D>,
}

/// Parse WFS 1.1.0 / 2.0.0 `GetCapabilities` XML into [`WfsFeatureTypeMeta`] records.
pub fn parse_wfs_capabilities(xml: &str) -> GsResult<Vec<WfsFeatureTypeMeta>> {
    let mut reader = XmlReader::from_str(xml);
    let mut out = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut current: Option<WfsFeatureTypeMeta> = None;
    let mut lower: Option<(f64, f64)> = None;
    let mut upper: Option<(f64, f64)> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let local = local_name(e.name().as_ref());
                if local == "FeatureType" {
                    current = Some(WfsFeatureTypeMeta {
                        name: String::new(),
                        title: None,
                        default_crs: None,
                        wgs84_bbox: None,
                    });
                    lower = None;
                    upper = None;
                }
                stack.push(local);
            }
            Ok(Event::Text(t)) => {
                let txt = t.as_ref().trim().to_owned();
                if txt.is_empty() {
                    continue;
                }
                if let (Some(tag), Some(cur)) = (stack.last(), current.as_mut()) {
                    match tag.as_str() {
                        "Name" if cur.name.is_empty() => cur.name = txt,
                        "Title" if cur.title.is_none() => cur.title = Some(txt),
                        "DefaultCRS" | "DefaultSRS" => {
                            cur.default_crs = CrsRef::parse(&txt).ok();
                        }
                        "LowerCorner" => {
                            let nums: Vec<f64> = txt
                                .split_whitespace()
                                .filter_map(|p| p.parse().ok())
                                .collect();
                            if nums.len() >= 2 {
                                lower = Some((nums[0], nums[1]));
                            }
                        }
                        "UpperCorner" => {
                            let nums: Vec<f64> = txt
                                .split_whitespace()
                                .filter_map(|p| p.parse().ok())
                                .collect();
                            if nums.len() >= 2 {
                                upper = Some((nums[0], nums[1]));
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(e)) => {
                let local = local_name(e.name().as_ref());
                if local == "WGS84BoundingBox" {
                    if let (Some(cur), Some((x0, y0)), Some((x1, y1))) =
                        (current.as_mut(), lower, upper)
                    {
                        cur.wgs84_bbox = BBox2D::new(x0, y0, x1, y1);
                    }
                } else if local == "FeatureType" {
                    if let Some(cur) = current.take() {
                        if !cur.name.is_empty() {
                            out.push(cur);
                        }
                    }
                }
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(GsError::ExternalService {
                    message: format!("failed to parse WFS Capabilities XML: {e}"),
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

/// Cascading remote WFS vector store implementing [`VectorStore`] (`CAS-03`).
#[derive(Debug)]
pub struct CascadingWfsStore {
    base_url: Url,
    version: String,
    http: GuardedHttpClient,
}

impl CascadingWfsStore {
    pub fn new(
        base_url: &str,
        version: impl Into<String>,
        guard: Arc<dyn OutboundUrlGuard>,
        auth: &CascadeAuth,
        key_ring: Option<&KeyRing>,
        opts: CascadeHttpOptions,
    ) -> GsResult<Self> {
        let url = Url::parse(base_url).map_err(|e| {
            GsError::invalid_param("url", format!("invalid WFS URL '{base_url}': {e}"))
        })?;
        guard.validate_url(&url)?;
        let http = GuardedHttpClient::new(guard, auth, key_ring, opts)?;
        Ok(Self {
            base_url: url,
            version: version.into(),
            http,
        })
    }

    /// Build a remote WFS `GetFeature` GeoJSON request URL.
    #[must_use]
    pub fn build_get_feature_url(&self, query: &VectorQuery) -> Url {
        let is_v2 = self.version.starts_with("2.");
        let mut url = self.base_url.clone();
        {
            let mut pairs = url.query_pairs_mut();
            pairs
                .append_pair("SERVICE", "WFS")
                .append_pair("REQUEST", "GetFeature")
                .append_pair("VERSION", &self.version)
                .append_pair(
                    if is_v2 { "TYPENAMES" } else { "TYPENAME" },
                    &query.native_name,
                )
                .append_pair("OUTPUTFORMAT", "application/json");
            if let Some(bb) = query.bbox {
                pairs.append_pair(
                    "BBOX",
                    &format!("{},{},{},{}", bb.min_x, bb.min_y, bb.max_x, bb.max_y),
                );
            }
            if let Some(limit) = query.limit {
                pairs.append_pair(
                    if is_v2 { "COUNT" } else { "MAXFEATURES" },
                    &limit.to_string(),
                );
            }
            if let Some(offset) = query.offset {
                pairs.append_pair("STARTINDEX", &offset.to_string());
            }
        }
        url
    }

    async fn fetch_remote_features(
        &self,
        ctx: &RequestContext,
        query: &VectorQuery,
    ) -> GsResult<(FeatureSchema, Vec<Feature>)> {
        let url = self.build_get_feature_url(query);
        let (status, _, body) = self.http.get_bytes(ctx, &url).await?;
        if !status.is_success() {
            return Err(GsError::ExternalService {
                message: format!("remote WFS GetFeature returned HTTP {status}"),
            });
        }
        let text = String::from_utf8_lossy(&body);
        let gj: GeoJson = text.parse().map_err(|e| GsError::ExternalService {
            message: format!("failed to parse remote WFS GeoJSON response: {e}"),
        })?;
        let mut features = Vec::new();
        if let GeoJson::FeatureCollection(fc) = gj {
            for (idx, f) in fc.features.iter().enumerate() {
                features.push(geojson_feature_to_gs(f, idx + 1)?);
            }
        }
        let fields = infer_schema_fields(&features, "geometry", Some(4326));
        let mut schema = FeatureSchema::new(query.native_name.clone(), fields);
        schema.native_crs = Some(CrsRef::epsg(4326));
        Ok((schema, features))
    }
}

#[async_trait]
impl VectorStore for CascadingWfsStore {
    fn store_type(&self) -> &'static str {
        store_types::REMOTE_WFS
    }

    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            spatial_filter_pushdown: true,
            pagination_pushdown: true,
            ..StoreCapabilities::default()
        }
    }

    async fn test_connection(&self, ctx: &RequestContext) -> GsResult<ConnectionTestResult> {
        let start = Instant::now();
        let layers = self.list_native_layers(ctx).await?;
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: start.elapsed().as_millis() as u64,
            server_version: Some(format!("WFS-{}", self.version)),
            message: format!(
                "Remote WFS '{}' discovered {} feature type(s)",
                self.base_url,
                layers.len()
            ),
            native_layer_count: Some(layers.len()),
        })
    }

    async fn list_native_layers(&self, ctx: &RequestContext) -> GsResult<Vec<NativeLayerMeta>> {
        let mut url = self.base_url.clone();
        url.query_pairs_mut()
            .append_pair("SERVICE", "WFS")
            .append_pair("REQUEST", "GetCapabilities")
            .append_pair("VERSION", &self.version);
        let (status, _, body) = self.http.get_bytes(ctx, &url).await?;
        if !status.is_success() {
            return Err(GsError::ExternalService {
                message: format!("remote WFS GetCapabilities returned HTTP {status}"),
            });
        }
        let fts = parse_wfs_capabilities(&String::from_utf8_lossy(&body))?;
        Ok(fts
            .into_iter()
            .map(|ft| NativeLayerMeta {
                native_name: ft.name,
                title: ft.title,
                geometry_type: None,
                native_crs: ft.default_crs,
                native_bbox: ft.wgs84_bbox,
                estimated_feature_count: None,
                is_view: false,
            })
            .collect())
    }

    async fn schema(
        &self,
        ctx: &RequestContext,
        native_name: &str,
    ) -> GsResult<Arc<FeatureSchema>> {
        let sample_q = VectorQuery::new(native_name).with_limit(1);
        let (schema, _) = self.fetch_remote_features(ctx, &sample_q).await?;
        Ok(Arc::new(schema))
    }

    async fn query_features(
        &self,
        ctx: &RequestContext,
        query: &VectorQuery,
    ) -> GsResult<FeatureStream> {
        let (schema, features) = self.fetch_remote_features(ctx, query).await?;
        let mut local_q = query.clone();
        local_q.offset = None;
        local_q.limit = None;
        let (out_schema, matched) = apply_query_pipeline(ctx, &schema, features, &local_q)?;
        Ok(features_to_stream(
            out_schema,
            matched,
            query.hints.batch_size,
        ))
    }

    async fn count_features(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<u64> {
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        let (schema, features) = self.fetch_remote_features(ctx, &q).await?;
        let (_, matched) = apply_query_pipeline(ctx, &schema, features, &q)?;
        Ok(matched.len() as u64)
    }

    async fn bounds(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<Option<BBox2D>> {
        let mut q = query.clone();
        q.offset = None;
        q.limit = None;
        let (schema, features) = self.fetch_remote_features(ctx, &q).await?;
        let (_, matched) = apply_query_pipeline(ctx, &schema, features, &q)?;
        Ok(matched
            .iter()
            .filter_map(Feature::bbox)
            .reduce(|acc, b| acc.union(&b)))
    }
}

/// Factory for [`CascadingWfsStore`].
#[derive(Debug, Default, Clone, Copy)]
pub struct CascadingWfsFactory;

#[async_trait]
impl StoreFactory for CascadingWfsFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("Cascading Remote WFS")
            .field(ParamFieldDescriptor {
                name: "url".to_owned(),
                title: "WFS Endpoint URL".to_owned(),
                description: "Base HTTP/HTTPS URL of the upstream WFS 1.1.0/2.0.0 server"
                    .to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "version".to_owned(),
                title: "WFS Version".to_owned(),
                description: "OGC WFS version".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::String("2.0.0".to_owned())),
                enum_values: vec![
                    Value::String("2.0.0".to_owned()),
                    Value::String("1.1.0".to_owned()),
                ],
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
            type_id: store_types::REMOTE_WFS.to_owned(),
            display_name: "Cascading Remote WFS".to_owned(),
            description: "SSRF-guarded OGC WFS 1.1.0/2.0.0 cascading vector store".to_owned(),
            kind: StoreKind::CascadingWfs,
            capabilities: StoreCapabilities {
                spatial_filter_pushdown: true,
                pagination_pushdown: true,
                ..StoreCapabilities::default()
            },
            param_schema,
            secret_fields,
            file_extensions: Vec::new(),
        }
    }

    fn validate_params(&self, params: &Value) -> GsResult<()> {
        let url_str = params
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("url", "WFS 'url' is required"))?;
        let url = Url::parse(url_str)
            .map_err(|e| GsError::invalid_param("url", format!("invalid WFS URL: {e}")))?;
        DefaultOutboundUrlGuard::strict().validate_url(&url)?;
        Ok(())
    }

    async fn open(&self, _ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle> {
        self.validate_params(params)?;
        let url = params
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| GsError::missing_param("url", "missing url"))?;
        let version = params
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("2.0.0");
        let auth = auth_from_params(params);
        let guard: Arc<dyn OutboundUrlGuard> = Arc::new(DefaultOutboundUrlGuard::strict());
        let store = CascadingWfsStore::new(
            url,
            version,
            guard,
            &auth,
            None,
            CascadeHttpOptions::default(),
        )?;
        Ok(StoreHandle::Vector(Arc::new(store)))
    }

    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult> {
        match self.open(ctx, params).await? {
            StoreHandle::Vector(v) => v.test_connection(ctx).await,
            _ => Err(GsError::internal("unexpected store handle kind")),
        }
    }
}
