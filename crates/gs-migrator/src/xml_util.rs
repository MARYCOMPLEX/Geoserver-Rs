//! Bounded, XXE-immune streaming XML tree reader built on `quick-xml` (`SEC-06`, `LIC-17`).
//!
//! Clean-room utility (`Apache-2.0 OR MIT`, Decision `D-11`) for safely reading publicly
//! documented legacy GeoServer `data_dir` XML configuration files without DOM blowups,
//! external entity expansion, or panics on malformed input.

use gs_crs::CrsRef;
use gs_kernel::{BBox2D, GsError, GsResult};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Maximum single XML/properties configuration file size accepted by the migrator (16 MiB, `SEC-06`).
pub const MAX_CONFIG_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Maximum XML element nesting depth allowed during parsing (`SEC-06`).
pub const MAX_XML_DEPTH: usize = 64;

/// Maximum total element count per XML document to guard against billion-element inputs (`SEC-06`).
pub const MAX_XML_NODES: usize = 200_000;

/// Lightweight, owned XML element representation constructed via streaming `quick-xml` pull parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlNode {
    /// Local element name (namespace prefix stripped if present).
    pub name: String,
    /// Element attributes keyed by local attribute name.
    pub attributes: BTreeMap<String, String>,
    /// Concatenated character data directly inside this element.
    pub text: String,
    /// Ordered child elements.
    pub children: Vec<XmlNode>,
}

impl XmlNode {
    /// Create an empty element node.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            attributes: BTreeMap::new(),
            text: String::new(),
            children: Vec::new(),
        }
    }

    /// Trimmed text content of this element.
    #[must_use]
    pub fn trimmed_text(&self) -> &str {
        self.text.trim()
    }

    /// Return the first direct child matching `tag` (exact match).
    #[must_use]
    pub fn child(&self, tag: &str) -> Option<&XmlNode> {
        self.children.iter().find(|c| c.name == tag)
    }

    /// Iterate over all direct children matching `tag`.
    pub fn children_named<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a XmlNode> {
        self.children.iter().filter(move |c| c.name == tag)
    }

    /// Trimmed text of the first child matching `tag`, returning `None` if absent or empty.
    #[must_use]
    pub fn child_text(&self, tag: &str) -> Option<String> {
        self.child(tag)
            .map(|c| c.trimmed_text().to_owned())
            .filter(|s| !s.is_empty())
    }

    /// Trimmed text of the first child matching any of the candidate tag names.
    #[must_use]
    pub fn child_text_any(&self, tags: &[&str]) -> Option<String> {
        for tag in tags {
            if let Some(val) = self.child_text(tag) {
                return Some(val);
            }
        }
        None
    }

    /// Parse a boolean child element (`true`/`false`, case-insensitive).
    #[must_use]
    pub fn child_bool(&self, tag: &str) -> Option<bool> {
        let raw = self.child_text(tag)?;
        match raw.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        }
    }

    /// Parse a signed integer child element.
    #[must_use]
    pub fn child_i64(&self, tag: &str) -> Option<i64> {
        self.child_text(tag)?.parse::<i64>().ok()
    }

    /// Parse an unsigned integer child element.
    #[must_use]
    pub fn child_u64(&self, tag: &str) -> Option<u64> {
        self.child_text(tag)?.parse::<u64>().ok()
    }

    /// Parse a floating-point child element.
    #[must_use]
    pub fn child_f64(&self, tag: &str) -> Option<f64> {
        self.child_text(tag)?.parse::<f64>().ok()
    }

    /// Return an attribute value by local name.
    #[must_use]
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attributes.get(key).map(String::as_str)
    }

    /// Parse `<entry key="k">v</entry>` children into a sorted map.
    ///
    /// Also handles two-element `<entry><string>k</string><string>v</string></entry>`
    /// map serialization occasionally present in documented legacy XML files.
    #[must_use]
    pub fn collect_entries(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for entry in self.children_named("entry") {
            if let Some(k) = entry.attr("key") {
                out.insert(k.to_owned(), entry.trimmed_text().to_owned());
            } else if entry.children.len() >= 2 {
                let k = entry.children[0].trimmed_text();
                let v = entry.children[1].trimmed_text();
                if !k.is_empty() {
                    out.insert(k.to_owned(), v.to_owned());
                }
            }
        }
        out
    }

    /// Collect text values of all `<string>` child elements inside a container tag.
    #[must_use]
    pub fn collect_string_list(&self, container_tag: &str) -> Vec<String> {
        let Some(container) = self.child(container_tag) else {
            return Vec::new();
        };
        container
            .children
            .iter()
            .filter(|c| c.name == "string" || c.name == "value")
            .map(|c| c.trimmed_text().to_owned())
            .filter(|s| !s.is_empty())
            .collect()
    }

    /// Extract a `<metadata><entry key="..."/>` child node by key.
    #[must_use]
    pub fn metadata_entry(&self, key: &str) -> Option<&XmlNode> {
        let meta = self.child("metadata")?;
        meta.children_named("entry")
            .find(|e| e.attr("key") == Some(key))
    }

    /// Extract `<internationalTitle>` / `<internationalAbstract>` localized `<entry key="lang">` map.
    #[must_use]
    pub fn collect_localized_map(&self, container_tag: &str) -> BTreeMap<String, String> {
        let Some(container) = self.child(container_tag) else {
            return BTreeMap::new();
        };
        container.collect_entries()
    }
}

