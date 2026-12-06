//! Automatic default style generator, thematic classification engine, and built-in
//! cartographic color ramps (`STY-10`, `STY-11`).
//!
//! Clean-room implementations of:
//! - Geometry-aware default styles (`Point`, `LineString`, `Polygon`, `Raster`, `Mixed`)
//! - Numeric classification algorithms: Equal Interval, Quantile, Fisher-Jenks Natural Breaks
//!   (optimal dynamic programming minimizing within-class sum of squared deviations),
//!   Standard Deviation, and Unique Values (categorical)
//! - Cartographic sequential, diverging, hypsometric, and qualitative color palettes

use crate::ir::{
    project_rich_to_core_symbolizer, ColorMapEntry, ColorMapSpec, ColorMapType, FillSpec,
    GraphicSpec, LineCap, LineJoin, LineSpec, MarkKind, PolygonSpec, RasterSpec, RichPassData,
    RichRuleData, RichSymbolizer, StrokeSpec, StyleExtensions, WellKnownMark,
};
use crate::{FeatureTypeStyleIr, RgbaColor, ScaleRange, StyleIR, StyleRule};
use gs_cql2::{BinaryOp, Expr, Literal};
use gs_kernel::{GsError, GsResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Geometry / layer class for automatic style generation (`STY-10`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeometryKind {
    Point,
    LineString,
    Polygon,
    Raster,
    Mixed,
}

/// Built-in cartographic color ramps & palettes (`STY-11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorPalette {
    // Sequential (perceptually uniform & ColorBrewer-inspired cartographic progressions)
    Viridis,
    Plasma,
    Blues,
    Greens,
    Oranges,
    Reds,
    YlOrRd,
    YlGnBu,
    Greys,
    // Diverging
    RdYlGn,
    Spectral,
    RdBu,
    BrBG,
    // Hypsometric / Bathymetric
    Terrain,
    Bathymetry,
    // Qualitative
    Category10,
    Set2,
}

impl ColorPalette {
    /// Return all built-in palettes for catalog / UI discovery.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[
            Self::Viridis,
            Self::Plasma,
            Self::Blues,
            Self::Greens,
            Self::Oranges,
            Self::Reds,
            Self::YlOrRd,
            Self::YlGnBu,
            Self::Greys,
            Self::RdYlGn,
            Self::Spectral,
            Self::RdBu,
            Self::BrBG,
            Self::Terrain,
            Self::Bathymetry,
            Self::Category10,
            Self::Set2,
        ]
    }

    /// Return the canonical control-point hex stops for this palette.
    #[must_use]
    pub const fn stops(self) -> &'static [&'static str] {
        match self {
            Self::Viridis => &[
                "#440154", "#482878", "#3E4989", "#31688E", "#26828E", "#1F9E89", "#35B779",
                "#6ECE58", "#B5DE2B", "#FDE725",
            ],
            Self::Plasma => &[
                "#0D0887", "#46039F", "#7201A8", "#9C179E", "#BD3786", "#D8576B", "#ED7953",
                "#FB9F3A", "#FDCA26", "#F0F921",
            ],
            Self::Blues => &[
                "#EFF6FF", "#DBEAFE", "#93C5FD", "#60A5FA", "#3B82F6", "#2563EB", "#1D4ED8",
                "#1E3A8A",
            ],
            Self::Greens => &[
                "#F0FDF4", "#DCFCE7", "#86EFAC", "#4ADE80", "#22C55E", "#16A34A", "#15803D",
                "#14532D",
            ],
            Self::Oranges => &[
                "#FFF7ED", "#FFEDD5", "#FDBA74", "#FB923C", "#F97316", "#EA580C", "#C2410C",
                "#7C2D12",
            ],
            Self::Reds => &[
                "#FEF2F2", "#FEE2E2", "#FCA5A5", "#F87171", "#EF4444", "#DC2626", "#B91C1C",
                "#7F1D1D",
            ],
            Self::YlOrRd => &[
                "#FFFFCC", "#FFEDA0", "#FED976", "#FEB24C", "#FD8D3C", "#FC4E2A", "#E31A1C",
                "#800026",
            ],
            Self::YlGnBu => &[
                "#FFFFD9", "#EDF8B1", "#C7E9B4", "#7FCDBB", "#41B6C4", "#1D91C0", "#225EA8",
                "#0C2C84",
            ],
            Self::Greys => &[
                "#F8FAFC", "#E2E8F0", "#CBD5E1", "#94A3B8", "#64748B", "#475569", "#334155",
                "#0F172A",
            ],
            Self::RdYlGn => &[
                "#A50026", "#D73027", "#F46D43", "#FDAE61", "#FEE08B", "#D9EF8B", "#A6D96A",
                "#66BD63", "#1A9850", "#006837",
            ],
            Self::Spectral => &[
                "#9E0142", "#D53E4F", "#F46D43", "#FDAE61", "#FEE08B", "#E6F598", "#ABDDA4",
                "#66C2A5", "#3288BD", "#5E4FA2",
            ],
            Self::RdBu => &[
                "#67001F", "#B2182B", "#D6604D", "#F4A582", "#FDDBC7", "#D1E5F0", "#92C5DE",
                "#4393C3", "#2166AC", "#053061",
            ],
            Self::BrBG => &[
                "#543005", "#8C510A", "#BF812D", "#DFC27D", "#F6E8C3", "#C7EAE5", "#80CDC1",
                "#35978F", "#01665E", "#003C30",
            ],
            Self::Terrain => &[
                "#1D6A4A", "#2E8B57", "#7FB069", "#C5D86D", "#E2C36B", "#C69054", "#A06944",
                "#9E8C84", "#F5F5F8",
            ],
            Self::Bathymetry => &[
                "#031D44", "#04395E", "#0A5C8A", "#157FB0", "#2CA5D1", "#68C7E2", "#B3E5F2",
            ],
            Self::Category10 => &[
                "#2563EB", "#EA580C", "#16A34A", "#DC2626", "#7C3AED", "#92400E", "#DB2777",
                "#475569", "#CA8A04", "#0891B2",
            ],
            Self::Set2 => &[
                "#66C2A5", "#FC8D62", "#8DA0CB", "#E78AC3", "#A6D854", "#FFD92F", "#E5C494",
                "#B3B3B3",
            ],
        }
    }

    /// Returns `true` if this palette is discrete qualitative rather than continuous.
    #[must_use]
    pub const fn is_qualitative(self) -> bool {
        matches!(self, Self::Category10 | Self::Set2)
    }
}

