//! Case-insensitive OGC KVP query parser, multi-value parameters, ENV / FORMAT_OPTIONS,
//! dimension parsing, and CQL/FES filter delegation (`OWS-02`, `OWS-13`, `WMS-04`, `WMS-17`).

use gs_cql2::{BinaryOp, Expr, FilterDialect, FilterEngine, Literal, SpatialOp};
use gs_kernel::{BBox2D, GsError, GsResult, Iso8601Temporal};
use gs_store_api::{DimensionSlice, DimensionValue};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// Parsed KVP query parameters preserving both single-value (last/first normalized)
/// and repeated multi-value keys (e.g. WCS 2.0 `SUBSET=...&SUBSET=...`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedKvp {
    /// Uppercase-keyed single values (for `OwsRequest::kvp`).
    pub single: BTreeMap<String, String>,
    /// Uppercase-keyed repeated values in wire order.
    pub multi: BTreeMap<String, Vec<String>>,
}

impl ParsedKvp {
    /// Parse a raw URL query string (`a=1&B=2&subset=x(0,1)&subset=y(0,1)`).
    #[must_use]
    pub fn from_query(query: Option<&str>) -> Self {
        let mut out = Self::default();
        let Some(raw) = query else {
            return out;
        };
        if raw.is_empty() {
            return out;
        }
        for (k, v) in url::form_urlencoded::parse(raw.as_bytes()) {
            let key = k.trim().to_ascii_uppercase();
            if key.is_empty() {
                continue;
            }
            let val = v.into_owned();
            out.single.insert(key.clone(), val.clone());
            out.multi.entry(key).or_default().push(val);
        }
        out
    }

    /// Look up a parameter case-insensitively.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.single
            .get(&key.to_ascii_uppercase())
            .map(String::as_str)
    }

    /// Look up all repeated values for `key` case-insensitively.
    #[must_use]
    pub fn get_all(&self, key: &str) -> &[String] {
        self.multi
            .get(&key.to_ascii_uppercase())
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

/// Parse GeoServer-compatible `ENV=k1:v1;k2:v2` into typed JSON values (`OWS-13`, `WMS-04`).
#[must_use]
pub fn parse_env_param(raw: &str) -> HashMap<String, Value> {
    let mut map = HashMap::new();
    for pair in split_escaped(raw, ';') {
        let trimmed = pair.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = split_once_escaped(trimmed, ':') {
            let key = k.trim().to_owned();
            if key.is_empty() {
                continue;
            }
            let val_s = unescape_kv(v.trim());
            let typed = if val_s.eq_ignore_ascii_case("true") {
                Value::Bool(true)
            } else if val_s.eq_ignore_ascii_case("false") {
                Value::Bool(false)
            } else if let Ok(i) = val_s.parse::<i64>() {
                Value::from(i)
            } else if let Ok(f) = val_s.parse::<f64>() {
                serde_json::Number::from_f64(f).map_or_else(|| Value::String(val_s), Value::Number)
            } else {
                Value::String(val_s)
            };
            map.insert(key, typed);
        }
    }
    map
}

/// Parse `FORMAT_OPTIONS=dpi:180;antialias:full` or `VIEWPARAMS=a:1;b:2` into lowercase-keyed map.
#[must_use]
pub fn parse_semicolon_kv(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in split_escaped(raw, ';') {
        let trimmed = pair.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = split_once_escaped(trimmed, ':') {
            let key = unescape_kv(k.trim()).to_ascii_lowercase();
            if !key.is_empty() {
                map.insert(key, unescape_kv(v.trim()));
            }
        }
    }
    map
}

/// Parse WMS/WMTS dimension parameters (`TIME`, `ELEVATION`, `DIM_*`) into a [`DimensionSlice`] (`WMS-17`).
pub fn parse_dimensions(kvp: &BTreeMap<String, String>) -> GsResult<DimensionSlice> {
    let mut slice = DimensionSlice::default();
    if let Some(time_raw) = kvp
        .get("TIME")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        // Support comma-separated list (pick first entry for single-frame slice) or interval/instant
        let first = time_raw.split(',').next().unwrap_or(time_raw).trim();
        if !first.eq_ignore_ascii_case("current") && !first.eq_ignore_ascii_case("default") {
            let parsed = Iso8601Temporal::parse(first).map_err(|_| {
                GsError::invalid_param("TIME", format!("invalid ISO 8601 TIME value '{time_raw}'"))
            })?;
            slice.time = Some(match parsed {
                Iso8601Temporal::Instant(dt) => DimensionValue::Instant(dt),
                Iso8601Temporal::Interval { start, end } => {
                    DimensionValue::TimeRange { start, end }
                }
                Iso8601Temporal::Periodic { start, end, .. } => DimensionValue::TimeRange {
                    start: Some(start),
                    end: Some(end),
                },
            });
        }
    }

    if let Some(elev_raw) = kvp
        .get("ELEVATION")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        let first = elev_raw.split(',').next().unwrap_or(elev_raw).trim();
        if !first.eq_ignore_ascii_case("default") {
            slice.elevation = Some(parse_numeric_dimension("ELEVATION", first)?);
        }
    }

    for (k, v) in kvp {
        if let Some(dim_name) = k.strip_prefix("DIM_") {
            let trimmed = v.trim();
            if trimmed.is_empty() || dim_name.is_empty() {
                continue;
            }
            let val = if let Ok(num) = parse_numeric_dimension(k, trimmed) {
                num
            } else {
                DimensionValue::Text(trimmed.to_owned())
            };
            slice.custom.insert(dim_name.to_ascii_lowercase(), val);
        }
    }
    Ok(slice)
}

