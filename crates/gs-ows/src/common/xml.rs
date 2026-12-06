//! Safe streaming XML POST request parser (`OWS-03`, `SEC-09`).
//!
//! Built on `quick-xml` without external entity resolution; explicitly forbids
//! `<!DOCTYPE` / `<!ENTITY`, enforces payload size and nesting depth caps,
//! and rejects excluded legacy protocols (CSW, XML WPS) per Decision D-14.

use crate::OwsServiceType;
use gs_kernel::{GsError, GsResult};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::BTreeMap;

/// Parse an OGC XML POST request envelope safely into normalized service/operation/version/KVP fields.
pub fn parse_xml_post_envelope(
    body: &str,
    default_service: Option<OwsServiceType>,
    max_bytes: usize,
    max_depth: usize,
) -> GsResult<ParsedXmlEnvelope> {
    if body.len() > max_bytes {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: max_bytes as u64,
        });
    }
    // Hard XXE / DTD rejection (OWS-03, SEC-09)
    let upper_prefix = body.as_bytes();
    if contains_ascii_case_insensitive(upper_prefix, b"<!DOCTYPE")
        || contains_ascii_case_insensitive(upper_prefix, b"<!ENTITY")
    {
        return Err(GsError::Security {
            message: "XML DOCTYPE and ENTITY declarations are forbidden".to_owned(),
        });
    }

    let mut reader = Reader::from_str(body);
    reader.config_mut().trim_text(true);

    let mut depth: usize = 0;
    let mut root_local: Option<String> = None;
    let mut root_ns: Option<String> = None;
    let mut service_attr: Option<String> = None;
    let mut version_attr: Option<String> = None;
    let mut accept_versions: Vec<String> = Vec::new();
    let mut kvp = BTreeMap::new();
    let mut in_accept_versions = false;
    let mut in_version_elem = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                depth += 1;
                if depth > max_depth {
                    return Err(GsError::InvalidParameter {
                        locator: "xml".to_owned(),
                        message: format!("XML nesting depth exceeds limit of {max_depth}"),
                    });
                }
                inspect_element(
                    e,
                    &mut root_local,
                    &mut root_ns,
                    &mut service_attr,
                    &mut version_attr,
                    &mut kvp,
                    &mut in_accept_versions,
                    &mut in_version_elem,
                );
            }
            Ok(Event::Empty(ref e)) => {
                if depth + 1 > max_depth {
                    return Err(GsError::InvalidParameter {
                        locator: "xml".to_owned(),
                        message: format!("XML nesting depth exceeds limit of {max_depth}"),
                    });
                }
                inspect_element(
                    e,
                    &mut root_local,
                    &mut root_ns,
                    &mut service_attr,
                    &mut version_attr,
                    &mut kvp,
                    &mut in_accept_versions,
                    &mut in_version_elem,
                );
            }
            Ok(Event::Text(t)) => {
                if in_version_elem {
                    let v = t.xml10_content().trim().to_owned();
                    if !v.is_empty() {
                        accept_versions.push(v);
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                depth = depth.saturating_sub(1);
                let local = e.local_name().into_inner();
                if local.eq_ignore_ascii_case("AcceptVersions") {
                    in_accept_versions = false;
                } else if local.eq_ignore_ascii_case("Version") {
                    in_version_elem = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(GsError::InvalidParameter {
                    locator: "xml".to_owned(),
                    message: format!("malformed XML POST request: {err}"),
                });
            }
            _ => {}
        }
    }

    let operation = root_local.ok_or_else(|| {
        GsError::InvalidParameter {
            locator: "xml".to_owned(),
            message: "XML POST body contains no root element".to_owned(),
        }
    })?;

    if !accept_versions.is_empty() {
        kvp.insert("ACCEPTVERSIONS".to_owned(), accept_versions.join(","));
    }

    let service = resolve_service_from_xml(
        service_attr.as_deref(),
        root_ns.as_deref(),
        &operation,
        default_service,
    )?;

    Ok(ParsedXmlEnvelope {
        service,
        version: version_attr,
        operation,
        kvp,
    })
}

/// Result of parsing an XML POST OGC request envelope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedXmlEnvelope {
    pub service: OwsServiceType,
    pub version: Option<String>,
    pub operation: String,
    pub kvp: BTreeMap<String, String>,
}

