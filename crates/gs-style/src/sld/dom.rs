//! Hardened bounded XML DOM loader for SLD 1.0 / SE 1.1 (`SLD-11`).
//!
//! Security guarantees:
//! - Strict document byte-size limit (`max_document_bytes`)
//! - Strict XML nesting depth limit (`max_xml_depth`)
//! - Strict total element node cap (`max_nodes`)
//! - ZERO external entities or DTDs: `<!DOCTYPE ...>` and non-predefined entity references
//!   are rejected unconditionally to prevent XXE and entity-expansion attacks.
//! - Tracks source byte offset on every element for 1-based line/column diagnostics (`STY-08`).

use crate::diagnostics::byte_offset_to_line_col;
use gs_kernel::{GsError, GsResult};
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use std::collections::BTreeMap;

/// Security and DoS limits for XML SLD parsing (`SLD-11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SldSecurityLimits {
    /// Maximum raw XML input size in bytes (default: 4 MiB).
    pub max_document_bytes: usize,
    /// Maximum XML element nesting depth (default: 64).
    pub max_xml_depth: usize,
    /// Maximum total XML elements allowed in one style document (default: 50,000).
    pub max_xml_nodes: usize,
    /// Maximum total `<Rule>` elements across all `FeatureTypeStyle` passes (default: 2,048).
    pub max_rules: usize,
}

impl Default for SldSecurityLimits {
    fn default() -> Self {
        Self {
            max_document_bytes: 4 * 1024 * 1024,
            max_xml_depth: 64,
            max_xml_nodes: 50_000,
            max_rules: 2_048,
        }
    }
}

/// Child node inside a bounded [`XmlElement`].
#[derive(Debug, Clone)]
pub enum XmlNode {
    Element(XmlElement),
    Text(String),
}

/// Minimal namespace-prefix-aware XML element carrying source position metadata.
#[derive(Debug, Clone)]
pub struct XmlElement {
    /// Local tag name with any namespace prefix stripped (e.g. `PolygonSymbolizer`).
    pub local_name: String,
    /// Qualified tag name as written in the XML (e.g. `se:PolygonSymbolizer`).
    pub qname: String,
    /// Element attributes keyed by local name (and also full qname when prefixed if distinct).
    pub attrs: BTreeMap<String, String>,
    /// Ordered child elements and text nodes.
    pub children: Vec<XmlNode>,
    /// Approximate byte offset of the opening tag in the original XML string.
    pub byte_offset: usize,
}

impl XmlElement {
    /// Return attribute value matching `name` (case-sensitive, checks local name then qname).
    #[must_use]
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).map(String::as_str)
    }

    /// Return attribute value matching `name` case-insensitively on local name.
    #[must_use]
    pub fn attr_ignore_ascii_case(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| {
                let local = strip_prefix(k);
                local.eq_ignore_ascii_case(name) || k.eq_ignore_ascii_case(name)
            })
            .map(|(_, v)| v.as_str())
    }

    /// Iterate over direct child elements.
    pub fn child_elements(&self) -> impl Iterator<Item = &XmlElement> {
        self.children.iter().filter_map(|n| match n {
            XmlNode::Element(el) => Some(el),
            XmlNode::Text(_) => None,
        })
    }

    /// Find the first direct child element whose local name matches `name`.
    #[must_use]
    pub fn child(&self, name: &str) -> Option<&XmlElement> {
        self.child_elements().find(|el| el.local_name == name)
    }

    /// Iterate over all direct child elements whose local name matches `name`.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a XmlElement> {
        self.child_elements()
            .filter(move |el| el.local_name == name)
    }

    /// Concatenate all direct text content (trimmed).
    #[must_use]
    pub fn text_trimmed(&self) -> String {
        let mut out = String::new();
        for node in &self.children {
            if let XmlNode::Text(t) = node {
                out.push_str(t);
            }
        }
        out.trim().to_owned()
    }

    /// Concatenate all direct text content without trimming internal whitespace.
    #[must_use]
    pub fn text_raw(&self) -> String {
        let mut out = String::new();
        for node in &self.children {
            if let XmlNode::Text(t) = node {
                out.push_str(t);
            }
        }
        out
    }

    /// Return `true` if this element contains at least one direct child element.
    #[must_use]
    pub fn has_child_elements(&self) -> bool {
        self.children
            .iter()
            .any(|n| matches!(n, XmlNode::Element(_)))
    }
}

