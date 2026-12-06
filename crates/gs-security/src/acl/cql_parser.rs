//! Built-in clean-room CQL2-Text subset parser & evaluator for ACL row filters (`ACL-07`, `EXP-20`).
//!
//! Used as the default fallback when no external `Arc<dyn gs_cql2::FilterEngine>` is injected,
//! ensuring `gs-security` compiles, parses, and enforces row-level CQL2 predicates standalone
//! with strict AST depth and node-count DoS limits.

use gs_cql2::{BinaryOp, Expr, Literal};
use gs_kernel::{GsError, GsResult};
use gs_store_api::PropertyValue;
use std::collections::BTreeMap;

/// Default maximum nesting depth for ACL CQL2 expressions (`EXP-20`).
pub const MAX_ACL_CQL_DEPTH: usize = 32;

/// Default maximum AST node count for ACL CQL2 expressions (`EXP-20`).
pub const MAX_ACL_CQL_NODES: usize = 512;

/// Parse a CQL2-Text boolean filter expression into a [`gs_cql2::Expr`] AST.
pub fn parse_cql2_filter(input: &str) -> GsResult<Expr> {
    let tokens = tokenize(input)?;
    let mut parser = Parser {
        tokens,
        pos: 0,
        depth: 0,
    };
    let expr = parser.parse_or()?;
    if !parser.is_eof() {
        return Err(GsError::Filter {
            message: format!(
                "unexpected trailing token in ACL CQL2 filter at position {}",
                parser.pos
            ),
        });
    }
    if expr.node_count() > MAX_ACL_CQL_NODES {
        return Err(GsError::Filter {
            message: format!(
                "ACL CQL2 filter exceeds maximum AST complexity ({MAX_ACL_CQL_NODES} nodes)"
            ),
        });
    }
    Ok(expr)
}

/// Evaluate a boolean [`Expr`] in memory against a feature's [`PropertyValue`] map.
///
/// Used by write-ACL validation (`ACL-07`, `WFST-09`) when no external `FilterEngine` is wired.
pub fn evaluate_boolean_expr(
    expr: &Expr,
    properties: &BTreeMap<String, PropertyValue>,
) -> GsResult<bool> {
    match eval_value(expr, properties)? {
        Literal::Bool(b) => Ok(b),
        Literal::Null => Ok(false),
        other => Err(GsError::Filter {
            message: format!("ACL filter expression did not evaluate to boolean (got {other:?})"),
        }),
    }
}

fn eval_value(expr: &Expr, props: &BTreeMap<String, PropertyValue>) -> GsResult<Literal> {
    match expr {
        Expr::Literal(lit) => Ok(lit.clone()),
        Expr::Property(name) => Ok(props
            .get(name)
            .map(PropertyValue::to_cql_literal)
            .unwrap_or(Literal::Null)),
        Expr::Not(inner) => match eval_value(inner, props)? {
            Literal::Bool(b) => Ok(Literal::Bool(!b)),
            Literal::Null => Ok(Literal::Bool(false)),
            _ => Err(GsError::Filter {
                message: "NOT requires a boolean operand".to_owned(),
            }),
        },
        Expr::Binary { op, left, right } => match op {
            BinaryOp::And => {
                let l = matches!(eval_value(left, props)?, Literal::Bool(true));
                if !l {
                    return Ok(Literal::Bool(false));
                }
                let r = matches!(eval_value(right, props)?, Literal::Bool(true));
                Ok(Literal::Bool(r))
            }
            BinaryOp::Or => {
                let l = matches!(eval_value(left, props)?, Literal::Bool(true));
                if l {
                    return Ok(Literal::Bool(true));
                }
                let r = matches!(eval_value(right, props)?, Literal::Bool(true));
                Ok(Literal::Bool(r))
            }
            BinaryOp::Eq
            | BinaryOp::Neq
            | BinaryOp::Lt
            | BinaryOp::Lte
            | BinaryOp::Gt
            | BinaryOp::Gte => {
                let l = eval_value(left, props)?;
                let r = eval_value(right, props)?;
                Ok(Literal::Bool(compare_literals(*op, &l, &r)))
            }
            _ => Err(GsError::Filter {
                message: format!(
                    "unsupported arithmetic operator {op:?} in built-in ACL evaluator"
                ),
            }),
        },
        Expr::IsNull { expr, negated } => {
            let is_null = matches!(eval_value(expr, props)?, Literal::Null);
            Ok(Literal::Bool(if *negated { !is_null } else { is_null }))
        }
        Expr::InList {
            expr,
            items,
            negated,
        } => {
            let lhs = eval_value(expr, props)?;
            if matches!(lhs, Literal::Null) {
                return Ok(Literal::Bool(false));
            }
            let mut found = false;
            for item in items {
                let rhs = eval_value(item, props)?;
                if compare_literals(BinaryOp::Eq, &lhs, &rhs) {
                    found = true;
                    break;
                }
            }
            Ok(Literal::Bool(if *negated { !found } else { found }))
        }
        Expr::Between {
            expr,
            low,
            high,
            negated,
        } => {
            let val = eval_value(expr, props)?;
            let lo = eval_value(low, props)?;
            let hi = eval_value(high, props)?;
            let inside = compare_literals(BinaryOp::Gte, &val, &lo)
                && compare_literals(BinaryOp::Lte, &val, &hi);
            Ok(Literal::Bool(if *negated { !inside } else { inside }))
        }
        Expr::Like {
            expr,
            pattern,
            case_insensitive,
            escape,
        } => {
            let Literal::String(val) = eval_value(expr, props)? else {
                return Ok(Literal::Bool(false));
            };
            Ok(Literal::Bool(sql_like_match(
                &val,
                pattern,
                *case_insensitive,
                escape.unwrap_or('\\'),
            )))
        }
        other => Err(GsError::Filter {
            message: format!("expression kind {other:?} requires external FilterEngine"),
        }),
    }
}