fn parse_numeric_dimension(locator: &str, raw: &str) -> GsResult<DimensionValue> {
    if let Some((a, b)) = raw.split_once('/') {
        let min = if a.trim().is_empty() || a.trim() == ".." {
            None
        } else {
            Some(a.trim().parse::<f64>().map_err(|_| {
                GsError::invalid_param(locator, format!("invalid numeric bound '{a}'"))
            })?)
        };
        let max = if b.trim().is_empty() || b.trim() == ".." {
            None
        } else {
            // Handle optional `/resolution` 3rd token
            let b_part = b.split('/').next().unwrap_or(b).trim();
            Some(b_part.parse::<f64>().map_err(|_| {
                GsError::invalid_param(locator, format!("invalid numeric bound '{b_part}'"))
            })?)
        };
        if min.is_none() && max.is_none() {
            return Err(GsError::invalid_param(
                locator,
                format!("unbounded numeric range '{raw}'"),
            ));
        }
        return Ok(DimensionValue::NumberRange { min, max });
    }
    let val = raw.parse::<f64>().map_err(|_| {
        GsError::invalid_param(locator, format!("invalid numeric dimension value '{raw}'"))
    })?;
    Ok(DimensionValue::Number(val))
}

/// Parse a CQL/ECQL or OGC FES XML filter using the configured [`FilterEngine`],
/// falling back to a clean-room built-in parser when no external engine is wired.
pub fn parse_filter_expr(
    engine: Option<&dyn FilterEngine>,
    dialect: FilterDialect,
    raw: &str,
) -> GsResult<Expr> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(GsError::Filter {
            message: "empty filter expression".to_owned(),
        });
    }
    if let Some(fe) = engine {
        return fe.parse(dialect, trimmed);
    }
    match dialect {
        FilterDialect::Fes10Xml | FilterDialect::Fes11Xml | FilterDialect::Fes20Xml => {
            parse_basic_fes_xml(trimmed)
        }
        _ => parse_basic_cql(trimmed),
    }
}

/// Split a `CQL_FILTER` KVP parameter by `;` (one filter per layer in WMS `LAYERS=a,b`).
#[must_use]
pub fn split_layer_cql_filters(raw: &str) -> Vec<Option<String>> {
    split_escaped(raw, ';')
        .into_iter()
        .map(|part| {
            let t = part.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("INCLUDE") {
                None
            } else {
                Some(t.to_owned())
            }
        })
        .collect()
}