/// Strip XML namespace prefix (`prefix:local` -> `local`).
#[must_use]
pub fn strip_prefix(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

/// Parse an XML string into a bounded [`XmlElement`] root tree with strict XXE/DoS guards (`SLD-11`).
pub fn parse_xml_secure(xml: &str, limits: &SldSecurityLimits) -> GsResult<XmlElement> {
    if xml.len() > limits.max_document_bytes {
        return Err(GsError::PayloadTooLarge {
            limit_bytes: limits.max_document_bytes as u64,
        });
    }

    // Fast pre-check for DTD / ENTITY declarations even before tokenization.
    if xml.contains("<!DOCTYPE") || xml.contains("<!ENTITY") {
        let pos = xml
            .find("<!DOCTYPE")
            .or_else(|| xml.find("<!ENTITY"))
            .unwrap_or(0);
        let (line, col) = byte_offset_to_line_col(xml, pos);
        return Err(GsError::Style {
            message: format!(
                "XML DTD/ENTITY declarations are forbidden for security (line {line}, col {col})"
            ),
        });
    }

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    reader.config_mut().check_end_names = true;

    let mut stack: Vec<XmlElement> = Vec::new();
    let mut root: Option<XmlElement> = None;
    let mut total_nodes: usize = 0;

    loop {
        let pos_before = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                total_nodes += 1;
                if total_nodes > limits.max_xml_nodes {
                    let (line, col) = byte_offset_to_line_col(xml, pos_before);
                    return Err(GsError::Style {
                        message: format!(
                            "SLD XML exceeds maximum node limit of {} at line {line}, col {col}",
                            limits.max_xml_nodes
                        ),
                    });
                }
                if stack.len() + 1 > limits.max_xml_depth {
                    let (line, col) = byte_offset_to_line_col(xml, pos_before);
                    return Err(GsError::Style {
                        message: format!(
                            "SLD XML exceeds maximum nesting depth of {} at line {line}, col {col}",
                            limits.max_xml_depth
                        ),
                    });
                }
                let el = build_element(&e, pos_before, xml)?;
                stack.push(el);
            }
            Ok(Event::Empty(e)) => {
                total_nodes += 1;
                if total_nodes > limits.max_xml_nodes {
                    let (line, col) = byte_offset_to_line_col(xml, pos_before);
                    return Err(GsError::Style {
                        message: format!(
                            "SLD XML exceeds maximum node limit of {} at line {line}, col {col}",
                            limits.max_xml_nodes
                        ),
                    });
                }
                if stack.len() + 1 > limits.max_xml_depth {
                    let (line, col) = byte_offset_to_line_col(xml, pos_before);
                    return Err(GsError::Style {
                        message: format!(
                            "SLD XML exceeds maximum nesting depth of {} at line {line}, col {col}",
                            limits.max_xml_depth
                        ),
                    });
                }
                let el = build_element(&e, pos_before, xml)?;
                attach_element(&mut stack, &mut root, el, xml, pos_before)?;
            }
            Ok(Event::End(_)) => {
                let Some(el) = stack.pop() else {
                    let (line, col) = byte_offset_to_line_col(xml, pos_before);
                    return Err(GsError::Style {
                        message: format!("unexpected XML closing tag at line {line}, col {col}"),
                    });
                };
                attach_element(&mut stack, &mut root, el, xml, pos_before)?;
            }
            Ok(Event::Text(t)) => {
                if let Some(parent) = stack.last_mut() {
                    let text: &str = &t;
                    if !text.is_empty() {
                        push_text(&mut parent.children, text);
                    }
                }
            }
            Ok(Event::CData(cd)) => {
                if let Some(parent) = stack.last_mut() {
                    let text: &str = &cd;
                    if !text.is_empty() {
                        push_text(&mut parent.children, text);
                    }
                }
            }
            Ok(Event::GeneralRef(ref_ev)) => {
                let resolved = resolve_safe_entity(&ref_ev, xml, pos_before)?;
                if let Some(parent) = stack.last_mut() {
                    push_text(&mut parent.children, &resolved);
                }
            }
            Ok(Event::DocType(_)) => {
                let (line, col) = byte_offset_to_line_col(xml, pos_before);
                return Err(GsError::Style {
                    message: format!(
                        "XML DOCTYPE declarations are forbidden for security (line {line}, col {col})"
                    ),
                });
            }
            Ok(Event::Comment(_) | Event::Decl(_) | Event::PI(_)) => {}
            Ok(Event::Eof) => break,
            Err(err) => {
                let err_pos = reader.error_position() as usize;
                let (line, col) = byte_offset_to_line_col(xml, err_pos);
                return Err(GsError::Style {
                    message: format!("malformed SLD XML at line {line}, col {col}: {err}"),
                });
            }
        }
    }

    if !stack.is_empty() {
        return Err(GsError::Style {
            message: "unclosed XML element at end of SLD document".into(),
        });
    }

    root.ok_or_else(|| GsError::Style {
        message: "SLD XML document contains no root element".into(),
    })
}