/// Read a UTF-8 text file safely enforcing [`MAX_CONFIG_FILE_BYTES`].
pub fn read_bounded_utf8(path: &Path) -> GsResult<String> {
    let meta = fs::metadata(path).map_err(|e| GsError::Config {
        message: format!("failed to stat '{}': {e}", path.display()),
    })?;
    if meta.len() > MAX_CONFIG_FILE_BYTES {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: MAX_CONFIG_FILE_BYTES,
        });
    }
    let raw = fs::read(path).map_err(|e| GsError::Config {
        message: format!("failed to read '{}': {e}", path.display()),
    })?;
    String::from_utf8(raw).map_err(|e| GsError::Config {
        message: format!("file '{}' is not valid UTF-8: {e}", path.display()),
    })
}

/// Parse an XML file on disk into an [`XmlNode`] tree using bounded streaming `quick-xml`.
pub fn parse_xml_file(path: &Path) -> GsResult<XmlNode> {
    let text = read_bounded_utf8(path)?;
    parse_xml_str(&text, &path.display().to_string())
}

/// Parse an XML string into an [`XmlNode`] tree with XXE/DOCTYPE rejection and depth/node guards (`SEC-06`).
pub fn parse_xml_str(xml: &str, source_label: &str) -> GsResult<XmlNode> {
    if xml.len() as u64 > MAX_CONFIG_FILE_BYTES {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: MAX_CONFIG_FILE_BYTES,
        });
    }

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    // Do not attempt external entity resolution; explicitly reject DOCTYPE below.

    let mut stack: Vec<XmlNode> = Vec::new();
    let mut root: Option<XmlNode> = None;
    let mut total_nodes: usize = 0;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                total_nodes += 1;
                if total_nodes > MAX_XML_NODES {
                    return Err(GsError::Validation {
                        message: format!(
                            "XML '{source_label}' exceeds maximum node count ({MAX_XML_NODES})"
                        ),
                        locator: Some(source_label.to_owned()),
                    });
                }
                if stack.len() >= MAX_XML_DEPTH {
                    return Err(GsError::Validation {
                        message: format!(
                            "XML '{source_label}' exceeds maximum nesting depth ({MAX_XML_DEPTH})"
                        ),
                        locator: Some(source_label.to_owned()),
                    });
                }
                let node = build_node(&e, source_label)?;
                stack.push(node);
            }
            Ok(Event::Empty(e)) => {
                total_nodes += 1;
                if total_nodes > MAX_XML_NODES {
                    return Err(GsError::Validation {
                        message: format!(
                            "XML '{source_label}' exceeds maximum node count ({MAX_XML_NODES})"
                        ),
                        locator: Some(source_label.to_owned()),
                    });
                }
                if stack.len() >= MAX_XML_DEPTH {
                    return Err(GsError::Validation {
                        message: format!(
                            "XML '{source_label}' exceeds maximum nesting depth ({MAX_XML_DEPTH})"
                        ),
                        locator: Some(source_label.to_owned()),
                    });
                }
                let node = build_node(&e, source_label)?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                } else {
                    root = Some(node);
                }
            }
            Ok(Event::End(_)) => {
                let Some(finished) = stack.pop() else {
                    return Err(GsError::Validation {
                        message: format!("XML '{source_label}' has unmatched closing tag"),
                        locator: Some(source_label.to_owned()),
                    });
                };
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(finished);
                } else {
                    root = Some(finished);
                }
            }
            Ok(Event::Text(e)) => {
                if let Some(current) = stack.last_mut() {
                    current.text.push_str(e.xml10_content().as_ref());
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Some(current) = stack.last_mut() {
                    match e.resolve_char_ref() {
                        Ok(Some(ch)) => current.text.push(ch),
                        Ok(None) => {
                            let entity_name = e.xml10_content();
                            match entity_name.as_ref() {
                                "amp" => current.text.push('&'),
                                "lt" => current.text.push('<'),
                                "gt" => current.text.push('>'),
                                "quot" => current.text.push('"'),
                                "apos" => current.text.push('\''),
                                other => {
                                    return Err(GsError::Security {
                                        message: format!(
                                            "XML '{source_label}' references non-predefined entity '&{other};' (blocked by XXE guard)"
                                        ),
                                    });
                                }
                            }
                        }
                        Err(err) => {
                            return Err(GsError::Validation {
                                message: format!(
                                    "XML '{source_label}' invalid character reference: {err}"
                                ),
                                locator: Some(source_label.to_owned()),
                            });
                        }
                    }
                }
            }
            Ok(Event::CData(e)) => {
                if let Some(current) = stack.last_mut() {
                    current.text.push_str(e.xml10_content().as_ref());
                }
            }
            Ok(Event::DocType(_)) => {
                return Err(GsError::Security {
                    message: format!(
                        "XML '{source_label}' contains a forbidden DOCTYPE/entity declaration (XXE guard)"
                    ),
                });
            }
            Ok(Event::Eof) => break,
            Ok(Event::Comment(_) | Event::Decl(_) | Event::PI(_)) => {}
            Err(err) => {
                return Err(GsError::Validation {
                    message: format!(
                        "malformed XML in '{source_label}' at byte {}: {err}",
                        reader.error_position()
                    ),
                    locator: Some(source_label.to_owned()),
                });
            }
        }
    }

    if !stack.is_empty() {
        return Err(GsError::Validation {
            message: format!("XML '{source_label}' ended with unclosed elements"),
            locator: Some(source_label.to_owned()),
        });
    }

    root.ok_or_else(|| GsError::Validation {
        message: format!("XML '{source_label}' has no root element"),
        locator: Some(source_label.to_owned()),
    })
}

