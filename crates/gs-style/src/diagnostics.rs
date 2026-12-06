//! Structured style validation diagnostics and loss-aware conversion reporting (`STY-08`, `STY-09`, `B5`).
//!
//! Every SLD <-> `StyleIR` <-> MapLibre Style conversion emits a [`ConversionReport`]
//! detailing exact, approximated, and unsupported elements (`STYLE_COMPATIBILITY.md §3`).

use crate::{
    ConversionIssue, ConversionReport, ConversionSeverity, StyleFormat, StyleIR, Symbolizer,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Canonical machine-readable diagnostic codes for style conversion and validation.
pub mod codes {
    pub const SCALE_LATITUDE_DEPENDENT: &str = "SCALE_LATITUDE_DEPENDENT";
    pub const ELSE_FILTER_APPROXIMATED: &str = "ELSE_FILTER_APPROXIMATED";
    pub const SPATIAL_FILTER_UNSUPPORTED_IN_MAPLIBRE: &str =
        "SPATIAL_FILTER_UNSUPPORTED_IN_MAPLIBRE";
    pub const ENV_FUNCTION_DEFAULT_SUBSTITUTED: &str = "ENV_FUNCTION_DEFAULT_SUBSTITUTED";
    pub const RENDER_TRANSFORM_UNSUPPORTED_IN_MAPLIBRE: &str =
        "RENDER_TRANSFORM_UNSUPPORTED_IN_MAPLIBRE";
    pub const HEATMAP_APPROXIMATED: &str = "HEATMAP_APPROXIMATED";
    pub const GRAPHIC_FILL_APPROXIMATED: &str = "GRAPHIC_FILL_APPROXIMATED";
    pub const DASH_OFFSET_UNSUPPORTED_IN_MAPLIBRE: &str = "DASH_OFFSET_UNSUPPORTED_IN_MAPLIBRE";
    pub const WKT_MARK_APPROXIMATED: &str = "WKT_MARK_APPROXIMATED";
    pub const FILL_EXTRUSION_DOWNGRADED: &str = "FILL_EXTRUSION_DOWNGRADED";
    pub const VENDOR_OPTION_APPROXIMATED: &str = "VENDOR_OPTION_APPROXIMATED";
    pub const VENDOR_OPTION_UNSUPPORTED: &str = "VENDOR_OPTION_UNSUPPORTED";
    pub const LABEL_SHIELD_APPROXIMATED: &str = "LABEL_SHIELD_APPROXIMATED";
    pub const RASTER_COLORMAP_UNSUPPORTED_IN_MAPLIBRE: &str =
        "RASTER_COLORMAP_UNSUPPORTED_IN_MAPLIBRE";
    pub const RASTER_CHANNEL_SELECTION_SERVER_ONLY: &str = "RASTER_CHANNEL_SELECTION_SERVER_ONLY";
    pub const RASTER_CONTRAST_ENHANCEMENT_SERVER_ONLY: &str =
        "RASTER_CONTRAST_ENHANCEMENT_SERVER_ONLY";
    pub const HILLSHADE_APPROXIMATED: &str = "HILLSHADE_APPROXIMATED";
    pub const BACKGROUND_UNSUPPORTED_IN_SLD: &str = "BACKGROUND_UNSUPPORTED_IN_SLD";
    pub const EXPRESSION_APPROXIMATED: &str = "EXPRESSION_APPROXIMATED";
    pub const UNSUPPORTED_SLD_ELEMENT: &str = "UNSUPPORTED_SLD_ELEMENT";
    pub const UNSUPPORTED_MAPLIBRE_LAYER: &str = "UNSUPPORTED_MAPLIBRE_LAYER";
    pub const CJK_LOCAL_IDEOGRAPH_RECOMMENDED: &str = "CJK_LOCAL_IDEOGRAPH_RECOMMENDED";
    pub const COLLISION_ALGORITHM_DIFFERS: &str = "COLLISION_ALGORITHM_DIFFERS";
    pub const INVALID_SCALE_RANGE: &str = "INVALID_SCALE_RANGE";
    pub const INVALID_OPACITY: &str = "INVALID_OPACITY";
    pub const INVALID_STROKE_WIDTH: &str = "INVALID_STROKE_WIDTH";
    pub const EMPTY_STYLE_NAME: &str = "EMPTY_STYLE_NAME";
    pub const EMPTY_STYLE_RULES: &str = "EMPTY_STYLE_RULES";
    pub const EMPTY_COLORMAP: &str = "EMPTY_COLORMAP";
}

/// Severity of a validation or source-located style diagnostic (`STY-08`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Info,
}

