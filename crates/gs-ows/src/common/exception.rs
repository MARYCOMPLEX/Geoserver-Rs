//! OGC Exception Report formatter (`OWS-05`, `OWS-11`).
//!
//! Supports:
//! - OWS Common 1.0.0 / 1.1.0 / 2.0.0 `ows:ExceptionReport`
//! - WMS 1.1.1 (`application/vnd.ogc.se_xml`) & WMS 1.3.0 (`text/xml`) `ServiceExceptionReport`
//! - WMS `INIMAGE` (renders valid PNG image containing error badge)
//! - WMS `BLANK` (renders valid transparent PNG image)
//! - JSON (`application/json`) exception report

use crate::OwsServiceType;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use gs_kernel::{xml_escape, ErrorCode, GsError, OgcExceptionCode};
use uuid::Uuid;

/// Wire encoding for OGC service exceptions (`OWS-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExceptionFormat {
    Ows10,
    Ows11,
    Ows20,
    Wms111Xml,
    Wms130Xml,
    InImage { width: u32, height: u32 },
    Blank { width: u32, height: u32 },
    Json,
}

impl ExceptionFormat {
    /// Determine the appropriate [`ExceptionFormat`] from service, negotiated version, and `EXCEPTIONS` KVP.
    #[must_use]
    pub fn resolve(
        service: OwsServiceType,
        version: Option<&str>,
        exceptions_param: Option<&str>,
        width: Option<u32>,
        height: Option<u32>,
    ) -> Self {
        let w = width.unwrap_or(256).clamp(32, 2048);
        let h = height.unwrap_or(256).clamp(32, 2048);
        if let Some(exc) = exceptions_param.map(str::trim) {
            let lower = exc.to_ascii_lowercase();
            if lower == "application/json" || lower == "json" {
                return Self::Json;
            }
            if lower.contains("inimage") {
                return Self::InImage {
                    width: w,
                    height: h,
                };
            }
            if lower.contains("blank") {
                return Self::Blank {
                    width: w,
                    height: h,
                };
            }
            if lower == "application/vnd.ogc.se_xml" || lower == "se_xml" {
                return Self::Wms111Xml;
            }
        }
        match service {
            OwsServiceType::Wms => {
                if version.is_some_and(|v| v.starts_with("1.1")) {
                    Self::Wms111Xml
                } else {
                    Self::Wms130Xml
                }
            }
            OwsServiceType::Wfs => {
                if version.is_some_and(|v| v.starts_with("1.1")) {
                    Self::Ows10
                } else {
                    Self::Ows20
                }
            }
            OwsServiceType::Wmts => Self::Ows11,
            OwsServiceType::Wcs => Self::Ows20,
        }
    }
}