fn build_node(start: &BytesStart<'_>, source_label: &str) -> GsResult<XmlNode> {
    let name = start.local_name().into_inner().to_owned();

    let mut node = XmlNode::new(name);
    for attr_res in start.attributes() {
        let attr = attr_res.map_err(|e| GsError::Validation {
            message: format!("invalid XML attribute in '{source_label}': {e}"),
            locator: Some(source_label.to_owned()),
        })?;
        let key = attr.key.local_name().into_inner().to_owned();
        let val = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|e| GsError::Validation {
                message: format!("invalid XML attribute value in '{source_label}': {e}"),
                locator: Some(source_label.to_owned()),
            })?
            .into_owned();
        node.attributes.insert(key, val);
    }
    Ok(node)
}

/// Parse a documented legacy `<nativeBoundingBox>` / `<latLonBoundingBox>` / `<bounds>` node.
///
/// Format basis (`LIC-17`): documented GeoServer XML bounding-box elements containing
/// `<minx>`, `<maxx>`, `<miny>`, `<maxy>`, and optional `<crs>` (either an EPSG/OGC code or WKT).
#[must_use]
pub fn parse_bbox_node(node: &XmlNode) -> Option<(BBox2D, Option<CrsRef>)> {
    let min_x = node.child_f64("minx")?;
    let max_x = node.child_f64("maxx")?;
    let min_y = node.child_f64("miny")?;
    let max_y = node.child_f64("maxy")?;
    let bbox = BBox2D::new(min_x, min_y, max_x, max_y)?;
    let crs = node
        .child_text("crs")
        .and_then(|raw| parse_crs_lenient(&raw));
    Some((bbox, crs))
}

/// Parse a CRS string leniently: handles `EPSG:xxxx`, OGC URNs/URIs, or extracts trailing
/// `AUTHORITY["EPSG","xxxx"]` from WKT1/WKT2 strings commonly found in `<nativeCRS>`.
#[must_use]
pub fn parse_crs_lenient(raw: &str) -> Option<CrsRef> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(crs) = CrsRef::parse(trimmed) {
        return Some(crs);
    }
    // Extract trailing AUTHORITY["EPSG","4326"] or ID["EPSG",4326] from WKT.
    let upper = trimmed.to_ascii_uppercase();
    if let Some(pos) = upper.rfind("AUTHORITY[") {
        let tail = &trimmed[pos..];
        let tokens: Vec<&str> = tail
            .split('"')
            .enumerate()
            .filter_map(|(i, s)| if i % 2 == 1 { Some(s) } else { None })
            .collect();
        if tokens.len() >= 2 {
            return Some(CrsRef::new(tokens[0], tokens[1]));
        }
    }
    if let Some(pos) = upper.rfind("ID[\"EPSG\",") {
        let tail = &trimmed[pos + "ID[\"EPSG\",".len()..];
        let digits: String = tail
            .chars()
            .skip_while(|c| c.is_whitespace() || *c == '"')
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if !digits.is_empty() {
            return Some(CrsRef::new("EPSG", digits));
        }
    }
    None
}

/// Convert a filesystem path to a portable slash-separated relative label for reports.
#[must_use]
pub fn relative_display(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.to_string_lossy().replace('\\', "/")
}

/// Validate that a referenced filename stays strictly inside `base_dir` (prevents `..` traversal).
pub fn safe_join_within(base_dir: &Path, rel_name: &str) -> GsResult<std::path::PathBuf> {
    let candidate = Path::new(rel_name);
    if candidate.is_absolute() {
        return Err(GsError::Security {
            message: format!("absolute path '{rel_name}' is forbidden in config reference"),
        });
    }
    for comp in candidate.components() {
        match comp {
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => {
                return Err(GsError::Security {
                    message: format!("path traversal detected in config reference '{rel_name}'"),
                });
            }
            std::path::Component::CurDir | std::path::Component::Normal(_) => {}
        }
    }
    Ok(base_dir.join(candidate))
}
