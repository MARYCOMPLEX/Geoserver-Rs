//! Color parsing, formatting, and interpolation utilities for [`RgbaColor`].
//!
//! Clean-room implementation supporting CSS Color Module Level 4 hex (`#RGB`, `#RGBA`,
//! `#RRGGBB`, `#RRGGBBAA`), `rgb(...)`, `rgba(...)`, `hsl(...)`, `hsla(...)`, and standard
//! named CSS colors used in OGC SLD 1.0/SE 1.1 and MapLibre Style Spec v8.

use crate::RgbaColor;
use gs_kernel::{GsError, GsResult};

impl RgbaColor {
    /// Pure opaque black (`#000000`).
    pub const BLACK: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };

    /// Pure opaque white (`#FFFFFF`).
    pub const WHITE: Self = Self {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };

    /// Fully transparent black.
    pub const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };

    /// Construct from normalized `[0.0, 1.0]` RGBA components (clamped).
    #[must_use]
    pub fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self {
            r: r.clamp(0.0, 1.0),
            g: g.clamp(0.0, 1.0),
            b: b.clamp(0.0, 1.0),
            a: a.clamp(0.0, 1.0),
        }
    }

    /// Construct from 8-bit `0..=255` RGBA bytes.
    #[must_use]
    pub fn from_u8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a: f32::from(a) / 255.0,
        }
    }

    /// Convert to 8-bit `0..=255` RGBA bytes.
    #[must_use]
    pub fn to_u8(self) -> [u8; 4] {
        [
            (self.r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.b.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.a.clamp(0.0, 1.0) * 255.0).round() as u8,
        ]
    }

    /// Return a copy with replaced alpha channel (clamped to `[0.0, 1.0]`).
    #[must_use]
    pub fn with_alpha(self, alpha: f32) -> Self {
        Self {
            a: alpha.clamp(0.0, 1.0),
            ..self
        }
    }

    /// Linearly interpolate between `self` and `other` with factor `t` clamped to `[0.0, 1.0]`.
    #[must_use]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    /// Parse a hex color (`#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`, with or without `#`).
    pub fn from_hex(input: &str) -> GsResult<Self> {
        let trimmed = input.trim();
        let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
        match hex.len() {
            3 => {
                let r = parse_hex_nibble(hex.as_bytes()[0])?;
                let g = parse_hex_nibble(hex.as_bytes()[1])?;
                let b = parse_hex_nibble(hex.as_bytes()[2])?;
                Ok(Self::from_u8(r * 17, g * 17, b * 17, 255))
            }
            4 => {
                let r = parse_hex_nibble(hex.as_bytes()[0])?;
                let g = parse_hex_nibble(hex.as_bytes()[1])?;
                let b = parse_hex_nibble(hex.as_bytes()[2])?;
                let a = parse_hex_nibble(hex.as_bytes()[3])?;
                Ok(Self::from_u8(r * 17, g * 17, b * 17, a * 17))
            }
            6 => {
                let r = parse_hex_byte(&hex[0..2])?;
                let g = parse_hex_byte(&hex[2..4])?;
                let b = parse_hex_byte(&hex[4..6])?;
                Ok(Self::from_u8(r, g, b, 255))
            }
            8 => {
                let r = parse_hex_byte(&hex[0..2])?;
                let g = parse_hex_byte(&hex[2..4])?;
                let b = parse_hex_byte(&hex[4..6])?;
                let a = parse_hex_byte(&hex[6..8])?;
                Ok(Self::from_u8(r, g, b, a))
            }
            _ => Err(GsError::Style {
                message: format!("invalid hex color '{input}'"),
            }),
        }
    }

    /// Parse any CSS / SLD / MapLibre color string: hex, `rgb(...)`, `rgba(...)`,
    /// `hsl(...)`, `hsla(...)`, or common CSS named colors.
    pub fn parse_css(input: &str) -> GsResult<Self> {
        let s = input.trim();
        if s.is_empty() {
            return Err(GsError::Style {
                message: "empty color string".into(),
            });
        }
        if s.starts_with('#') {
            return Self::from_hex(s);
        }
        let lower = s.to_ascii_lowercase();
        if let Some(inner) = lower
            .strip_prefix("rgba(")
            .and_then(|v| v.strip_suffix(')'))
        {
            return parse_rgb_fn(inner);
        }
        if let Some(inner) = lower.strip_prefix("rgb(").and_then(|v| v.strip_suffix(')')) {
            return parse_rgb_fn(inner);
        }
        if let Some(inner) = lower
            .strip_prefix("hsla(")
            .and_then(|v| v.strip_suffix(')'))
        {
            return parse_hsl_fn(inner);
        }
        if let Some(inner) = lower.strip_prefix("hsl(").and_then(|v| v.strip_suffix(')')) {
            return parse_hsl_fn(inner);
        }
        if let Some(named) = named_css_color(&lower) {
            return Ok(named);
        }
        // Fallback: bare 6-char or 8-char hex (some legacy styles omit `#`)
        if (s.len() == 6 || s.len() == 8) && s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Self::from_hex(s);
        }
        Err(GsError::Style {
            message: format!("unrecognized color syntax '{input}'"),
        })
    }

    /// Format as uppercase 6-digit hex string `#RRGGBB` (standard SLD CssParameter format).
    #[must_use]
    pub fn to_hex(self) -> String {
        let [r, g, b, _] = self.to_u8();
        format!("#{r:02X}{g:02X}{b:02X}")
    }

    /// Format as `#RRGGBB` when opaque or `rgba(r, g, b, a)` when translucent (MapLibre-friendly).
    #[must_use]
    pub fn to_css(self) -> String {
        let [r, g, b, a] = self.to_u8();
        if a == 255 {
            format!("#{r:02X}{g:02X}{b:02X}")
        } else {
            let af = (f64::from(self.a.clamp(0.0, 1.0)) * 1000.0).round() / 1000.0;
            format!("rgba({r}, {g}, {b}, {af})")
        }
    }
}

