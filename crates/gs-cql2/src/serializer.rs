//! AST serializers to CQL2-Text, CQL2-JSON, and OGC FES 2.0 XML (`EXP-17`).
//!
//! Standards referenced:
//! - OGC 21-065r2 (CQL2-Text & CQL2-JSON)
//! - OGC 09-026r2 (Filter Encoding 2.0 / FES)
//! - OGC 07-036 (GML 3.2.1)

use crate::ast::{BinaryOp, Expr, Literal, SpatialOp};
use crate::geom::{format_wkt, geometry_to_geojson_value};
use chrono::{DateTime, SecondsFormat, Utc};
use geo_types::{Geometry, LineString, Polygon};
use gs_kernel::{xml_escape, GsError, GsResult};
use serde_json::{json, Map, Value};

// ---------------------------------------------------------------------------
// CQL2-Text Serialization
// ---------------------------------------------------------------------------

/// Format an [`Expr`] as canonical CQL2-Text (`EXP-17`).
pub fn to_cql2_text(expr: &Expr) -> GsResult<String> {
    let mut out = String::new();
    write_cql2_text(expr, 0, &mut out)?;
    Ok(out)
}

fn expr_precedence(expr: &Expr) -> u8 {
    match expr {
        Expr::Binary { op, .. } => match op {
            BinaryOp::Or => 1,
            BinaryOp::And => 2,
            BinaryOp::Eq
            | BinaryOp::Neq
            | BinaryOp::Lt
            | BinaryOp::Lte
            | BinaryOp::Gt
            | BinaryOp::Gte => 4,
            BinaryOp::Add | BinaryOp::Sub => 5,
            BinaryOp::Mul | BinaryOp::Div | BinaryOp::IntDiv | BinaryOp::Mod => 6,
            BinaryOp::Pow => 7,
        },
        Expr::Not(_) => 3,
        Expr::Like { .. }
        | Expr::Between { .. }
        | Expr::InList { .. }
        | Expr::IsNull { .. } => 4,
        Expr::Neg(_) => 8,
        Expr::Literal(_)
        | Expr::Property(_)
        | Expr::Spatial { .. }
        | Expr::Temporal { .. }
        | Expr::Array { .. }
        | Expr::Function { .. }
        | Expr::ResourceId(_) => 9,
    }
}