/// Sample `count` colors evenly along a [`ColorPalette`] (`STY-11`).
///
/// For qualitative palettes, colors cycle cleanly; for continuous ramps, colors are
/// smoothly interpolated in RGB space across the palette control points.
#[must_use]
pub fn sample_palette(palette: ColorPalette, count: usize) -> Vec<RgbaColor> {
    if count == 0 {
        return Vec::new();
    }
    let stops: Vec<RgbaColor> = palette
        .stops()
        .iter()
        .filter_map(|h| RgbaColor::from_hex(h).ok())
        .collect();
    if stops.is_empty() {
        return vec![RgbaColor::BLACK; count];
    }
    if palette.is_qualitative() {
        return (0..count).map(|i| stops[i % stops.len()]).collect();
    }
    if count == 1 {
        return vec![stops[stops.len() / 2]];
    }
    let last_idx = (stops.len() - 1) as f32;
    (0..count)
        .map(|i| {
            let t = i as f32 / (count - 1) as f32;
            let pos = t * last_idx;
            let lo = (pos.floor() as usize).min(stops.len() - 1);
            let hi = (lo + 1).min(stops.len() - 1);
            let frac = pos - lo as f32;
            stops[lo].lerp(stops[hi], frac)
        })
        .collect()
}

/// Generate a balanced, clean-room default [`StyleIR`] for a layer's geometry type (`STY-10`).
#[must_use]
pub fn default_style_for_geometry(layer_name: &str, kind: GeometryKind) -> StyleIR {
    let style_name = format!("{layer_name}_default");
    let mut rules = Vec::new();
    let mut rich_rules = Vec::new();

    match kind {
        GeometryKind::Point => {
            let rich = RichSymbolizer::Point(GraphicSpec {
                mark: MarkKind::WellKnown(WellKnownMark::Circle),
                size: 10.0,
                size_expr: None,
                opacity: 1.0,
                rotation_deg: 0.0,
                rotation_expr: None,
                fill: Some(FillSpec {
                    color: Some(RgbaColor::from_u8(37, 99, 235, 255)),
                    opacity: 0.92,
                    ..FillSpec::default()
                }),
                stroke: Some(StrokeSpec {
                    color: RgbaColor::WHITE,
                    width: 1.5,
                    ..StrokeSpec::default()
                }),
                anchor: [0.5, 0.5],
                displacement: [0.0, 0.0],
                icon_expr: None,
            });
            push_default_rule(&mut rules, &mut rich_rules, "default_point", "Point", rich);
        }
        GeometryKind::LineString => {
            let rich = RichSymbolizer::Line(LineSpec {
                stroke: StrokeSpec {
                    color: RgbaColor::from_u8(2, 132, 199, 255),
                    width: 2.0,
                    opacity: 0.95,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..StrokeSpec::default()
                },
                vendor_options: BTreeMap::new(),
            });
            push_default_rule(&mut rules, &mut rich_rules, "default_line", "Line", rich);
        }
        GeometryKind::Polygon => {
            let rich = RichSymbolizer::Polygon(PolygonSpec {
                fill: Some(FillSpec {
                    color: Some(RgbaColor::from_u8(147, 197, 253, 255)),
                    opacity: 0.75,
                    ..FillSpec::default()
                }),
                stroke: Some(StrokeSpec {
                    color: RgbaColor::from_u8(30, 58, 138, 255),
                    width: 1.0,
                    ..StrokeSpec::default()
                }),
                perpendicular_offset: 0.0,
                displacement: [0.0, 0.0],
                vendor_options: BTreeMap::new(),
            });
            push_default_rule(
                &mut rules,
                &mut rich_rules,
                "default_polygon",
                "Polygon",
                rich,
            );
        }
        GeometryKind::Raster => {
            let colors = sample_palette(ColorPalette::Terrain, 5);
            let stops = [0.0, 500.0, 1000.0, 1500.0, 2000.0];
            let entries = stops
                .iter()
                .zip(colors)
                .map(|(q, color)| ColorMapEntry {
                    quantity: *q,
                    color,
                    opacity: 1.0,
                    label: Some(format!("{q}")),
                })
                .collect();
            let rich = RichSymbolizer::Raster(RasterSpec {
                opacity: 1.0,
                channel_selection: None,
                color_map: Some(ColorMapSpec {
                    kind: ColorMapType::Ramp,
                    extended: false,
                    nodata: None,
                    entries,
                }),
                contrast_enhancement: None,
                shaded_relief: None,
                brightness_min: None,
                brightness_max: None,
                saturation: None,
                contrast: None,
                resampling: Some("linear".into()),
            });
            push_default_rule(
                &mut rules,
                &mut rich_rules,
                "default_raster",
                "Raster",
                rich,
            );
        }
        GeometryKind::Mixed => {
            let poly = RichSymbolizer::Polygon(PolygonSpec {
                fill: Some(FillSpec {
                    color: Some(RgbaColor::from_u8(203, 213, 225, 255)),
                    opacity: 0.65,
                    ..FillSpec::default()
                }),
                stroke: Some(StrokeSpec {
                    color: RgbaColor::from_u8(71, 85, 105, 255),
                    width: 1.0,
                    ..StrokeSpec::default()
                }),
                perpendicular_offset: 0.0,
                displacement: [0.0, 0.0],
                vendor_options: BTreeMap::new(),
            });
            let line = RichSymbolizer::Line(LineSpec {
                stroke: StrokeSpec {
                    color: RgbaColor::from_u8(15, 118, 110, 255),
                    width: 1.8,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..StrokeSpec::default()
                },
                vendor_options: BTreeMap::new(),
            });
            let point = RichSymbolizer::Point(GraphicSpec {
                mark: MarkKind::WellKnown(WellKnownMark::Circle),
                size: 8.0,
                size_expr: None,
                opacity: 1.0,
                rotation_deg: 0.0,
                rotation_expr: None,
                fill: Some(FillSpec {
                    color: Some(RgbaColor::from_u8(220, 38, 38, 255)),
                    ..FillSpec::default()
                }),
                stroke: Some(StrokeSpec {
                    color: RgbaColor::WHITE,
                    width: 1.2,
                    ..StrokeSpec::default()
                }),
                anchor: [0.5, 0.5],
                displacement: [0.0, 0.0],
                icon_expr: None,
            });
            push_default_rule(
                &mut rules,
                &mut rich_rules,
                "default_polygon",
                "Polygons",
                poly,
            );
            push_default_rule(&mut rules, &mut rich_rules, "default_line", "Lines", line);
            push_default_rule(
                &mut rules,
                &mut rich_rules,
                "default_point",
                "Points",
                point,
            );
        }
    }

    let mut style = StyleIR {
        name: style_name,
        title: Some(format!("Default Style ({layer_name})")),
        abstract_text: Some(format!(
            "Auto-generated clean-room default style for {kind:?} layer '{layer_name}'."
        )),
        feature_type_styles: vec![FeatureTypeStyleIr {
            name: Some(format!("{layer_name}_default_fts")),
            rules,
            render_transform: None,
        }],
        metadata: BTreeMap::new(),
    };
    let ext = StyleExtensions {
        named_layer: Some(layer_name.to_owned()),
        passes: vec![RichPassData { rules: rich_rules }],
        ..StyleExtensions::default()
    };
    style.set_extensions(&ext);
    style
}

