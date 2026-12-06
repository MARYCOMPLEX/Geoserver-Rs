//! Clean-room parser for legacy GeoWebCache (GWC) configuration files (`MIG-08`, `LIC-17`).
//!
//! Public format basis (`LIC-17`, Decision `D-11`, `Apache-2.0 OR MIT`):
//! - Documented `gwc-gs.xml` (`<GeoServerGWCConfig>` global GWC integration settings).
//! - Documented `gwc/geowebcache.xml` (`<gwcConfiguration><gridSets><gridSet>...</gridSet></gridSets>`).
//! - Documented `gwc-layers/*.xml` (`<GeoServerTileLayer>` per-layer caching configuration,
//!   gridSubsets, mimeFormats, metaWidthHeight, gutter, expireCache, parameterFilters).

use crate::xml_util::{parse_xml_file, relative_display, XmlNode};
use crate::{MigrationFinding, MigrationSeverity};
use gs_kernel::BBox2D;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Parsed global GeoWebCache settings from `gwc-gs.xml` (`MIG-08`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GwcGlobalConfig {
    pub direct_wms_integration_enabled: bool,
    pub wmsc_enabled: bool,
    pub tms_enabled: bool,
    pub require_tiled_parameter: bool,
    pub cache_layers_by_default: bool,
    pub cache_non_default_styles: bool,
    pub meta_tiling_x: u32,
    pub meta_tiling_y: u32,
    pub gutter: u32,
    pub default_gridset_ids: Vec<String>,
    pub default_vector_formats: Vec<String>,
    pub default_coverage_formats: Vec<String>,
    pub default_other_formats: Vec<String>,
    pub security_enabled: bool,
}

/// Custom GridSet definition parsed from `gwc/geowebcache.xml` (`MIG-08`, `TILE-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GwcGridSetConfig {
    pub name: String,
    pub crs: String,
    pub extent: Option<BBox2D>,
    pub align_top_left: bool,
    pub resolutions: Vec<f64>,
    pub scale_denominators: Vec<f64>,
    pub tile_width: u32,
    pub tile_height: u32,
    pub meters_per_unit: Option<f64>,
    pub pixel_size: Option<f64>,
}

/// Per-layer gridset subset inside a `gwc-layers/*.xml` tile layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GwcGridSubset {
    pub gridset_name: String,
    pub extent: Option<BBox2D>,
    pub zoom_start: Option<u32>,
    pub zoom_stop: Option<u32>,
    pub min_cached_level: Option<u32>,
    pub max_cached_level: Option<u32>,
}

/// Parameter filter declared on a cached tile layer (`TILE-04`, `MIG-08`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GwcParameterFilter {
    pub kind: String,
    pub key: String,
    pub default_value: Option<String>,
    pub values: Vec<String>,
    pub regex: Option<String>,
}

/// Per-layer tile caching configuration parsed from `gwc-layers/*.xml` (`MIG-08`, `TILE-03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GwcTileLayerConfig {
    pub legacy_id: Option<String>,
    /// Qualified layer or layer-group name (e.g. `topp:states`).
    pub name: String,
    pub enabled: bool,
    pub in_memory_cached: bool,
    pub mime_formats: Vec<String>,
    pub grid_subsets: Vec<GwcGridSubset>,
    pub meta_tiling: (u32, u32),
    pub gutter: u32,
    pub expire_cache_sec: i64,
    pub expire_clients_sec: i64,
    pub blob_store_id: Option<String>,
    pub parameter_filters: Vec<GwcParameterFilter>,
}

/// Aggregated GeoWebCache migration output (`MIG-08`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MigratedGwc {
    pub global_config: Option<GwcGlobalConfig>,
    pub gridsets: Vec<GwcGridSetConfig>,
    pub tile_layers: Vec<GwcTileLayerConfig>,
}

/// Parse `gwc-gs.xml`, `gwc/geowebcache.xml`, and `gwc-layers/*.xml` if present (`MIG-08`).
pub fn parse_gwc_configs(data_dir: &Path, findings: &mut Vec<MigrationFinding>) -> MigratedGwc {
    let mut out = MigratedGwc::default();

    let gwc_gs = data_dir.join("gwc-gs.xml");
    if gwc_gs.is_file() {
        out.global_config = parse_gwc_gs_xml(data_dir, &gwc_gs, findings);
    }

    let geowebcache_xml = data_dir.join("gwc").join("geowebcache.xml");
    if geowebcache_xml.is_file() {
        out.gridsets = parse_geowebcache_gridsets(data_dir, &geowebcache_xml, findings);
    }

    let gwc_layers_dir = data_dir.join("gwc-layers");
    if gwc_layers_dir.is_dir() {
        let mut files = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&gwc_layers_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
                {
                    files.push(p);
                }
            }
        }
        files.sort();
        for f in files {
            if let Some(layer) = parse_gwc_layer_xml(data_dir, &f, findings) {
                out.tile_layers.push(layer);
            }
        }
    }

    out
}