fn write_cql2_text(expr: &Expr, parent_prec: u8, out: &mut String) -> GsResult<()> {
    let my_prec = expr_precedence(expr);
    let need_parens = my_prec < parent_prec;
    if need_parens {
        out.push('(');
    }

    match expr {
        Expr::Literal(lit) => write_literal_text(lit, out)?,
        Expr::Property(name) => write_identifier_text(name, out),
        Expr::Not(inner) => {
            out.push_str("NOT ");
            write_cql2_text(inner, 3, out)?;
        }
        Expr::Neg(inner) => {
            out.push('-');
            // Avoid `--x` ambiguity or `-1` collapsing into literal
            let wrap = matches!(inner.as_ref(), Expr::Neg(_) | Expr::Literal(Literal::Int(_) | Literal::Float(_)));
            if wrap {
                out.push('(');
                write_cql2_text(inner, 0, out)?;
                out.push(')');
            } else {
                write_cql2_text(inner, 8, out)?;
            }
        }
        Expr::Binary { op, left, right } => {
            let prec = expr_precedence(expr);
            let left_prec = if *op == BinaryOp::Pow || op.is_comparison() {
                prec + 1
            } else {
                prec
            };
            let right_prec = if *op == BinaryOp::Pow {
                prec
            } else {
                prec + 1
            };
            write_cql2_text(left, left_prec, out)?;
            out.push(' ');
            out.push_str(op.as_symbol());
            out.push(' ');
            write_cql2_text(right, right_prec, out)?;
        }
        Expr::Like {
            expr: inner,
            pattern,
            case_insensitive,
            escape,
        } => {
            write_cql2_text(inner, 5, out)?;
            if *case_insensitive {
                out.push_str(" ILIKE ");
            } else {
                out.push_str(" LIKE ");
            }
            write_string_literal(pattern, out);
            if let Some(esc) = escape {
                out.push_str(" ESCAPE ");
                write_string_literal(&esc.to_string(), out);
            }
        }
        Expr::Between {
            expr: target,
            low,
            high,
            negated,
        } => {
            write_cql2_text(target, 5, out)?;
            if *negated {
                out.push_str(" NOT BETWEEN ");
            } else {
                out.push_str(" BETWEEN ");
            }
            write_cql2_text(low, 5, out)?;
            out.push_str(" AND ");
            write_cql2_text(high, 5, out)?;
        }
        Expr::InList {
            expr: target,
            items,
            negated,
        } => {
            write_cql2_text(target, 5, out)?;
            if *negated {
                out.push_str(" NOT IN (");
            } else {
                out.push_str(" IN (");
            }
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_cql2_text(item, 5, out)?;
            }
            out.push(')');
        }
        Expr::IsNull {
            expr: target,
            negated,
        } => {
            write_cql2_text(target, 5, out)?;
            if *negated {
                out.push_str(" IS NOT NULL");
            } else {
                out.push_str(" IS NULL");
            }
        }
        Expr::Spatial {
            op,
            left,
            right,
            distance,
            units,
        } => match op {
            SpatialOp::BBox => {
                if let (Expr::Literal(Literal::BBox(b)), Some(crs)) = (right.as_ref(), units) {
                    out.push_str("BBOX(");
                    write_cql2_text(left, 0, out)?;
                    out.push_str(&format!(
                        ", {}, {}, {}, {}, ",
                        format_f64(b.min_x),
                        format_f64(b.min_y),
                        format_f64(b.max_x),
                        format_f64(b.max_y),
                    ));
                    write_string_literal(crs, out);
                    out.push(')');
                } else {
                    out.push_str("S_BBOX(");
                    write_cql2_text(left, 0, out)?;
                    out.push_str(", ");
                    write_cql2_text(right, 0, out)?;
                    out.push(')');
                }
            }
            SpatialOp::DWithin | SpatialOp::Beyond => {
                out.push_str(&op.cql2_name().to_ascii_uppercase());
                out.push('(');
                write_cql2_text(left, 0, out)?;
                out.push_str(", ");
                write_cql2_text(right, 0, out)?;
                out.push_str(", ");
                let d = distance.ok_or_else(|| GsError::Filter {
                    message: format!("{} requires distance value for serialization", op.fes_name()),
                })?;
                out.push_str(&format_f64(d));
                if let Some(u) = units {
                    out.push_str(", ");
                    write_string_literal(u, out);
                }
                out.push(')');
            }
            _ => {
                out.push_str(&op.cql2_name().to_ascii_uppercase());
                out.push('(');
                write_cql2_text(left, 0, out)?;
                out.push_str(", ");
                write_cql2_text(right, 0, out)?;
                out.push(')');
            }
        },
        Expr::Temporal { op, left, right } => {
            out.push_str(&op.cql2_name().to_ascii_uppercase());
            out.push('(');
            write_cql2_text(left, 0, out)?;
            out.push_str(", ");
            write_cql2_text(right, 0, out)?;
            out.push(')');
        }
        Expr::Array { op, left, right } => {
            out.push_str(&op.cql2_name().to_ascii_uppercase());
            out.push('(');
            write_cql2_text(left, 0, out)?;
            out.push_str(", ");
            write_cql2_text(right, 0, out)?;
            out.push(')');
        }
        Expr::Function { name, args } => {
            out.push_str(name);
            out.push('(');
            for (i, arg) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_cql2_text(arg, 0, out)?;
            }
            out.push(')');
        }
        Expr::ResourceId(ids) => {
            out.push_str("resourceId(");
            for (i, id) in ids.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_string_literal(id, out);
            }
            out.push(')');
        }
    }

    if need_parens {
        out.push(')');
    }
    Ok(())
}

fn write_string_literal(s: &str, out: &mut String) {
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
}

fn format_f64(v: f64) -> String {
    if !v.is_finite() {
        return "0.0".to_owned();
    }
    let s = v.to_string();
    if s.contains('.') || s.contains('e') || s.contains('E') {
        s
    } else {
        format!("{s}.0")
    }
}

