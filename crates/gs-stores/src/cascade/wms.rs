//! Cascading remote OGC WMS 1.1.1 / 1.3.0 store implementing [`CoverageReader`] (`CAS-01`, `CAS-08`).

use crate::cascade::{auth_from_params, CascadeAuth, CascadeHttpOptions, GuardedHttpClient};
use crate::common::DefaultOutboundUrlGuard;
use crate::store_types;
use async_trait::async_trait;
use geo_types::Coord;
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsError, GsResult, KeyRing, RequestContext};
use gs_security::OutboundUrlGuard;
use gs_store_api::{
    BandMetadata, ColorInterpretation, ConnectionTestResult, CoverageMetadata, CoverageReader,
    DimensionSlice, JsonSchemaParamBuilder, ParamFieldDescriptor, PropertyValue, RasterDataType,
    RasterPixelSample, RasterReadPlan, RasterSampleData, RasterTileBuffer, StoreCapabilities,
    StoreFactory, StoreFactoryDescriptor, StoreHandle, StoreKind,
};
use quick_xml::events::Event;
use quick_xml::Reader as XmlReader;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;
use url::Url;

/// Layer metadata parsed from a remote WMS `GetCapabilities` XML document (`CAS-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WmsLayerMeta {
    pub name: String,
    pub title: Option<String>,
    pub crs_list: Vec<String>,
    pub wgs84_bbox: Option<BBox2D>,
    pub queryable: bool,
}