fn push_default_rule(
    rules: &mut Vec<StyleRule>,
    rich_rules: &mut Vec<RichRuleData>,
    name: &str,
    title: &str,
    rich: RichSymbolizer,
) {
    let core = project_rich_to_core_symbolizer(&rich).into_iter().collect();
    rules.push(StyleRule {
        name: name.to_owned(),
        title: Some(title.to_owned()),
        filter: None,
        else_filter: false,
        scale_range: ScaleRange::default(),
        symbolizers: core,
    });
    rich_rules.push(RichRuleData {
        rich_symbolizers: vec![rich],
        ..RichRuleData::default()
    });
}

// ---------------------------------------------------------------------------
// Thematic Classification Algorithms (`STY-11`)
// ---------------------------------------------------------------------------

/// Statistical data classification method for thematic mapping (`STY-11`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum ClassificationMethod {
    /// Divides `[min, max]` into equal-width numeric spans.
    EqualInterval,
    /// Divides sorted observations into equal-count quantile bins.
    Quantile,
    /// Fisher-Jenks Natural Breaks minimizing within-class variance (SDCM).
    JenksNaturalBreaks,
    /// Breaks centered on sample mean `mu` spaced by `step * sigma` (default `step = 1.0`).
    StandardDeviation { step: f64 },
}