fn compare_literals(op: BinaryOp, left: &Literal, right: &Literal) -> bool {
    if matches!(left, Literal::Null) || matches!(right, Literal::Null) {
        return false;
    }
    match (left, right) {
        (Literal::Int(a), Literal::Int(b)) => match op {
            BinaryOp::Eq => a == b,
            BinaryOp::Neq => a != b,
            BinaryOp::Lt => a < b,
            BinaryOp::Lte => a <= b,
            BinaryOp::Gt => a > b,
            BinaryOp::Gte => a >= b,
            _ => false,
        },
        (Literal::Float(a), Literal::Float(b)) => cmp_f64(op, *a, *b),
        (Literal::Int(a), Literal::Float(b)) => cmp_f64(op, *a as f64, *b),
        (Literal::Float(a), Literal::Int(b)) => cmp_f64(op, *a, *b as f64),
        (Literal::String(a), Literal::String(b)) => match op {
            BinaryOp::Eq => a == b,
            BinaryOp::Neq => a != b,
            BinaryOp::Lt => a < b,
            BinaryOp::Lte => a <= b,
            BinaryOp::Gt => a > b,
            BinaryOp::Gte => a >= b,
            _ => false,
        },
        (Literal::Bool(a), Literal::Bool(b)) => match op {
            BinaryOp::Eq => a == b,
            BinaryOp::Neq => a != b,
            _ => false,
        },
        _ => false,
    }
}

fn cmp_f64(op: BinaryOp, a: f64, b: f64) -> bool {
    match op {
        BinaryOp::Eq => (a - b).abs() <= f64::EPSILON,
        BinaryOp::Neq => (a - b).abs() > f64::EPSILON,
        BinaryOp::Lt => a < b,
        BinaryOp::Lte => a <= b,
        BinaryOp::Gt => a > b,
        BinaryOp::Gte => a >= b,
        _ => false,
    }
}

