//! WMS `tiled=true` grid alignment detector and cache interceptor (`TILE-15`).
//!
//! When a WMS `GetMap` request sets `TILED=true`, [`WmsCacheInterceptor`] checks whether the
//! requested CRS, dimensions, resolution, and bounding-box origin align to an exact tile in any
//! of the layer's configured GridSets. Aligned cacheable requests are satisfied directly from
//! [`DefaultTileCacheEngine`] (including pre-tiled PMTiles/MBTiles passthrough), while misaligned
//! or cache-bypassed requests return `Ok(None)` so WMS seamlessly falls back to dynamic rendering.

use crate::config::{
    compute_params_hash, resolve_acl_cache_policy, AclCacheResolution, ParameterEvalResult,
    TileCacheKey,
};
use crate::engine::{DefaultTileCacheEngine, TileLookupRequest, TileResponse};
use crate::gridset::{crs_equivalent, GridSet};
use crate::http_cache::ConditionalHeaders;
use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsResult, LayerId, RequestContext};
use gs_render::RenderFormat;
use gs_security::AclDecision;
use gs_store_api::TileCoord;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Tolerances used when matching WMS `GetMap` bounding boxes to discrete tile grid boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WmsAlignmentConfig {
    /// Maximum allowed relative error between requested pixel size and `TileMatrix::resolution` (default `0.5%`).
    pub resolution_tolerance_ratio: f64,
    /// Maximum allowed origin offset expressed in tile pixels (default `0.25 px`).
    pub origin_tolerance_px: f64,
}

impl Default for WmsAlignmentConfig {
    fn default() -> Self {
        Self {
            resolution_tolerance_ratio: 0.005,
            origin_tolerance_px: 0.25,
        }
    }
}

/// Extracted WMS `GetMap` request attributes probed for tile-cache alignment (`TILE-15`).
#[derive(Debug, Clone, PartialEq)]
pub struct WmsTileProbe {
    pub layer_id: LayerId,
    pub style_name: String,
    pub crs: CrsRef,
    pub bbox: BBox2D,
    pub width: u32,
    pub height: u32,
    pub format: RenderFormat,
    /// Value of the WMS `TILED=true|false` vendor parameter.
    pub tiled: bool,
    /// Optional WMS `TILESORIGIN=x,y` hint provided by clients (e.g. OpenLayers).
    pub tiles_origin: Option<(f64, f64)>,
    /// Additional WMS parameters (`TIME`, `ELEVATION`, `CQL_FILTER`, `ENV`, `DIM_*`).
    pub params: BTreeMap<String, String>,
}

/// Specific reason why a WMS `GetMap` request did not hit the tile cache.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignmentMissReason {
    TiledFlagFalse,
    LayerCachingDisabled,
    UnsupportedFormat,
    InvalidDimensions,
    NoMatchingGridSet,
    ResolutionMismatch,
    GridOriginMisaligned,
    OutOfBounds,
    UnmatchedParameters(String),
    AclBypass(String),
}

/// Outcome of probing a WMS `GetMap` request for GridSet alignment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WmsAlignmentResult {
    Aligned {
        gridset_name: String,
        coord: TileCoord,
        cache_key: TileCacheKey,
    },
    NotAligned {
        reason: AlignmentMissReason,
    },
}

/// WMS `tiled=true` alignment detector and tile cache interceptor (`TILE-15`).
#[derive(Debug, Clone)]
pub struct WmsCacheInterceptor {
    engine: DefaultTileCacheEngine,
    alignment_config: WmsAlignmentConfig,
}

impl WmsCacheInterceptor {
    /// Wrap a [`DefaultTileCacheEngine`] with default alignment tolerances.
    #[must_use]
    pub fn new(engine: DefaultTileCacheEngine) -> Self {
        Self {
            engine,
            alignment_config: WmsAlignmentConfig::default(),
        }
    }

    /// Override alignment tolerance thresholds.
    #[must_use]
    pub const fn with_alignment_config(mut self, config: WmsAlignmentConfig) -> Self {
        self.alignment_config = config;
        self
    }

