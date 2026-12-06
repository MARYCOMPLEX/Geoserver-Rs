//! Process input resolver supporting inline GeoJSON/raster grids AND local catalog
//! collection references with feature/pixel resource bounds (`OAP-05`, `OAP-06`).

use crate::features::encoding::{
    geojson_value_to_geometry, json_value_to_property, parse_incoming_feature,
};
use crate::state::StoreResolver;
use futures::StreamExt;
use gs_catalog::{CatalogEngine, PublishedRef};
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{
    DimensionSlice, Feature, OverviewPolicy, RasterReadPlan, ResamplingMethod, StoreHandle,
    VectorQuery,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Lightweight in-memory 2D single-band raster grid used by raster spatial processes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessRasterGrid {
    pub width: u32,
    pub height: u32,
    pub bounds: BBox2D,
    pub crs: CrsRef,
    pub nodata: Option<f64>,
    /// Row-major (`y * width + x`) sample values; `None` represents NoData.
    pub values: Vec<Option<f64>>,
}

impl ProcessRasterGrid {
    /// Pixel cell size in X direction.
    #[must_use]
    pub fn cell_size_x(&self) -> f64 {
        self.bounds.width() / f64::from(self.width.max(1))
    }

    /// Pixel cell size in Y direction.
    #[must_use]
    pub fn cell_size_y(&self) -> f64 {
        self.bounds.height() / f64::from(self.height.max(1))
    }

    /// Pixel center coordinate `(x, y)` for column `col`, row `row` (row 0 = top / max_y).
    #[must_use]
    pub fn pixel_center(&self, col: u32, row: u32) -> (f64, f64) {
        let dx = self.cell_size_x();
        let dy = self.cell_size_y();
        let x = self.bounds.min_x + (f64::from(col) + 0.5) * dx;
        let y = self.bounds.max_y - (f64::from(row) + 0.5) * dy;
        (x, y)
    }

    /// Sample value at `(col, row)`, returning `None` if out of bounds or NoData.
    #[must_use]
    pub fn get(&self, col: u32, row: u32) -> Option<f64> {
        if col >= self.width || row >= self.height {
            return None;
        }
        let idx = (row as usize) * (self.width as usize) + (col as usize);
        let val = self.values.get(idx).copied().flatten()?;
        if !val.is_finite() {
            return None;
        }
        if let Some(nd) = self.nodata {
            if (val - nd).abs() <= f64::EPSILON {
                return None;
            }
        }
        Some(val)
    }

    /// Serialize into a compact JSON representation suitable for process outputs.
    #[must_use]
    pub fn to_json_value(&self) -> Value {
        json!({
            "width": self.width,
            "height": self.height,
            "bounds": self.bounds.to_array(),
            "crs": self.crs.as_auth_code(),
            "nodata": self.nodata,
            "values": self.values,
        })
    }
}

/// Shared execution context passed to built-in spatial processes so they can resolve
/// catalog layers, CRS transforms, and resource caps cleanly (`OAP-05`, `OAP-06`).
#[derive(Clone)]
pub struct ProcessRuntimeEnv {
    pub catalog: Arc<CatalogEngine>,
    pub stores: Arc<dyn StoreResolver>,
    pub crs_registry: Option<Arc<dyn gs_crs::CrsRegistry>>,
    pub max_features: usize,
    pub max_raster_pixels: usize,
}

impl std::fmt::Debug for ProcessRuntimeEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessRuntimeEnv")
            .field("max_features", &self.max_features)
            .field("max_raster_pixels", &self.max_raster_pixels)
            .finish()
    }
}

