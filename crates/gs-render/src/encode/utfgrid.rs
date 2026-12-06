//! Mapbox UTFGrid 1.3 JSON interaction grid encoder (`ENC-10`).
//!
//! Clean-room implementation based on the public Mapbox UTFGrid 1.3 specification:
//! - Downsamples a rendered viewport by `resolution` (default `4` px -> `64×64` for `256×256` tile)
//! - Encodes feature IDs as single Unicode characters starting at code point `32` (`' '`),
//!   skipping `34` (`'"'`) and `92` (`'\\'`) per spec §3.2
//! - Emits `{"grid": [...], "keys": [...], "data": {...}}` JSON

use crate::context::ViewportTransform;
use crate::hit_test::geometry_hits_pixel;
use bytes::Bytes;
use gs_kernel::{GsError, GsResult};
use gs_store_api::Feature;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;

/// Configuration options for [`encode_utfgrid`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UtfGridOptions {
    /// Pixel stride per grid cell (UTFGrid 1.3 standard default = `4`).
    pub resolution: u32,
    /// Hit tolerance radius in pixels for points and lines.
    pub hit_tolerance_px: u32,
}

impl Default for UtfGridOptions {
    fn default() -> Self {
        Self {
            resolution: 4,
            hit_tolerance_px: 4,
        }
    }
}

/// UTFGrid 1.3 JSON document (`ENC-10`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UtfGridDocument {
    pub grid: Vec<String>,
    pub keys: Vec<String>,
    pub data: BTreeMap<String, Value>,
}

/// Encode a UTFGrid 1.3 JSON interaction payload for `features` over `viewport` (`ENC-10`).
pub fn encode_utfgrid(
    features: &[Feature],
    viewport: &ViewportTransform,
    opts: UtfGridOptions,
    cancel_token: &CancellationToken,
) -> GsResult<Bytes> {
    let doc = build_utfgrid_document(features, viewport, opts, cancel_token)?;
    let bytes = serde_json::to_vec(&doc).map_err(|e| GsError::Render {
        message: format!("failed to serialize UTFGrid JSON: {e}"),
    })?;
    Ok(Bytes::from(bytes))
}

/// Build the structured [`UtfGridDocument`] for inspection or serialization.
pub fn build_utfgrid_document(
    features: &[Feature],
    viewport: &ViewportTransform,
    opts: UtfGridOptions,
    cancel_token: &CancellationToken,
) -> GsResult<UtfGridDocument> {
    if cancel_token.is_cancelled() {
        return Err(GsError::Cancelled);
    }
    let res = opts.resolution.max(1);
    let cols = viewport.width.div_ceil(res).max(1) as usize;
    let rows = viewport.height.div_ceil(res).max(1) as usize;
    let tol = f64::from(opts.hit_tolerance_px.max(1));

    // Index 0 is always empty background (`""` key, `' '` character).
    let mut keys: Vec<String> = vec![String::new()];
    let mut data: BTreeMap<String, Value> = BTreeMap::new();
    let mut feat_id_to_slot: BTreeMap<usize, usize> = BTreeMap::new();
    let mut grid: Vec<String> = Vec::with_capacity(rows);

    for gy in 0..rows {
        if gy % 8 == 0 && cancel_token.is_cancelled() {
            return Err(GsError::Cancelled);
        }
        let py = f64::from(gy as u32 * res) + f64::from(res) * 0.5;
        let mut row_str = String::with_capacity(cols);

        for gx in 0..cols {
            let px = f64::from(gx as u32 * res) + f64::from(res) * 0.5;

            // Top-most drawn feature wins (iterate in reverse draw order)
            let mut hit_slot = 0usize;
            for (idx, feat) in features.iter().enumerate().rev() {
                let Some(geom) = &feat.geometry else {
                    continue;
                };
                if geometry_hits_pixel(geom, viewport, px, py, tol, tol) {
                    hit_slot = *feat_id_to_slot.entry(idx).or_insert_with(|| {
                        let slot = keys.len();
                        let key = if feat.id.is_empty() {
                            slot.to_string()
                        } else {
                            feat.id.clone()
                        };
                        let mut obj = Map::new();
                        for (k, v) in &feat.properties {
                            obj.insert(k.clone(), v.to_json_value());
                        }
                        keys.push(key.clone());
                        data.insert(key, Value::Object(obj));
                        slot
                    });
                    break;
                }
            }
            row_str.push(encode_utfgrid_char(hit_slot));
        }
        grid.push(row_str);
    }

    Ok(UtfGridDocument { grid, keys, data })
}

/// Map a 0-based feature index to a legal UTFGrid 1.3 Unicode scalar value (Spec §3.2).
#[must_use]
pub fn encode_utfgrid_char(index: usize) -> char {
    let mut code = index as u32 + 32;
    if code >= 34 {
        code += 1; // skip '"' (34)
    }
    if code >= 92 {
        code += 1; // skip '\\' (92)
    }
    char::from_u32(code).unwrap_or(' ')
}

/// Inverse of [`encode_utfgrid_char`] for verification and round-trip tests.
#[must_use]
pub fn decode_utfgrid_char(ch: char) -> usize {
    let mut code = ch as u32;
    if code >= 93 {
        code -= 1;
    }
    if code >= 35 {
        code -= 1;
    }
    code.saturating_sub(32) as usize
}
