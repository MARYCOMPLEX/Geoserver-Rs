//! MapLibre source, sprite, and glyphs URL rewriter for offline local serving (`MBS-04`, `MBS-05`, `B4`).
//!
//! Rewrites external or symbolic MapLibre `sources`, `sprite`, and `glyphs` URLs to
//! point directly at the local GeoServer-RS MVT / OGC API Tiles / WMS endpoints and
//! embedded offline sprite/font routes, eliminating external CDN dependencies.

use crate::diagnostics::codes;
use crate::ir::{DEFAULT_LOCAL_IDEOGRAPH_FONT_FAMILY, LOCAL_IDEOGRAPH_FONT_META_KEY};
use crate::{ConversionReport, ConversionSeverity, StyleFormat};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// Target local tile protocol used when rewriting vector/raster sources (`MBS-04`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TileUrlProtocol {
    /// OGC API - Tiles MVT endpoint:
    /// `{base}/geoserver/{ws?}/ogc/tiles/v1/collections/{layer}/tiles/{tms}/{z}/{y}/{x}?f=mvt`
    #[default]
    OgcApiTilesMvt,
    /// XYZ MVT endpoint: `{base}/geoserver/{ws?}/tiles/{layer}/{z}/{x}/{y}.mvt`
    XyzMvt,
    /// WMS 1.3.0 raster GetMap tile template.
    WmsRaster,
}

/// Configuration for rewriting MapLibre style URLs to local GeoServer-RS offline routes (`MBS-04`, `MBS-05`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapLibreRewriteConfig {
    /// Optional server origin prefix (empty string `""` produces root-relative offline URLs like `/geoserver/...`).
    pub base_url: String,
    /// Optional workspace name for virtual service routing.
    pub workspace: Option<String>,
    /// Target style identifier for `/sprites/{style_name}`.
    pub style_name: String,
    /// TileMatrixSet identifier (default: `WebMercatorQuad`).
    pub tile_matrix_set: String,
    /// Target protocol for vector sources.
    pub vector_protocol: TileUrlProtocol,
    /// Explicit source-id -> catalog collection/layer name remappings.
    pub source_layer_map: BTreeMap<String, String>,
    /// CJK local ideograph font family guidance stored in style metadata (`B4`).
    pub local_ideograph_font_family: String,
}

impl Default for MapLibreRewriteConfig {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            workspace: None,
            style_name: "default".to_owned(),
            tile_matrix_set: "WebMercatorQuad".to_owned(),
            vector_protocol: TileUrlProtocol::OgcApiTilesMvt,
            source_layer_map: BTreeMap::new(),
            local_ideograph_font_family: DEFAULT_LOCAL_IDEOGRAPH_FONT_FAMILY.to_owned(),
        }
    }
}

impl MapLibreRewriteConfig {
    /// Build a local sprite URL (`/sprites/{style_name}`).
    #[must_use]
    pub fn sprite_url(&self) -> String {
        let base = self.base_url.trim_end_matches('/');
        format!("{base}/sprites/{}", self.style_name)
    }

    /// Build a local offline glyphs URL template (`/fonts/{fontstack}/{range}.pbf`).
    #[must_use]
    pub fn glyphs_url(&self) -> String {
        let base = self.base_url.trim_end_matches('/');
        format!("{base}/fonts/{{fontstack}}/{{range}}.pbf")
    }

    /// Build a local vector tile URL template for `collection_id`.
    #[must_use]
    pub fn vector_tile_url(&self, collection_id: &str) -> String {
        let base = self.base_url.trim_end_matches('/');
        let ws_seg = match &self.workspace {
            Some(ws) if !ws.is_empty() => format!("/{ws}"),
            _ => String::new(),
        };
        match self.vector_protocol {
            TileUrlProtocol::OgcApiTilesMvt => format!(
                "{base}/geoserver{ws_seg}/ogc/tiles/v1/collections/{collection_id}/tiles/{}/{{z}}/{{y}}/{{x}}?f=mvt",
                self.tile_matrix_set
            ),
            TileUrlProtocol::XyzMvt => {
                format!("{base}/geoserver{ws_seg}/tiles/{collection_id}/{{z}}/{{x}}/{{y}}.mvt")
            }
            TileUrlProtocol::WmsRaster => self.raster_wms_url(collection_id),
        }
    }

    /// Build a local WMS 1.3.0 raster tile URL template for `layer_name`.
    #[must_use]
    pub fn raster_wms_url(&self, layer_name: &str) -> String {
        let base = self.base_url.trim_end_matches('/');
        let ws_seg = match &self.workspace {
            Some(ws) if !ws.is_empty() => format!("/{ws}"),
            _ => String::new(),
        };
        format!(
            "{base}/geoserver{ws_seg}/wms?service=WMS&version=1.3.0&request=GetMap&layers={layer_name}&styles={}&bbox={{bbox-epsg-3857}}&width=256&height=256&crs=EPSG:3857&format=image/png&transparent=true",
            self.style_name
        )
    }
}

