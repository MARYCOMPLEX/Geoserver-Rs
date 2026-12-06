//! Clean-room CQL2-JSON parser (`EXP-05`, `EXP-20`).
//!
//! Standards referenced:
//! - OGC 21-065r2: Common Query Language (CQL2) — CQL2-JSON Encoding

use crate::ast::{ArrayOp, BinaryOp, Expr, Literal, ParserLimits, SpatialOp, TemporalOp};
use crate::geom::{
    geojson_value_to_geometry, is_geojson_geometry_type, make_interval, parse_date_literal,
    parse_interval_bound, parse_timestamp_literal,
};
use gs_kernel::{BBox2D, GsError, GsResult};
use serde_json::Value;

struct JsonParser {
    limits: ParserLimits,
    depth: usize,
    nodes: usize,
}

impl JsonParser {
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
                    "CQL2-JSON nesting depth exceeded maximum allowed depth {}",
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
                    "CQL2-JSON AST node count exceeded maximum allowed nodes {}",
                    self.limits.max_nodes
                ),
            });
        }
        Ok(())
    }

    fn parse_value(&mut self, val: &Value) -> GsResult<Expr> {
        self.enter()?;
        let res = match val {
            Value::Null => {
                self.bump_node()?;
                Ok(Expr::Literal(Literal::Null))
            }
            Value::Bool(b) => {
                self.bump_node()?;
                Ok(Expr::Literal(Literal::Bool(*b)))
            }
            Value::Number(n) => {
                self.bump_node()?;
                if let Some(i) = n.as_i64() {
                    Ok(Expr::Literal(Literal::Int(i)))
                } else if let Some(f) = n.as_f64().filter(|x| x.is_finite()) {
                    Ok(Expr::Literal(Literal::Float(f)))
                } else {
                    Err(GsError::Filter {
                        message: format!("invalid numeric value in CQL2-JSON: {n}"),
                    })
                }
            }
            Value::String(s) => {
                self.bump_node()?;
                Ok(Expr::Literal(Literal::String(s.clone())))
            }
            Value::Array(arr) => self.parse_array(arr),
            Value::Object(obj) => self.parse_object(obj, val),
        };
        self.leave();
        res
    }

    fn parse_array(&mut self, arr: &[Value]) -> GsResult<Expr> {
        let mut items = Vec::with_capacity(arr.len());
        for item in arr {
            items.push(self.parse_value(item)?);
        }
        self.bump_node()?;
        if items.iter().all(|e| matches!(e, Expr::Literal(_))) {
            let lits = items
                .into_iter()
                .map(|e| match e {
                    Expr::Literal(l) => l,
                    _ => unreachable!(),
                })
                .collect();
            Ok(Expr::Literal(Literal::Array(lits)))
        } else {
            Ok(Expr::Function {
                name: "array".to_owned(),
                args: items,
            })
        }
    }

    fn parse_object(
        &mut self,
        obj: &serde_json::Map<String, Value>,
        raw_val: &Value,
    ) -> GsResult<Expr> {
        // Property reference: {"property": "name"}
        if let Some(prop) = obj.get("property") {
            let name = prop.as_str().ok_or_else(|| GsError::Filter {
                message: "CQL2-JSON 'property' must be a string".to_owned(),
            })?;
            if name.is_empty() {
                return Err(GsError::Filter {
                    message: "CQL2-JSON 'property' name must not be empty".to_owned(),
                });
            }
            self.bump_node()?;
            return Ok(Expr::Property(name.to_owned()));
        }

        // Date literal: {"date": "YYYY-MM-DD"}
        if let Some(date_val) = obj.get("date") {
            let s = date_val.as_str().ok_or_else(|| GsError::Filter {
                message: "CQL2-JSON 'date' must be a string".to_owned(),
            })?;
            self.bump_node()?;
            return Ok(Expr::Literal(Literal::Date(parse_date_literal(s)?)));
        }

        // Timestamp literal: {"timestamp": "..."}
        if let Some(ts_val) = obj.get("timestamp") {
            let s = ts_val.as_str().ok_or_else(|| GsError::Filter {
                message: "CQL2-JSON 'timestamp' must be a string".to_owned(),
            })?;
            self.bump_node()?;
            return Ok(Expr::Literal(Literal::Timestamp(parse_timestamp_literal(
                s,
            )?)));
        }

        // Temporal interval literal: {"interval": [start, end]}
        if let Some(int_val) = obj.get("interval") {
            let arr = int_val.as_array().ok_or_else(|| GsError::Filter {
                message: "CQL2-JSON 'interval' must be a 2-element array".to_owned(),
            })?;
            if arr.len() != 2 {
                return Err(GsError::Filter {
                    message: format!(
                        "CQL2-JSON 'interval' requires 2 elements, got {}",
                        arr.len()
                    ),
                });
            }
            let s_str = arr[0].as_str().ok_or_else(|| GsError::Filter {
                message: "CQL2-JSON 'interval' start must be a string".to_owned(),
            })?;
            let e_str = arr[1].as_str().ok_or_else(|| GsError::Filter {
                message: "CQL2-JSON 'interval' end must be a string".to_owned(),
            })?;
            let start = parse_interval_bound(s_str, false)?;
            let end = parse_interval_bound(e_str, true)?;
            self.bump_node()?;
            return Ok(Expr::Literal(make_interval(start, end)?));
        }

        // Spatial BBox literal: {"bbox": [minx, miny, maxx, maxy]} or 6-element 3D bbox
        if let Some(bbox_val) = obj.get("bbox") {
            let arr = bbox_val.as_array().ok_or_else(|| GsError::Filter {
                message: "CQL2-JSON 'bbox' must be an array of 4 or 6 numbers".to_owned(),
            })?;
            let nums: Vec<f64> = arr
                .iter()
                .map(|v| {
                    v.as_f64()
                        .filter(|x| x.is_finite())
                        .ok_or_else(|| GsError::Filter {
                            message: "CQL2-JSON 'bbox' elements must be finite numbers".to_owned(),
                        })
                })
                .collect::<GsResult<_>>()?;
            let bbox = match nums.as_slice() {
                [minx, miny, maxx, maxy] => BBox2D::new(*minx, *miny, *maxx, *maxy),
                [minx, miny, _minz, maxx, maxy, _maxz] => BBox2D::new(*minx, *miny, *maxx, *maxy),
                _ => {
                    return Err(GsError::Filter {
                        message: format!(
                            "CQL2-JSON 'bbox' requires 4 or 6 numbers, got {}",
                            nums.len()
                        ),
                    });
                }
            }
            .ok_or_else(|| GsError::Filter {
                message: format!("invalid CQL2-JSON bbox bounds: {nums:?}"),
            })?;
            self.bump_node()?;
            return Ok(Expr::Literal(Literal::BBox(bbox)));
        }

        // GeoJSON geometry object: {"type": "Point" | ..., "coordinates": ...}
        if let Some(ty) = obj.get("type").and_then(Value::as_str) {
            if is_geojson_geometry_type(ty) {
                let geom = geojson_value_to_geometry(raw_val, self.depth, self.limits.max_depth)?;
                self.bump_node()?;
                return Ok(Expr::Literal(Literal::Geometry(geom)));
            }
        }

        // Operator / Function object: {"op": "...", "args": [...]}
        if let Some(op_val) = obj.get("op") {
            let op_name = op_val.as_str().ok_or_else(|| GsError::Filter {
                message: "CQL2-JSON 'op' must be a string".to_owned(),
            })?;
            let args_val =
                obj.get("args")
                    .and_then(Value::as_array)
                    .ok_or_else(|| GsError::Filter {
                        message: format!("CQL2-JSON op '{op_name}' missing 'args' array"),
                    })?;
            return self.parse_op(op_name, args_val, obj);
        }

        Err(GsError::Filter {
            message: format!("unrecognized CQL2-JSON object: {raw_val}"),
        })
    }

    fn parse_op(
        &mut self,
        op_name: &str,
        raw_args: &[Value],
        obj: &serde_json::Map<String, Value>,
    ) -> GsResult<Expr> {
        let lower = op_name.to_ascii_lowercase();

        match lower.as_str() {
            "and" | "or" => {
                if raw_args.len() < 2 {
                    return Err(GsError::Filter {
                        message: format!("CQL2-JSON '{op_name}' requires at least 2 arguments"),
                    });
                }
                let bin_op = if lower == "and" {
                    BinaryOp::And
                } else {
                    BinaryOp::Or
                };
                let mut acc = self.parse_value(&raw_args[0])?;
                for arg in &raw_args[1..] {
                    let rhs = self.parse_value(arg)?;
                    self.bump_node()?;
                    acc = Expr::binary(bin_op, acc, rhs);
                }
                Ok(acc)
            }
            "not" => {
                if raw_args.len() != 1 {
                    return Err(GsError::Filter {
                        message: format!(
                            "CQL2-JSON 'not' requires 1 argument, got {}",
                            raw_args.len()
                        ),
                    });
                }
                let inner = self.parse_value(&raw_args[0])?;
                self.bump_node()?;
                Ok(Expr::Not(Box::new(inner)))
            }
            "=" | "<>" | "!=" | "<" | "<=" | ">" | ">=" | "+" | "*" | "/" | "%" | "div" | "^" => {
                if raw_args.len() != 2 {
                    return Err(GsError::Filter {
                        message: format!(
                            "CQL2-JSON '{op_name}' requires 2 arguments, got {}",
                            raw_args.len()
                        ),
                    });
                }
                let bin_op = match lower.as_str() {
                    "=" => BinaryOp::Eq,
                    "<>" | "!=" => BinaryOp::Neq,
                    "<" => BinaryOp::Lt,
                    "<=" => BinaryOp::Lte,
                    ">" => BinaryOp::Gt,
                    ">=" => BinaryOp::Gte,
                    "+" => BinaryOp::Add,
                    "*" => BinaryOp::Mul,
                    "/" => BinaryOp::Div,
                    "div" => BinaryOp::IntDiv,
                    "%" => BinaryOp::Mod,
                    "^" => BinaryOp::Pow,
                    _ => unreachable!(),
                };
                let left = self.parse_value(&raw_args[0])?;
                let right = self.parse_value(&raw_args[1])?;
                self.bump_node()?;
                Ok(Expr::binary(bin_op, left, right))
            }
            "-" => match raw_args.len() {
                1 => {
                    let inner = self.parse_value(&raw_args[0])?;
                    self.bump_node()?;
                    Ok(Expr::Neg(Box::new(inner)))
                }
                2 => {
                    let left = self.parse_value(&raw_args[0])?;
                    let right = self.parse_value(&raw_args[1])?;
                    self.bump_node()?;
                    Ok(Expr::binary(BinaryOp::Sub, left, right))
                }
                n => Err(GsError::Filter {
                    message: format!("CQL2-JSON '-' requires 1 or 2 arguments, got {n}"),
                }),
            },
            "like" | "ilike" => {
                if raw_args.len() < 2 || raw_args.len() > 3 {
                    return Err(GsError::Filter {
                        message: format!(
                            "CQL2-JSON '{op_name}' requires 2 (or 3 with escape) arguments, got {}",
                            raw_args.len()
                        ),
                    });
                }
                let mut case_insensitive = lower == "ilike";
                let mut left = self.parse_value(&raw_args[0])?;
                let right_expr = self.parse_value(&raw_args[1])?;

                let pattern = match right_expr {
                    Expr::Literal(Literal::String(s)) => s,
                    Expr::Function { name, mut args }
                        if name.eq_ignore_ascii_case("casei") && args.len() == 1 =>
                    {
                        case_insensitive = true;
                        match args.pop().expect("1 arg") {
                            Expr::Literal(Literal::String(s)) => s,
                            other => {
                                return Err(GsError::Filter {
                                    message: format!(
                                        "CQL2-JSON LIKE casei() pattern must be string, got {other:?}"
                                    ),
                                });
                            }
                        }
                    }
                    other => {
                        return Err(GsError::Filter {
                            message: format!(
                                "CQL2-JSON LIKE pattern must be string, got {other:?}"
                            ),
                        });
                    }
                };

                // If both sides were wrapped in casei(...), unwrap left too for clean AST
                if case_insensitive {
                    if let Expr::Function {
                        ref name,
                        ref mut args,
                    } = left
                    {
                        if name.eq_ignore_ascii_case("casei") && args.len() == 1 {
                            left = args.remove(0);
                        }
                    }
                }

                if pattern.len() > self.limits.max_pattern_len {
                    return Err(GsError::Filter {
                        message: format!(
                            "LIKE pattern length {} exceeds maximum allowed {}",
                            pattern.len(),
                            self.limits.max_pattern_len
                        ),
                    });
                }

                let escape = if raw_args.len() == 3 {
                    let s = raw_args[2].as_str().ok_or_else(|| GsError::Filter {
                        message: "CQL2-JSON LIKE escape argument must be single-char string"
                            .to_owned(),
                    })?;
                    if s.chars().count() != 1 {
                        return Err(GsError::Filter {
                            message: format!("LIKE escape must be a single char, got '{s}'"),
                        });
                    }
                    s.chars().next()
                } else if let Some(esc_val) = obj.get("escape") {
                    let s = esc_val.as_str().ok_or_else(|| GsError::Filter {
                        message: "CQL2-JSON LIKE 'escape' must be a single-char string".to_owned(),
                    })?;
                    if s.chars().count() != 1 {
                        return Err(GsError::Filter {
                            message: format!("LIKE escape must be a single char, got '{s}'"),
                        });
                    }
                    s.chars().next()
                } else {
                    None
                };

                self.bump_node()?;
                Ok(Expr::Like {
                    expr: Box::new(left),
                    pattern,
                    case_insensitive,
                    escape,
                })
            }
            "between" => {
                if raw_args.len() != 3 {
                    return Err(GsError::Filter {
                        message: format!(
                            "CQL2-JSON 'between' requires 3 arguments, got {}",
                            raw_args.len()
                        ),
                    });
                }
                let expr = self.parse_value(&raw_args[0])?;
                let low = self.parse_value(&raw_args[1])?;
                let high = self.parse_value(&raw_args[2])?;
                self.bump_node()?;
                Ok(Expr::Between {
                    expr: Box::new(expr),
                    low: Box::new(low),
                    high: Box::new(high),
                    negated: false,
                })
            }
            "in" => {
                if raw_args.len() != 2 {
                    return Err(GsError::Filter {
                        message: format!(
                            "CQL2-JSON 'in' requires 2 arguments [expr, [items...]], got {}",
                            raw_args.len()
                        ),
                    });
                }
                let expr = self.parse_value(&raw_args[0])?;
                let list_arr = raw_args[1].as_array().ok_or_else(|| GsError::Filter {
                    message: "CQL2-JSON 'in' second argument must be an array".to_owned(),
                })?;
                let mut items = Vec::with_capacity(list_arr.len());
                for item in list_arr {
                    items.push(self.parse_value(item)?);
                }
                self.bump_node()?;
                Ok(Expr::InList {
                    expr: Box::new(expr),
                    items,
                    negated: false,
                })
            }
            "isnull" => {
                if raw_args.len() != 1 {
                    return Err(GsError::Filter {
                        message: format!(
                            "CQL2-JSON 'isNull' requires 1 argument, got {}",
                            raw_args.len()
                        ),
                    });
                }
                let expr = self.parse_value(&raw_args[0])?;
                self.bump_node()?;
                Ok(Expr::IsNull {
                    expr: Box::new(expr),
                    negated: false,
                })
            }
            "s_intersects" | "s_contains" | "s_within" | "s_disjoint" | "s_touches"
            | "s_overlaps" | "s_crosses" | "s_equals" | "s_bbox" | "bbox" => {
                if raw_args.len() != 2 {
                    return Err(GsError::Filter {
                        message: format!(
                            "CQL2-JSON spatial op '{op_name}' requires 2 arguments, got {}",
                            raw_args.len()
                        ),
                    });
                }
                let sp = match lower.as_str() {
                    "s_intersects" => SpatialOp::Intersects,
                    "s_contains" => SpatialOp::Contains,
                    "s_within" => SpatialOp::Within,
                    "s_disjoint" => SpatialOp::Disjoint,
                    "s_touches" => SpatialOp::Touches,
                    "s_overlaps" => SpatialOp::Overlaps,
                    "s_crosses" => SpatialOp::Crosses,
                    "s_equals" => SpatialOp::Equals,
                    "s_bbox" | "bbox" => SpatialOp::BBox,
                    _ => unreachable!(),
                };
                let left = self.parse_value(&raw_args[0])?;
                let right = self.parse_value(&raw_args[1])?;
                self.bump_node()?;
                Ok(Expr::Spatial {
                    op: sp,
                    left: Box::new(left),
                    right: Box::new(right),
                    distance: None,
                    units: None,
                })
            }
            "s_dwithin" | "dwithin" | "s_beyond" | "beyond" => {
                if raw_args.len() < 3 || raw_args.len() > 4 {
                    return Err(GsError::Filter {
                        message: format!(
                            "CQL2-JSON '{op_name}' requires 3 or 4 arguments, got {}",
                            raw_args.len()
                        ),
                    });
                }
                let sp = if lower.ends_with("dwithin") {
                    SpatialOp::DWithin
                } else {
                    SpatialOp::Beyond
                };
                let left = self.parse_value(&raw_args[0])?;
                let right = self.parse_value(&raw_args[1])?;
                let distance = raw_args[2]
                    .as_f64()
                    .filter(|d| d.is_finite())
                    .ok_or_else(|| GsError::Filter {
                        message: format!("CQL2-JSON '{op_name}' distance must be a finite number"),
                    })?;
                let units = if raw_args.len() == 4 {
                    Some(
                        raw_args[3]
                            .as_str()
                            .ok_or_else(|| GsError::Filter {
                                message: format!("CQL2-JSON '{op_name}' units must be a string"),
                            })?
                            .to_owned(),
                    )
                } else {
                    None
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
            "resourceid" | "in_ids" => {
                let ids: Vec<String> = raw_args
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .map(ToOwned::to_owned)
                            .ok_or_else(|| GsError::Filter {
                                message: "resourceId arguments must be strings".to_owned(),
                            })
                    })
                    .collect::<GsResult<_>>()?;
                self.bump_node()?;
                Ok(Expr::ResourceId(ids))
            }
            _ => {
                if let Some(tp) = TemporalOp::from_cql2_name(&lower) {
                    if raw_args.len() != 2 {
                        return Err(GsError::Filter {
                            message: format!(
                                "CQL2-JSON temporal op '{op_name}' requires 2 arguments, got {}",
                                raw_args.len()
                            ),
                        });
                    }
                    let left = self.parse_value(&raw_args[0])?;
                    let right = self.parse_value(&raw_args[1])?;
                    self.bump_node()?;
                    return Ok(Expr::Temporal {
                        op: tp,
                        left: Box::new(left),
                        right: Box::new(right),
                    });
                }

                if let Some(ap) = ArrayOp::from_cql2_name(&lower) {
                    if raw_args.len() != 2 {
                        return Err(GsError::Filter {
                            message: format!(
                                "CQL2-JSON array op '{op_name}' requires 2 arguments, got {}",
                                raw_args.len()
                            ),
                        });
                    }
                    let left = self.parse_value(&raw_args[0])?;
                    let right = self.parse_value(&raw_args[1])?;
                    self.bump_node()?;
                    return Ok(Expr::Array {
                        op: ap,
                        left: Box::new(left),
                        right: Box::new(right),
                    });
                }

                let mut parsed_args = Vec::with_capacity(raw_args.len());
                for a in raw_args {
                    parsed_args.push(self.parse_value(a)?);
                }
                self.bump_node()?;
                Ok(Expr::Function {
                    name: op_name.to_owned(),
                    args: parsed_args,
                })
            }
        }
    }
}

/// Parse a CQL2-JSON string into an [`Expr`] with DoS limits enforced.
pub fn parse_cql2_json(input: &str, limits: &ParserLimits) -> GsResult<Expr> {
    limits.check_input_size(input)?;
    let value: Value = serde_json::from_str(input).map_err(|e| GsError::Filter {
        message: format!("invalid CQL2-JSON syntax: {e}"),
    })?;
    parse_cql2_json_value(&value, limits)
}

/// Parse an already-decoded `serde_json::Value` as CQL2-JSON with DoS limits enforced.
pub fn parse_cql2_json_value(value: &Value, limits: &ParserLimits) -> GsResult<Expr> {
    let mut parser = JsonParser::new(*limits);
    let expr = parser.parse_value(value)?;
    expr.validate_limits(limits)?;
    Ok(expr)
}