/// Parse WMS 1.1.1 / 1.3.0 `GetCapabilities` XML into a list of publishable named layers (`CAS-01`).
pub fn parse_wms_capabilities(xml: &str) -> GsResult<Vec<WmsLayerMeta>> {
    let mut reader = XmlReader::from_str(xml);
    let mut layers = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut current: Option<WmsLayerMeta> = None;
    let mut bbox_vals: [Option<f64>; 4] = [None; 4]; // west, south, east, north
    let mut in_ex_geo_bbox = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let local = local_name(e.name().as_ref());
                if local.eq_ignore_ascii_case("Layer") {
                    let queryable = e
                        .attributes()
                        .flatten()
                        .find(|a| local_name(a.key.as_ref()).eq_ignore_ascii_case("queryable"))
                        .is_some_and(|a| a.value.as_ref() == "1");
                    current = Some(WmsLayerMeta {
                        name: String::new(),
                        title: None,
                        crs_list: Vec::new(),
                        wgs84_bbox: None,
                        queryable,
                    });
                    bbox_vals = [None; 4];
                } else if local.eq_ignore_ascii_case("EX_GeographicBoundingBox") {
                    in_ex_geo_bbox = true;
                    bbox_vals = [None; 4];
                } else if local.eq_ignore_ascii_case("LatLonBoundingBox") {
                    if let Some(cur) = current.as_mut() {
                        let mut vals = [None; 4];
                        for a in e.attributes().flatten() {
                            let k = local_name(a.key.as_ref());
                            let v = a.value.as_ref().parse::<f64>().ok();
                            match k.as_str() {
                                "minx" => vals[0] = v,
                                "miny" => vals[1] = v,
                                "maxx" => vals[2] = v,
                                "maxy" => vals[3] = v,
                                _ => {}
                            }
                        }
                        if let [Some(x0), Some(y0), Some(x1), Some(y1)] = vals {
                            cur.wgs84_bbox = BBox2D::new(x0, y0, x1, y1);
                        }
                    }
                }
                stack.push(local);
            }
            Ok(Event::Empty(e)) => {
                let local = local_name(e.name().as_ref());
                if local.eq_ignore_ascii_case("LatLonBoundingBox") {
                    if let Some(cur) = current.as_mut() {
                        let mut vals = [None; 4];
                        for a in e.attributes().flatten() {
                            let k = local_name(a.key.as_ref());
                            let v = a.value.as_ref().parse::<f64>().ok();
                            match k.as_str() {
                                "minx" => vals[0] = v,
                                "miny" => vals[1] = v,
                                "maxx" => vals[2] = v,
                                "maxy" => vals[3] = v,
                                _ => {}
                            }
                        }
                        if let [Some(x0), Some(y0), Some(x1), Some(y1)] = vals {
                            cur.wgs84_bbox = BBox2D::new(x0, y0, x1, y1);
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
                    if in_ex_geo_bbox {
                        match tag.as_str() {
                            "westBoundLongitude" => bbox_vals[0] = txt.parse().ok(),
                            "southBoundLatitude" => bbox_vals[1] = txt.parse().ok(),
                            "eastBoundLongitude" => bbox_vals[2] = txt.parse().ok(),
                            "northBoundLatitude" => bbox_vals[3] = txt.parse().ok(),
                            _ => {}
                        }
                    } else if parent.is_some_and(|p| p.eq_ignore_ascii_case("Layer")) {
                        match tag.as_str() {
                            "Name" if cur.name.is_empty() => cur.name = txt,
                            "Title" if cur.title.is_none() => cur.title = Some(txt),
                            "CRS" | "SRS" => cur.crs_list.push(txt),
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::End(e)) => {
                let local = local_name(e.name().as_ref());
                if local.eq_ignore_ascii_case("EX_GeographicBoundingBox") {
                    in_ex_geo_bbox = false;
                    if let (Some(cur), [Some(x0), Some(y0), Some(x1), Some(y1)]) =
                        (current.as_mut(), bbox_vals)
                    {
                        cur.wgs84_bbox = BBox2D::new(x0, y0, x1, y1);
                    }
                } else if local.eq_ignore_ascii_case("Layer") {
                    if let Some(cur) = current.take() {
                        if !cur.name.is_empty() {
                            layers.push(cur);
                        }
                    }
                }
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(GsError::ExternalService {
                    message: format!("failed to parse WMS GetCapabilities XML: {e}"),
                })
            }
            _ => {}
        }
    }
    Ok(layers)
}

fn local_name(raw: &str) -> String {
    raw.rsplit(':').next().unwrap_or(raw).to_owned()
}

/// Cascading remote WMS store implementing [`CoverageReader`] (`CAS-01`, `CAS-08`).
#[derive(Debug)]
pub struct CascadingWmsStore {
    base_url: Url,
    version: String,
    layer_name: String,
    format: String,
    http: GuardedHttpClient,
    metadata: CoverageMetadata,
}

impl CascadingWmsStore {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        base_url: &str,
        layer_name: impl Into<String>,
        version: impl Into<String>,
        crs: CrsRef,
        bounds: BBox2D,
        guard: Arc<dyn OutboundUrlGuard>,
        auth: &CascadeAuth,
        key_ring: Option<&KeyRing>,
        opts: CascadeHttpOptions,
    ) -> GsResult<Self> {
        let url = Url::parse(base_url).map_err(|e| {
            GsError::invalid_param("url", format!("invalid WMS URL '{base_url}': {e}"))
        })?;
        guard.validate_url(&url)?;
        let http = GuardedHttpClient::new(guard, auth, key_ring, opts)?;
        let layer_str = layer_name.into();
        let metadata = CoverageMetadata {
            native_name: layer_str.clone(),
            crs,
            bounds,
            width: 256,
            height: 256,
            pixel_size_x: bounds.width() / 256.0,
            pixel_size_y: bounds.height() / 256.0,
            bands: vec![
                BandMetadata {
                    index: 0,
                    name: "Red".to_owned(),
                    data_type: RasterDataType::UInt8,
                    nodata: None,
                    scale: None,
                    offset: None,
                    color_interpretation: ColorInterpretation::RedBand,
                    min_value: Some(0.0),
                    max_value: Some(255.0),
                    has_rat: false,
                },
                BandMetadata {
                    index: 1,
                    name: "Green".to_owned(),
                    data_type: RasterDataType::UInt8,
                    nodata: None,
                    scale: None,
                    offset: None,
                    color_interpretation: ColorInterpretation::GreenBand,
                    min_value: Some(0.0),
                    max_value: Some(255.0),
                    has_rat: false,
                },
                BandMetadata {
                    index: 2,
                    name: "Blue".to_owned(),
                    data_type: RasterDataType::UInt8,
                    nodata: None,
                    scale: None,
                    offset: None,
                    color_interpretation: ColorInterpretation::BlueBand,
                    min_value: Some(0.0),
                    max_value: Some(255.0),
                    has_rat: false,
                },
                BandMetadata {
                    index: 3,
                    name: "Alpha".to_owned(),
                    data_type: RasterDataType::UInt8,
                    nodata: None,
                    scale: None,
                    offset: None,
                    color_interpretation: ColorInterpretation::AlphaBand,
                    min_value: Some(0.0),
                    max_value: Some(255.0),
                    has_rat: false,
                },
            ],
            overviews: Vec::new(),
            has_internal_mask: false,
            dimensions: Vec::new(),
            metadata_tags: BTreeMap::new(),
        };
        Ok(Self {
            base_url: url,
            version: version.into(),
            layer_name: layer_str,
            format: "image/png".to_owned(),
            http,
            metadata,
        })
    }

    /// Fetch and parse remote WMS `GetCapabilities`.
    pub async fn fetch_capabilities(&self, ctx: &RequestContext) -> GsResult<Vec<WmsLayerMeta>> {
        let mut url = self.base_url.clone();
        url.query_pairs_mut()
            .append_pair("SERVICE", "WMS")
            .append_pair("REQUEST", "GetCapabilities")
            .append_pair("VERSION", &self.version);
        let (status, _, body) = self.http.get_bytes(ctx, &url).await?;
        if !status.is_success() {
            return Err(GsError::ExternalService {
                message: format!("remote WMS GetCapabilities returned HTTP {status}"),
            });
        }
        let xml = String::from_utf8_lossy(&body);
        parse_wms_capabilities(&xml)
    }

    /// Build a standards-compliant WMS `GetMap` URL respecting 1.3.0 EPSG:4326 axis order (`CAS-01`).
    #[must_use]
    pub fn build_get_map_url(&self, plan: &RasterReadPlan) -> Url {
        let crs = plan.target_crs.as_ref().unwrap_or(&self.metadata.crs);
        let is_130 = self.version.starts_with("1.3");
        let swap_axes = is_130 && crs.epsg_code() == Some(4326);
        let bbox_str = if swap_axes {
            format!(
                "{},{},{},{}",
                plan.bbox.min_y, plan.bbox.min_x, plan.bbox.max_y, plan.bbox.max_x
            )
        } else {
            format!(
                "{},{},{},{}",
                plan.bbox.min_x, plan.bbox.min_y, plan.bbox.max_x, plan.bbox.max_y
            )
        };
        let mut url = self.base_url.clone();
        url.query_pairs_mut()
            .append_pair("SERVICE", "WMS")
            .append_pair("REQUEST", "GetMap")
            .append_pair("VERSION", &self.version)
            .append_pair("LAYERS", &self.layer_name)
            .append_pair("STYLES", "")
            .append_pair(if is_130 { "CRS" } else { "SRS" }, &crs.as_auth_code())
            .append_pair("BBOX", &bbox_str)
            .append_pair("WIDTH", &plan.out_width.to_string())
            .append_pair("HEIGHT", &plan.out_height.to_string())
            .append_pair("FORMAT", &self.format)
            .append_pair("TRANSPARENT", "TRUE");
        url
    }

    /// Build a remote WMS `GetFeatureInfo` URL (`CAS-08`).
    #[must_use]
    pub fn build_get_feature_info_url(&self, coord: Coord<f64>) -> Url {
        let eps = 0.001;
        let is_130 = self.version.starts_with("1.3");
        let bbox_str = if is_130 && self.metadata.crs.epsg_code() == Some(4326) {
            format!(
                "{},{},{},{}",
                coord.y - eps,
                coord.x - eps,
                coord.y + eps,
                coord.x + eps
            )
        } else {
            format!(
                "{},{},{},{}",
                coord.x - eps,
                coord.y - eps,
                coord.x + eps,
                coord.y + eps
            )
        };
        let mut url = self.base_url.clone();
        url.query_pairs_mut()
            .append_pair("SERVICE", "WMS")
            .append_pair("REQUEST", "GetFeatureInfo")
            .append_pair("VERSION", &self.version)
            .append_pair("LAYERS", &self.layer_name)
            .append_pair("QUERY_LAYERS", &self.layer_name)
            .append_pair(
                if is_130 { "CRS" } else { "SRS" },
                &self.metadata.crs.as_auth_code(),
            )
            .append_pair("BBOX", &bbox_str)
            .append_pair("WIDTH", "3")
            .append_pair("HEIGHT", "3")
            .append_pair(if is_130 { "I" } else { "X" }, "1")
            .append_pair(if is_130 { "J" } else { "Y" }, "1")
            .append_pair("INFO_FORMAT", "application/json");
        url
    }
}

#[async_trait]
impl CoverageReader for CascadingWmsStore {
    fn metadata(&self) -> &CoverageMetadata {
        &self.metadata
    }

    async fn read_window(
        &self,
        ctx: &RequestContext,
        plan: &RasterReadPlan,
    ) -> GsResult<RasterTileBuffer> {
        let url = self.build_get_map_url(plan);
        let (status, _, bytes) = self.http.get_bytes(ctx, &url).await?;
        if !status.is_success() {
            return Err(GsError::ExternalService {
                message: format!("remote WMS GetMap returned HTTP {status}"),
            });
        }
        let dyn_img = image::load_from_memory(&bytes).map_err(|e| GsError::ExternalService {
            message: format!("failed to decode remote WMS image response: {e}"),
        })?;
        let rgba = dyn_img.to_rgba8();
        let (w, h) = (rgba.width(), rgba.height());
        let raw = rgba.into_raw();
        let alpha_mask: Vec<u8> = raw.chunks_exact(4).map(|px| px[3]).collect();

        Ok(RasterTileBuffer {
            width: w,
            height: h,
            band_count: 4,
            bounds: plan.bbox,
            crs: plan
                .target_crs
                .clone()
                .unwrap_or_else(|| self.metadata.crs.clone()),
            nodata: vec![None; 4],
            data: RasterSampleData::U8(raw),
            alpha_mask: Some(alpha_mask),
        })
    }

    async fn sample_point(
        &self,
        ctx: &RequestContext,
        coord_native: Coord<f64>,
        _dimensions: &DimensionSlice,
    ) -> GsResult<Option<RasterPixelSample>> {
        let url = self.build_get_feature_info_url(coord_native);
        let (status, _, body) = self.http.get_bytes(ctx, &url).await?;
        if !status.is_success() {
            return Ok(None);
        }
        let mut attrs = BTreeMap::new();
        if let Ok(json) = serde_json::from_slice::<Value>(&body) {
            attrs.insert("raw_response".to_owned(), PropertyValue::Json(json));
        } else {
            attrs.insert(
                "raw_response".to_owned(),
                PropertyValue::String(String::from_utf8_lossy(&body).into_owned()),
            );
        }
        Ok(Some(RasterPixelSample {
            coord: coord_native,
            col: 0,
            row: 0,
            band_names: vec!["feature_info".to_owned()],
            values: vec![None],
            rat_attributes: Some(attrs),
        }))
    }
}

/// Factory for [`CascadingWmsStore`].
#[derive(Debug, Default, Clone, Copy)]
pub struct CascadingWmsFactory;

#[async_trait]
impl StoreFactory for CascadingWmsFactory {
    fn descriptor(&self) -> StoreFactoryDescriptor {
        let (param_schema, secret_fields) = JsonSchemaParamBuilder::new("Cascading Remote WMS")
            .field(ParamFieldDescriptor {
                name: "url".to_owned(),
                title: "WMS Endpoint URL".to_owned(),
                description: "Base HTTP/HTTPS URL of the upstream WMS 1.1.1/1.3.0 server"
                    .to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "layer".to_owned(),
                title: "Remote Layer Name".to_owned(),
                description: "Upstream WMS layer identifier to cascade".to_owned(),
                json_type: "string".to_owned(),
                required: true,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "version".to_owned(),
                title: "WMS Version".to_owned(),
                description: "OGC WMS version".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::String("1.3.0".to_owned())),
                enum_values: vec![
                    Value::String("1.3.0".to_owned()),
                    Value::String("1.1.1".to_owned()),
                ],
            })
            .field(ParamFieldDescriptor {
                name: "auth_mode".to_owned(),
                title: "Authentication Mode".to_owned(),
                description: "Upstream authentication method".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: Some(Value::String("none".to_owned())),
                enum_values: vec![
                    Value::String("none".to_owned()),
                    Value::String("basic".to_owned()),
                    Value::String("bearer".to_owned()),
                    Value::String("api_key".to_owned()),
                ],
            })
            .field(ParamFieldDescriptor {
                name: "username".to_owned(),
                title: "Username".to_owned(),
                description: "HTTP Basic username".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: false,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "password".to_owned(),
                title: "Password".to_owned(),
                description: "HTTP Basic password (encrypted at rest)".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: true,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "auth_token".to_owned(),
                title: "Bearer Token".to_owned(),
                description: "Bearer token (encrypted at rest)".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: true,
                default_value: None,
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "api_key".to_owned(),
                title: "API Key".to_owned(),
                description: "Header API key (encrypted at rest)".to_owned(),
                json_type: "string".to_owned(),
                required: false,
                secret: true,
                default_value: None,
                enum_values: Vec::new(),
            })
            .build();

        StoreFactoryDescriptor {
            type_id: store_types::REMOTE_WMS.to_owned(),
            display_name: "Cascading Remote WMS".to_owned(),
            description: "SSRF-guarded OGC WMS 1.1.1/1.3.0 proxy store with GetCapabilities, GetMap, GetFeatureInfo, and circuit breaker".to_owned(),
            kind: StoreKind::CascadingWms,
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
            .ok_or_else(|| GsError::missing_param("url", "WMS 'url' is required"))?;
        let url = Url::parse(url_str)
            .map_err(|e| GsError::invalid_param("url", format!("invalid WMS URL: {e}")))?;
        DefaultOutboundUrlGuard::strict().validate_url(&url)?;
        if params
            .get("layer")
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty())
        {
            return Err(GsError::missing_param("layer", "WMS 'layer' is required"));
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
        let version = params
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("1.3.0");
        let auth = auth_from_params(params);
        let guard: Arc<dyn OutboundUrlGuard> = Arc::new(DefaultOutboundUrlGuard::strict());
        let store = CascadingWmsStore::new(
            url,
            layer,
            version,
            CrsRef::epsg(4326),
            BBox2D::world_wgs84(),
            guard,
            &auth,
            None,
            CascadeHttpOptions::default(),
        )?;
        Ok(StoreHandle::Raster(Arc::new(store)))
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
        let layer = params.get("layer").and_then(Value::as_str).unwrap_or("");
        let version = params
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("1.3.0");
        let auth = auth_from_params(params);
        let guard: Arc<dyn OutboundUrlGuard> = Arc::new(DefaultOutboundUrlGuard::strict());
        let store = CascadingWmsStore::new(
            url,
            layer,
            version,
            CrsRef::epsg(4326),
            BBox2D::world_wgs84(),
            guard,
            &auth,
            None,
            CascadeHttpOptions::default(),
        )?;
        let layers = store.fetch_capabilities(ctx).await?;
        Ok(ConnectionTestResult {
            ok: true,
            latency_ms: start.elapsed().as_millis() as u64,
            server_version: Some(format!("WMS-{version}")),
            message: format!(
                "Remote WMS GetCapabilities returned {} layer(s)",
                layers.len()
            ),
            native_layer_count: Some(layers.len()),
        })
    }
}