fn normalize_gridset_name(
    raw: &str,
    rel: &str,
    entity: &str,
    findings: &mut Vec<MigrationFinding>,
) -> String {
    if raw.eq_ignore_ascii_case("EPSG:900913") {
        findings.push(MigrationFinding {
            severity: MigrationSeverity::Info,
            source_path: rel.to_owned(),
            entity: entity.to_owned(),
            message:
                "Normalized legacy gridset alias 'EPSG:900913' to 'EPSG:3857' (WebMercatorQuad)"
                    .to_owned(),
        });
        "EPSG:3857".to_owned()
    } else {
        raw.to_owned()
    }
}

fn parse_gwc_gs_xml(
    data_dir: &Path,
    path: &Path,
    findings: &mut Vec<MigrationFinding>,
) -> Option<GwcGlobalConfig> {
    let rel = relative_display(data_dir, path);
    let root = match parse_xml_file(path) {
        Ok(n) => n,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel,
                entity: "gwc:global".to_owned(),
                message: format!("failed to parse gwc-gs.xml: {err}"),
            });
            return None;
        }
    };

    let raw_gridsets = root.collect_string_list("defaultCachingGridSetIds");
    let default_gridset_ids = raw_gridsets
        .iter()
        .map(|g| normalize_gridset_name(g, &rel, "gwc:global", findings))
        .collect();

    Some(GwcGlobalConfig {
        direct_wms_integration_enabled: root
            .child_bool("directWMSIntegrationEnabled")
            .unwrap_or(false),
        wmsc_enabled: root.child_bool("WMSCEnabled").unwrap_or(false),
        tms_enabled: root.child_bool("TMSEnabled").unwrap_or(true),
        require_tiled_parameter: root.child_bool("requireTiledParameter").unwrap_or(false),
        cache_layers_by_default: root.child_bool("cacheLayersByDefault").unwrap_or(true),
        cache_non_default_styles: root.child_bool("cacheNonDefaultStyles").unwrap_or(true),
        meta_tiling_x: root
            .child_u64("metaTilingX")
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(4),
        meta_tiling_y: root
            .child_u64("metaTilingY")
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(4),
        gutter: root
            .child_u64("gutter")
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0),
        default_gridset_ids,
        default_vector_formats: root.collect_string_list("defaultVectorCacheFormats"),
        default_coverage_formats: root.collect_string_list("defaultCoverageCacheFormats"),
        default_other_formats: root.collect_string_list("defaultOtherCacheFormats"),
        security_enabled: root.child_bool("securityEnabled").unwrap_or(false),
    })
}

fn parse_geowebcache_gridsets(
    data_dir: &Path,
    path: &Path,
    findings: &mut Vec<MigrationFinding>,
) -> Vec<GwcGridSetConfig> {
    let rel = relative_display(data_dir, path);
    let root = match parse_xml_file(path) {
        Ok(n) => n,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel,
                entity: "gwc:geowebcache.xml".to_owned(),
                message: format!("failed to parse geowebcache.xml: {err}"),
            });
            return Vec::new();
        }
    };

    let mut out = Vec::new();
    if let Some(gridsets_node) = root.child("gridSets") {
        for gs in gridsets_node.children_named("gridSet") {
            let Some(name) = gs.child_text("name") else {
                continue;
            };
            let crs = gs
                .child("srs")
                .and_then(|s| s.child_text("number"))
                .map(|num| {
                    if num == "900913" {
                        "EPSG:3857".to_owned()
                    } else if num.contains(':') {
                        num
                    } else {
                        format!("EPSG:{num}")
                    }
                })
                .unwrap_or_else(|| "EPSG:4326".to_owned());

            let extent = gs.child("extent").and_then(parse_gwc_coords_bbox);
            let resolutions = gs
                .child("resolutions")
                .map(collect_doubles)
                .unwrap_or_default();
            let scale_denominators = gs
                .child("scaleDenominators")
                .map(collect_doubles)
                .unwrap_or_default();

            out.push(GwcGridSetConfig {
                name,
                crs,
                extent,
                align_top_left: gs.child_bool("alignTopLeft").unwrap_or(false),
                resolutions,
                scale_denominators,
                tile_width: gs
                    .child_u64("tileWidth")
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(256),
                tile_height: gs
                    .child_u64("tileHeight")
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(256),
                meters_per_unit: gs.child_f64("metersPerUnit"),
                pixel_size: gs.child_f64("pixelSize"),
            });
        }
    }
    out
}