fn format_dt_rfc3339(dt: &DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

fn write_literal_text(lit: &Literal, out: &mut String) -> GsResult<()> {
    match lit {
        Literal::Null => out.push_str("NULL"),
        Literal::Bool(true) => out.push_str("TRUE"),
        Literal::Bool(false) => out.push_str("FALSE"),
        Literal::Int(i) => out.push_str(&i.to_string()),
        Literal::Float(f) => {
            if !f.is_finite() {
                return Err(GsError::Filter {
                    message: format!("cannot serialize non-finite float {f} to CQL2-Text"),
                });
            }
            out.push_str(&format_f64(*f));
        }
        Literal::String(s) => write_string_literal(s, out),
        Literal::Date(d) => {
            out.push_str("DATE('");
            out.push_str(&d.format("%Y-%m-%d").to_string());
            out.push_str("')");
        }
        Literal::Timestamp(dt) => {
            out.push_str("TIMESTAMP('");
            out.push_str(&format_dt_rfc3339(dt));
            out.push_str("')");
        }
        Literal::Interval { start, end } => {
            out.push_str("INTERVAL('");
            match start {
                Some(s) => out.push_str(&format_dt_rfc3339(s)),
                None => out.push_str(".."),
            }
            out.push_str("', '");
            match end {
                Some(e) => out.push_str(&format_dt_rfc3339(e)),
                None => out.push_str(".."),
            }
            out.push_str("')");
        }
        Literal::BBox(b) => {
            out.push_str(&format!(
                "BBOX({}, {}, {}, {})",
                format_f64(b.min_x),
                format_f64(b.min_y),
                format_f64(b.max_x),
                format_f64(b.max_y)
            ));
        }
        Literal::Geometry(g) => {
            out.push_str(&format_wkt(g));
        }
        Literal::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_literal_text(item, out)?;
            }
            out.push(']');
        }
    }
    Ok(())
}

fn needs_quoting(ident: &str) -> bool {
    if ident.is_empty() {
        return true;
    }
    let bytes = ident.as_bytes();
    if !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_') {
        return true;
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        return true;
    }
    matches!(
        ident.to_ascii_uppercase().as_str(),
        "AND"
            | "OR"
            | "NOT"
            | "TRUE"
            | "FALSE"
            | "NULL"
            | "LIKE"
            | "ILIKE"
            | "ESCAPE"
            | "BETWEEN"
            | "IN"
            | "IS"
            | "DIV"
            | "CASE"
            | "WHEN"
            | "THEN"
            | "ELSE"
            | "END"
            | "DATE"
            | "TIMESTAMP"
            | "INTERVAL"
            | "BBOX"
            | "POINT"
            | "LINESTRING"
            | "POLYGON"
            | "MULTIPOINT"
            | "MULTILINESTRING"
            | "MULTIPOLYGON"
            | "GEOMETRYCOLLECTION"
            | "INCLUDE"
            | "EXCLUDE"
            | "BEFORE"
            | "AFTER"
            | "DURING"
    )
}

fn write_identifier_text(ident: &str, out: &mut String) {
    if needs_quoting(ident) {
        out.push('"');
        for ch in ident.chars() {
            if ch == '"' {
                out.push_str("\"\"");
            } else {
                out.push(ch);
            }
        }
        out.push('"');
    } else {
        out.push_str(ident);
    }
}

// ---------------------------------------------------------------------------
// CQL2-JSON Serialization (OGC 21-065r2)
// ---------------------------------------------------------------------------