/// Source-located style diagnostic carrying optional 1-based line and column coordinates (`STY-08`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleDiagnostic {
    pub severity: DiagnosticSeverity,
    pub code: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    pub message: String,
}

impl StyleDiagnostic {
    /// Construct a new diagnostic without line/column coordinates.
    #[must_use]
    pub fn new(
        severity: DiagnosticSeverity,
        code: impl Into<String>,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            code: code.into(),
            path: path.into(),
            line: None,
            column: None,
            message: message.into(),
        }
    }

    /// Attach 1-based source line and column numbers.
    #[must_use]
    pub const fn with_position(mut self, line: usize, column: usize) -> Self {
        self.line = Some(line);
        self.column = Some(column);
        self
    }

    /// Attach source position calculated from a byte offset inside `source`.
    #[must_use]
    pub fn with_byte_offset(self, source: &str, byte_offset: usize) -> Self {
        let (line, col) = byte_offset_to_line_col(source, byte_offset);
        self.with_position(line, col)
    }
}

/// Aggregate summary counts for a [`ConversionReport`] (`STYLE_COMPATIBILITY.md §3`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversionSummary {
    pub info: usize,
    pub approximated: usize,
    pub unsupported: usize,
}

impl ConversionSummary {
    /// Returns `true` if any element was approximated or unsupported.
    #[must_use]
    pub const fn has_loss(&self) -> bool {
        self.approximated > 0 || self.unsupported > 0
    }
}

impl ConversionIssue {
    /// Construct a [`ConversionIssue`] carrying an explicit machine-readable code prefix `[CODE] message`.
    #[must_use]
    pub fn coded(
        severity: ConversionSeverity,
        code: &str,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            path: path.into(),
            message: format!("[{code}] {}", message.into()),
        }
    }

    /// Extract the machine-readable code if formatted as `[CODE] ...`.
    #[must_use]
    pub fn code(&self) -> Option<&str> {
        let rest = self.message.strip_prefix('[')?;
        let end = rest.find(']')?;
        let code = &rest[..end];
        if !code.is_empty()
            && code
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        {
            Some(code)
        } else {
            None
        }
    }

    /// Return the human-readable message text stripped of any `[CODE] ` prefix.
    #[must_use]
    pub fn detail_message(&self) -> &str {
        if let Some(code) = self.code() {
            let prefix_len = code.len() + 2; // `[CODE]`
            self.message[prefix_len..].trim_start()
        } else {
            &self.message
        }
    }

    /// Convert to a [`StyleDiagnostic`].
    #[must_use]
    pub fn to_diagnostic(&self) -> StyleDiagnostic {
        let severity = match self.severity {
            ConversionSeverity::Info => DiagnosticSeverity::Info,
            ConversionSeverity::Approximated | ConversionSeverity::Unsupported => {
                DiagnosticSeverity::Warning
            }
        };
        StyleDiagnostic {
            severity,
            code: self.code().unwrap_or("CONVERSION_NOTE").to_owned(),
            path: self.path.clone(),
            line: None,
            column: None,
            message: self.detail_message().to_owned(),
        }
    }
}

impl ConversionReport {
    /// Create a new report for a conversion between `source_format` and `target_format`.
    #[must_use]
    pub const fn new(
        source_format: Option<StyleFormat>,
        target_format: Option<StyleFormat>,
    ) -> Self {
        Self {
            source_format,
            target_format,
            issues: Vec::new(),
        }
    }

    /// Push a raw conversion issue.
    pub fn push(
        &mut self,
        severity: ConversionSeverity,
        path: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.issues.push(ConversionIssue {
            severity,
            path: path.into(),
            message: message.into(),
        });
    }

    /// Push a coded conversion issue (`[CODE] message`).
    pub fn push_coded(
        &mut self,
        severity: ConversionSeverity,
        code: &str,
        path: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.issues
            .push(ConversionIssue::coded(severity, code, path, message));
    }