/// Parse a minimal subset of CQL/ECQL expressions (`=`, `<>`, `!=`, `<`, `<=`, `>`, `>=`, `LIKE`,
/// `IS NULL`, `IS NOT NULL`, `IN (...)`, `AND`, `OR`, `NOT`, `BBOX(...)`) as a clean-room fallback.
fn parse_basic_cql(input: &str) -> GsResult<Expr> {
    let s = strip_outer_parens(input.trim());
    if s.eq_ignore_ascii_case("INCLUDE") || s.eq_ignore_ascii_case("TRUE") {
        return Ok(Expr::Literal(Literal::Bool(true)));
    }
    if s.eq_ignore_ascii_case("EXCLUDE") || s.eq_ignore_ascii_case("FALSE") {
        return Ok(Expr::Literal(Literal::Bool(false)));
    }
    if let Some((lhs, rhs)) = split_top_level_keyword(s, "OR") {
        return Ok(parse_basic_cql(lhs)?.or(parse_basic_cql(rhs)?));
    }
    if let Some((lhs, rhs)) = split_top_level_keyword(s, "AND") {
        return Ok(parse_basic_cql(lhs)?.and(parse_basic_cql(rhs)?));
    }
    if let Some(rest) = strip_leading_keyword(s, "NOT") {
        return Ok(parse_basic_cql(rest)?.negate());
    }
    // BBOX(geom, minx, miny, maxx, maxy)
    let upper = s.to_ascii_uppercase();
    if upper.starts_with("BBOX(") && s.ends_with(')') {
        let inner = &s[5..s.len() - 1];
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() >= 5 {
            let min_x = parts[1].parse::<f64>().map_err(|_| GsError::Filter {
                message: format!("invalid BBOX min_x '{}'", parts[1]),
            })?;
            let min_y = parts[2].parse::<f64>().map_err(|_| GsError::Filter {
                message: format!("invalid BBOX min_y '{}'", parts[2]),
            })?;
            let max_x = parts[3].parse::<f64>().map_err(|_| GsError::Filter {
                message: format!("invalid BBOX max_x '{}'", parts[3]),
            })?;
            let max_y = parts[4].parse::<f64>().map_err(|_| GsError::Filter {
                message: format!("invalid BBOX max_y '{}'", parts[4]),
            })?;
            let bbox = BBox2D::new(min_x, min_y, max_x, max_y).ok_or_else(|| GsError::Filter {
                message: "invalid BBOX bounds in CQL filter".to_owned(),
            })?;
            return Ok(Expr::Spatial {
                op: SpatialOp::BBox,
                left: Box::new(Expr::Property(parts[0].trim_matches('"').to_owned())),
                right: Box::new(Expr::Literal(Literal::BBox(bbox))),
                distance: None,
                units: None,
            });
        }
    }
    // IS NOT NULL / IS NULL
    if let Some((lhs, _)) = split_top_level_keyword(s, "IS NOT NULL") {
        return Ok(Expr::IsNull {
            expr: Box::new(Expr::Property(lhs.trim().trim_matches('"').to_owned())),
            negated: true,
        });
    }
    if let Some((lhs, _)) = split_top_level_keyword(s, "IS NULL") {
        return Ok(Expr::IsNull {
            expr: Box::new(Expr::Property(lhs.trim().trim_matches('"').to_owned())),
            negated: false,
        });
    }
    // LIKE / ILIKE
    if let Some((lhs, rhs)) = split_top_level_keyword(s, "ILIKE") {
        return Ok(Expr::Like {
            expr: Box::new(Expr::Property(lhs.trim().trim_matches('"').to_owned())),
            pattern: unquote_cql_string(rhs.trim()),
            case_insensitive: true,
            escape: Some('\\'),
        });
    }
    if let Some((lhs, rhs)) = split_top_level_keyword(s, "LIKE") {
        return Ok(Expr::Like {
            expr: Box::new(Expr::Property(lhs.trim().trim_matches('"').to_owned())),
            pattern: unquote_cql_string(rhs.trim()),
            case_insensitive: false,
            escape: Some('\\'),
        });
    }
    // IN (...)
    if let Some((lhs, rhs)) = split_top_level_keyword(s, "IN") {
        let inner = strip_outer_parens(rhs.trim());
        let items = inner
            .split(',')
            .map(|p| Expr::Literal(parse_cql_literal(p.trim())))
            .collect();
        return Ok(Expr::InList {
            expr: Box::new(Expr::Property(lhs.trim().trim_matches('"').to_owned())),
            items,
            negated: false,
        });
    }
    // Binary comparisons
    for (tok, op) in [
        ("<=", BinaryOp::Lte),
        (">=", BinaryOp::Gte),
        ("<>", BinaryOp::Neq),
        ("!=", BinaryOp::Neq),
        ("=", BinaryOp::Eq),
        ("<", BinaryOp::Lt),
        (">", BinaryOp::Gt),
    ] {
        if let Some((lhs, rhs)) = split_top_level_op(s, tok) {
            return Ok(Expr::Binary {
                op,
                left: Box::new(Expr::Property(lhs.trim().trim_matches('"').to_owned())),
                right: Box::new(Expr::Literal(parse_cql_literal(rhs.trim()))),
            });
        }
    }
    Err(GsError::Filter {
        message: format!("unsupported CQL filter expression '{input}'"),
    })
}