fn sql_like_match(text: &str, pattern: &str, case_insensitive: bool, escape: char) -> bool {
    let t: Vec<char> = if case_insensitive {
        text.to_lowercase().chars().collect()
    } else {
        text.chars().collect()
    };
    let p_raw: Vec<char> = if case_insensitive {
        pattern.to_lowercase().chars().collect()
    } else {
        pattern.chars().collect()
    };

    // Parse escaped pattern into tokens: WildcardAny (%), WildcardOne (_), Literal(c).
    enum PatTok {
        Any,
        One,
        Lit(char),
    }
    let mut pat = Vec::with_capacity(p_raw.len());
    let mut i = 0;
    while i < p_raw.len() {
        let ch = p_raw[i];
        if ch == escape && i + 1 < p_raw.len() {
            pat.push(PatTok::Lit(p_raw[i + 1]));
            i += 2;
        } else if ch == '%' {
            pat.push(PatTok::Any);
            i += 1;
        } else if ch == '_' {
            pat.push(PatTok::One);
            i += 1;
        } else {
            pat.push(PatTok::Lit(ch));
            i += 1;
        }
    }

    // Dynamic programming O(|t| * |p|), immune to catastrophic backtracking.
    let mut dp = vec![false; pat.len() + 1];
    dp[0] = true;
    for (j, tok) in pat.iter().enumerate() {
        if matches!(tok, PatTok::Any) {
            dp[j + 1] = dp[j];
        }
    }
    for &ch in &t {
        let mut next = vec![false; pat.len() + 1];
        for (j, tok) in pat.iter().enumerate() {
            next[j + 1] = match tok {
                PatTok::Any => next[j] || dp[j + 1],
                PatTok::One => dp[j],
                PatTok::Lit(pc) => dp[j] && *pc == ch,
            };
        }
        dp = next;
    }
    dp[pat.len()]
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Ident(String),
    StringLit(String),
    IntLit(i64),
    FloatLit(f64),
    LParen,
    RParen,
    Comma,
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    And,
    Or,
    Not,
    In,
    Is,
    Null,
    Between,
    Like,
    Ilike,
    True,
    False,
}