fn parse_hex_nibble(b: u8) -> GsResult<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(GsError::Style {
            message: format!("invalid hex digit '{}'", b as char),
        }),
    }
}

fn parse_hex_byte(pair: &str) -> GsResult<u8> {
    u8::from_str_radix(pair, 16).map_err(|_| GsError::Style {
        message: format!("invalid hex byte '{pair}'"),
    })
}

fn parse_rgb_channel(part: &str) -> GsResult<f32> {
    let trimmed = part.trim();
    if let Some(pct) = trimmed.strip_suffix('%') {
        let val: f32 = pct.trim().parse().map_err(|_| GsError::Style {
            message: format!("invalid RGB percentage '{trimmed}'"),
        })?;
        Ok((val / 100.0).clamp(0.0, 1.0))
    } else {
        let val: f32 = trimmed.parse().map_err(|_| GsError::Style {
            message: format!("invalid RGB component '{trimmed}'"),
        })?;
        Ok((val / 255.0).clamp(0.0, 1.0))
    }
}

fn parse_alpha(part: &str) -> GsResult<f32> {
    let trimmed = part.trim();
    if let Some(pct) = trimmed.strip_suffix('%') {
        let val: f32 = pct.trim().parse().map_err(|_| GsError::Style {
            message: format!("invalid alpha percentage '{trimmed}'"),
        })?;
        Ok((val / 100.0).clamp(0.0, 1.0))
    } else {
        let val: f32 = trimmed.parse().map_err(|_| GsError::Style {
            message: format!("invalid alpha value '{trimmed}'"),
        })?;
        Ok(val.clamp(0.0, 1.0))
    }
}