/// Clean-room minimal FES 1.1 / 2.0 XML filter parser fallback (no external entities).
pub fn parse_basic_fes_xml(xml: &str) -> GsResult<Expr> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut exprs: Vec<Expr> = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut current_prop: Option<String> = None;
    let mut current_lit: Option<String> = None;
    let mut current_op: Option<BinaryOp> = None;
    let mut resource_ids: Vec<String> = Vec::new();
    let mut bbox_lower: Option<String> = None;
    let mut bbox_upper: Option<String> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let local = e.local_name().into_inner().to_owned();
                match local.as_str() {
                    "PropertyIsEqualTo" => current_op = Some(BinaryOp::Eq),
                    "PropertyIsNotEqualTo" => current_op = Some(BinaryOp::Neq),
                    "PropertyIsLessThan" => current_op = Some(BinaryOp::Lt),
                    "PropertyIsLessThanOrEqualTo" => current_op = Some(BinaryOp::Lte),
                    "PropertyIsGreaterThan" => current_op = Some(BinaryOp::Gt),
                    "PropertyIsGreaterThanOrEqualTo" => current_op = Some(BinaryOp::Gte),
                    "ResourceId" | "FeatureId" | "GmlObjectId" => {
                        for attr in e.attributes().flatten() {
                            let k = attr.key.local_name().into_inner();
                            if k == "rid" || k == "fid" || k == "id" {
                                if let Ok(v) =
                                    attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                {
                                    resource_ids.push(v.into_owned());
                                }
                            }
                        }
                    }
                    _ => {}
                }
                stack.push(local);
            }
            Ok(Event::Empty(e)) => {
                let local = e.local_name().into_inner();
                if matches!(local, "ResourceId" | "FeatureId" | "GmlObjectId") {
                    for attr in e.attributes().flatten() {
                        let k = attr.key.local_name().into_inner();
                        if k == "rid" || k == "fid" || k == "id" {
                            if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            {
                                resource_ids.push(v.into_owned());
                            }
                        }
                    }
                }
            }
            Ok(Event::Text(t)) => {
                let txt = t.xml10_content().trim().to_owned();
                if txt.is_empty() {
                    continue;
                }
                if let Some(top) = stack.last().map(String::as_str) {
                    match top {
                        "ValueReference" | "PropertyName" => current_prop = Some(txt),
                        "Literal" => current_lit = Some(txt),
                        "lowerCorner" => bbox_lower = Some(txt),
                        "upperCorner" => bbox_upper = Some(txt),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(e)) => {
                let local = e.local_name().into_inner();
                stack.pop();
                match local {
                    "PropertyIsEqualTo"
                    | "PropertyIsNotEqualTo"
                    | "PropertyIsLessThan"
                    | "PropertyIsLessThanOrEqualTo"
                    | "PropertyIsGreaterThan"
                    | "PropertyIsGreaterThanOrEqualTo" => {
                        if let (Some(op), Some(prop), Some(lit)) =
                            (current_op.take(), current_prop.take(), current_lit.take())
                        {
                            exprs.push(Expr::Binary {
                                op,
                                left: Box::new(Expr::Property(prop)),
                                right: Box::new(Expr::Literal(parse_unquoted_literal(&lit))),
                            });
                        }
                    }
                    "BBOX" => {
                        if let (Some(lo), Some(hi)) = (bbox_lower.take(), bbox_upper.take()) {
                            let lo_v: Vec<f64> = lo
                                .split_whitespace()
                                .filter_map(|p| p.parse().ok())
                                .collect();
                            let hi_v: Vec<f64> = hi
                                .split_whitespace()
                                .filter_map(|p| p.parse().ok())
                                .collect();
                            if lo_v.len() >= 2 && hi_v.len() >= 2 {
                                if let Some(bbox) = BBox2D::new(lo_v[0], lo_v[1], hi_v[0], hi_v[1])
                                {
                                    let geom_prop =
                                        current_prop.take().unwrap_or_else(|| "geom".to_owned());
                                    exprs.push(Expr::Spatial {
                                        op: SpatialOp::BBox,
                                        left: Box::new(Expr::Property(geom_prop)),
                                        right: Box::new(Expr::Literal(Literal::BBox(bbox))),
                                        distance: None,
                                        units: None,
                                    });
                                }
                            }
                        }
                    }
                    "Or" => {
                        if exprs.len() >= 2 {
                            if let (Some(right), Some(left)) = (exprs.pop(), exprs.pop()) {
                                exprs.push(left.or(right));
                            }
                        }
                    }
                    "And" => {
                        if exprs.len() >= 2 {
                            if let (Some(right), Some(left)) = (exprs.pop(), exprs.pop()) {
                                exprs.push(left.and(right));
                            }
                        }
                    }
                    "Not" => {
                        if let Some(inner) = exprs.pop() {
                            exprs.push(inner.negate());
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(GsError::Filter {
                    message: format!("invalid FES XML filter: {err}"),
                });
            }
            _ => {}
        }
    }

    if !resource_ids.is_empty() {
        let items = resource_ids
            .into_iter()
            .map(|id| Expr::Literal(Literal::String(id)))
            .collect();
        exprs.push(Expr::InList {
            expr: Box::new(Expr::Property("@id".to_owned())),
            items,
            negated: false,
        });
    }

    let mut iter = exprs.into_iter();
    let Some(first) = iter.next() else {
        return Err(GsError::Filter {
            message: "empty or unrecognized FES XML filter".to_owned(),
        });
    };
    Ok(iter.fold(first, Expr::and))
}

fn parse_cql_literal(raw: &str) -> Literal {
    let t = raw.trim();
    if t.eq_ignore_ascii_case("NULL") {
        return Literal::Null;
    }
    if t.eq_ignore_ascii_case("TRUE") {
        return Literal::Bool(true);
    }
    if t.eq_ignore_ascii_case("FALSE") {
        return Literal::Bool(false);
    }
    if (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
        || (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
    {
        return Literal::String(unquote_cql_string(t));
    }
    if let Ok(i) = t.parse::<i64>() {
        return Literal::Int(i);
    }
    if let Ok(f) = t.parse::<f64>() {
        return Literal::Float(f);
    }
    Literal::String(t.to_owned())
}

fn parse_unquoted_literal(raw: &str) -> Literal {
    let t = raw.trim();
    if t.eq_ignore_ascii_case("true") {
        Literal::Bool(true)
    } else if t.eq_ignore_ascii_case("false") {
        Literal::Bool(false)
    } else if let Ok(i) = t.parse::<i64>() {
        Literal::Int(i)
    } else if let Ok(f) = t.parse::<f64>() {
        Literal::Float(f)
    } else {
        Literal::String(t.to_owned())
    }
}

fn unquote_cql_string(s: &str) -> String {
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        s[1..s.len() - 1].replace("''", "'")
    } else if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s[1..s.len() - 1].replace("\"\"", "\"")
    } else {
        s.to_owned()
    }
}

fn strip_outer_parens(mut s: &str) -> &str {
    loop {
        let trimmed = s.trim();
        if trimmed.starts_with('(') && trimmed.ends_with(')') {
            let mut depth = 0_i32;
            let mut in_quote = false;
            let mut wraps_all = true;
            for (idx, ch) in trimmed.char_indices() {
                if ch == '\'' {
                    in_quote = !in_quote;
                } else if !in_quote {
                    if ch == '(' {
                        depth += 1;
                    } else if ch == ')' {
                        depth -= 1;
                        if depth == 0 && idx < trimmed.len() - 1 {
                            wraps_all = false;
                            break;
                        }
                    }
                }
            }
            if wraps_all && depth == 0 {
                s = &trimmed[1..trimmed.len() - 1];
                continue;
            }
        }
        return trimmed;
    }
}

fn strip_leading_keyword<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let upper = s.to_ascii_uppercase();
    if upper.starts_with(kw) {
        let rest = &s[kw.len()..];
        if rest.starts_with(char::is_whitespace) || rest.starts_with('(') {
            return Some(rest.trim());
        }
    }
    None
}

fn split_top_level_keyword<'a>(s: &'a str, kw: &str) -> Option<(&'a str, &'a str)> {
    let upper = s.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    let kw_bytes = kw.as_bytes();
    let mut depth = 0_i32;
    let mut in_quote = false;
    let mut i = 0;
    while i + kw_bytes.len() <= bytes.len() {
        let b = bytes[i];
        if b == b'\'' {
            in_quote = !in_quote;
        } else if !in_quote {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth -= 1;
            } else if depth == 0 && &bytes[i..i + kw_bytes.len()] == kw_bytes {
                let prev_ok = i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b')';
                let next_idx = i + kw_bytes.len();
                let next_ok = next_idx == bytes.len()
                    || bytes[next_idx].is_ascii_whitespace()
                    || bytes[next_idx] == b'(';
                if prev_ok && next_ok {
                    return Some((&s[..i], &s[next_idx..]));
                }
            }
        }
        i += 1;
    }
    None
}

