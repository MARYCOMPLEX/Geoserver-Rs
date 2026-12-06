//! Content negotiation (`Accept` header + `?f=` query parameter) (`OAC-03`).
//!
//! Implements RFC 9110 media-range preference matching with quality factors (`q=`)
//! while giving explicit `?f=` query parameter precedence per OGC API - Common.

use crate::common::problem::{OgcApiError, OgcApiResult};
use axum::http::{header, HeaderMap};

/// Canonical negotiated response formats across all 6 OGC APIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResponseFormat {
    Json,
    GeoJson,
    JsonFg,
    Html,
    Csv,
    FlatGeobuf,
    OpenApiJson,
    SchemaJson,
    CoverageJson,
    GeoTiff,
    Png,
    Jpeg,
    Webp,
    Svg,
    Mvt,
    Sld10,
    Sld11,
    MaplibreJson,
    TileJson,
    Zip,
}

impl ResponseFormat {
    /// Canonical `Content-Type` header value.
    #[must_use]
    pub const fn mime_type(self) -> &'static str {
        self.media_type()
    }

    /// Canonical `Content-Type` media type string.
    #[must_use]
    pub const fn media_type(self) -> &'static str {
        match self {
            Self::Json => "application/json",
            Self::GeoJson => "application/geo+json",
            Self::JsonFg => "application/vnd.ogc.fg+json",
            Self::Html => "text/html; charset=utf-8",
            Self::Csv => "text/csv; charset=utf-8",
            Self::FlatGeobuf => "application/flatgeobuf",
            Self::OpenApiJson => "application/vnd.oai.openapi+json;version=3.1",
            Self::SchemaJson => "application/schema+json",
            Self::CoverageJson => "application/prs.coverage+json",
            Self::GeoTiff => "image/tiff; application=geotiff; profile=cloud-optimized",
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Svg => "image/svg+xml",
            Self::Mvt => "application/vnd.mapbox-vector-tile",
            Self::Sld10 => "application/vnd.ogc.sld+xml;version=1.0",
            Self::Sld11 => "application/vnd.ogc.sld+xml;version=1.1",
            Self::MaplibreJson => "application/vnd.mapbox.style+json",
            Self::TileJson => "application/vnd.mapbox.tile+json",
            Self::Zip => "application/zip",
        }
    }

    /// Base MIME essence without parameters (used for Accept matching).
    #[must_use]
    pub const fn media_essence(self) -> &'static str {
        match self {
            Self::Json => "application/json",
            Self::GeoJson => "application/geo+json",
            Self::JsonFg => "application/vnd.ogc.fg+json",
            Self::Html => "text/html",
            Self::Csv => "text/csv",
            Self::FlatGeobuf => "application/flatgeobuf",
            Self::OpenApiJson => "application/vnd.oai.openapi+json",
            Self::SchemaJson => "application/schema+json",
            Self::CoverageJson => "application/prs.coverage+json",
            Self::GeoTiff => "image/tiff",
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Svg => "image/svg+xml",
            Self::Mvt => "application/vnd.mapbox-vector-tile",
            Self::Sld10 | Self::Sld11 => "application/vnd.ogc.sld+xml",
            Self::MaplibreJson => "application/vnd.mapbox.style+json",
            Self::TileJson => "application/vnd.mapbox.tile+json",
            Self::Zip => "application/zip",
        }
    }

    /// Short `?f=` query token used in hypermedia `alternate` links.
    #[must_use]
    pub const fn query_token(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::GeoJson => "geojson",
            Self::JsonFg => "jsonfg",
            Self::Html => "html",
            Self::Csv => "csv",
            Self::FlatGeobuf => "fgb",
            Self::OpenApiJson => "openapi",
            Self::SchemaJson => "schema",
            Self::CoverageJson => "covjson",
            Self::GeoTiff => "geotiff",
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Webp => "webp",
            Self::Svg => "svg",
            Self::Mvt => "mvt",
            Self::Sld10 => "sld10",
            Self::Sld11 => "sld11",
            Self::MaplibreJson => "mbstyle",
            Self::TileJson => "tilejson",
            Self::Zip => "zip",
        }
    }

    /// Human-readable display label for links and HTML views.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::GeoJson => "GeoJSON",
            Self::JsonFg => "JSON-FG",
            Self::Html => "HTML",
            Self::Csv => "CSV",
            Self::FlatGeobuf => "FlatGeobuf",
            Self::OpenApiJson => "OpenAPI 3.1 JSON",
            Self::SchemaJson => "JSON Schema",
            Self::CoverageJson => "CoverageJSON",
            Self::GeoTiff => "GeoTIFF / COG",
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Webp => "WebP",
            Self::Svg => "SVG",
            Self::Mvt => "Mapbox Vector Tile (MVT)",
            Self::Sld10 => "OGC SLD 1.0",
            Self::Sld11 => "OGC SE / SLD 1.1",
            Self::MaplibreJson => "MapLibre Style JSON",
            Self::TileJson => "TileJSON",
            Self::Zip => "ZIP Archive",
        }
    }

    /// Parse a `?f=` query parameter or explicit media type string.
    #[must_use]
    pub fn parse_token(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        let essence = lower.split(';').next().unwrap_or("").trim();
        let params = lower.split_once(';').map(|(_, p)| p).unwrap_or("");

        match essence {
            "json" | "application/json" => Some(Self::Json),
            "geojson" | "application/geo+json" => Some(Self::GeoJson),
            "jsonfg" | "json-fg" | "fg+json" | "application/vnd.ogc.fg+json" => Some(Self::JsonFg),
            "html" | "htm" | "text/html" | "application/xhtml+xml" => Some(Self::Html),
            "csv" | "text/csv" => Some(Self::Csv),
            "fgb" | "flatgeobuf" | "application/flatgeobuf" => Some(Self::FlatGeobuf),
            "openapi" | "application/vnd.oai.openapi+json" => Some(Self::OpenApiJson),
            "schema" | "application/schema+json" => Some(Self::SchemaJson),
            "covjson" | "coveragejson" | "application/prs.coverage+json" => {
                Some(Self::CoverageJson)
            }
            "tif" | "tiff" | "geotiff" | "cog" | "image/tiff" => Some(Self::GeoTiff),
            "png" | "image/png" => Some(Self::Png),
            "jpg" | "jpeg" | "image/jpeg" => Some(Self::Jpeg),
            "webp" | "image/webp" => Some(Self::Webp),
            "svg" | "image/svg+xml" => Some(Self::Svg),
            "mvt" | "pbf" | "application/vnd.mapbox-vector-tile" | "application/x-protobuf" => {
                Some(Self::Mvt)
            }
            "sld10" | "sld" | "sld_10" => Some(Self::Sld10),
            "sld11" | "se" | "se11" | "sld_11" => Some(Self::Sld11),
            "application/vnd.ogc.sld+xml" | "application/xml" | "text/xml" => {
                if params.contains("1.1") {
                    Some(Self::Sld11)
                } else {
                    Some(Self::Sld10)
                }
            }
            "mbstyle"
            | "maplibre"
            | "mapbox"
            | "stylejson"
            | "application/vnd.mapbox.style+json" => Some(Self::MaplibreJson),
            "tilejson" | "application/vnd.mapbox.tile+json" => Some(Self::TileJson),
            "zip" | "application/zip" => Some(Self::Zip),
            _ => None,
        }
    }
}