impl ProcessRuntimeEnv {
    /// Resolve a vector input from EITHER:
    /// - inline GeoJSON `FeatureCollection`, `Feature`, or `Geometry`
    /// - local collection reference `{ "collection": "ws:layer" }` or `{ "href": "collection://ws:layer" }`
    ///   or `{ "href": "/geoserver/ogc/features/v1/collections/{id}/items" }`
    pub async fn resolve_features(
        &self,
        ctx: &RequestContext,
        input: &Value,
        param_name: &str,
    ) -> GsResult<(Vec<Feature>, CrsRef)> {
        // Unwrap OGC API Processes `{ "value": ... }` wrapper if present.
        let val = input.get("value").unwrap_or(input);

        if let Some(col_id) = extract_collection_ref(val) {
            return self.load_vector_collection(ctx, &col_id).await;
        }

        let obj = val.as_object().ok_or_else(|| {
            GsError::invalid_param(
                param_name,
                "expected GeoJSON FeatureCollection/Feature/Geometry or collection reference",
            )
        })?;

        let crs = obj
            .get("crs")
            .and_then(Value::as_str)
            .and_then(|s| crate::common::crs::parse_crs_param(s).ok())
            .unwrap_or_else(CrsRef::crs84);

        match obj.get("type").and_then(Value::as_str) {
            Some("FeatureCollection") => {
                let arr = obj
                    .get("features")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        GsError::invalid_param(
                            param_name,
                            "FeatureCollection missing 'features' array",
                        )
                    })?;
                if arr.len() > self.max_features {
                    return Err(GsError::PayloadTooLarge {
                        limit_bytes: self.max_features as u64,
                    });
                }
                let mut features = Vec::with_capacity(arr.len());
                for item in arr {
                    features.push(parse_incoming_feature(item, None)?);
                }
                Ok((features, crs))
            }
            Some("Feature") => {
                let f = parse_incoming_feature(val, None)?;
                Ok((vec![f], crs))
            }
            Some(_) => {
                let geom = geojson_value_to_geometry(val)?;
                let mut properties = BTreeMap::new();
                if let Some(Value::Object(p)) = obj.get("properties") {
                    for (k, v) in p {
                        properties.insert(k.clone(), json_value_to_property(v));
                    }
                }
                Ok((
                    vec![Feature {
                        id: "1".to_owned(),
                        geometry: Some(geom),
                        properties,
                    }],
                    crs,
                ))
            }
            None => Err(GsError::invalid_param(
                param_name,
                "vector input missing GeoJSON 'type' or 'collection'/'href' reference",
            )),
        }
    }

    /// Resolve a raster grid from EITHER inline JSON `{ width, height, bounds, values, ... }`
    /// OR a catalog coverage collection reference (`{ "collection": "ws:dem" }`).
    pub async fn resolve_raster(
        &self,
        ctx: &RequestContext,
        input: &Value,
        param_name: &str,
        band_index: usize,
    ) -> GsResult<ProcessRasterGrid> {
        let val = input.get("value").unwrap_or(input);

        if let Some(col_id) = extract_collection_ref(val) {
            return self.load_raster_collection(ctx, &col_id, band_index).await;
        }

        let obj = val.as_object().ok_or_else(|| {
            GsError::invalid_param(
                param_name,
                "expected inline raster grid object or coverage collection reference",
            )
        })?;

        let width = obj
            .get("width")
            .and_then(Value::as_u64)
            .ok_or_else(|| GsError::invalid_param(param_name, "raster missing 'width'"))?
            as u32;
        let height = obj
            .get("height")
            .and_then(Value::as_u64)
            .ok_or_else(|| GsError::invalid_param(param_name, "raster missing 'height'"))?
            as u32;

        let pixel_count = (width as usize).saturating_mul(height as usize);
        if pixel_count == 0 || pixel_count > self.max_raster_pixels {
            return Err(GsError::invalid_param(
                param_name,
                format!(
                    "raster pixel count {pixel_count} exceeds allowed range 1..={}",
                    self.max_raster_pixels
                ),
            ));
        }

        let bounds_arr = obj.get("bounds").and_then(Value::as_array).ok_or_else(|| {
            GsError::invalid_param(param_name, "raster missing 'bounds' [minx,miny,maxx,maxy]")
        })?;
        let b_nums: Vec<f64> = bounds_arr.iter().filter_map(Value::as_f64).collect();
        if b_nums.len() != 4 {
            return Err(GsError::invalid_param(
                param_name,
                "raster 'bounds' must have 4 finite numbers",
            ));
        }
        let bounds = BBox2D::new(b_nums[0], b_nums[1], b_nums[2], b_nums[3])
            .ok_or_else(|| GsError::invalid_param(param_name, "invalid raster bounds"))?;

        let crs = obj
            .get("crs")
            .and_then(Value::as_str)
            .and_then(|s| crate::common::crs::parse_crs_param(s).ok())
            .unwrap_or_else(CrsRef::crs84);

        let nodata = obj.get("nodata").and_then(Value::as_f64);

        let vals_arr = obj
            .get("values")
            .and_then(Value::as_array)
            .ok_or_else(|| GsError::invalid_param(param_name, "raster missing 'values' array"))?;
        if vals_arr.len() != pixel_count {
            return Err(GsError::invalid_param(
                param_name,
                format!(
                    "raster values length {} does not match width*height ({pixel_count})",
                    vals_arr.len()
                ),
            ));
        }

        let values: Vec<Option<f64>> = vals_arr
            .iter()
            .map(|v| {
                let f = v.as_f64()?;
                if let Some(nd) = nodata {
                    if (f - nd).abs() <= f64::EPSILON {
                        return None;
                    }
                }
                Some(f)
            })
            .collect();

        Ok(ProcessRasterGrid {
            width,
            height,
            bounds,
            crs,
            nodata,
            values,
        })
    }

    async fn load_vector_collection(
        &self,
        ctx: &RequestContext,
        col_id: &str,
    ) -> GsResult<(Vec<Feature>, CrsRef)> {
        let snap = self.catalog.snapshot();
        let layer_id = resolve_layer_id(&snap, ctx, col_id)?;
        let layer = snap
            .layers_by_id
            .get(&layer_id)
            .ok_or_else(|| GsError::not_found("collection", col_id))?;
        let resource = snap
            .resources_by_id
            .get(&layer.resource_id)
            .ok_or_else(|| GsError::not_found("resource", col_id))?;
        let store = snap
            .stores_by_id
            .get(&resource.store_id)
            .ok_or_else(|| GsError::not_found("store", col_id))?;

        let handle = self.stores.resolve_store(ctx, store).await?;
        let StoreHandle::Vector(vs) = handle else {
            return Err(GsError::invalid_param(
                "collection",
                format!("collection '{col_id}' is not a vector collection"),
            ));
        };

        let mut vq = VectorQuery::new(&resource.native_name);
        vq.limit = Some(self.max_features as u64);
        let mut stream = vs.query_features(ctx, &vq).await?;
        let mut features = Vec::new();
        while let Some(batch) = stream.next().await {
            for f in batch?.features {
                if features.len() >= self.max_features {
                    return Err(GsError::PayloadTooLarge {
                        limit_bytes: self.max_features as u64,
                    });
                }
                features.push(f);
            }
        }
        let crs = resource
            .native_crs
            .clone()
            .unwrap_or_else(|| resource.declared_crs.clone());
        Ok((features, crs))
    }

    async fn load_raster_collection(
        &self,
        ctx: &RequestContext,
        col_id: &str,
        band_index: usize,
    ) -> GsResult<ProcessRasterGrid> {
        let snap = self.catalog.snapshot();
        let layer_id = resolve_layer_id(&snap, ctx, col_id)?;
        let layer = snap
            .layers_by_id
            .get(&layer_id)
            .ok_or_else(|| GsError::not_found("collection", col_id))?;
        let resource = snap
            .resources_by_id
            .get(&layer.resource_id)
            .ok_or_else(|| GsError::not_found("resource", col_id))?;
        let store = snap
            .stores_by_id
            .get(&resource.store_id)
            .ok_or_else(|| GsError::not_found("store", col_id))?;

        let handle = self.stores.resolve_store(ctx, store).await?;
        let StoreHandle::Raster(reader) = handle else {
            return Err(GsError::invalid_param(
                "collection",
                format!("collection '{col_id}' is not a raster coverage"),
            ));
        };

        let meta = reader.metadata();
        let pixel_count = (meta.width as usize).saturating_mul(meta.height as usize);
        if pixel_count > self.max_raster_pixels {
            return Err(GsError::invalid_param(
                "collection",
                format!(
                    "coverage '{col_id}' has {pixel_count} pixels, exceeding limit {}",
                    self.max_raster_pixels
                ),
            ));
        }

        let plan = RasterReadPlan {
            bbox: meta.bounds,
            target_crs: None,
            out_width: meta.width,
            out_height: meta.height,
            bands: Some(vec![band_index]),
            overview_policy: OverviewPolicy::None,
            resampling: ResamplingMethod::Nearest,
            dimensions: DimensionSlice::default(),
            acl_clip_geometry: None,
        };
        let tile = reader.read_window(ctx, &plan).await?;
        let mut values = Vec::with_capacity((tile.width as usize) * (tile.height as usize));
        for y in 0..tile.height {
            for x in 0..tile.width {
                values.push(tile.sample_as_f64(0, x, y));
            }
        }
        Ok(ProcessRasterGrid {
            width: tile.width,
            height: tile.height,
            bounds: tile.bounds,
            crs: tile.crs,
            nodata: tile.nodata.first().copied().flatten(),
            values,
        })
    }
}