/// Serialize an [`Expr`] as a CQL2-JSON [`serde_json::Value`] (`EXP-17`).
pub fn to_cql2_json(expr: &Expr) -> GsResult<Value> {
    match expr {
        Expr::Literal(lit) => literal_to_json(lit),
        Expr::Property(name) => Ok(json!({ "property": name })),
        Expr::Not(inner) => Ok(json!({
            "op": "not",
            "args": [to_cql2_json(inner)?]
        })),
        Expr::Neg(inner) => Ok(json!({
            "op": "-",
            "args": [to_cql2_json(inner)?]
        })),
        Expr::Binary { op, left, right } => {
            let op_str = match op {
                BinaryOp::And => "and",
                BinaryOp::Or => "or",
                BinaryOp::Eq => "=",
                BinaryOp::Neq => "<>",
                BinaryOp::Lt => "<",
                BinaryOp::Lte => "<=",
                BinaryOp::Gt => ">",
                BinaryOp::Gte => ">=",
                BinaryOp::Add => "+",
                BinaryOp::Sub => "-",
                BinaryOp::Mul => "*",
                BinaryOp::Div => "/",
                BinaryOp::IntDiv => "div",
                BinaryOp::Mod => "%",
                BinaryOp::Pow => "^",
            };
            Ok(json!({
                "op": op_str,
                "args": [to_cql2_json(left)?, to_cql2_json(right)?]
            }))
        }
        Expr::Like {
            expr: inner,
            pattern,
            case_insensitive,
            escape,
        } => {
            let mut obj = Map::new();
            obj.insert(
                "op".to_owned(),
                Value::String(if *case_insensitive { "ilike" } else { "like" }.to_owned()),
            );
            obj.insert(
                "args".to_owned(),
                Value::Array(vec![to_cql2_json(inner)?, Value::String(pattern.clone())]),
            );
            if let Some(esc) = escape {
                obj.insert("escape".to_owned(), Value::String(esc.to_string()));
            }
            Ok(Value::Object(obj))
        }
        Expr::Between {
            expr: target,
            low,
            high,
            negated,
        } => {
            let node = json!({
                "op": "between",
                "args": [to_cql2_json(target)?, to_cql2_json(low)?, to_cql2_json(high)?]
            });
            if *negated {
                Ok(json!({ "op": "not", "args": [node] }))
            } else {
                Ok(node)
            }
        }
        Expr::InList {
            expr: target,
            items,
            negated,
        } => {
            let encoded_items: Vec<Value> = items
                .iter()
                .map(to_cql2_json)
                .collect::<GsResult<_>>()?;
            let node = json!({
                "op": "in",
                "args": [to_cql2_json(target)?, Value::Array(encoded_items)]
            });
            if *negated {
                Ok(json!({ "op": "not", "args": [node] }))
            } else {
                Ok(node)
            }
        }
        Expr::IsNull {
            expr: target,
            negated,
        } => {
            let node = json!({
                "op": "isNull",
                "args": [to_cql2_json(target)?]
            });
            if *negated {
                Ok(json!({ "op": "not", "args": [node] }))
            } else {
                Ok(node)
            }
        }
        Expr::Spatial {
            op,
            left,
            right,
            distance,
            units,
        } => {
            let mut args = vec![to_cql2_json(left)?, to_cql2_json(right)?];
            if matches!(op, SpatialOp::DWithin | SpatialOp::Beyond) {
                let d = distance.ok_or_else(|| GsError::Filter {
                    message: format!("{} requires distance value", op.fes_name()),
                })?;
                args.push(json!(d));
                if let Some(u) = units {
                    args.push(Value::String(u.clone()));
                }
            }
            Ok(json!({
                "op": op.cql2_name(),
                "args": args
            }))
        }
        Expr::Temporal { op, left, right } => Ok(json!({
            "op": op.cql2_name(),
            "args": [to_cql2_json(left)?, to_cql2_json(right)?]
        })),
        Expr::Array { op, left, right } => Ok(json!({
            "op": op.cql2_name(),
            "args": [to_cql2_json(left)?, to_cql2_json(right)?]
        })),
        Expr::Function { name, args } => {
            let encoded: Vec<Value> = args.iter().map(to_cql2_json).collect::<GsResult<_>>()?;
            Ok(json!({
                "op": name,
                "args": encoded
            }))
        }
        Expr::ResourceId(ids) => Ok(json!({
            "op": "resourceId",
            "args": ids
        })),
    }
}