/// One numeric classification interval `[min, max]` (last class is closed on right).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClassBreak {
    pub index: usize,
    pub lower: f64,
    pub upper: f64,
    pub count: usize,
    pub label: String,
    pub color: RgbaColor,
}

/// Compute numeric class breaks for `values` using `method`, `num_classes`, and `palette` (`STY-11`).
///
/// Filters out non-finite (`NaN`/`Infinity`) inputs safely and never panics on degenerate
/// datasets (e.g. constant values or fewer unique values than `num_classes`).
pub fn classify_numeric(
    values: &[f64],
    method: ClassificationMethod,
    num_classes: usize,
    palette: ColorPalette,
) -> GsResult<Vec<ClassBreak>> {
    if num_classes == 0 {
        return Err(GsError::invalid_param(
            "num_classes",
            "number of classes must be >= 1",
        ));
    }

    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return Err(GsError::invalid_param(
            "values",
            "classification requires at least one finite numeric value",
        ));
    }
    sorted.sort_by(f64::total_cmp);

    let min_v = sorted[0];
    let max_v = sorted[sorted.len() - 1];

    // Degenerate single-value or 1-class case.
    if num_classes == 1 || (max_v - min_v).abs() <= f64::EPSILON {
        let color = sample_palette(palette, 1)[0];
        return Ok(vec![ClassBreak {
            index: 0,
            lower: min_v,
            upper: max_v,
            count: sorted.len(),
            label: format!("{min_v:.2} - {max_v:.2}"),
            color,
        }]);
    }

    let edges: Vec<f64> = match method {
        ClassificationMethod::EqualInterval => {
            compute_equal_interval_edges(min_v, max_v, num_classes)
        }
        ClassificationMethod::Quantile => compute_quantile_edges(&sorted, num_classes),
        ClassificationMethod::JenksNaturalBreaks => compute_jenks_edges(&sorted, num_classes),
        ClassificationMethod::StandardDeviation { step } => {
            let safe_step = if step.is_finite() && step > 0.0 {
                step
            } else {
                1.0
            };
            compute_stddev_edges(&sorted, num_classes, safe_step)
        }
    };

    let actual_classes = edges.len().saturating_sub(1).max(1);
    let colors = sample_palette(palette, actual_classes);
    let mut breaks = Vec::with_capacity(actual_classes);

    for (idx, (pair, color)) in edges.windows(2).zip(colors).enumerate() {
        let lo = pair[0];
        let hi = pair[1];
        let is_last = idx + 1 == actual_classes;
        let count = sorted
            .iter()
            .filter(|&&v| {
                if is_last {
                    v >= lo && v <= hi
                } else {
                    v >= lo && v < hi
                }
            })
            .count();
        breaks.push(ClassBreak {
            index: idx,
            lower: lo,
            upper: hi,
            count,
            label: format!("{lo:.2} - {hi:.2}"),
            color,
        });
    }

    Ok(breaks)
}