fn build_element(e: &BytesStart<'_>, byte_offset: usize, xml: &str) -> GsResult<XmlElement> {
    let qname = e.name().as_ref().to_owned();
    let local_name = e.local_name().as_ref().to_owned();
    let mut attrs = BTreeMap::new();
    for attr_res in e.attributes() {
        let attr = attr_res.map_err(|err| {
            let (line, col) = byte_offset_to_line_col(xml, byte_offset);
            GsError::Style {
                message: format!("invalid XML attribute at line {line}, col {col}: {err}"),
            }
        })?;
        let key_qname = attr.key.as_ref().to_owned();
        let key_local = attr.key.local_name().as_ref().to_owned();
        let val = attr
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|err| {
                let (line, col) = byte_offset_to_line_col(xml, byte_offset);
                GsError::Style {
                    message: format!(
                        "disallowed or invalid entity in XML attribute '{key_qname}' at line {line}, col {col}: {err}"
                    ),
                }
            })?
            .into_owned();
        attrs.insert(key_local.clone(), val.clone());
        if key_qname != key_local {
            attrs.insert(key_qname, val);
        }
    }
    Ok(XmlElement {
        local_name,
        qname,
        attrs,
        children: Vec::new(),
        byte_offset,
    })
}

fn attach_element(
    stack: &mut [XmlElement],
    root: &mut Option<XmlElement>,
    el: XmlElement,
    xml: &str,
    byte_offset: usize,
) -> GsResult<()> {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(XmlNode::Element(el));
        Ok(())
    } else if root.is_none() {
        *root = Some(el);
        Ok(())
    } else {
        let (line, col) = byte_offset_to_line_col(xml, byte_offset);
        Err(GsError::Style {
            message: format!("multiple XML root elements at line {line}, col {col}"),
        })
    }
}

fn push_text(children: &mut Vec<XmlNode>, text: &str) {
    if let Some(XmlNode::Text(existing)) = children.last_mut() {
        existing.push_str(text);
    } else {
        children.push(XmlNode::Text(text.to_owned()));
    }
}

/// Resolve ONLY XML 1.0 predefined entities (`amp`, `lt`, `gt`, `quot`, `apos`) and
/// numeric character references (`&#...;`); reject any custom or external entity (`SLD-11`).
fn resolve_safe_entity(ref_ev: &BytesRef<'_>, xml: &str, byte_offset: usize) -> GsResult<String> {
    let raw: &str = ref_ev;
    match raw {
        "amp" => Ok("&".to_owned()),
        "lt" => Ok("<".to_owned()),
        "gt" => Ok(">".to_owned()),
        "quot" => Ok("\"".to_owned()),
        "apos" => Ok("'".to_owned()),
        _ => match ref_ev.resolve_char_ref() {
            Ok(Some(ch)) => Ok(ch.to_string()),
            _ => {
                let (line, col) = byte_offset_to_line_col(xml, byte_offset);
                Err(GsError::Style {
                    message: format!(
                        "external or custom XML entity '&{raw};' is forbidden at line {line}, col {col}"
                    ),
                })
            }
        },
    }
}