/// Serialize an [`Expr`] as a compact CQL2-JSON string (`EXP-17`).
pub fn to_cql2_json_string(expr: &Expr) -> GsResult<String> {
    let val = to_cql2_json(expr)?;
    serde_json::to_string(&val).map_err(|e| GsError::Filter {
        message: format!("failed to serialize CQL2-JSON: {e}"),
    })
}

fn literal_to_json(lit: &Literal) -> GsResult<Value> {
    match lit {
        Literal::Null => Ok(Value::Null),
        Literal::Bool(b) => Ok(Value::Bool(*b)),
        Literal::Int(i) => Ok(json!(i)),
        Literal::Float(f) => {
            if !f.is_finite() {
                return Err(GsError::Filter {
                    message: format!("cannot serialize non-finite float {f} to CQL2-JSON"),
                });
            }
            Ok(json!(f))
        }
        Literal::String(s) => Ok(Value::String(s.clone())),
        Literal::Date(d) => Ok(json!({ "date": d.format("%Y-%m-%d").to_string() })),
        Literal::Timestamp(dt) => Ok(json!({ "timestamp": format_dt_rfc3339(dt) })),
        Literal::Interval { start, end } => {
            let s = start
                .as_ref()
                .map_or_else(|| "..".to_owned(), format_dt_rfc3339);
            let e = end
                .as_ref()
                .map_or_else(|| "..".to_owned(), format_dt_rfc3339);
            Ok(json!({ "interval": [s, e] }))
        }
        Literal::BBox(b) => Ok(json!({ "bbox": [b.min_x, b.min_y, b.max_x, b.max_y] })),
        Literal::Geometry(g) => Ok(geometry_to_geojson_value(g)),
        Literal::Array(items) => {
            let arr: Vec<Value> = items
                .iter()
                .map(literal_to_json)
                .collect::<GsResult<_>>()?;
            Ok(Value::Array(arr))
        }
    }
}

// ---------------------------------------------------------------------------
// OGC FES 2.0 XML Serialization (OGC 09-026r2)
// ---------------------------------------------------------------------------

/// Serialize an [`Expr`] as an OGC Filter Encoding 2.0 (`fes:Filter`) XML document (`EXP-17`).
pub fn to_fes20_xml(expr: &Expr) -> GsResult<String> {
    let mut out = String::new();
    out.push_str(
        "<fes:Filter xmlns:fes=\"http://www.opengis.net/fes/2.0\" \
         xmlns:gml=\"http://www.opengis.net/gml/3.2\">",
    );
    write_fes_expr(expr, &mut out)?;
    out.push_str("</fes:Filter>");
    Ok(out)
}