fn compute_equal_interval_edges(min_v: f64, max_v: f64, k: usize) -> Vec<f64> {
    let step = (max_v - min_v) / k as f64;
    let mut edges = Vec::with_capacity(k + 1);
    for i in 0..k {
        edges.push(min_v + step * i as f64);
    }
    edges.push(max_v);
    edges
}

fn compute_quantile_edges(sorted: &[f64], k: usize) -> Vec<f64> {
    let n = sorted.len();
    let mut edges = Vec::with_capacity(k + 1);
    edges.push(sorted[0]);
    for i in 1..k {
        let rank = (i as f64 / k as f64) * (n - 1) as f64;
        let lo = rank.floor() as usize;
        let hi = (lo + 1).min(n - 1);
        let frac = rank - lo as f64;
        let val = sorted[lo] + (sorted[hi] - sorted[lo]) * frac;
        edges.push(val);
    }
    edges.push(sorted[n - 1]);
    edges
}

fn compute_stddev_edges(sorted: &[f64], k: usize, step: f64) -> Vec<f64> {
    let n = sorted.len() as f64;
    let mean = sorted.iter().sum::<f64>() / n;
    let variance = sorted.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n;
    let sigma = variance.sqrt();
    let min_v = sorted[0];
    let max_v = sorted[sorted.len() - 1];

    if sigma <= f64::EPSILON {
        return vec![min_v, max_v];
    }

    let mut edges = Vec::with_capacity(k + 1);
    edges.push(min_v);
    let half = (k as f64) / 2.0;
    for i in 1..k {
        let offset = (i as f64 - half) * step * sigma;
        let candidate = (mean + offset).clamp(min_v, max_v);
        if candidate > *edges.last().unwrap_or(&min_v) && candidate < max_v {
            edges.push(candidate);
        }
    }
    edges.push(max_v);
    edges
}

/// Optimal Fisher-Jenks Natural Breaks dynamic programming algorithm (`STY-11`).
///
/// Minimizes the total Sum of Squared Deviations from Class Means (SDCM) over sorted
/// observations. When `n` is very large (> 1024), uses a stratified representative sample
/// so interactive style generation stays fast while preserving distribution fidelity.
fn compute_jenks_edges(sorted: &[f64], requested_k: usize) -> Vec<f64> {
    let min_v = sorted[0];
    let max_v = sorted[sorted.len() - 1];

    // Compress if larger than 512 points to keep O(k * n^2) instantaneous (< 5 ms).
    let sample: Vec<f64> = if sorted.len() > 512 {
        (0..512)
            .map(|i| {
                let idx = i * (sorted.len() - 1) / 511;
                sorted[idx]
            })
            .collect()
    } else {
        sorted.to_vec()
    };

    let n = sample.len();
    let mut unique_count = 1usize;
    for w in sample.windows(2) {
        if (w[1] - w[0]).abs() > f64::EPSILON {
            unique_count += 1;
        }
    }
    let k = requested_k.min(unique_count).min(n);
    if k <= 1 {
        return vec![min_v, max_v];
    }

    // Prefix sums for O(1) variance of any contiguous slice [start..=end].
    let mut prefix_sum = vec![0.0_f64; n + 1];
    let mut prefix_sq = vec![0.0_f64; n + 1];
    for (i, &val) in sample.iter().enumerate() {
        prefix_sum[i + 1] = prefix_sum[i] + val;
        prefix_sq[i + 1] = prefix_sq[i] + val * val;
    }

    let slice_ssd = |start: usize, end: usize| -> f64 {
        let count = (end - start + 1) as f64;
        let s = prefix_sum[end + 1] - prefix_sum[start];
        let sq = prefix_sq[end + 1] - prefix_sq[start];
        (sq - (s * s) / count).max(0.0)
    };

    // dp[c][i] = min SSD partitioning sample[0..=i] into c+1 classes.
    let mut dp = vec![vec![f64::INFINITY; n]; k];
    let mut split = vec![vec![0usize; n]; k];

    for (i, slot) in dp[0].iter_mut().enumerate() {
        *slot = slice_ssd(0, i);
    }

    for c in 1..k {
        for i in c..n {
            let mut best_cost = f64::INFINITY;
            let mut best_j = c;
            for j in c..=i {
                let cost = dp[c - 1][j - 1] + slice_ssd(j, i);
                if cost < best_cost {
                    best_cost = cost;
                    best_j = j;
                }
            }
            dp[c][i] = best_cost;
            split[c][i] = best_j;
        }
    }

    // Backtrack class start indices.
    let mut starts = vec![0usize; k];
    let mut cur = n - 1;
    for c in (1..k).rev() {
        let s = split[c][cur];
        starts[c] = s;
        cur = s.saturating_sub(1);
    }
    starts[0] = 0;

    let mut edges = Vec::with_capacity(k + 1);
    edges.push(min_v);
    for &start_idx in &starts[1..] {
        edges.push(sample[start_idx]);
    }
    edges.push(max_v);
    edges
}