    /// Inspect a [`WmsTileProbe`] and determine whether it aligns cleanly to a cached tile coordinate.
    pub fn detect_alignment(
        &self,
        ctx: &RequestContext,
        probe: &WmsTileProbe,
        acl_decision: Option<&AclDecision>,
    ) -> GsResult<WmsAlignmentResult> {
        if !probe.tiled {
            return Ok(WmsAlignmentResult::NotAligned {
                reason: AlignmentMissReason::TiledFlagFalse,
            });
        }

        if probe.width == 0 || probe.height == 0 {
            return Ok(WmsAlignmentResult::NotAligned {
                reason: AlignmentMissReason::InvalidDimensions,
            });
        }

        let layer_cfg = self.engine.layer_config(probe.layer_id);
        if !layer_cfg.enabled {
            return Ok(WmsAlignmentResult::NotAligned {
                reason: AlignmentMissReason::LayerCachingDisabled,
            });
        }
        if !layer_cfg.supports_format(probe.format) {
            return Ok(WmsAlignmentResult::NotAligned {
                reason: AlignmentMissReason::UnsupportedFormat,
            });
        }

        // Enforce ACL access & cache partitioning before computing cache key (`TILE-18`).
        let acl_resolution = if let Some(dec) = acl_decision {
            resolve_acl_cache_policy(dec, ctx, &self.engine.config().acl_cache)?
        } else {
            AclCacheResolution::Public
        };
        let acl_partition = match &acl_resolution {
            AclCacheResolution::Public => None,
            AclCacheResolution::RolePartition { partition_id } => Some(partition_id.as_str()),
            AclCacheResolution::BypassCache { reason } => {
                return Ok(WmsAlignmentResult::NotAligned {
                    reason: AlignmentMissReason::AclBypass(reason.clone()),
                });
            }
        };

        // Evaluate parameter filter whitelist (`TILE-04`).
        let filter_set = layer_cfg.to_parameter_filter_set();
        let canonical_params = match filter_set.evaluate(&probe.params)? {
            ParameterEvalResult::Cacheable(p) => p,
            ParameterEvalResult::BypassCache { reason } => {
                return Ok(WmsAlignmentResult::NotAligned {
                    reason: AlignmentMissReason::UnmatchedParameters(reason),
                });
            }
        };

        // Candidate gridsets configured on this layer matching the requested CRS and tile size.
        let mut matched_crs_gridsets = Vec::new();
        for gs_name in &layer_cfg.gridsets {
            if let Some(gs) = self.engine.gridsets().get(gs_name) {
                if crs_equivalent(&gs.crs, &probe.crs)
                    && gs.tile_width == probe.width
                    && gs.tile_height == probe.height
                {
                    matched_crs_gridsets.push(gs);
                }
            }
        }

        if matched_crs_gridsets.is_empty() {
            return Ok(WmsAlignmentResult::NotAligned {
                reason: AlignmentMissReason::NoMatchingGridSet,
            });
        }

        let mut last_reason = AlignmentMissReason::ResolutionMismatch;
        for gs in matched_crs_gridsets {
            match match_bbox_to_gridset(&gs, probe, &self.alignment_config) {
                Ok(coord) => {
                    let params_hash = compute_params_hash(&canonical_params, acl_partition);
                    let cache_key = TileCacheKey::new(
                        probe.layer_id,
                        probe.style_name.clone(),
                        gs.name.clone(),
                        coord,
                        probe.format,
                        params_hash,
                    );
                    return Ok(WmsAlignmentResult::Aligned {
                        gridset_name: gs.name.clone(),
                        coord,
                        cache_key,
                    });
                }
                Err(reason) => {
                    last_reason = reason;
                }
            }
        }

        Ok(WmsAlignmentResult::NotAligned {
            reason: last_reason,
        })
    }