fn split_top_level_op<'a>(s: &'a str, op: &str) -> Option<(&'a str, &'a str)> {
    let bytes = s.as_bytes();
    let op_bytes = op.as_bytes();
    let mut depth = 0_i32;
    let mut in_quote = false;
    let mut i = 0;
    while i + op_bytes.len() <= bytes.len() {
        let b = bytes[i];
        if b == b'\'' {
            in_quote = !in_quote;
        } else if !in_quote {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth -= 1;
            } else if depth == 0 && &bytes[i..i + op_bytes.len()] == op_bytes {
                return Some((&s[..i], &s[i + op_bytes.len()..]));
            }
        }
        i += 1;
    }
    None
}

fn split_escaped(input: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut escaped = false;
    let mut in_quote = false;
    for ch in input.chars() {
        if escaped {
            buf.push('\\');
            buf.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '\'' {
            in_quote = !in_quote;
            buf.push(ch);
            continue;
        }
        if ch == sep && !in_quote {
            out.push(std::mem::take(&mut buf));
        } else {
            buf.push(ch);
        }
    }
    if escaped {
        buf.push('\\');
    }
    out.push(buf);
    out
}

fn split_once_escaped(input: &str, sep: char) -> Option<(&str, &str)> {
    let mut escaped = false;
    for (idx, ch) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == sep {
            return Some((&input[..idx], &input[idx + ch.len_utf8()..]));
        }
    }
    None
}

fn unescape_kv(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            out.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else {
            out.push(ch);
        }
    }
    if escaped {
        out.push('\\');
    }
    out
}