/// Compute Goodness of Variance Fit (`GVF = 1 - SDCM / SDAM`) in `[0.0, 1.0]` for a
/// classification result (higher = better separation, useful for evaluating Jenks breaks).
#[must_use]
pub fn goodness_of_variance_fit(values: &[f64], breaks: &[ClassBreak]) -> f64 {
    let finite: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.is_empty() || breaks.is_empty() {
        return 0.0;
    }
    let global_mean = finite.iter().sum::<f64>() / finite.len() as f64;
    let sdam: f64 = finite.iter().map(|v| (v - global_mean).powi(2)).sum();
    if sdam <= f64::EPSILON {
        return 1.0;
    }

    let mut sdcm = 0.0;
    for (idx, brk) in breaks.iter().enumerate() {
        let is_last = idx + 1 == breaks.len();
        let bin: Vec<f64> = finite
            .iter()
            .copied()
            .filter(|&v| {
                if is_last {
                    v >= brk.lower && v <= brk.upper
                } else {
                    v >= brk.lower && v < brk.upper
                }
            })
            .collect();
        if !bin.is_empty() {
            let m = bin.iter().sum::<f64>() / bin.len() as f64;
            sdcm += bin.iter().map(|v| (v - m).powi(2)).sum::<f64>();
        }
    }

    (1.0 - sdcm / sdam).clamp(0.0, 1.0)
}

