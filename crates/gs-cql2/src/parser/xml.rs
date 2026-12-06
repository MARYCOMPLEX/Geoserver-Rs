//! Clean-room streaming XML parser for OGC Filter 1.0, Filter 1.1, and FES 2.0 (`EXP-06`, `EXP-07`).
//!
//! Security properties:
//! - Uses `quick-xml` streaming reader with external entities & `<!DOCTYPE>` strictly forbidden.
//! - Rejects unknown entity references (only the 5 standard XML predefined entities + numeric char refs).
//! - Enforces configurable input byte size, XML element count, and AST depth/node DoS caps.
//!
//! Standards referenced:
//! - OGC 02-059 (Filter Encoding 1.0)
//! - OGC 04-095 (Filter Encoding 1.1)
//! - OGC 09-026r2 (Filter Encoding 2.0 / FES)
//! - OGC 07-036 (GML 3.2.1) & GML 2.1.2 / 3.1.1 geometry/temporal encodings

use crate::ast::{BinaryOp, Expr, FilterDialect, Literal, ParserLimits, SpatialOp, TemporalOp};
use crate::geom::{
    make_interval, parse_date_literal, parse_interval_bound, parse_timestamp_literal,
};
use geo_types::{
    Coord, Geometry, GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon,
    Point, Polygon,
};
use gs_kernel::{BBox2D, GsError, GsResult};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
struct XmlNode {
    local_name: String,
    attrs: BTreeMap<String, String>,
    text: String,
    children: Vec<XmlNode>,
}

impl XmlNode {
    fn attr(&self, local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| local_name_str(k).eq_ignore_ascii_case(local))
            .map(|(_, v)| v.as_str())
    }

    fn find_child(&self, local: &str) -> Option<&XmlNode> {
        self.children
            .iter()
            .find(|c| c.local_name.eq_ignore_ascii_case(local))
    }

    fn trimmed_text(&self) -> &str {
        self.text.trim()
    }
}

fn local_name_str(qname: &str) -> &str {
    match qname.rsplit_once(':') {
        Some((_, local)) => local,
        None => qname,
    }
}

fn decode_general_ref(raw: &str) -> GsResult<String> {
    match raw {
        "amp" => Ok("&".to_owned()),
        "lt" => Ok("<".to_owned()),
        "gt" => Ok(">".to_owned()),
        "quot" => Ok("\"".to_owned()),
        "apos" => Ok("'".to_owned()),
        _ if raw.starts_with("#x") || raw.starts_with("#X") => {
            let code = u32::from_str_radix(&raw[2..], 16).map_err(|_| GsError::Filter {
                message: format!("invalid hex character reference '&{raw};'"),
            })?;
            let ch = char::from_u32(code).ok_or_else(|| GsError::Filter {
                message: format!("invalid Unicode scalar in character reference '&{raw};'"),
            })?;
            Ok(ch.to_string())
        }
        _ if raw.starts_with('#') => {
            let code: u32 = raw[1..].parse().map_err(|_| GsError::Filter {
                message: format!("invalid decimal character reference '&{raw};'"),
            })?;
            let ch = char::from_u32(code).ok_or_else(|| GsError::Filter {
                message: format!("invalid Unicode scalar in character reference '&{raw};'"),
            })?;
            Ok(ch.to_string())
        }
        other => Err(GsError::Filter {
            message: format!(
                "custom/external XML entity reference '&{other};' is forbidden for security"
            ),
        }),
    }
}

fn parse_xml_tree(input: &str, limits: &ParserLimits) -> GsResult<XmlNode> {
    limits.check_input_size(input)?;
    let mut reader = Reader::from_str(input);
    reader.config_mut().trim_text(false);

    let max_xml_depth = limits.max_depth.saturating_mul(4).max(32);
    let max_xml_elems = limits.max_nodes.saturating_mul(8).max(512);

    let mut stack: Vec<XmlNode> = Vec::new();
    let mut root: Option<XmlNode> = None;
    let mut elem_count: usize = 0;

    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => {
                return Err(GsError::Filter {
                    message: "XML DOCTYPE/entity declarations are forbidden for security"
                        .to_owned(),
                });
            }
            Ok(Event::Start(ref e)) => {
                elem_count += 1;
                if elem_count > max_xml_elems {
                    return Err(GsError::Filter {
                        message: format!(
                            "XML filter element count exceeded safety limit {max_xml_elems}"
                        ),
                    });
                }
                if stack.len() + 1 > max_xml_depth {
                    return Err(GsError::Filter {
                        message: format!(
                            "XML filter nesting depth exceeded safety limit {max_xml_depth}"
                        ),
                    });
                }
                let node = build_node_from_start(e)?;
                stack.push(node);
            }
            Ok(Event::Empty(ref e)) => {
                elem_count += 1;
                if elem_count > max_xml_elems {
                    return Err(GsError::Filter {
                        message: format!(
                            "XML filter element count exceeded safety limit {max_xml_elems}"
                        ),
                    });
                }
                let node = build_node_from_start(e)?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                } else if root.is_none() {
                    root = Some(node);
                } else {
                    return Err(GsError::Filter {
                        message: "XML filter document has multiple root elements".to_owned(),
                    });
                }
            }
            Ok(Event::End(ref e)) => {
                let end_name = e.name();
                let end_qname: &str = end_name.as_ref();
                let end_local = local_name_str(end_qname);
                let finished = stack.pop().ok_or_else(|| GsError::Filter {
                    message: format!("unexpected closing XML tag </{end_qname}>"),
                })?;
                if finished.local_name != end_local {
                    return Err(GsError::Filter {
                        message: format!(
                            "mismatched XML closing tag: expected </{}>, found </{end_local}>",
                            finished.local_name
                        ),
                    });
                }
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(finished);
                } else if root.is_none() {
                    root = Some(finished);
                } else {
                    return Err(GsError::Filter {
                        message: "XML filter document has multiple root elements".to_owned(),
                    });
                }
            }
            Ok(Event::Text(ref e)) => {
                if let Some(top) = stack.last_mut() {
                    let s: &str = e.as_ref();
                    top.text.push_str(s);
                }
            }
            Ok(Event::CData(ref e)) => {
                if let Some(top) = stack.last_mut() {
                    let s: &str = e.as_ref();
                    top.text.push_str(s);
                }
            }
            Ok(Event::GeneralRef(ref e)) => {
                let raw: &str = e.as_ref();
                let resolved = decode_general_ref(raw)?;
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&resolved);
                }
            }
            Ok(Event::Decl(_) | Event::Comment(_) | Event::PI(_)) => {}
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(GsError::Filter {
                    message: format!("XML filter parse error: {err}"),
                });
            }
        }
    }

    if !stack.is_empty() {
        return Err(GsError::Filter {
            message: "unclosed XML elements in filter document".to_owned(),
        });
    }

    root.ok_or_else(|| GsError::Filter {
        message: "empty XML filter document".to_owned(),
    })
}