/// Rewrite all `sources`, `sprite`, and `glyphs` URLs inside a MapLibre Style v8 JSON document
/// so the style is 100% air-gapped and points to local GeoServer-RS services (`MBS-04`, `MBS-05`, `B4`).
pub fn rewrite_maplibre_urls(
    style_json: &mut Value,
    cfg: &MapLibreRewriteConfig,
) -> ConversionReport {
    let mut report = ConversionReport::new(
        Some(StyleFormat::MaplibreJson),
        Some(StyleFormat::MaplibreJson),
    );

    let Some(root) = style_json.as_object_mut() else {
        return report;
    };

    // Rewrite sprite & glyphs to offline local endpoints.
    root.insert("sprite".into(), Value::String(cfg.sprite_url()));
    root.insert("glyphs".into(), Value::String(cfg.glyphs_url()));

    // Ensure offline + CJK localIdeographFontFamily guidance in metadata (per B4).
    let meta = root
        .entry("metadata".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(meta_obj) = meta.as_object_mut() {
        meta_obj.insert("geoserver-rs:offline".into(), Value::Bool(true));
        meta_obj.insert(
            LOCAL_IDEOGRAPH_FONT_META_KEY.into(),
            Value::String(cfg.local_ideograph_font_family.clone()),
        );
    }

    // Rewrite sources to point at local OGC API Tiles MVT / WMS endpoints.
    if let Some(sources) = root.get_mut("sources").and_then(Value::as_object_mut) {
        let keys: Vec<String> = sources.keys().cloned().collect();
        for src_id in keys {
            let mapped_layer = cfg
                .source_layer_map
                .get(&src_id)
                .map(String::as_str)
                .unwrap_or(&src_id);
            if let Some(src_obj) = sources.get_mut(&src_id).and_then(Value::as_object_mut) {
                let src_type = src_obj
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("vector")
                    .to_owned();
                match src_type.as_str() {
                    "vector" => {
                        let new_url = cfg.vector_tile_url(mapped_layer);
                        src_obj.remove("url");
                        src_obj.insert("tiles".into(), json!([new_url]));
                        report.push_coded(
                            ConversionSeverity::Info,
                            "SOURCE_REWRITTEN",
                            format!("sources.{src_id}"),
                            format!(
                                "Rewrote vector source '{src_id}' to local MVT tiles for collection '{mapped_layer}'."
                            ),
                        );
                    }
                    "raster" => {
                        let new_url = cfg.raster_wms_url(mapped_layer);
                        src_obj.remove("url");
                        src_obj.insert("tiles".into(), json!([new_url]));
                        src_obj
                            .entry("tileSize".to_owned())
                            .or_insert_with(|| json!(256));
                        report.push_coded(
                            ConversionSeverity::Info,
                            "SOURCE_REWRITTEN",
                            format!("sources.{src_id}"),
                            format!(
                                "Rewrote raster source '{src_id}' to local WMS GetMap for layer '{mapped_layer}'."
                            ),
                        );
                    }
                    "geojson" => {
                        // Rewrite external http(s) GeoJSON URLs to local OGC API Features items endpoint.
                        if let Some(data_url) = src_obj.get("data").and_then(Value::as_str) {
                            if data_url.starts_with("http://") || data_url.starts_with("https://") {
                                let base = cfg.base_url.trim_end_matches('/');
                                let ws_seg = match &cfg.workspace {
                                    Some(ws) if !ws.is_empty() => format!("/{ws}"),
                                    _ => String::new(),
                                };
                                let local_items = format!(
                                    "{base}/geoserver{ws_seg}/ogc/features/v1/collections/{mapped_layer}/items?f=json"
                                );
                                src_obj.insert("data".into(), Value::String(local_items));
                                report.push_coded(
                                    ConversionSeverity::Approximated,
                                    "SOURCE_REWRITTEN",
                                    format!("sources.{src_id}"),
                                    format!(
                                        "Rewrote external GeoJSON source '{src_id}' to local OGC API Features items endpoint."
                                    ),
                                );
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    report.push_coded(
        ConversionSeverity::Info,
        codes::CJK_LOCAL_IDEOGRAPH_RECOMMENDED,
        "metadata",
        format!(
            "Configured offline glyphs '{}' and CJK localIdeographFontFamily guidance.",
            cfg.glyphs_url()
        ),
    );

    report
}