    /// Push a coded conversion issue with 1-based line/column annotation appended to `path`.
    pub fn push_located(
        &mut self,
        severity: ConversionSeverity,
        code: &str,
        path: impl Into<String>,
        source: &str,
        byte_offset: usize,
        message: impl Into<String>,
    ) {
        let (line, col) = byte_offset_to_line_col(source, byte_offset);
        let located_path = format!("{} (line {line}, col {col})", path.into());
        self.push_coded(severity, code, located_path, message);
    }

    /// Merge issues from another report into this one.
    pub fn extend_from(&mut self, other: Self) {
        self.issues.extend(other.issues);
    }

    /// Compute aggregate counts by severity.
    #[must_use]
    pub fn summary(&self) -> ConversionSummary {
        let mut s = ConversionSummary::default();
        for issue in &self.issues {
            match issue.severity {
                ConversionSeverity::Info => s.info += 1,
                ConversionSeverity::Approximated => s.approximated += 1,
                ConversionSeverity::Unsupported => s.unsupported += 1,
            }
        }
        s
    }

    /// Returns `true` if any element was approximated or dropped as unsupported.
    #[must_use]
    pub fn has_loss(&self) -> bool {
        self.summary().has_loss()
    }

    /// Returns `true` if there are zero approximated or unsupported issues.
    #[must_use]
    pub fn is_lossless(&self) -> bool {
        !self.has_loss()
    }

    /// Returns `true` if any issue carries the given machine-readable `code`.
    #[must_use]
    pub fn contains_code(&self, code: &str) -> bool {
        self.issues.iter().any(|i| i.code() == Some(code))
    }

    /// Convert all conversion issues into structured [`StyleDiagnostic`] entries.
    #[must_use]
    pub fn to_diagnostics(&self) -> Vec<StyleDiagnostic> {
        self.issues
            .iter()
            .map(ConversionIssue::to_diagnostic)
            .collect()
    }

    /// Produce the structured JSON representation documented in `STYLE_COMPATIBILITY.md §3`.
    #[must_use]
    pub fn to_detailed_json(&self) -> Value {
        let summary = self.summary();
        let diagnostics: Vec<Value> = self
            .issues
            .iter()
            .map(|i| {
                json!({
                    "severity": i.severity,
                    "code": i.code().unwrap_or("CONVERSION_NOTE"),
                    "location": i.path,
                    "message": i.detail_message(),
                })
            })
            .collect();
        json!({
            "source_format": self.source_format,
            "target_format": self.target_format,
            "summary": {
                "info": summary.info,
                "approximated": summary.approximated,
                "unsupported": summary.unsupported,
                "lossless": !summary.has_loss(),
            },
            "diagnostics": diagnostics,
        })
    }
}

/// Convert a 0-based byte offset inside `source` into 1-based `(line, column)` coordinates.
#[must_use]
pub fn byte_offset_to_line_col(source: &str, byte_offset: usize) -> (usize, usize) {
    let clamped = byte_offset.min(source.len());
    // Ensure we slice at a valid UTF-8 char boundary.
    let mut boundary = clamped;
    while boundary > 0 && !source.is_char_boundary(boundary) {
        boundary -= 1;
    }
    let prefix = &source[..boundary];
    let mut line = 1usize;
    let mut last_nl = 0usize;
    for (idx, b) in prefix.bytes().enumerate() {
        if b == b'\n' {
            line += 1;
            last_nl = idx + 1;
        }
    }
    let col = prefix[last_nl..].chars().count() + 1;
    (line, col)
}