fn build_node_from_start(e: &quick_xml::events::BytesStart<'_>) -> GsResult<XmlNode> {
    let start_name = e.name();
    let qname: &str = start_name.as_ref();
    let local_name = local_name_str(qname).to_owned();
    let mut attrs = BTreeMap::new();
    for attr_res in e.attributes() {
        let attr = attr_res.map_err(|err| GsError::Filter {
            message: format!("invalid XML attribute: {err}"),
        })?;
        let key: String = AsRef::<str>::as_ref(&attr.key).to_owned();
        let val = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|err| GsError::Filter {
                message: format!("invalid XML attribute value for '{key}': {err}"),
            })?
            .into_owned();
        attrs.insert(key, val);
    }
    Ok(XmlNode {
        local_name,
        attrs,
        text: String::new(),
        children: Vec::new(),
    })
}

struct FesConverter {
    limits: ParserLimits,
    depth: usize,
    nodes: usize,
}

impl FesConverter {
    fn new(limits: ParserLimits) -> Self {
        Self {
            limits,
            depth: 0,
            nodes: 0,
        }
    }

    fn enter(&mut self) -> GsResult<()> {
        self.depth += 1;
        if self.depth > self.limits.max_depth {
            return Err(GsError::Filter {
                message: format!(
                    "XML filter AST depth exceeded maximum allowed depth {}",
                    self.limits.max_depth
                ),
            });
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn bump_node(&mut self) -> GsResult<()> {
        self.nodes += 1;
        if self.nodes > self.limits.max_nodes {
            return Err(GsError::Filter {
                message: format!(
                    "XML filter AST node count exceeded maximum allowed nodes {}",
                    self.limits.max_nodes
                ),
            });
        }
        Ok(())
    }

    fn convert_root(&mut self, root: &XmlNode) -> GsResult<Expr> {
        let expr = if root.local_name.eq_ignore_ascii_case("Filter") {
            if root.children.is_empty() {
                return Err(GsError::Filter {
                    message: "<Filter> element must contain at least one predicate or ID element"
                        .to_owned(),
                });
            }
            // Check if all children are ID filters (FeatureId / GmlObjectId / ResourceId)
            if root.children.iter().all(|c| is_id_element(&c.local_name)) {
                let ids = collect_resource_ids(&root.children)?;
                self.bump_node()?;
                Expr::ResourceId(ids)
            } else if root.children.len() == 1 {
                self.convert_node(&root.children[0])?
            } else {
                // Implicitly AND multiple children inside <Filter>
                let mut acc = self.convert_node(&root.children[0])?;
                for child in &root.children[1..] {
                    let rhs = self.convert_node(child)?;
                    self.bump_node()?;
                    acc = Expr::binary(BinaryOp::And, acc, rhs);
                }
                acc
            }
        } else {
            self.convert_node(root)?
        };
        expr.validate_limits(&self.limits)?;
        Ok(expr)
    }

    fn convert_node(&mut self, node: &XmlNode) -> GsResult<Expr> {
        self.enter()?;
        let res = self.convert_node_inner(node);
        self.leave();
        res
    }

    fn convert_node_inner(&mut self, node: &XmlNode) -> GsResult<Expr> {
        let tag = node.local_name.as_str();
        match tag {
            // Logical operators
            "And" | "Or" => {
                if node.children.len() < 2 {
                    return Err(GsError::Filter {
                        message: format!("<{tag}> requires at least 2 child predicates"),
                    });
                }
                let op = if tag == "And" {
                    BinaryOp::And
                } else {
                    BinaryOp::Or
                };
                let mut acc = self.convert_node(&node.children[0])?;
                for child in &node.children[1..] {
                    let rhs = self.convert_node(child)?;
                    self.bump_node()?;
                    acc = Expr::binary(op, acc, rhs);
                }
                Ok(acc)
            }
            "Not" => {
                if node.children.len() != 1 {
                    return Err(GsError::Filter {
                        message: "<Not> requires exactly 1 child predicate".to_owned(),
                    });
                }
                let inner = self.convert_node(&node.children[0])?;
                self.bump_node()?;
                Ok(Expr::Not(Box::new(inner)))
            }

            // Comparison operators
            "PropertyIsEqualTo"
            | "PropertyIsNotEqualTo"
            | "PropertyIsLessThan"
            | "PropertyIsLessThanOrEqualTo"
            | "PropertyIsGreaterThan"
            | "PropertyIsGreaterThanOrEqualTo" => {
                if node.children.len() != 2 {
                    return Err(GsError::Filter {
                        message: format!("<{tag}> requires exactly 2 operands"),
                    });
                }
                let op = match tag {
                    "PropertyIsEqualTo" => BinaryOp::Eq,
                    "PropertyIsNotEqualTo" => BinaryOp::Neq,
                    "PropertyIsLessThan" => BinaryOp::Lt,
                    "PropertyIsLessThanOrEqualTo" => BinaryOp::Lte,
                    "PropertyIsGreaterThan" => BinaryOp::Gt,
                    "PropertyIsGreaterThanOrEqualTo" => BinaryOp::Gte,
                    _ => unreachable!(),
                };
                let mut left = self.convert_node(&node.children[0])?;
                let mut right = self.convert_node(&node.children[1])?;
                let match_case = node
                    .attr("matchCase")
                    .map(|v| !v.eq_ignore_ascii_case("false"))
                    .unwrap_or(true);
                if !match_case {
                    self.bump_node()?;
                    left = Expr::function("casei", vec![left]);
                    self.bump_node()?;
                    right = Expr::function("casei", vec![right]);
                }
                self.bump_node()?;
                Ok(Expr::binary(op, left, right))
            }

            "PropertyIsLike" => {
                if node.children.len() != 2 {
                    return Err(GsError::Filter {
                        message: "<PropertyIsLike> requires property and literal children"
                            .to_owned(),
                    });
                }
                let expr = self.convert_node(&node.children[0])?;
                let raw_pat = node.children[1].text.clone();
                if raw_pat.len() > self.limits.max_pattern_len {
                    return Err(GsError::Filter {
                        message: format!(
                            "PropertyIsLike pattern length {} exceeds maximum allowed {}",
                            raw_pat.len(),
                            self.limits.max_pattern_len
                        ),
                    });
                }
                let wild_card = single_char_attr(node, "wildCard", '*')?;
                let single_char = single_char_attr(node, "singleChar", '.')?;
                let escape_char = if node.attr("escapeChar").is_some() {
                    single_char_attr(node, "escapeChar", '\\')?
                } else {
                    single_char_attr(node, "escape", '\\')?
                };
                let match_case = node
                    .attr("matchCase")
                    .map(|v| !v.eq_ignore_ascii_case("false"))
                    .unwrap_or(true);

                let canonical_pat =
                    translate_fes_like_pattern(&raw_pat, wild_card, single_char, escape_char);
                self.bump_node()?;
                Ok(Expr::Like {
                    expr: Box::new(expr),
                    pattern: canonical_pat,
                    case_insensitive: !match_case,
                    escape: Some(escape_char),
                })
            }

            "PropertyIsNull" | "PropertyIsNil" => {
                if node.children.len() != 1 {
                    return Err(GsError::Filter {
                        message: format!("<{tag}> requires exactly 1 child"),
                    });
                }
                let expr = self.convert_node(&node.children[0])?;
                self.bump_node()?;
                Ok(Expr::IsNull {
                    expr: Box::new(expr),
                    negated: false,
                })
            }

            "PropertyIsBetween" => {
                let low_node = node
                    .find_child("LowerBoundary")
                    .ok_or_else(|| GsError::Filter {
                        message: "<PropertyIsBetween> missing <LowerBoundary>".to_owned(),
                    })?;
                let high_node =
                    node.find_child("UpperBoundary")
                        .ok_or_else(|| GsError::Filter {
                            message: "<PropertyIsBetween> missing <UpperBoundary>".to_owned(),
                        })?;
                let target_node = node
                    .children
                    .iter()
                    .find(|c| {
                        !c.local_name.eq_ignore_ascii_case("LowerBoundary")
                            && !c.local_name.eq_ignore_ascii_case("UpperBoundary")
                    })
                    .ok_or_else(|| GsError::Filter {
                        message: "<PropertyIsBetween> missing target expression".to_owned(),
                    })?;

                let target = if target_node.local_name.eq_ignore_ascii_case("Expression")
                    && target_node.children.len() == 1
                {
                    self.convert_node(&target_node.children[0])?
                } else {
                    self.convert_node(target_node)?
                };
                let low = self.unwrap_boundary(low_node)?;
                let high = self.unwrap_boundary(high_node)?;
                self.bump_node()?;
                Ok(Expr::Between {
                    expr: Box::new(target),
                    low: Box::new(low),
                    high: Box::new(high),
                    negated: false,
                })
            }

            // ID filters
            "FeatureId" | "GmlObjectId" | "ResourceId" => {
                let ids = collect_resource_ids(std::slice::from_ref(node))?;
                self.bump_node()?;
                Ok(Expr::ResourceId(ids))
            }

            // Spatial operators
            "BBOX" => {
                if node.children.is_empty() || node.children.len() > 2 {
                    return Err(GsError::Filter {
                        message: "<BBOX> requires 1 or 2 children (property + Envelope/Box)"
                            .to_owned(),
                    });
                }
                let (left, env_node) = if node.children.len() == 2 {
                    (self.convert_node(&node.children[0])?, &node.children[1])
                } else {
                    self.bump_node()?;
                    (Expr::Property("geom".to_owned()), &node.children[0])
                };
                let right = self.convert_gml_geometry_or_bbox(env_node)?;
                self.bump_node()?;
                Ok(Expr::Spatial {
                    op: SpatialOp::BBox,
                    left: Box::new(left),
                    right: Box::new(right),
                    distance: None,
                    units: env_node.attr("srsName").map(ToOwned::to_owned),
                })
            }
            "Intersects" | "Contains" | "Within" | "Disjoint" | "Touches" | "Overlaps"
            | "Crosses" | "Equals" => {
                if node.children.len() != 2 {
                    return Err(GsError::Filter {
                        message: format!("<{tag}> requires exactly 2 operands"),
                    });
                }
                let sp = match tag {
                    "Intersects" => SpatialOp::Intersects,
                    "Contains" => SpatialOp::Contains,
                    "Within" => SpatialOp::Within,
                    "Disjoint" => SpatialOp::Disjoint,
                    "Touches" => SpatialOp::Touches,
                    "Overlaps" => SpatialOp::Overlaps,
                    "Crosses" => SpatialOp::Crosses,
                    "Equals" => SpatialOp::Equals,
                    _ => unreachable!(),
                };
                let left = self.convert_spatial_operand(&node.children[0])?;
                let right = self.convert_spatial_operand(&node.children[1])?;
                self.bump_node()?;
                Ok(Expr::Spatial {
                    op: sp,
                    left: Box::new(left),
                    right: Box::new(right),
                    distance: None,
                    units: None,
                })
            }
            "DWithin" | "Beyond" => {
                let dist_node = node.find_child("Distance").ok_or_else(|| GsError::Filter {
                    message: format!("<{tag}> missing <Distance> element"),
                })?;
                let non_dist: Vec<&XmlNode> = node
                    .children
                    .iter()
                    .filter(|c| !c.local_name.eq_ignore_ascii_case("Distance"))
                    .collect();
                if non_dist.len() != 2 {
                    return Err(GsError::Filter {
                        message: format!("<{tag}> requires 2 geometry operands plus <Distance>"),
                    });
                }
                let left = self.convert_spatial_operand(non_dist[0])?;
                let right = self.convert_spatial_operand(non_dist[1])?;
                let distance: f64 =
                    dist_node
                        .trimmed_text()
                        .parse()
                        .map_err(|_| GsError::Filter {
                            message: format!(
                                "invalid numeric <Distance> '{}'",
                                dist_node.trimmed_text()
                            ),
                        })?;
                if !distance.is_finite() {
                    return Err(GsError::Filter {
                        message: "spatial <Distance> must be finite".to_owned(),
                    });
                }
                let units = dist_node
                    .attr("units")
                    .or_else(|| dist_node.attr("uom"))
                    .map(ToOwned::to_owned);
                let sp = if tag == "DWithin" {
                    SpatialOp::DWithin
                } else {
                    SpatialOp::Beyond
                };
                self.bump_node()?;
                Ok(Expr::Spatial {
                    op: sp,
                    left: Box::new(left),
                    right: Box::new(right),
                    distance: Some(distance),
                    units,
                })
            }

            // Temporal operators (FES 2.0)
            "Before" | "After" | "Meets" | "MetBy" | "TOverlaps" | "OverlappedBy" | "Begins"
            | "BegunBy" | "During" | "TContains" | "Ends" | "EndedBy" | "TEquals"
            | "AnyInteracts" | "TDisjoint" => {
                if node.children.len() != 2 {
                    return Err(GsError::Filter {
                        message: format!("<{tag}> requires exactly 2 temporal operands"),
                    });
                }
                let tp = match tag {
                    "Before" => TemporalOp::TBefore,
                    "After" => TemporalOp::TAfter,
                    "Meets" => TemporalOp::TMeets,
                    "MetBy" => TemporalOp::TMetBy,
                    "TOverlaps" => TemporalOp::TOverlaps,
                    "OverlappedBy" => TemporalOp::TOverlappedBy,
                    "Begins" => TemporalOp::TBegins,
                    "BegunBy" => TemporalOp::TBegunBy,
                    "During" => TemporalOp::TDuring,
                    "TContains" => TemporalOp::TContains,
                    "Ends" => TemporalOp::TEnds,
                    "EndedBy" => TemporalOp::TEndedBy,
                    "TEquals" => TemporalOp::TEquals,
                    "AnyInteracts" => TemporalOp::TIntersects,
                    "TDisjoint" => TemporalOp::TDisjoint,
                    _ => unreachable!(),
                };
                let left = self.convert_temporal_operand(&node.children[0])?;
                let right = self.convert_temporal_operand(&node.children[1])?;
                self.bump_node()?;
                Ok(Expr::Temporal {
                    op: tp,
                    left: Box::new(left),
                    right: Box::new(right),
                })
            }

            // Arithmetic operators
            "Add" | "Sub" | "Mul" | "Div" => {
                if node.children.len() != 2 {
                    return Err(GsError::Filter {
                        message: format!("<{tag}> requires exactly 2 operands"),
                    });
                }
                let op = match tag {
                    "Add" => BinaryOp::Add,
                    "Sub" => BinaryOp::Sub,
                    "Mul" => BinaryOp::Mul,
                    "Div" => BinaryOp::Div,
                    _ => unreachable!(),
                };
                let left = self.convert_node(&node.children[0])?;
                let right = self.convert_node(&node.children[1])?;
                self.bump_node()?;
                Ok(Expr::binary(op, left, right))
            }

            // Property / ValueReference
            "PropertyName" | "ValueReference" => {
                let name = node.trimmed_text();
                if name.is_empty() {
                    return Err(GsError::Filter {
                        message: format!("<{tag}> must not be empty"),
                    });
                }
                self.bump_node()?;
                Ok(Expr::Property(name.to_owned()))
            }

            // Literal
            "Literal" => {
                if node.children.len() == 1 {
                    let child = &node.children[0];
                    if is_gml_geom_tag(&child.local_name) {
                        return self.convert_gml_geometry_or_bbox(child);
                    }
                    if is_gml_time_tag(&child.local_name) {
                        return self.convert_gml_temporal(child);
                    }
                }
                self.bump_node()?;
                Ok(Expr::Literal(parse_xml_literal_text(&node.text)))
            }

            // Function
            "Function" => {
                let name = node
                    .attr("name")
                    .ok_or_else(|| GsError::Filter {
                        message: "<Function> missing required 'name' attribute".to_owned(),
                    })?
                    .to_owned();
                let mut args = Vec::with_capacity(node.children.len());
                for child in &node.children {
                    args.push(self.convert_node(child)?);
                }
                self.bump_node()?;
                Ok(Expr::Function { name, args })
            }

            // Direct GML geometry or temporal element
            other if is_gml_geom_tag(other) => self.convert_gml_geometry_or_bbox(node),
            other if is_gml_time_tag(other) => self.convert_gml_temporal(node),

            other => Err(GsError::Filter {
                message: format!("unsupported OGC Filter XML element <{other}>"),
            }),
        }
    }

    fn unwrap_boundary(&mut self, boundary: &XmlNode) -> GsResult<Expr> {
        if boundary.children.len() == 1 {
            self.convert_node(&boundary.children[0])
        } else if boundary.children.is_empty() && !boundary.trimmed_text().is_empty() {
            self.bump_node()?;
            Ok(Expr::Literal(parse_xml_literal_text(&boundary.text)))
        } else {
            Err(GsError::Filter {
                message: format!("<{}> must contain an expression", boundary.local_name),
            })
        }
    }

    fn convert_spatial_operand(&mut self, node: &XmlNode) -> GsResult<Expr> {
        if is_gml_geom_tag(&node.local_name) {
            self.convert_gml_geometry_or_bbox(node)
        } else {
            self.convert_node(node)
        }
    }

    fn convert_temporal_operand(&mut self, node: &XmlNode) -> GsResult<Expr> {
        if is_gml_time_tag(&node.local_name) {
            self.convert_gml_temporal(node)
        } else {
            self.convert_node(node)
        }
    }

    fn convert_gml_temporal(&mut self, node: &XmlNode) -> GsResult<Expr> {
        match node.local_name.as_str() {
            "TimeInstant" => {
                let pos = node
                    .find_child("timePosition")
                    .ok_or_else(|| GsError::Filter {
                        message: "<TimeInstant> missing <timePosition>".to_owned(),
                    })?;
                let txt = pos.trimmed_text();
                self.bump_node()?;
                if let Ok(d) = parse_date_literal(txt) {
                    Ok(Expr::Literal(Literal::Date(d)))
                } else {
                    Ok(Expr::Literal(Literal::Timestamp(parse_timestamp_literal(
                        txt,
                    )?)))
                }
            }
            "TimePeriod" => {
                let start_str = extract_time_period_bound(node, true)?;
                let end_str = extract_time_period_bound(node, false)?;
                let start = match start_str.as_deref() {
                    Some(s) => parse_interval_bound(s, false)?,
                    None => None,
                };
                let end = match end_str.as_deref() {
                    Some(s) => parse_interval_bound(s, true)?,
                    None => None,
                };
                self.bump_node()?;
                Ok(Expr::Literal(make_interval(start, end)?))
            }
            other => Err(GsError::Filter {
                message: format!("unsupported GML temporal element <{other}>"),
            }),
        }
    }

    fn convert_gml_geometry_or_bbox(&mut self, node: &XmlNode) -> GsResult<Expr> {
        self.bump_node()?;
        match node.local_name.as_str() {
            "Envelope" | "Box" => Ok(Expr::Literal(Literal::BBox(parse_gml_envelope(node)?))),
            _ => Ok(Expr::Literal(Literal::Geometry(parse_gml_geometry(node)?))),
        }
    }
}

fn is_id_element(name: &str) -> bool {
    matches!(name, "FeatureId" | "GmlObjectId" | "ResourceId")
}

fn collect_resource_ids(nodes: &[XmlNode]) -> GsResult<Vec<String>> {
    let mut ids = Vec::with_capacity(nodes.len());
    for n in nodes {
        let id = match n.local_name.as_str() {
            "FeatureId" => n.attr("fid"),
            "GmlObjectId" => n.attr("id"),
            "ResourceId" => n.attr("rid"),
            _ => None,
        }
        .ok_or_else(|| GsError::Filter {
            message: format!("<{}> missing ID attribute", n.local_name),
        })?;
        ids.push(id.to_owned());
    }
    Ok(ids)
}

fn single_char_attr(node: &XmlNode, attr_name: &str, default: char) -> GsResult<char> {
    let Some(val) = node.attr(attr_name) else {
        return Ok(default);
    };
    let mut chars = val.chars();
    let Some(ch) = chars.next() else {
        return Err(GsError::Filter {
            message: format!("XML attribute '{attr_name}' must not be empty"),
        });
    };
    if chars.next().is_some() {
        return Err(GsError::Filter {
            message: format!("XML attribute '{attr_name}' must be a single character, got '{val}'"),
        });
    }
    Ok(ch)
}

fn translate_fes_like_pattern(
    raw: &str,
    wild_card: char,
    single_char: char,
    escape_char: char,
) -> String {
    if wild_card == '%' && single_char == '_' {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == escape_char {
            if let Some(next) = chars.next() {
                if next == '%' || next == '_' || next == escape_char {
                    out.push(escape_char);
                }
                out.push(next);
            } else {
                out.push(escape_char);
            }
        } else if ch == wild_card {
            out.push('%');
        } else if ch == single_char {
            out.push('_');
        } else if ch == '%' || ch == '_' {
            out.push(escape_char);
            out.push(ch);
        } else {
            out.push(ch);
        }
    }
    out
}

fn parse_xml_literal_text(raw: &str) -> Literal {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Literal::String(raw.to_owned());
    }
    if trimmed.eq_ignore_ascii_case("true") {
        return Literal::Bool(true);
    }
    if trimmed.eq_ignore_ascii_case("false") {
        return Literal::Bool(false);
    }
    // Only coerce clean integers without leading zeros (e.g. keep "00123" as string!)
    let digits_part = trimmed.strip_prefix('-').unwrap_or(trimmed);
    let clean_int_form =
        digits_part == "0" || (!digits_part.is_empty() && !digits_part.starts_with('0'));
    if clean_int_form {
        if let Ok(i) = trimmed.parse::<i64>() {
            return Literal::Int(i);
        }
    }
    if (trimmed.contains(['.', 'e', 'E']) && !trimmed.starts_with('0'))
        || trimmed.starts_with("0.")
        || trimmed.starts_with("-0.")
    {
        if let Ok(f) = trimmed.parse::<f64>() {
            if f.is_finite() {
                return Literal::Float(f);
            }
        }
    }
    Literal::String(raw.to_owned())
}

fn is_gml_geom_tag(name: &str) -> bool {
    matches!(
        name,
        "Envelope"
            | "Box"
            | "Point"
            | "LineString"
            | "Polygon"
            | "LinearRing"
            | "MultiPoint"
            | "MultiLineString"
            | "MultiCurve"
            | "MultiPolygon"
            | "MultiSurface"
            | "GeometryCollection"
            | "MultiGeometry"
    )
}

fn is_gml_time_tag(name: &str) -> bool {
    matches!(name, "TimeInstant" | "TimePeriod")
}

fn extract_time_period_bound(node: &XmlNode, is_begin: bool) -> GsResult<Option<String>> {
    let pos_name = if is_begin {
        "beginPosition"
    } else {
        "endPosition"
    };
    if let Some(pos) = node.find_child(pos_name) {
        if pos.attr("indeterminatePosition").is_some() && pos.trimmed_text().is_empty() {
            return Ok(None);
        }
        let txt = pos.trimmed_text();
        if txt.is_empty() {
            return Ok(None);
        }
        return Ok(Some(txt.to_owned()));
    }
    let wrapper_name = if is_begin { "begin" } else { "end" };
    if let Some(w) = node.find_child(wrapper_name) {
        if let Some(inst) = w.find_child("TimeInstant") {
            if let Some(pos) = inst.find_child("timePosition") {
                let txt = pos.trimmed_text();
                if !txt.is_empty() {
                    return Ok(Some(txt.to_owned()));
                }
            }
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// GML 2 / 3.1 / 3.2 Geometry Decoding
// ---------------------------------------------------------------------------

fn parse_f64_list(raw: &str) -> GsResult<Vec<f64>> {
    raw.split_whitespace()
        .map(|tok| {
            tok.parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| GsError::Filter {
                    message: format!("invalid GML coordinate number '{tok}'"),
                })
        })
        .collect()
}

fn parse_gml_coordinates_attr(node: &XmlNode) -> GsResult<Vec<Coord<f64>>> {
    let cs = node.attr("cs").unwrap_or(",");
    let ts = node.attr("ts").unwrap_or(" ");
    let txt = node.trimmed_text();
    let mut coords = Vec::new();
    let tuples: Vec<&str> = if ts == " " {
        txt.split_whitespace().collect()
    } else {
        txt.split(ts)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect()
    };
    for tuple in tuples {
        let parts: Vec<&str> = tuple.split(cs).collect();
        if parts.len() < 2 {
            return Err(GsError::Filter {
                message: format!("GML <coordinates> tuple '{tuple}' must have at least x,y"),
            });
        }
        let x: f64 = parts[0].trim().parse().map_err(|_| GsError::Filter {
            message: format!("invalid GML x coordinate '{}'", parts[0]),
        })?;
        let y: f64 = parts[1].trim().parse().map_err(|_| GsError::Filter {
            message: format!("invalid GML y coordinate '{}'", parts[1]),
        })?;
        if !x.is_finite() || !y.is_finite() {
            return Err(GsError::Filter {
                message: "GML coordinates must be finite".to_owned(),
            });
        }
        coords.push(Coord { x, y });
    }
    Ok(coords)
}

fn parse_gml_pos_list(node: &XmlNode) -> GsResult<Vec<Coord<f64>>> {
    let dim: usize = node
        .attr("srsDimension")
        .and_then(|s| s.parse().ok())
        .unwrap_or(2);
    if dim < 2 {
        return Err(GsError::Filter {
            message: format!("invalid GML srsDimension {dim}"),
        });
    }
    let nums = parse_f64_list(node.trimmed_text())?;
    if nums.len() % dim != 0 {
        return Err(GsError::Filter {
            message: format!(
                "GML <posList> has {} numbers, not divisible by dimension {dim}",
                nums.len()
            ),
        });
    }
    Ok(nums
        .chunks_exact(dim)
        .map(|c| Coord { x: c[0], y: c[1] })
        .collect())
}

fn parse_gml_coord_children(node: &XmlNode) -> GsResult<Vec<Coord<f64>>> {
    let mut out = Vec::new();
    for c in &node.children {
        if c.local_name == "coord" {
            let x: f64 = c
                .find_child("X")
                .ok_or_else(|| GsError::Filter {
                    message: "GML <coord> missing <X>".to_owned(),
                })?
                .trimmed_text()
                .parse()
                .map_err(|_| GsError::Filter {
                    message: "invalid GML <coord><X>".to_owned(),
                })?;
            let y: f64 = c
                .find_child("Y")
                .ok_or_else(|| GsError::Filter {
                    message: "GML <coord> missing <Y>".to_owned(),
                })?
                .trimmed_text()
                .parse()
                .map_err(|_| GsError::Filter {
                    message: "invalid GML <coord><Y>".to_owned(),
                })?;
            out.push(Coord { x, y });
        }
    }
    Ok(out)
}

fn parse_gml_envelope(node: &XmlNode) -> GsResult<BBox2D> {
    if let (Some(lower), Some(upper)) = (
        node.find_child("lowerCorner"),
        node.find_child("upperCorner"),
    ) {
        let lo = parse_f64_list(lower.trimmed_text())?;
        let hi = parse_f64_list(upper.trimmed_text())?;
        if lo.len() < 2 || hi.len() < 2 {
            return Err(GsError::Filter {
                message: "GML Envelope corners require at least 2 coordinates".to_owned(),
            });
        }
        return BBox2D::new(lo[0], lo[1], hi[0], hi[1]).ok_or_else(|| GsError::Filter {
            message: format!(
                "invalid GML Envelope bounds ({}, {}, {}, {})",
                lo[0], lo[1], hi[0], hi[1]
            ),
        });
    }
    if let Some(coords_node) = node.find_child("coordinates") {
        let coords = parse_gml_coordinates_attr(coords_node)?;
        if coords.len() < 2 {
            return Err(GsError::Filter {
                message: "GML Box <coordinates> requires 2 corners".to_owned(),
            });
        }
        return BBox2D::new(coords[0].x, coords[0].y, coords[1].x, coords[1].y).ok_or_else(|| {
            GsError::Filter {
                message: "invalid GML Box bounds".to_owned(),
            }
        });
    }
    let coord_nodes = parse_gml_coord_children(node)?;
    if coord_nodes.len() >= 2 {
        return BBox2D::new(
            coord_nodes[0].x,
            coord_nodes[0].y,
            coord_nodes[1].x,
            coord_nodes[1].y,
        )
        .ok_or_else(|| GsError::Filter {
            message: "invalid GML Box <coord> bounds".to_owned(),
        });
    }
    Err(GsError::Filter {
        message: format!("cannot parse GML <{}> bounds", node.local_name),
    })
}

fn parse_gml_coord_sequence(node: &XmlNode) -> GsResult<Vec<Coord<f64>>> {
    if let Some(pl) = node.find_child("posList") {
        return parse_gml_pos_list(pl);
    }
    if let Some(cn) = node.find_child("coordinates") {
        return parse_gml_coordinates_attr(cn);
    }
    let pos_nodes: Vec<&XmlNode> = node
        .children
        .iter()
        .filter(|c| c.local_name == "pos")
        .collect();
    if !pos_nodes.is_empty() {
        let mut out = Vec::with_capacity(pos_nodes.len());
        for p in pos_nodes {
            let nums = parse_f64_list(p.trimmed_text())?;
            if nums.len() < 2 {
                return Err(GsError::Filter {
                    message: "GML <pos> requires at least 2 numbers".to_owned(),
                });
            }
            out.push(Coord {
                x: nums[0],
                y: nums[1],
            });
        }
        return Ok(out);
    }
    let coord_nodes = parse_gml_coord_children(node)?;
    if !coord_nodes.is_empty() {
        return Ok(coord_nodes);
    }
    Err(GsError::Filter {
        message: format!("GML <{}> contains no coordinate sequence", node.local_name),
    })
}

fn parse_gml_ring(wrapper: &XmlNode) -> GsResult<LineString<f64>> {
    let ring = wrapper
        .find_child("LinearRing")
        .ok_or_else(|| GsError::Filter {
            message: format!("GML <{}> missing <LinearRing>", wrapper.local_name),
        })?;
    Ok(LineString::from(parse_gml_coord_sequence(ring)?))
}

fn parse_gml_polygon(node: &XmlNode) -> GsResult<Polygon<f64>> {
    let ext_wrap = node
        .find_child("exterior")
        .or_else(|| node.find_child("outerBoundaryIs"))
        .ok_or_else(|| GsError::Filter {
            message: "GML <Polygon> missing <exterior> or <outerBoundaryIs>".to_owned(),
        })?;
    let exterior = parse_gml_ring(ext_wrap)?;
    let mut interiors = Vec::new();
    for child in &node.children {
        if child.local_name == "interior" || child.local_name == "innerBoundaryIs" {
            interiors.push(parse_gml_ring(child)?);
        }
    }
    Ok(Polygon::new(exterior, interiors))
}

fn parse_gml_geometry(node: &XmlNode) -> GsResult<Geometry<f64>> {
    match node.local_name.as_str() {
        "Point" => {
            let coords = parse_gml_coord_sequence(node)?;
            let first = coords.first().copied().ok_or_else(|| GsError::Filter {
                message: "GML <Point> has no coordinates".to_owned(),
            })?;
            Ok(Geometry::Point(Point(first)))
        }
        "LineString" | "LinearRing" => Ok(Geometry::LineString(LineString::from(
            parse_gml_coord_sequence(node)?,
        ))),
        "Polygon" => Ok(Geometry::Polygon(parse_gml_polygon(node)?)),
        "MultiPoint" => {
            let mut pts = Vec::new();
            for member in &node.children {
                if let Some(pt_node) = member.find_child("Point") {
                    if let Geometry::Point(p) = parse_gml_geometry(pt_node)? {
                        pts.push(p);
                    }
                } else if member.local_name == "Point" {
                    if let Geometry::Point(p) = parse_gml_geometry(member)? {
                        pts.push(p);
                    }
                }
            }
            Ok(Geometry::MultiPoint(MultiPoint::new(pts)))
        }
        "MultiLineString" | "MultiCurve" => {
            let mut lines = Vec::new();
            for member in &node.children {
                if let Some(ls_node) = member.find_child("LineString") {
                    lines.push(LineString::from(parse_gml_coord_sequence(ls_node)?));
                } else if member.local_name == "LineString" {
                    lines.push(LineString::from(parse_gml_coord_sequence(member)?));
                }
            }
            Ok(Geometry::MultiLineString(MultiLineString::new(lines)))
        }
        "MultiPolygon" | "MultiSurface" => {
            let mut polys = Vec::new();
            for member in &node.children {
                if let Some(poly_node) = member.find_child("Polygon") {
                    polys.push(parse_gml_polygon(poly_node)?);
                } else if member.local_name == "Polygon" {
                    polys.push(parse_gml_polygon(member)?);
                }
            }
            Ok(Geometry::MultiPolygon(MultiPolygon::new(polys)))
        }
        "GeometryCollection" | "MultiGeometry" => {
            let mut geoms = Vec::new();
            for member in &node.children {
                for g_node in &member.children {
                    if is_gml_geom_tag(&g_node.local_name) {
                        geoms.push(parse_gml_geometry(g_node)?);
                    }
                }
            }
            Ok(Geometry::GeometryCollection(GeometryCollection::new_from(
                geoms,
            )))
        }
        "Envelope" | "Box" => {
            let bbox = parse_gml_envelope(node)?;
            Ok(Geometry::Polygon(crate::geom::bbox_to_polygon(bbox)))
        }
        other => Err(GsError::Filter {
            message: format!("unsupported GML geometry <{other}>"),
        }),
    }
}

/// Parse an OGC Filter 1.0, Filter 1.1, or FES 2.0 XML document into an [`Expr`].
pub fn parse_fes_xml(
    input: &str,
    _dialect: FilterDialect,
    limits: &ParserLimits,
) -> GsResult<Expr> {
    let root = parse_xml_tree(input, limits)?;
    let mut converter = FesConverter::new(*limits);
    converter.convert_root(&root)
}