fn tokenize(input: &str) -> GsResult<Vec<Token>> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        match ch {
            '(' => {
                out.push(Token::LParen);
                i += 1;
            }
            ')' => {
                out.push(Token::RParen);
                i += 1;
            }
            ',' => {
                out.push(Token::Comma);
                i += 1;
            }
            '=' => {
                out.push(Token::Eq);
                i += 1;
            }
            '!' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    out.push(Token::Neq);
                    i += 2;
                } else {
                    return Err(GsError::Filter {
                        message: "unexpected '!' in ACL CQL2 filter".to_owned(),
                    });
                }
            }
            '<' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    out.push(Token::Lte);
                    i += 2;
                } else if i + 1 < chars.len() && chars[i + 1] == '>' {
                    out.push(Token::Neq);
                    i += 2;
                } else {
                    out.push(Token::Lt);
                    i += 1;
                }
            }
            '>' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    out.push(Token::Gte);
                    i += 2;
                } else {
                    out.push(Token::Gt);
                    i += 1;
                }
            }
            '\'' => {
                i += 1;
                let mut s = String::new();
                let mut closed = false;
                while i < chars.len() {
                    if chars[i] == '\'' {
                        if i + 1 < chars.len() && chars[i + 1] == '\'' {
                            s.push('\'');
                            i += 2;
                        } else {
                            i += 1;
                            closed = true;
                            break;
                        }
                    } else {
                        s.push(chars[i]);
                        i += 1;
                    }
                }
                if !closed {
                    return Err(GsError::Filter {
                        message: "unterminated string literal in ACL CQL2 filter".to_owned(),
                    });
                }
                out.push(Token::StringLit(s));
            }
            '"' => {
                i += 1;
                let mut ident = String::new();
                let mut closed = false;
                while i < chars.len() {
                    if chars[i] == '"' {
                        if i + 1 < chars.len() && chars[i + 1] == '"' {
                            ident.push('"');
                            i += 2;
                        } else {
                            i += 1;
                            closed = true;
                            break;
                        }
                    } else {
                        ident.push(chars[i]);
                        i += 1;
                    }
                }
                if !closed || ident.is_empty() {
                    return Err(GsError::Filter {
                        message: "unterminated or empty quoted identifier in ACL CQL2 filter"
                            .to_owned(),
                    });
                }
                out.push(Token::Ident(ident));
            }
            c if c.is_ascii_digit()
                || (c == '-' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit()) =>
            {
                let start = i;
                if c == '-' {
                    i += 1;
                }
                let mut is_float = false;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    if chars[i] == '.' {
                        if is_float {
                            break;
                        }
                        is_float = true;
                    }
                    i += 1;
                }
                let num_str: String = chars[start..i].iter().collect();
                if is_float {
                    let f: f64 = num_str.parse().map_err(|_| GsError::Filter {
                        message: format!("invalid float literal '{num_str}'"),
                    })?;
                    out.push(Token::FloatLit(f));
                } else {
                    let n: i64 = num_str.parse().map_err(|_| GsError::Filter {
                        message: format!("invalid integer literal '{num_str}'"),
                    })?;
                    out.push(Token::IntLit(n));
                }
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '_' | '.' | '-'))
                {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let tok = match word.to_ascii_uppercase().as_str() {
                    "AND" => Token::And,
                    "OR" => Token::Or,
                    "NOT" => Token::Not,
                    "IN" => Token::In,
                    "IS" => Token::Is,
                    "NULL" => Token::Null,
                    "BETWEEN" => Token::Between,
                    "LIKE" => Token::Like,
                    "ILIKE" => Token::Ilike,
                    "TRUE" => Token::True,
                    "FALSE" => Token::False,
                    _ => Token::Ident(word),
                };
                out.push(tok);
            }
            other => {
                return Err(GsError::Filter {
                    message: format!("unexpected character '{other}' in ACL CQL2 filter"),
                });
            }
        }
    }

    if out.is_empty() {
        return Err(GsError::Filter {
            message: "ACL CQL2 filter must not be empty".to_owned(),
        });
    }
    Ok(out)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn is_eof(&self) -> bool {
        self.pos >= self.tokens.len()
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        if self.pos < self.tokens.len() {
            let tok = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(tok)
        } else {
            None
        }
    }

    fn enter(&mut self) -> GsResult<()> {
        self.depth += 1;
        if self.depth > MAX_ACL_CQL_DEPTH {
            return Err(GsError::Filter {
                message: format!(
                    "ACL CQL2 filter exceeds maximum nesting depth ({MAX_ACL_CQL_DEPTH})"
                ),
            });
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn parse_or(&mut self) -> GsResult<Expr> {
        self.enter()?;
        let mut lhs = self.parse_and()?;
        while matches!(self.peek(), Some(Token::Or)) {
            self.next();
            let rhs = self.parse_and()?;
            lhs = lhs.or(rhs);
        }
        self.leave();
        Ok(lhs)
    }

    fn parse_and(&mut self) -> GsResult<Expr> {
        self.enter()?;
        let mut lhs = self.parse_not()?;
        while matches!(self.peek(), Some(Token::And)) {
            self.next();
            let rhs = self.parse_not()?;
            lhs = lhs.and(rhs);
        }
        self.leave();
        Ok(lhs)
    }

    fn parse_not(&mut self) -> GsResult<Expr> {
        self.enter()?;
        let res = if matches!(self.peek(), Some(Token::Not)) {
            self.next();
            let inner = self.parse_not()?;
            Ok(inner.negate())
        } else {
            self.parse_predicate()
        };
        self.leave();
        res
    }

    fn parse_predicate(&mut self) -> GsResult<Expr> {
        if matches!(self.peek(), Some(Token::LParen)) {
            self.next();
            let inner = self.parse_or()?;
            if !matches!(self.next(), Some(Token::RParen)) {
                return Err(GsError::Filter {
                    message: "expected closing ')' in ACL CQL2 filter".to_owned(),
                });
            }
            return Ok(inner);
        }

        let lhs = self.parse_atom()?;
        match self.peek() {
            Some(Token::Eq) => {
                self.next();
                let rhs = self.parse_atom()?;
                Ok(Expr::Binary {
                    op: BinaryOp::Eq,
                    left: Box::new(lhs),
                    right: Box::new(rhs),
                })
            }
            Some(Token::Neq) => {
                self.next();
                let rhs = self.parse_atom()?;
                Ok(Expr::Binary {
                    op: BinaryOp::Neq,
                    left: Box::new(lhs),
                    right: Box::new(rhs),
                })
            }
            Some(Token::Lt) => {
                self.next();
                let rhs = self.parse_atom()?;
                Ok(Expr::Binary {
                    op: BinaryOp::Lt,
                    left: Box::new(lhs),
                    right: Box::new(rhs),
                })
            }
            Some(Token::Lte) => {
                self.next();
                let rhs = self.parse_atom()?;
                Ok(Expr::Binary {
                    op: BinaryOp::Lte,
                    left: Box::new(lhs),
                    right: Box::new(rhs),
                })
            }
            Some(Token::Gt) => {
                self.next();
                let rhs = self.parse_atom()?;
                Ok(Expr::Binary {
                    op: BinaryOp::Gt,
                    left: Box::new(lhs),
                    right: Box::new(rhs),
                })
            }
            Some(Token::Gte) => {
                self.next();
                let rhs = self.parse_atom()?;
                Ok(Expr::Binary {
                    op: BinaryOp::Gte,
                    left: Box::new(lhs),
                    right: Box::new(rhs),
                })
            }
            Some(Token::Is) => {
                self.next();
                let negated = if matches!(self.peek(), Some(Token::Not)) {
                    self.next();
                    true
                } else {
                    false
                };
                if !matches!(self.next(), Some(Token::Null)) {
                    return Err(GsError::Filter {
                        message: "expected NULL after IS in ACL CQL2 filter".to_owned(),
                    });
                }
                Ok(Expr::IsNull {
                    expr: Box::new(lhs),
                    negated,
                })
            }
            Some(Token::Not) => {
                self.next();
                self.parse_postfix(lhs, true)
            }
            Some(Token::In | Token::Between | Token::Like | Token::Ilike) => {
                self.parse_postfix(lhs, false)
            }
            _ => Ok(lhs),
        }
    }

    fn parse_postfix(&mut self, lhs: Expr, negated: bool) -> GsResult<Expr> {
        match self.next() {
            Some(Token::In) => {
                if !matches!(self.next(), Some(Token::LParen)) {
                    return Err(GsError::Filter {
                        message: "expected '(' after IN".to_owned(),
                    });
                }
                let mut items = Vec::new();
                loop {
                    items.push(self.parse_atom()?);
                    match self.peek() {
                        Some(Token::Comma) => {
                            self.next();
                        }
                        Some(Token::RParen) => {
                            self.next();
                            break;
                        }
                        _ => {
                            return Err(GsError::Filter {
                                message: "expected ',' or ')' inside IN list".to_owned(),
                            });
                        }
                    }
                }
                Ok(Expr::InList {
                    expr: Box::new(lhs),
                    items,
                    negated,
                })
            }
            Some(Token::Between) => {
                let low = self.parse_atom()?;
                if !matches!(self.next(), Some(Token::And)) {
                    return Err(GsError::Filter {
                        message: "expected AND inside BETWEEN clause".to_owned(),
                    });
                }
                let high = self.parse_atom()?;
                Ok(Expr::Between {
                    expr: Box::new(lhs),
                    low: Box::new(low),
                    high: Box::new(high),
                    negated,
                })
            }
            Some(Token::Like | Token::Ilike) => {
                let case_insensitive = matches!(self.tokens[self.pos - 1], Token::Ilike);
                let Some(Token::StringLit(pattern)) = self.next() else {
                    return Err(GsError::Filter {
                        message: "expected string pattern after LIKE/ILIKE".to_owned(),
                    });
                };
                let expr = Expr::Like {
                    expr: Box::new(lhs),
                    pattern,
                    case_insensitive,
                    escape: Some('\\'),
                };
                Ok(if negated { expr.negate() } else { expr })
            }
            _ => Err(GsError::Filter {
                message: "expected IN, BETWEEN, LIKE, or ILIKE after NOT".to_owned(),
            }),
        }
    }

    fn parse_atom(&mut self) -> GsResult<Expr> {
        match self.next() {
            Some(Token::Ident(name)) => Ok(Expr::Property(name)),
            Some(Token::StringLit(s)) => Ok(Expr::Literal(Literal::String(s))),
            Some(Token::IntLit(i)) => Ok(Expr::Literal(Literal::Int(i))),
            Some(Token::FloatLit(f)) => Ok(Expr::Literal(Literal::Float(f))),
            Some(Token::True) => Ok(Expr::Literal(Literal::Bool(true))),
            Some(Token::False) => Ok(Expr::Literal(Literal::Bool(false))),
            Some(Token::Null) => Ok(Expr::Literal(Literal::Null)),
            other => Err(GsError::Filter {
                message: format!("unexpected token {other:?} in ACL CQL2 filter"),
            }),
        }
    }
}