/// Validate semantic invariants of a [`StyleIR`] and emit structured [`StyleDiagnostic`] entries (`STY-08`).
#[must_use]
pub fn validate_style_ir(style: &StyleIR) -> Vec<StyleDiagnostic> {
    let mut diags = Vec::new();

    if style.name.trim().is_empty() {
        diags.push(StyleDiagnostic::new(
            DiagnosticSeverity::Warning,
            codes::EMPTY_STYLE_NAME,
            "StyleIR.name",
            "Style name is empty; clients may not be able to address this style by name.",
        ));
    }

    let total_rules: usize = style
        .feature_type_styles
        .iter()
        .map(|fts| fts.rules.len())
        .sum();
    if total_rules == 0 && style.extensions().and_then(|e| e.background).is_none() {
        diags.push(StyleDiagnostic::new(
            DiagnosticSeverity::Warning,
            codes::EMPTY_STYLE_RULES,
            "StyleIR.feature_type_styles",
            "Style contains zero rendering rules and no background layer.",
        ));
    }

    for (fts_idx, fts) in style.feature_type_styles.iter().enumerate() {
        for (rule_idx, rule) in fts.rules.iter().enumerate() {
            let rule_path = format!("FeatureTypeStyle[{fts_idx}]/Rule[{rule_idx}]");
            if let (Some(min_s), Some(max_s)) = (
                rule.scale_range.min_denominator,
                rule.scale_range.max_denominator,
            ) {
                if !min_s.is_finite() || !max_s.is_finite() || min_s < 0.0 || min_s >= max_s {
                    diags.push(StyleDiagnostic::new(
                        DiagnosticSeverity::Error,
                        codes::INVALID_SCALE_RANGE,
                        format!("{rule_path}/ScaleRange"),
                        format!(
                            "Invalid scale range: MinScaleDenominator ({min_s}) must be >= 0 and < MaxScaleDenominator ({max_s})."
                        ),
                    ));
                }
            }
            for (sym_idx, sym) in rule.symbolizers.iter().enumerate() {
                let sym_path = format!("{rule_path}/Symbolizer[{sym_idx}]");
                match sym {
                    Symbolizer::Polygon {
                        fill_opacity,
                        stroke_width,
                        ..
                    } => {
                        check_opacity(*fill_opacity, &sym_path, "fill_opacity", &mut diags);
                        check_non_negative(*stroke_width, &sym_path, "stroke_width", &mut diags);
                    }
                    Symbolizer::Line {
                        stroke_width,
                        stroke_opacity,
                        ..
                    } => {
                        check_opacity(*stroke_opacity, &sym_path, "stroke_opacity", &mut diags);
                        check_non_negative(*stroke_width, &sym_path, "stroke_width", &mut diags);
                    }
                    Symbolizer::Point {
                        size, stroke_width, ..
                    } => {
                        check_non_negative(*size, &sym_path, "size", &mut diags);
                        check_non_negative(*stroke_width, &sym_path, "stroke_width", &mut diags);
                    }
                    Symbolizer::Text {
                        font_size,
                        halo_radius,
                        ..
                    } => {
                        check_non_negative(*font_size, &sym_path, "font_size", &mut diags);
                        check_non_negative(*halo_radius, &sym_path, "halo_radius", &mut diags);
                    }
                    Symbolizer::Raster {
                        opacity,
                        colormap,
                        colormap_mode,
                        ..
                    } => {
                        check_opacity(*opacity, &sym_path, "opacity", &mut diags);
                        if !colormap_mode.is_empty()
                            && !matches!(
                                colormap_mode.as_str(),
                                "ramp" | "intervals" | "values" | "none"
                            )
                        {
                            diags.push(StyleDiagnostic::new(
                                DiagnosticSeverity::Warning,
                                codes::EMPTY_COLORMAP,
                                format!("{sym_path}/colormap_mode"),
                                format!("Unrecognized raster colormap mode '{colormap_mode}'."),
                            ));
                        }
                        if matches!(colormap_mode.as_str(), "ramp" | "intervals" | "values")
                            && colormap.is_empty()
                        {
                            diags.push(StyleDiagnostic::new(
                                DiagnosticSeverity::Warning,
                                codes::EMPTY_COLORMAP,
                                format!("{sym_path}/colormap"),
                                format!(
                                    "Raster colormap mode '{colormap_mode}' declared with zero entries."
                                ),
                            ));
                        }
                    }
                }
            }
        }
    }

    diags
}

fn check_opacity(val: f32, path: &str, field: &str, diags: &mut Vec<StyleDiagnostic>) {
    if !val.is_finite() || !(0.0..=1.0).contains(&val) {
        diags.push(StyleDiagnostic::new(
            DiagnosticSeverity::Error,
            codes::INVALID_OPACITY,
            format!("{path}/{field}"),
            format!("Opacity value {val} is outside valid [0.0, 1.0] range."),
        ));
    }
}

fn check_non_negative(val: f32, path: &str, field: &str, diags: &mut Vec<StyleDiagnostic>) {
    if !val.is_finite() || val < 0.0 {
        diags.push(StyleDiagnostic::new(
            DiagnosticSeverity::Error,
            codes::INVALID_STROKE_WIDTH,
            format!("{path}/{field}"),
            format!("Numeric size/width '{field}' = {val} must be finite and >= 0."),
        ));
    }
}