/// Generate a complete classified choropleth / graduated [`StyleIR`] from numeric samples (`STY-11`).
pub fn generate_classified_style(
    layer_name: &str,
    attribute: &str,
    geometry_kind: GeometryKind,
    values: &[f64],
    method: ClassificationMethod,
    num_classes: usize,
    palette: ColorPalette,
) -> GsResult<(StyleIR, Vec<ClassBreak>)> {
    let breaks = classify_numeric(values, method, num_classes, palette)?;

    if geometry_kind == GeometryKind::Raster {
        let entries = breaks
            .iter()
            .map(|b| ColorMapEntry {
                quantity: b.lower,
                color: b.color,
                opacity: 1.0,
                label: Some(b.label.clone()),
            })
            .collect();
        let rich = RichSymbolizer::Raster(RasterSpec {
            opacity: 1.0,
            channel_selection: None,
            color_map: Some(ColorMapSpec {
                kind: ColorMapType::Intervals,
                extended: false,
                nodata: None,
                entries,
            }),
            contrast_enhancement: None,
            shaded_relief: None,
            brightness_min: None,
            brightness_max: None,
            saturation: None,
            contrast: None,
            resampling: None,
        });
        let mut rules = Vec::new();
        let mut rich_rules = Vec::new();
        push_default_rule(
            &mut rules,
            &mut rich_rules,
            "raster_classes",
            attribute,
            rich,
        );
        let mut style = StyleIR {
            name: format!("{layer_name}_{attribute}_classified"),
            title: Some(format!("{layer_name} classified by {attribute}")),
            abstract_text: None,
            feature_type_styles: vec![FeatureTypeStyleIr {
                name: Some(format!("{layer_name}_classified")),
                rules,
                render_transform: None,
            }],
            metadata: BTreeMap::new(),
        };
        let ext = StyleExtensions {
            named_layer: Some(layer_name.to_owned()),
            passes: vec![RichPassData { rules: rich_rules }],
            ..StyleExtensions::default()
        };
        style.set_extensions(&ext);
        return Ok((style, breaks));
    }

    let mut rules = Vec::with_capacity(breaks.len());
    let mut rich_rules = Vec::with_capacity(breaks.len());

    for (idx, brk) in breaks.iter().enumerate() {
        let is_last = idx + 1 == breaks.len();
        let ge_lower = Expr::Binary {
            op: BinaryOp::Gte,
            left: Box::new(Expr::Property(attribute.to_owned())),
            right: Box::new(Expr::Literal(Literal::Float(brk.lower))),
        };
        let upper_cmp = Expr::Binary {
            op: if is_last { BinaryOp::Lte } else { BinaryOp::Lt },
            left: Box::new(Expr::Property(attribute.to_owned())),
            right: Box::new(Expr::Literal(Literal::Float(brk.upper))),
        };
        let filter = ge_lower.and(upper_cmp);

        let rich = match geometry_kind {
            GeometryKind::Point => RichSymbolizer::Point(GraphicSpec {
                mark: MarkKind::WellKnown(WellKnownMark::Circle),
                size: 7.0 + (idx as f32) * 2.0,
                size_expr: None,
                opacity: 1.0,
                rotation_deg: 0.0,
                rotation_expr: None,
                fill: Some(FillSpec {
                    color: Some(brk.color),
                    opacity: 0.9,
                    ..FillSpec::default()
                }),
                stroke: Some(StrokeSpec {
                    color: RgbaColor::WHITE,
                    width: 1.2,
                    ..StrokeSpec::default()
                }),
                anchor: [0.5, 0.5],
                displacement: [0.0, 0.0],
                icon_expr: None,
            }),
            GeometryKind::LineString => RichSymbolizer::Line(LineSpec {
                stroke: StrokeSpec {
                    color: brk.color,
                    width: 1.5 + (idx as f32) * 0.6,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..StrokeSpec::default()
                },
                vendor_options: BTreeMap::new(),
            }),
            GeometryKind::Polygon | GeometryKind::Mixed | GeometryKind::Raster => {
                RichSymbolizer::Polygon(PolygonSpec {
                    fill: Some(FillSpec {
                        color: Some(brk.color),
                        opacity: 0.85,
                        ..FillSpec::default()
                    }),
                    stroke: Some(StrokeSpec {
                        color: RgbaColor::from_u8(51, 65, 85, 255),
                        width: 0.8,
                        ..StrokeSpec::default()
                    }),
                    perpendicular_offset: 0.0,
                    displacement: [0.0, 0.0],
                    vendor_options: BTreeMap::new(),
                })
            }
        };

        let core = project_rich_to_core_symbolizer(&rich).into_iter().collect();
        rules.push(StyleRule {
            name: format!("class_{idx}"),
            title: Some(brk.label.clone()),
            filter: Some(filter),
            else_filter: false,
            scale_range: ScaleRange::default(),
            symbolizers: core,
        });
        rich_rules.push(RichRuleData {
            rich_symbolizers: vec![rich],
            ..RichRuleData::default()
        });
    }

    let mut style = StyleIR {
        name: format!("{layer_name}_{attribute}_classified"),
        title: Some(format!("{layer_name} classified by {attribute}")),
        abstract_text: None,
        feature_type_styles: vec![FeatureTypeStyleIr {
            name: Some(format!("{layer_name}_classified")),
            rules,
            render_transform: None,
        }],
        metadata: BTreeMap::new(),
    };
    let ext = StyleExtensions {
        named_layer: Some(layer_name.to_owned()),
        passes: vec![RichPassData { rules: rich_rules }],
        ..StyleExtensions::default()
    };
    style.set_extensions(&ext);

    Ok((style, breaks))
}