/// Resolve [`OwsServiceType`] from a raw string (`SERVICE=...`), rejecting excluded protocols (D-14).
pub fn parse_service_name(raw: &str) -> GsResult<OwsServiceType> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "WMS" => Ok(OwsServiceType::Wms),
        "WFS" => Ok(OwsServiceType::Wfs),
        "WMTS" => Ok(OwsServiceType::Wmts),
        "WCS" => Ok(OwsServiceType::Wcs),
        "CSW" => Err(GsError::UnsupportedOperation {
            operation: "CSW".to_owned(),
            message: "OGC CSW 2.0.2 is excluded by architecture policy (D-14); use OGC API Collections metadata instead".to_owned(),
        }),
        "WPS" => Err(GsError::UnsupportedOperation {
            operation: "WPS".to_owned(),
            message: "OGC XML WPS 1.0/2.0 is excluded by architecture policy (D-14); use OGC API - Processes instead".to_owned(),
        }),
        other => Err(GsError::InvalidParameter {
            locator: "SERVICE".to_owned(),
            message: format!("unsupported OGC service '{other}'"),
        }),
    }
}

fn resolve_service_from_xml(
    service_attr: Option<&str>,
    root_ns: Option<&str>,
    operation: &str,
    default_service: Option<OwsServiceType>,
) -> GsResult<OwsServiceType> {
    if let Some(svc) = service_attr.filter(|s| !s.trim().is_empty()) {
        return parse_service_name(svc);
    }
    if let Some(ns) = root_ns {
        let lower = ns.to_ascii_lowercase();
        if lower.contains("/csw") {
            return parse_service_name("CSW");
        }
        if lower.contains("/wps") {
            return parse_service_name("WPS");
        }
        if lower.contains("/wfs") {
            return Ok(OwsServiceType::Wfs);
        }
        if lower.contains("/wcs") {
            return Ok(OwsServiceType::Wcs);
        }
        if lower.contains("/wmts") {
            return Ok(OwsServiceType::Wmts);
        }
        if lower.contains("/wms") || lower.contains("/sld") {
            return Ok(OwsServiceType::Wms);
        }
    }
    if let Some(svc) = default_service {
        return Ok(svc);
    }
    match operation.to_ascii_lowercase().as_str() {
        "getmap" | "getfeatureinfo" | "getlegendgraphic" | "describelayer" => {
            Ok(OwsServiceType::Wms)
        }
        "describefeaturetype"
        | "getfeature"
        | "getpropertyvalue"
        | "transaction"
        | "liststoredqueries"
        | "describestoredqueries"
        | "createstoredquery"
        | "dropstoredquery" => Ok(OwsServiceType::Wfs),
        "describecoverage" | "getcoverage" => Ok(OwsServiceType::Wcs),
        "gettile" => Ok(OwsServiceType::Wmts),
        _ => Err(GsError::MissingParameter {
            locator: "SERVICE".to_owned(),
            message: "unable to determine OGC service from XML request; supply service attribute"
                .to_owned(),
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn inspect_element(
    e: &quick_xml::events::BytesStart<'_>,
    root_local: &mut Option<String>,
    root_ns: &mut Option<String>,
    service_attr: &mut Option<String>,
    version_attr: &mut Option<String>,
    kvp: &mut BTreeMap<String, String>,
    in_accept_versions: &mut bool,
    in_version_elem: &mut bool,
) {
    let local = e.local_name().into_inner().to_owned();
    if root_local.is_none() {
        *root_local = Some(local);
        for attr in e.attributes().flatten() {
            let key_full = attr.key.into_inner();
            let key_local = attr.key.local_name().into_inner();
            let val = attr
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map(|c| c.into_owned())
                .unwrap_or_default();
            if key_full == "xmlns" || key_full.starts_with("xmlns:") {
                if root_ns.is_none()
                    && (val.contains("/wfs")
                        || val.contains("/wcs")
                        || val.contains("/wms")
                        || val.contains("/wmts")
                        || val.contains("/csw")
                        || val.contains("/wps"))
                {
                    *root_ns = Some(val);
                }
                continue;
            }
            match key_local.to_ascii_uppercase().as_str() {
                "SERVICE" => *service_attr = Some(val),
                "VERSION" => *version_attr = Some(val),
                "OUTPUTFORMAT" => {
                    kvp.insert("OUTPUTFORMAT".to_owned(), val);
                }
                "RESULTTYPE" => {
                    kvp.insert("RESULTTYPE".to_owned(), val);
                }
                "COUNT" => {
                    kvp.insert("COUNT".to_owned(), val);
                }
                "MAXFEATURES" => {
                    kvp.insert("MAXFEATURES".to_owned(), val);
                }
                "STARTINDEX" => {
                    kvp.insert("STARTINDEX".to_owned(), val);
                }
                "VALUEREFERENCE" => {
                    kvp.insert("VALUEREFERENCE".to_owned(), val);
                }
                "UPDATESEQUENCE" => {
                    kvp.insert("UPDATESEQUENCE".to_owned(), val);
                }
                _ => {}
            }
        }
    } else if local.eq_ignore_ascii_case("AcceptVersions") {
        *in_accept_versions = true;
    } else if *in_accept_versions && local.eq_ignore_ascii_case("Version") {
        *in_version_elem = true;
    }
}

fn contains_ascii_case_insensitive(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}