fn write_fes_expr(expr: &Expr, out: &mut String) -> GsResult<()> {
    match expr {
        Expr::Literal(lit) => write_fes_literal(lit, out),
        Expr::Property(name) => {
            out.push_str("<fes:ValueReference>");
            out.push_str(&xml_escape(name));
            out.push_str("</fes:ValueReference>");
            Ok(())
        }
        Expr::Not(inner) => {
            out.push_str("<fes:Not>");
            write_fes_expr(inner, out)?;
            out.push_str("</fes:Not>");
            Ok(())
        }
        Expr::Neg(inner) => {
            // Represent unary negation cleanly as 0 - inner in FES 2.0 XML
            out.push_str("<fes:Sub><fes:Literal>0</fes:Literal>");
            write_fes_expr(inner, out)?;
            out.push_str("</fes:Sub>");
            Ok(())
        }
        Expr::Binary { op, left, right } => {
            let tag = match op {
                BinaryOp::And => "And",
                BinaryOp::Or => "Or",
                BinaryOp::Eq => "PropertyIsEqualTo",
                BinaryOp::Neq => "PropertyIsNotEqualTo",
                BinaryOp::Lt => "PropertyIsLessThan",
                BinaryOp::Lte => "PropertyIsLessThanOrEqualTo",
                BinaryOp::Gt => "PropertyIsGreaterThan",
                BinaryOp::Gte => "PropertyIsGreaterThanOrEqualTo",
                BinaryOp::Add => "Add",
                BinaryOp::Sub => "Sub",
                BinaryOp::Mul => "Mul",
                BinaryOp::Div => "Div",
                BinaryOp::IntDiv | BinaryOp::Mod | BinaryOp::Pow => {
                    let fn_name = match op {
                        BinaryOp::IntDiv => "int_div",
                        BinaryOp::Mod => "mod",
                        BinaryOp::Pow => "pow",
                        _ => unreachable!(),
                    };
                    out.push_str(&format!("<fes:Function name=\"{fn_name}\">"));
                    write_fes_expr(left, out)?;
                    write_fes_expr(right, out)?;
                    out.push_str("</fes:Function>");
                    return Ok(());
                }
            };
            out.push_str(&format!("<fes:{tag}>"));
            write_fes_expr(left, out)?;
            write_fes_expr(right, out)?;
            out.push_str(&format!("</fes:{tag}>"));
            Ok(())
        }
        Expr::Like {
            expr: inner,
            pattern,
            case_insensitive,
            escape,
        } => {
            let esc = escape.unwrap_or('\\');
            let match_case = if *case_insensitive { "false" } else { "true" };
            out.push_str(&format!(
                "<fes:PropertyIsLike wildCard=\"%\" singleChar=\"_\" escapeChar=\"{}\" matchCase=\"{match_case}\">",
                xml_escape(&esc.to_string())
            ));
            write_fes_expr(inner, out)?;
            out.push_str("<fes:Literal>");
            out.push_str(&xml_escape(pattern));
            out.push_str("</fes:Literal></fes:PropertyIsLike>");
            Ok(())
        }
        Expr::Between {
            expr: target,
            low,
            high,
            negated,
        } => {
            if *negated {
                out.push_str("<fes:Not>");
            }
            out.push_str("<fes:PropertyIsBetween>");
            write_fes_expr(target, out)?;
            out.push_str("<fes:LowerBoundary>");
            write_fes_expr(low, out)?;
            out.push_str("</fes:LowerBoundary><fes:UpperBoundary>");
            write_fes_expr(high, out)?;
            out.push_str("</fes:UpperBoundary></fes:PropertyIsBetween>");
            if *negated {
                out.push_str("</fes:Not>");
            }
            Ok(())
        }
        Expr::InList {
            expr: target,
            items,
            negated,
        } => {
            if items.is_empty() {
                out.push_str(if *negated {
                    "<fes:Literal>true</fes:Literal>"
                } else {
                    "<fes:Literal>false</fes:Literal>"
                });
                return Ok(());
            }
            if *negated {
                out.push_str("<fes:Not>");
            }
            if items.len() == 1 {
                out.push_str("<fes:PropertyIsEqualTo>");
                write_fes_expr(target, out)?;
                write_fes_expr(&items[0], out)?;
                out.push_str("</fes:PropertyIsEqualTo>");
            } else {
                out.push_str("<fes:Or>");
                for item in items {
                    out.push_str("<fes:PropertyIsEqualTo>");
                    write_fes_expr(target, out)?;
                    write_fes_expr(item, out)?;
                    out.push_str("</fes:PropertyIsEqualTo>");
                }
                out.push_str("</fes:Or>");
            }
            if *negated {
                out.push_str("</fes:Not>");
            }
            Ok(())
        }
        Expr::IsNull {
            expr: target,
            negated,
        } => {
            if *negated {
                out.push_str("<fes:Not>");
            }
            out.push_str("<fes:PropertyIsNull>");
            write_fes_expr(target, out)?;
            out.push_str("</fes:PropertyIsNull>");
            if *negated {
                out.push_str("</fes:Not>");
            }
            Ok(())
        }
        Expr::Spatial {
            op,
            left,
            right,
            distance,
            units,
        } => {
            let tag = op.fes_name();
            out.push_str(&format!("<fes:{tag}>"));
            write_fes_expr(left, out)?;
            write_fes_spatial_rhs(right, units.as_deref(), out)?;
            if matches!(op, SpatialOp::DWithin | SpatialOp::Beyond) {
                let d = distance.ok_or_else(|| GsError::Filter {
                    message: format!("FES <{tag}> requires distance value"),
                })?;
                let uom = units.as_deref().unwrap_or("m");
                out.push_str(&format!(
                    "<fes:Distance uom=\"{}\">{}</fes:Distance>",
                    xml_escape(uom),
                    format_f64(d)
                ));
            }
            out.push_str(&format!("</fes:{tag}>"));
            Ok(())
        }
        Expr::Temporal { op, left, right } => {
            let tag = op.fes_name();
            out.push_str(&format!("<fes:{tag}>"));
            write_fes_expr(left, out)?;
            write_fes_expr(right, out)?;
            out.push_str(&format!("</fes:{tag}>"));
            Ok(())
        }
        Expr::Array { op, left, right } => {
            out.push_str(&format!("<fes:Function name=\"{}\">", op.cql2_name()));
            write_fes_expr(left, out)?;
            write_fes_expr(right, out)?;
            out.push_str("</fes:Function>");
            Ok(())
        }
        Expr::Function { name, args } => {
            out.push_str(&format!("<fes:Function name=\"{}\">", xml_escape(name)));
            for arg in args {
                write_fes_expr(arg, out)?;
            }
            out.push_str("</fes:Function>");
            Ok(())
        }
        Expr::ResourceId(ids) => {
            for id in ids {
                out.push_str(&format!("<fes:ResourceId rid=\"{}\"/>", xml_escape(id)));
            }
            Ok(())
        }
    }
}