/// Generate a Unique Values categorical [`StyleIR`] from distinct category labels (`STY-11`).
///
/// Caps categories at `max_classes` (sorted by frequency descending, then alphabetically)
/// and automatically adds an `<ElseFilter/>` catch-all rule when categories exceed `max_classes`.
pub fn generate_unique_values_style(
    layer_name: &str,
    attribute: &str,
    geometry_kind: GeometryKind,
    values: &[String],
    max_classes: usize,
    palette: ColorPalette,
) -> GsResult<StyleIR> {
    if max_classes == 0 {
        return Err(GsError::invalid_param(
            "max_classes",
            "max_classes must be >= 1",
        ));
    }

    let mut freq: BTreeMap<&str, usize> = BTreeMap::new();
    for v in values {
        if !v.trim().is_empty() {
            *freq.entry(v.as_str()).or_insert(0) += 1;
        }
    }
    if freq.is_empty() {
        return Err(GsError::invalid_param(
            "values",
            "unique values style requires at least one non-empty value",
        ));
    }

    let mut ordered: Vec<(&str, usize)> = freq.into_iter().collect();
    ordered.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));

    let has_overflow = ordered.len() > max_classes;
    let selected = &ordered[..ordered.len().min(max_classes)];
    let colors = sample_palette(palette, selected.len());

    let mut rules = Vec::with_capacity(selected.len() + usize::from(has_overflow));
    let mut rich_rules = Vec::with_capacity(selected.len() + usize::from(has_overflow));

    for ((cat, _count), color) in selected.iter().zip(colors) {
        let filter = Expr::Binary {
            op: BinaryOp::Eq,
            left: Box::new(Expr::Property(attribute.to_owned())),
            right: Box::new(Expr::Literal(Literal::String((*cat).to_owned()))),
        };
        let rich = make_categorical_symbolizer(geometry_kind, color);
        let core = project_rich_to_core_symbolizer(&rich).into_iter().collect();
        rules.push(StyleRule {
            name: format!("cat_{}", sanitize_ident(cat)),
            title: Some((*cat).to_owned()),
            filter: Some(filter),
            else_filter: false,
            scale_range: ScaleRange::default(),
            symbolizers: core,
        });
        rich_rules.push(RichRuleData {
            rich_symbolizers: vec![rich],
            ..RichRuleData::default()
        });
    }

    if has_overflow {
        let fallback_color = RgbaColor::from_u8(148, 163, 184, 255);
        let rich = make_categorical_symbolizer(geometry_kind, fallback_color);
        let core = project_rich_to_core_symbolizer(&rich).into_iter().collect();
        rules.push(StyleRule {
            name: "cat_other".into(),
            title: Some("Other".into()),
            filter: None,
            else_filter: true,
            scale_range: ScaleRange::default(),
            symbolizers: core,
        });
        rich_rules.push(RichRuleData {
            rich_symbolizers: vec![rich],
            ..RichRuleData::default()
        });
    }

    let mut style = StyleIR {
        name: format!("{layer_name}_{attribute}_unique"),
        title: Some(format!("{layer_name} unique values ({attribute})")),
        abstract_text: None,
        feature_type_styles: vec![FeatureTypeStyleIr {
            name: Some(format!("{layer_name}_unique")),
            rules,
            render_transform: None,
        }],
        metadata: BTreeMap::new(),
    };
    let ext = StyleExtensions {
        named_layer: Some(layer_name.to_owned()),
        passes: vec![RichPassData { rules: rich_rules }],
        ..StyleExtensions::default()
    };
    style.set_extensions(&ext);

    Ok(style)
}

fn make_categorical_symbolizer(kind: GeometryKind, color: RgbaColor) -> RichSymbolizer {
    match kind {
        GeometryKind::Point => RichSymbolizer::Point(GraphicSpec {
            mark: MarkKind::WellKnown(WellKnownMark::Circle),
            size: 10.0,
            size_expr: None,
            opacity: 1.0,
            rotation_deg: 0.0,
            rotation_expr: None,
            fill: Some(FillSpec {
                color: Some(color),
                ..FillSpec::default()
            }),
            stroke: Some(StrokeSpec {
                color: RgbaColor::WHITE,
                width: 1.4,
                ..StrokeSpec::default()
            }),
            anchor: [0.5, 0.5],
            displacement: [0.0, 0.0],
            icon_expr: None,
        }),
        GeometryKind::LineString => RichSymbolizer::Line(LineSpec {
            stroke: StrokeSpec {
                color,
                width: 2.2,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..StrokeSpec::default()
            },
            vendor_options: BTreeMap::new(),
        }),
        GeometryKind::Polygon | GeometryKind::Mixed | GeometryKind::Raster => {
            RichSymbolizer::Polygon(PolygonSpec {
                fill: Some(FillSpec {
                    color: Some(color),
                    opacity: 0.85,
                    ..FillSpec::default()
                }),
                stroke: Some(StrokeSpec {
                    color: RgbaColor::from_u8(51, 65, 85, 255),
                    width: 0.9,
                    ..StrokeSpec::default()
                }),
                perpendicular_offset: 0.0,
                displacement: [0.0, 0.0],
                vendor_options: BTreeMap::new(),
            })
        }
    }
}

fn sanitize_ident(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        "value".into()
    } else {
        out
    }
}