fn parse_gwc_layer_xml(
    data_dir: &Path,
    path: &Path,
    findings: &mut Vec<MigrationFinding>,
) -> Option<GwcTileLayerConfig> {
    let rel = relative_display(data_dir, path);
    let root = match parse_xml_file(path) {
        Ok(n) => n,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel,
                entity: "gwc:layer".to_owned(),
                message: format!("failed to parse GWC layer XML: {err}"),
            });
            return None;
        }
    };

    let name = root.child_text("name")?;
    let entity = format!("gwc:layer:{name}");
    let legacy_id = root.child_text("id");

    let mut meta_x = 4u32;
    let mut meta_y = 4u32;
    if let Some(mwh) = root.child("metaWidthHeight") {
        let vals: Vec<u32> = mwh
            .children
            .iter()
            .filter_map(|c| c.trimmed_text().parse::<u32>().ok())
            .collect();
        if vals.len() >= 2 {
            meta_x = vals[0];
            meta_y = vals[1];
        }
    }

    let mut grid_subsets = Vec::new();
    if let Some(subsets) = root.child("gridSubsets") {
        for sub in subsets.children_named("gridSubset") {
            let Some(raw_name) = sub.child_text("gridSetName") else {
                continue;
            };
            let gridset_name = normalize_gridset_name(&raw_name, &rel, &entity, findings);
            let extent = sub.child("extent").and_then(parse_gwc_coords_bbox);
            grid_subsets.push(GwcGridSubset {
                gridset_name,
                extent,
                zoom_start: sub
                    .child_u64("zoomStart")
                    .and_then(|v| u32::try_from(v).ok()),
                zoom_stop: sub
                    .child_u64("zoomStop")
                    .and_then(|v| u32::try_from(v).ok()),
                min_cached_level: sub
                    .child_u64("minCachedLevel")
                    .and_then(|v| u32::try_from(v).ok()),
                max_cached_level: sub
                    .child_u64("maxCachedLevel")
                    .and_then(|v| u32::try_from(v).ok()),
            });
        }
    }

    let mut parameter_filters = Vec::new();
    if let Some(filters) = root.child("parameterFilters") {
        for f in &filters.children {
            let Some(key) = f.child_text("key") else {
                continue;
            };
            let values = f
                .child("values")
                .map(|v| {
                    v.children
                        .iter()
                        .map(|c| c.trimmed_text().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            parameter_filters.push(GwcParameterFilter {
                kind: f.name.clone(),
                key,
                default_value: f.child_text("defaultValue"),
                values,
                regex: f.child_text("regex"),
            });
        }
    }

    Some(GwcTileLayerConfig {
        legacy_id,
        name,
        enabled: root.child_bool("enabled").unwrap_or(true),
        in_memory_cached: root.child_bool("inMemoryCached").unwrap_or(true),
        mime_formats: root.collect_string_list("mimeFormats"),
        grid_subsets,
        meta_tiling: (meta_x, meta_y),
        gutter: root
            .child_u64("gutter")
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0),
        expire_cache_sec: root.child_i64("expireCache").unwrap_or(0),
        expire_clients_sec: root.child_i64("expireClients").unwrap_or(0),
        blob_store_id: root.child_text("blobStoreId"),
        parameter_filters,
    })
}

fn parse_gwc_coords_bbox(extent_node: &XmlNode) -> Option<BBox2D> {
    let coords_node = extent_node.child("coords").unwrap_or(extent_node);
    let doubles = collect_doubles(coords_node);
    if doubles.len() >= 4 {
        BBox2D::new(doubles[0], doubles[1], doubles[2], doubles[3])
    } else {
        None
    }
}

fn collect_doubles(node: &XmlNode) -> Vec<f64> {
    node.children
        .iter()
        .filter_map(|c| c.trimmed_text().parse::<f64>().ok())
        .collect()
}