fn write_fes_spatial_rhs(expr: &Expr, srs: Option<&str>, out: &mut String) -> GsResult<()> {
    match expr {
        Expr::Literal(Literal::BBox(b)) => {
            let srs_attr = srs
                .map(|s| format!(" srsName=\"{}\"", xml_escape(s)))
                .unwrap_or_default();
            out.push_str(&format!(
                "<gml:Envelope{srs_attr}><gml:lowerCorner>{} {}</gml:lowerCorner><gml:upperCorner>{} {}</gml:upperCorner></gml:Envelope>",
                format_f64(b.min_x),
                format_f64(b.min_y),
                format_f64(b.max_x),
                format_f64(b.max_y),
            ));
            Ok(())
        }
        Expr::Literal(Literal::Geometry(g)) => {
            write_gml32_geometry(g, out);
            Ok(())
        }
        other => write_fes_expr(other, out),
    }
}

fn write_fes_literal(lit: &Literal, out: &mut String) -> GsResult<()> {
    match lit {
        Literal::Null => out.push_str("<fes:Literal/>"),
        Literal::Bool(b) => out.push_str(&format!("<fes:Literal>{b}</fes:Literal>")),
        Literal::Int(i) => out.push_str(&format!("<fes:Literal>{i}</fes:Literal>")),
        Literal::Float(f) => {
            if !f.is_finite() {
                return Err(GsError::Filter {
                    message: format!("cannot serialize non-finite float {f} to FES XML"),
                });
            }
            out.push_str(&format!("<fes:Literal>{}</fes:Literal>", format_f64(*f)));
        }
        Literal::String(s) => {
            out.push_str("<fes:Literal>");
            out.push_str(&xml_escape(s));
            out.push_str("</fes:Literal>");
        }
        Literal::Date(d) => {
            out.push_str(&format!(
                "<gml:TimeInstant><gml:timePosition>{}</gml:timePosition></gml:TimeInstant>",
                d.format("%Y-%m-%d")
            ));
        }
        Literal::Timestamp(dt) => {
            out.push_str(&format!(
                "<gml:TimeInstant><gml:timePosition>{}</gml:timePosition></gml:TimeInstant>",
                format_dt_rfc3339(dt)
            ));
        }
        Literal::Interval { start, end } => {
            out.push_str("<gml:TimePeriod>");
            match start {
                Some(s) => out.push_str(&format!(
                    "<gml:beginPosition>{}</gml:beginPosition>",
                    format_dt_rfc3339(s)
                )),
                None => out.push_str("<gml:beginPosition indeterminatePosition=\"unknown\"/>"),
            }
            match end {
                Some(e) => out.push_str(&format!(
                    "<gml:endPosition>{}</gml:endPosition>",
                    format_dt_rfc3339(e)
                )),
                None => out.push_str("<gml:endPosition indeterminatePosition=\"unknown\"/>"),
            }
            out.push_str("</gml:TimePeriod>");
        }
        Literal::BBox(b) => {
            out.push_str(&format!(
                "<gml:Envelope><gml:lowerCorner>{} {}</gml:lowerCorner><gml:upperCorner>{} {}</gml:upperCorner></gml:Envelope>",
                format_f64(b.min_x),
                format_f64(b.min_y),
                format_f64(b.max_x),
                format_f64(b.max_y),
            ));
        }
        Literal::Geometry(g) => write_gml32_geometry(g, out),
        Literal::Array(items) => {
            out.push_str("<fes:Function name=\"array\">");
            for item in items {
                write_fes_literal(item, out)?;
            }
            out.push_str("</fes:Function>");
        }
    }
    Ok(())
}