fn resolve_layer_id(
    snap: &gs_catalog::CatalogSnapshot,
    ctx: &RequestContext,
    col_id: &str,
) -> GsResult<gs_kernel::LayerId> {
    if let Some(PublishedRef::Layer(lid)) =
        snap.resolve_published(ctx.virtual_scope.workspace_id(), col_id)
    {
        return Ok(lid);
    }
    for layer in snap.layers_by_id.values() {
        if layer.name == col_id {
            return Ok(layer.id);
        }
    }
    Err(GsError::not_found("collection", col_id))
}

fn extract_collection_ref(val: &Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        if let Some(rest) = s.strip_prefix("collection://") {
            return Some(rest.to_owned());
        }
        return None;
    }
    let obj = val.as_object()?;
    if let Some(col) = obj.get("collection").and_then(Value::as_str) {
        return Some(col.to_owned());
    }
    if let Some(href) = obj.get("href").and_then(Value::as_str) {
        if let Some(rest) = href.strip_prefix("collection://") {
            return Some(rest.to_owned());
        }
        if let Some(pos) = href.find("/collections/") {
            let after = &href[pos + "/collections/".len()..];
            let id = after.split('/').next().unwrap_or("");
            if !id.is_empty() {
                return Some(id.to_owned());
            }
        }
    }
    None
}