    /// Intercept a WMS `GetMap` request: returns `Ok(Some(TileResponse))` if aligned and served
    /// from the tile cache (or pre-tiled source), or `Ok(None)` if WMS should render dynamically.
    pub async fn try_serve_wms(
        &self,
        ctx: &RequestContext,
        probe: &WmsTileProbe,
        acl_decision: Option<AclDecision>,
        conditional: ConditionalHeaders,
    ) -> GsResult<Option<TileResponse>> {
        let alignment = self.detect_alignment(ctx, probe, acl_decision.as_ref())?;
        let WmsAlignmentResult::Aligned {
            gridset_name,
            coord,
            ..
        } = alignment
        else {
            return Ok(None);
        };

        let lookup = TileLookupRequest {
            layer_id: probe.layer_id,
            style_name: probe.style_name.clone(),
            gridset_name,
            coord,
            format: probe.format,
            params: probe.params.clone(),
            acl_decision,
            conditional,
        };
        let resp = self.engine.fetch_tile_with_options(ctx, &lookup).await?;
        Ok(Some(resp))
    }
}

fn match_bbox_to_gridset(
    gs: &GridSet,
    probe: &WmsTileProbe,
    cfg: &WmsAlignmentConfig,
) -> Result<TileCoord, AlignmentMissReason> {
    let req_res_x = probe.bbox.width() / f64::from(probe.width);
    let req_res_y = probe.bbox.height() / f64::from(probe.height);
    if !req_res_x.is_finite() || !req_res_y.is_finite() || req_res_x <= 0.0 || req_res_y <= 0.0 {
        return Err(AlignmentMissReason::ResolutionMismatch);
    }

    // Require square pixel resolution within tolerance.
    let aspect_err = (req_res_x - req_res_y).abs() / req_res_x.max(req_res_y);
    if aspect_err > cfg.resolution_tolerance_ratio {
        return Err(AlignmentMissReason::ResolutionMismatch);
    }
    let req_res = 0.5 * (req_res_x + req_res_y);

    // Find the matrix whose resolution matches within tolerance.
    let mut matched_matrix = None;
    let mut best_rel_err = f64::INFINITY;
    for matrix in &gs.matrices {
        if matrix.tile_width != probe.width || matrix.tile_height != probe.height {
            continue;
        }
        let rel_err = (matrix.resolution - req_res).abs() / matrix.resolution;
        if rel_err <= cfg.resolution_tolerance_ratio && rel_err < best_rel_err {
            best_rel_err = rel_err;
            matched_matrix = Some(matrix);
        }
    }

    let Some(matrix) = matched_matrix else {
        return Err(AlignmentMissReason::ResolutionMismatch);
    };

    let span_x = matrix.tile_span_x();
    let span_y = matrix.tile_span_y();

    // If caller supplied TILESORIGIN, ensure it is aligned to an integer tile boundary of this grid.
    if let Some((ox, oy)) = probe.tiles_origin {
        if !ox.is_finite() || !oy.is_finite() {
            return Err(AlignmentMissReason::GridOriginMisaligned);
        }
        let ox_tiles = (ox - matrix.top_left_x) / span_x;
        let oy_tiles = (matrix.top_left_y - oy) / span_y;
        let ox_px_err = (ox_tiles - ox_tiles.round()).abs() * f64::from(matrix.tile_width);
        let oy_px_err = (oy_tiles - oy_tiles.round()).abs() * f64::from(matrix.tile_height);
        if ox_px_err > cfg.origin_tolerance_px || oy_px_err > cfg.origin_tolerance_px {
            return Err(AlignmentMissReason::GridOriginMisaligned);
        }
    }

    let col_f = (probe.bbox.min_x - matrix.top_left_x) / span_x;
    let row_f = (matrix.top_left_y - probe.bbox.max_y) / span_y;

    let col_px_err = (col_f - col_f.round()).abs() * f64::from(matrix.tile_width);
    let row_px_err = (row_f - row_f.round()).abs() * f64::from(matrix.tile_height);
    if col_px_err > cfg.origin_tolerance_px || row_px_err > cfg.origin_tolerance_px {
        return Err(AlignmentMissReason::GridOriginMisaligned);
    }

    let col_i = col_f.round() as i64;
    let row_i = row_f.round() as i64;
    if col_i < 0
        || row_i < 0
        || col_i >= i64::from(matrix.matrix_width)
        || row_i >= i64::from(matrix.matrix_height)
    {
        return Err(AlignmentMissReason::OutOfBounds);
    }

    Ok(TileCoord::new(matrix.zoom, col_i as u32, row_i as u32))
}