fn write_pos_list(ls: &LineString<f64>, out: &mut String) {
    out.push_str("<gml:posList srsDimension=\"2\">");
    for (i, c) in ls.0.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&format!("{} {}", c.x, c.y));
    }
    out.push_str("</gml:posList>");
}

fn write_gml32_polygon(poly: &Polygon<f64>, out: &mut String) {
    out.push_str("<gml:Polygon><gml:exterior><gml:LinearRing>");
    write_pos_list(poly.exterior(), out);
    out.push_str("</gml:LinearRing></gml:exterior>");
    for inner in poly.interiors() {
        out.push_str("<gml:interior><gml:LinearRing>");
        write_pos_list(inner, out);
        out.push_str("</gml:LinearRing></gml:interior>");
    }
    out.push_str("</gml:Polygon>");
}

fn write_gml32_geometry(geom: &Geometry<f64>, out: &mut String) {
    match geom {
        Geometry::Point(p) => {
            out.push_str(&format!(
                "<gml:Point><gml:pos>{} {}</gml:pos></gml:Point>",
                p.x(),
                p.y()
            ));
        }
        Geometry::Line(l) => {
            out.push_str(&format!(
                "<gml:LineString><gml:posList srsDimension=\"2\">{} {} {} {}</gml:posList></gml:LineString>",
                l.start.x, l.start.y, l.end.x, l.end.y
            ));
        }
        Geometry::LineString(ls) => {
            out.push_str("<gml:LineString>");
            write_pos_list(ls, out);
            out.push_str("</gml:LineString>");
        }
        Geometry::Polygon(p) => write_gml32_polygon(p, out),
        Geometry::Rect(r) => write_gml32_polygon(&r.to_polygon(), out),
        Geometry::Triangle(t) => write_gml32_polygon(&t.to_polygon(), out),
        Geometry::MultiPoint(mp) => {
            out.push_str("<gml:MultiPoint>");
            for p in &mp.0 {
                out.push_str(&format!(
                    "<gml:pointMember><gml:Point><gml:pos>{} {}</gml:pos></gml:Point></gml:pointMember>",
                    p.x(),
                    p.y()
                ));
            }
            out.push_str("</gml:MultiPoint>");
        }
        Geometry::MultiLineString(mls) => {
            out.push_str("<gml:MultiCurve>");
            for ls in &mls.0 {
                out.push_str("<gml:curveMember><gml:LineString>");
                write_pos_list(ls, out);
                out.push_str("</gml:LineString></gml:curveMember>");
            }
            out.push_str("</gml:MultiCurve>");
        }
        Geometry::MultiPolygon(mp) => {
            out.push_str("<gml:MultiSurface>");
            for poly in &mp.0 {
                out.push_str("<gml:surfaceMember>");
                write_gml32_polygon(poly, out);
                out.push_str("</gml:surfaceMember>");
            }
            out.push_str("</gml:MultiSurface>");
        }
        Geometry::GeometryCollection(gc) => {
            out.push_str("<gml:MultiGeometry>");
            for g in &gc.0 {
                out.push_str("<gml:geometryMember>");
                write_gml32_geometry(g, out);
                out.push_str("</gml:geometryMember>");
            }
            out.push_str("</gml:MultiGeometry>");
        }
    }
}