/// Format a [`GsError`] into an Axum HTTP [`Response`] obeying OGC exception rules and echoing `X-Request-Id`.
#[must_use]
pub fn format_exception_response(
    err: &GsError,
    format: ExceptionFormat,
    request_id: Uuid,
    verbose: bool,
) -> Response {
    let ogc_code = derive_ogc_code(err);
    let locator = err.locator();
    let message = if !verbose && err.http_status().is_server_error() {
        format!("Internal server error (request_id={request_id})")
    } else {
        err.to_string()
    };

    let mut resp = match format {
        ExceptionFormat::Ows10 => {
            let body = render_ows_xml(
                "1.0.0",
                "http://www.opengis.net/ows",
                ogc_code,
                locator,
                &message,
            );
            let status = ows_http_status(err, false);
            (
                status,
                [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
                body,
            )
                .into_response()
        }
        ExceptionFormat::Ows11 => {
            let body = render_ows_xml(
                "1.1.0",
                "http://www.opengis.net/ows/1.1",
                ogc_code,
                locator,
                &message,
            );
            let status = ows_http_status(err, false);
            (
                status,
                [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
                body,
            )
                .into_response()
        }
        ExceptionFormat::Ows20 => {
            let body = render_ows_xml(
                "2.0.0",
                "http://www.opengis.net/ows/2.0",
                ogc_code,
                locator,
                &message,
            );
            let status = ows_http_status(err, true);
            (
                status,
                [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
                body,
            )
                .into_response()
        }
        ExceptionFormat::Wms111Xml => {
            let body = render_wms_xml(false, ogc_code, locator, &message);
            let status = wms_xml_status(err);
            (
                status,
                [(
                    header::CONTENT_TYPE,
                    "application/vnd.ogc.se_xml; charset=utf-8",
                )],
                body,
            )
                .into_response()
        }
        ExceptionFormat::Wms130Xml => {
            let body = render_wms_xml(true, ogc_code, locator, &message);
            let status = wms_xml_status(err);
            (
                status,
                [(header::CONTENT_TYPE, "text/xml; charset=utf-8")],
                body,
            )
                .into_response()
        }
        ExceptionFormat::Json => {
            let payload = serde_json::json!({
                "version": "1.3.0",
                "requestId": request_id.to_string(),
                "exceptions": [{
                    "code": ogc_code.as_str(),
                    "locator": locator.unwrap_or("noLocator"),
                    "text": message,
                }],
            });
            let status = ows_http_status(err, true);
            (
                status,
                [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                payload.to_string(),
            )
                .into_response()
        }
        ExceptionFormat::Blank { width, height } => {
            let bytes = encode_blank_png(width, height);
            (StatusCode::OK, [(header::CONTENT_TYPE, "image/png")], bytes).into_response()
        }
        ExceptionFormat::InImage { width, height } => {
            let bytes = encode_inimage_error_png(width, height);
            (StatusCode::OK, [(header::CONTENT_TYPE, "image/png")], bytes).into_response()
        }
    };

    if let Ok(hv) = HeaderValue::from_str(&request_id.to_string()) {
        resp.headers_mut().insert("x-request-id", hv);
    }
    resp
}

fn derive_ogc_code(err: &GsError) -> OgcExceptionCode {
    if let GsError::InvalidParameter { locator, message } = err {
        if message.contains("VersionNegotiationFailed") {
            return OgcExceptionCode::VersionNegotiationFailed;
        }
        if locator.eq_ignore_ascii_case("UPDATESEQUENCE") {
            return if message.contains("CurrentUpdateSequence") {
                OgcExceptionCode::CurrentUpdateSequence
            } else {
                OgcExceptionCode::InvalidUpdateSequence
            };
        }
        if locator.eq_ignore_ascii_case("I")
            || locator.eq_ignore_ascii_case("J")
            || locator.eq_ignore_ascii_case("X")
            || locator.eq_ignore_ascii_case("Y")
        {
            return OgcExceptionCode::InvalidPoint;
        }
        if locator.eq_ignore_ascii_case("TIME") || locator.eq_ignore_ascii_case("ELEVATION") {
            return OgcExceptionCode::InvalidDimensionValue;
        }
    }
    if let GsError::NotFound { entity, .. } = err {
        if entity.eq_ignore_ascii_case("Style") {
            return OgcExceptionCode::StyleNotDefined;
        }
    }
    if let GsError::Validation {
        locator: Some(loc), ..
    } = err
    {
        if loc.eq_ignore_ascii_case("QUERY_LAYERS") {
            return OgcExceptionCode::LayerNotQueryable;
        }
    }
    err.ogc_code()
}

fn ows_http_status(err: &GsError, ows20: bool) -> StatusCode {
    match err.code() {
        ErrorCode::Unauthorized => StatusCode::UNAUTHORIZED,
        ErrorCode::Forbidden | ErrorCode::SecurityError => StatusCode::FORBIDDEN,
        ErrorCode::NotFound => {
            if ows20 {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            }
        }
        ErrorCode::Conflict => StatusCode::CONFLICT,
        ErrorCode::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        ErrorCode::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::Timeout => StatusCode::GATEWAY_TIMEOUT,
        ErrorCode::MemoryBudgetExceeded => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::UnsupportedOperation => {
            if ows20 {
                StatusCode::NOT_IMPLEMENTED
            } else {
                StatusCode::BAD_REQUEST
            }
        }
        _ => err.http_status(),
    }
}

fn wms_xml_status(err: &GsError) -> StatusCode {
    match err.code() {
        ErrorCode::Unauthorized => StatusCode::UNAUTHORIZED,
        ErrorCode::Forbidden | ErrorCode::SecurityError => StatusCode::FORBIDDEN,
        ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::Timeout => StatusCode::GATEWAY_TIMEOUT,
        ErrorCode::MemoryBudgetExceeded => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::BAD_REQUEST,
    }
}

fn render_ows_xml(
    version: &str,
    ns: &str,
    code: OgcExceptionCode,
    locator: Option<&str>,
    message: &str,
) -> String {
    let loc_attr = locator
        .map(|l| format!(" locator=\"{}\"", xml_escape(l)))
        .unwrap_or_default();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <ows:ExceptionReport xmlns:ows=\"{ns}\" version=\"{version}\">\n  \
           <ows:Exception exceptionCode=\"{code}\"{loc_attr}>\n    \
             <ows:ExceptionText>{msg}</ows:ExceptionText>\n  \
           </ows:Exception>\n\
         </ows:ExceptionReport>\n",
        code = code.as_str(),
        msg = xml_escape(message),
    )
}

fn render_wms_xml(
    is_130: bool,
    code: OgcExceptionCode,
    locator: Option<&str>,
    message: &str,
) -> String {
    let loc_attr = locator
        .map(|l| format!(" locator=\"{}\"", xml_escape(l)))
        .unwrap_or_default();
    if is_130 {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <ServiceExceptionReport version=\"1.3.0\" xmlns=\"http://www.opengis.net/ogc\">\n  \
               <ServiceException code=\"{code}\"{loc_attr}>{msg}</ServiceException>\n\
             </ServiceExceptionReport>\n",
            code = code.as_str(),
            msg = xml_escape(message),
        )
    } else {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <ServiceExceptionReport version=\"1.1.1\">\n  \
               <ServiceException code=\"{code}\"{loc_attr}>{msg}</ServiceException>\n\
             </ServiceExceptionReport>\n",
            code = code.as_str(),
            msg = xml_escape(message),
        )
    }
}

/// Encode a valid transparent RGBA PNG image of dimensions `(width, height)`.
#[must_use]
pub fn encode_blank_png(width: u32, height: u32) -> Vec<u8> {
    let w = width.clamp(1, 2048);
    let h = height.clamp(1, 2048);
    let rgba = vec![0_u8; (w as usize) * (h as usize) * 4];
    encode_rgba_png(w, h, &rgba)
}

/// Encode a valid RGBA PNG image containing a subtle red error frame/crosshair (`INIMAGE`).
#[must_use]
pub fn encode_inimage_error_png(width: u32, height: u32) -> Vec<u8> {
    let w = width.clamp(16, 2048);
    let h = height.clamp(16, 2048);
    let mut rgba = vec![0_u8; (w as usize) * (h as usize) * 4];
    // Light cream background with crimson 2px border and diagonal error marker
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) as usize) * 4;
            let border = x < 2 || y < 2 || x + 2 >= w || y + 2 >= h;
            let diag = (x as i64 - y as i64).abs() <= 1 && x < 20 && y < 20;
            if border || diag {
                rgba[idx] = 200;
                rgba[idx + 1] = 35;
                rgba[idx + 2] = 51;
                rgba[idx + 3] = 255;
            } else {
                rgba[idx] = 255;
                rgba[idx + 1] = 248;
                rgba[idx + 2] = 248;
                rgba[idx + 3] = 235;
            }
        }
    }
    encode_rgba_png(w, h, &rgba)
}

fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    if let Ok(mut writer) = encoder.write_header() {
        let _ = writer.write_image_data(rgba);
    }
    out
}