/// Negotiate the best response format from `?f=` (highest precedence) or HTTP `Accept`.
///
/// `supported[0]` is treated as the default format when no preference is provided or `*/*` matches.
pub fn negotiate_format(
    headers: &HeaderMap,
    f_param: Option<&str>,
    supported: &[ResponseFormat],
) -> OgcApiResult<ResponseFormat> {
    if supported.is_empty() {
        return Err(OgcApiError::not_acceptable(
            "none",
            "no supported output formats for this resource",
        ));
    }

    if let Some(raw_f) = f_param.map(str::trim).filter(|s| !s.is_empty()) {
        // Handle `?f=json` mapping naturally to GeoJSON / OpenAPI / Schema / MapLibre when supported.
        let parsed = ResponseFormat::parse_token(raw_f);
        if let Some(fmt) = parsed {
            if supported.contains(&fmt) {
                return Ok(fmt);
            }
            if fmt == ResponseFormat::Json {
                for json_like in [
                    ResponseFormat::GeoJson,
                    ResponseFormat::OpenApiJson,
                    ResponseFormat::SchemaJson,
                    ResponseFormat::MaplibreJson,
                    ResponseFormat::CoverageJson,
                    ResponseFormat::TileJson,
                ] {
                    if supported.contains(&json_like) {
                        return Ok(json_like);
                    }
                }
            }
        }
        return Err(OgcApiError::not_acceptable(
            raw_f,
            format!(
                "requested format '{raw_f}' is not supported; supported formats: {}",
                supported
                    .iter()
                    .map(|f| f.query_token())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    }

    let Some(accept_val) = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(supported[0]);
    };

    let mut ranges = parse_accept_header(accept_val);
    // Sort by quality descending, then specificity descending (exact > type/* > */*).
    ranges.sort_by(|a, b| {
        b.q.total_cmp(&a.q)
            .then_with(|| b.specificity.cmp(&a.specificity))
    });

    for range in ranges {
        if range.q <= 0.0 {
            continue;
        }
        if range.media_type == "*/*" {
            return Ok(supported[0]);
        }
        // Special-case SLD version parameter discrimination.
        if range.media_type == "application/vnd.ogc.sld+xml" {
            let target = if range.version.as_deref() == Some("1.1") {
                ResponseFormat::Sld11
            } else {
                ResponseFormat::Sld10
            };
            if supported.contains(&target) {
                return Ok(target);
            }
        }
        for &cand in supported {
            if matches_media_range(&range.media_type, cand) {
                return Ok(cand);
            }
        }
        // Allow `application/json` Accept header to match JSON-derived OGC media types.
        if range.media_type == "application/json" {
            for &cand in supported {
                if matches!(
                    cand,
                    ResponseFormat::GeoJson
                        | ResponseFormat::OpenApiJson
                        | ResponseFormat::SchemaJson
                        | ResponseFormat::MaplibreJson
                        | ResponseFormat::CoverageJson
                        | ResponseFormat::TileJson
                ) {
                    return Ok(cand);
                }
            }
        }
    }

    Err(OgcApiError::not_acceptable(
        accept_val,
        format!("Accept header '{accept_val}' does not match any supported media type"),
    ))
}

#[derive(Debug)]
struct AcceptRange {
    media_type: String,
    q: f32,
    specificity: u8,
    version: Option<String>,
}

fn parse_accept_header(header_val: &str) -> Vec<AcceptRange> {
    let mut out = Vec::new();
    for item in header_val.split(',') {
        let mut parts = item.split(';');
        let Some(media_raw) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let media_type = media_raw.to_ascii_lowercase();
        let mut q = 1.0_f32;
        let mut version = None;
        for param in parts {
            if let Some((k, v)) = param.split_once('=') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim().trim_matches('"');
                if key == "q" {
                    if let Ok(parsed) = val.parse::<f32>() {
                        q = parsed.clamp(0.0, 1.0);
                    }
                } else if key == "version" {
                    version = Some(val.to_owned());
                }
            }
        }
        let specificity = if media_type == "*/*" {
            0
        } else if media_type.ends_with("/*") {
            1
        } else if version.is_some() {
            3
        } else {
            2
        };
        out.push(AcceptRange {
            media_type,
            q,
            specificity,
            version,
        });
    }
    out
}

fn matches_media_range(range: &str, format: ResponseFormat) -> bool {
    let essence = format.media_essence();
    if range == essence {
        return true;
    }
    if let Some((r_type, r_sub)) = range.split_once('/') {
        if r_sub == "*" {
            if let Some((e_type, _)) = essence.split_once('/') {
                return r_type == e_type;
            }
        }
    }
    // Common alias: application/x-protobuf for MVT
    if range == "application/x-protobuf" && format == ResponseFormat::Mvt {
        return true;
    }
    false
}