fn parse_rgb_fn(inner: &str) -> GsResult<RgbaColor> {
    let normalized = inner.replace('/', ",");
    let parts: Vec<&str> = if normalized.contains(',') {
        normalized
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        normalized.split_whitespace().collect()
    };
    if parts.len() < 3 || parts.len() > 4 {
        return Err(GsError::Style {
            message: format!("invalid rgb/rgba arguments '({inner})'"),
        });
    }
    let r = parse_rgb_channel(parts[0])?;
    let g = parse_rgb_channel(parts[1])?;
    let b = parse_rgb_channel(parts[2])?;
    let a = if parts.len() == 4 {
        parse_alpha(parts[3])?
    } else {
        1.0
    };
    Ok(RgbaColor::new(r, g, b, a))
}

fn parse_hsl_fn(inner: &str) -> GsResult<RgbaColor> {
    let normalized = inner.replace('/', ",");
    let parts: Vec<&str> = if normalized.contains(',') {
        normalized
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect()
    } else {
        normalized.split_whitespace().collect()
    };
    if parts.len() < 3 || parts.len() > 4 {
        return Err(GsError::Style {
            message: format!("invalid hsl/hsla arguments '({inner})'"),
        });
    }
    let h_str = parts[0].trim_end_matches("deg").trim();
    let h: f32 = h_str.parse().map_err(|_| GsError::Style {
        message: format!("invalid HSL hue '{}'", parts[0]),
    })?;
    let s: f32 = parts[1]
        .trim_end_matches('%')
        .trim()
        .parse::<f32>()
        .map_err(|_| GsError::Style {
            message: format!("invalid HSL saturation '{}'", parts[1]),
        })?
        .clamp(0.0, 100.0)
        / 100.0;
    let l: f32 = parts[2]
        .trim_end_matches('%')
        .trim()
        .parse::<f32>()
        .map_err(|_| GsError::Style {
            message: format!("invalid HSL lightness '{}'", parts[2]),
        })?
        .clamp(0.0, 100.0)
        / 100.0;
    let a = if parts.len() == 4 {
        parse_alpha(parts[3])?
    } else {
        1.0
    };

    let h = ((h % 360.0) + 360.0) % 360.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r1, g1, b1) = match h {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Ok(RgbaColor::new(r1 + m, g1 + m, b1 + m, a))
}

fn named_css_color(name: &str) -> Option<RgbaColor> {
    let hex = match name {
        "transparent" => return Some(RgbaColor::TRANSPARENT),
        "black" => "#000000",
        "white" => "#FFFFFF",
        "red" => "#FF0000",
        "lime" => "#00FF00",
        "green" => "#008000",
        "blue" => "#0000FF",
        "yellow" => "#FFFF00",
        "cyan" | "aqua" => "#00FFFF",
        "magenta" | "fuchsia" => "#FF00FF",
        "silver" => "#C0C0C0",
        "gray" | "grey" => "#808080",
        "darkgray" | "darkgrey" => "#A9A9A9",
        "lightgray" | "lightgrey" => "#D3D3D3",
        "maroon" => "#800000",
        "olive" => "#808000",
        "purple" => "#800080",
        "teal" => "#008080",
        "navy" => "#000080",
        "orange" => "#FFA500",
        "brown" => "#A52A2A",
        "pink" => "#FFC0CB",
        "gold" => "#FFD700",
        "coral" => "#FF7F50",
        "crimson" => "#DC143C",
        "darkblue" => "#00008B",
        "darkgreen" => "#006400",
        "darkred" => "#8B0000",
        "steelblue" => "#4682B4",
        "royalblue" => "#4169E1",
        "skyblue" => "#87CEEB",
        "forestgreen" => "#228B22",
        "seagreen" => "#2E8B57",
        "slategray" | "slategrey" => "#708090",
        "tan" => "#D2B48C",
        "wheat" => "#F5DEB3",
        "beige" => "#F5F5DC",
        "ivory" => "#FFFFF0",
        "khaki" => "#F0E68C",
        "indigo" => "#4B0082",
        "violet" => "#EE82EE",
        "turquoise" => "#40E0D0",
        _ => return None,
    };
    RgbaColor::from_hex(hex).ok()
}
