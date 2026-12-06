//! Clean-room recursive-descent lexer and parser for CQL2-Text, Classic CQL, and ECQL
//! (`EXP-02`, `EXP-03`, `EXP-04`, `EXP-08`..`EXP-12`, `EXP-20`).
//!
//! Standards referenced:
//! - OGC 21-065r2 (CQL2-Text BNF grammar)
//! - OGC CSW 2.0.2 CQL / public ECQL predicate conventions

use crate::ast::{
    ArrayOp, BinaryOp, Expr, FilterDialect, Literal, ParserLimits, SpatialOp, TemporalOp,
};
use crate::geom::{
    make_interval, parse_date_literal, parse_interval_bound, parse_timestamp_literal, parse_wkt,
};
use chrono::{Duration, TimeZone, Utc};
use gs_kernel::{BBox2D, GsError, GsResult, Iso8601Temporal, IsoDuration};

#[derive(Debug, Clone, PartialEq)]
enum TokenKind {
    Ident(String),
    QuotedIdent(String),
    String(String),
    Int(i64),
    Float(f64),
    IsoTemporal(String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Eof,
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokenKind,
    start: usize,
    end: usize,
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    dialect: FilterDialect,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str, dialect: FilterDialect) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            dialect,
        }
    }

    fn is_cql_legacy(&self) -> bool {
        matches!(self.dialect, FilterDialect::Cql | FilterDialect::Ecql)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn tokenize_all(&mut self, max_tokens: usize) -> GsResult<Vec<Token>> {
        let mut tokens = Vec::new();
        loop {
            self.skip_ws();
            let start = self.pos;
            let Some(b) = self.peek() else {
                tokens.push(Token {
                    kind: TokenKind::Eof,
                    start,
                    end: start,
                });
                break;
            };

            if tokens.len() >= max_tokens {
                return Err(GsError::Filter {
                    message: format!("filter token count exceeded safety limit {max_tokens}"),
                });
            }

            let kind = match b {
                b'(' => {
                    self.pos += 1;
                    TokenKind::LParen
                }
                b')' => {
                    self.pos += 1;
                    TokenKind::RParen
                }
                b'[' => {
                    self.pos += 1;
                    TokenKind::LBracket
                }
                b']' => {
                    self.pos += 1;
                    TokenKind::RBracket
                }
                b',' => {
                    self.pos += 1;
                    TokenKind::Comma
                }
                b'+' => {
                    self.pos += 1;
                    TokenKind::Plus
                }
                b'-' => {
                    self.pos += 1;
                    TokenKind::Minus
                }
                b'*' => {
                    self.pos += 1;
                    TokenKind::Star
                }
                b'/' => {
                    self.pos += 1;
                    TokenKind::Slash
                }
                b'%' => {
                    self.pos += 1;
                    TokenKind::Percent
                }
                b'^' => {
                    self.pos += 1;
                    TokenKind::Caret
                }
                b'=' => {
                    self.pos += 1;
                    TokenKind::Eq
                }
                b'!' => {
                    if self.peek_at(1) == Some(b'=') {
                        self.pos += 2;
                        TokenKind::Neq
                    } else {
                        return Err(GsError::Filter {
                            message: format!(
                                "unexpected '!' at byte offset {start} (expected '!=')"
                            ),
                        });
                    }
                }
                b'<' => match self.peek_at(1) {
                    Some(b'=') => {
                        self.pos += 2;
                        TokenKind::Lte
                    }
                    Some(b'>') => {
                        self.pos += 2;
                        TokenKind::Neq
                    }
                    _ => {
                        self.pos += 1;
                        TokenKind::Lt
                    }
                },
                b'>' => {
                    if self.peek_at(1) == Some(b'=') {
                        self.pos += 2;
                        TokenKind::Gte
                    } else {
                        self.pos += 1;
                        TokenKind::Gt
                    }
                }
                b'\'' => self.lex_single_quoted()?,
                b'"' => self.lex_double_quoted()?,
                b'0'..=b'9' => {
                    if self.is_cql_legacy() && self.looks_like_iso_temporal() {
                        self.lex_iso_temporal()
                    } else {
                        self.lex_number()?
                    }
                }
                b'.' if self.peek_at(1).is_some_and(|c| c.is_ascii_digit()) => self.lex_number()?,
                b'A'..=b'Z' | b'a'..=b'z' | b'_' => self.lex_ident(),
                other => {
                    // Allow UTF-8 non-ASCII letters inside identifiers if valid char
                    if other >= 0x80 {
                        self.lex_unicode_ident()?
                    } else {
                        return Err(GsError::Filter {
                            message: format!(
                                "unexpected character '{}' at byte offset {start}",
                                other as char
                            ),
                        });
                    }
                }
            };

            let end = self.pos;
            tokens.push(Token { kind, start, end });
        }
        Ok(tokens)
    }

    fn lex_single_quoted(&mut self) -> GsResult<TokenKind> {
        let start = self.pos;
        self.pos += 1; // opening '
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let ch = self.src[self.pos..]
                .chars()
                .next()
                .ok_or_else(|| GsError::Filter {
                    message: "unexpected end of string literal".to_owned(),
                })?;
            self.pos += ch.len_utf8();
            if ch == '\'' {
                if self.peek() == Some(b'\'') {
                    self.pos += 1;
                    out.push('\'');
                } else {
                    return Ok(TokenKind::String(out));
                }
            } else {
                out.push(ch);
            }
        }
        Err(GsError::Filter {
            message: format!("unterminated string literal starting at byte offset {start}"),
        })
    }

    fn lex_double_quoted(&mut self) -> GsResult<TokenKind> {
        let start = self.pos;
        self.pos += 1; // opening "
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let ch = self.src[self.pos..]
                .chars()
                .next()
                .ok_or_else(|| GsError::Filter {
                    message: "unexpected end of quoted identifier".to_owned(),
                })?;
            self.pos += ch.len_utf8();
            if ch == '"' {
                if self.peek() == Some(b'"') {
                    self.pos += 1;
                    out.push('"');
                } else {
                    if out.is_empty() {
                        return Err(GsError::Filter {
                            message: format!("empty quoted identifier at byte offset {start}"),
                        });
                    }
                    return Ok(TokenKind::QuotedIdent(out));
                }
            } else {
                out.push(ch);
            }
        }
        Err(GsError::Filter {
            message: format!("unterminated quoted identifier starting at byte offset {start}"),
        })
    }

    fn looks_like_iso_temporal(&self) -> bool {
        // Matches YYYY-MM-DDT... or YYYY-MM-DD/...
        let rem = &self.bytes[self.pos..];
        if rem.len() < 11 {
            return false;
        }
        rem[0].is_ascii_digit()
            && rem[1].is_ascii_digit()
            && rem[2].is_ascii_digit()
            && rem[3].is_ascii_digit()
            && rem[4] == b'-'
            && rem[5].is_ascii_digit()
            && rem[6].is_ascii_digit()
            && rem[7] == b'-'
            && rem[8].is_ascii_digit()
            && rem[9].is_ascii_digit()
            && matches!(rem[10], b'T' | b't' | b'/')
    }

    fn lex_iso_temporal(&mut self) -> TokenKind {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b':' | b'.' | b'/' | b'+') {
                self.pos += 1;
            } else {
                break;
            }
        }
        TokenKind::IsoTemporal(self.src[start..self.pos].to_owned())
    }

    fn lex_number(&mut self) -> GsResult<TokenKind> {
        let start = self.pos;
        let mut is_float = false;

        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.pos == exp_start {
                return Err(GsError::Filter {
                    message: format!("invalid exponent in number at byte offset {start}"),
                });
            }
        }

        let slice = &self.src[start..self.pos];
        if is_float {
            let v: f64 = slice.parse().map_err(|_| GsError::Filter {
                message: format!("invalid float literal '{slice}' at byte offset {start}"),
            })?;
            if !v.is_finite() {
                return Err(GsError::Filter {
                    message: format!("non-finite float literal '{slice}' at byte offset {start}"),
                });
            }
            Ok(TokenKind::Float(v))
        } else {
            let v: i64 = slice.parse().map_err(|_| GsError::Filter {
                message: format!("invalid integer literal '{slice}' at byte offset {start}"),
            })?;
            Ok(TokenKind::Int(v))
        }
    }

    fn lex_ident(&mut self) -> TokenKind {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric()
                || b == b'_'
                || ((b == b'.' || b == b':')
                    && self
                        .peek_at(1)
                        .is_some_and(|next| next.is_ascii_alphabetic() || next == b'_'))
            {
                self.pos += 1;
            } else {
                break;
            }
        }
        TokenKind::Ident(self.src[start..self.pos].to_owned())
    }

    fn lex_unicode_ident(&mut self) -> GsResult<TokenKind> {
        let start = self.pos;
        let first = self.src[self.pos..]
            .chars()
            .next()
            .ok_or_else(|| GsError::Filter {
                message: "unexpected EOF".to_owned(),
            })?;
        if !first.is_alphabetic() && first != '_' {
            return Err(GsError::Filter {
                message: format!("unexpected character '{first}' at byte offset {start}"),
            });
        }
        self.pos += first.len_utf8();
        while let Some(ch) = self.src[self.pos..].chars().next() {
            if ch.is_alphanumeric() || ch == '_' {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        Ok(TokenKind::Ident(self.src[start..self.pos].to_owned()))
    }
}

struct TextParser<'a> {
    src: &'a str,
    tokens: Vec<Token>,
    idx: usize,
    dialect: FilterDialect,
    limits: ParserLimits,
    depth: usize,
    nodes: usize,
}

impl<'a> TextParser<'a> {
    fn new(src: &'a str, tokens: Vec<Token>, dialect: FilterDialect, limits: ParserLimits) -> Self {
        Self {
            src,
            tokens,
            idx: 0,
            dialect,
            limits,
            depth: 0,
            nodes: 0,
        }
    }

    fn is_cql_legacy(&self) -> bool {
        matches!(self.dialect, FilterDialect::Cql | FilterDialect::Ecql)
    }

    fn enter(&mut self) -> GsResult<()> {
        self.depth += 1;
        if self.depth > self.limits.max_depth {
            return Err(GsError::Filter {
                message: format!(
                    "filter nesting depth exceeded maximum allowed depth {}",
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
                    "filter AST node count exceeded maximum allowed nodes {}",
                    self.limits.max_nodes
                ),
            });
        }
        Ok(())
    }

    fn current(&self) -> &Token {
        self.tokens
            .get(self.idx)
            .unwrap_or_else(|| self.tokens.last().expect("tokens has Eof"))
    }

    fn peek_next(&self) -> &Token {
        self.tokens
            .get(self.idx + 1)
            .unwrap_or_else(|| self.tokens.last().expect("tokens has Eof"))
    }

    fn advance(&mut self) -> Token {
        let tok = self.current().clone();
        if self.idx + 1 < self.tokens.len() {
            self.idx += 1;
        }
        tok
    }

    fn is_keyword(&self, kw: &str) -> bool {
        matches!(&self.current().kind, TokenKind::Ident(s) if s.eq_ignore_ascii_case(kw))
    }

    fn eat_keyword(&mut self, kw: &str) -> bool {
        if self.is_keyword(kw) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect_token(&mut self, expected: &TokenKind, label: &str) -> GsResult<Token> {
        if &self.current().kind == expected {
            Ok(self.advance())
        } else {
            Err(GsError::Filter {
                message: format!(
                    "expected {label} at byte offset {}, found {:?}",
                    self.current().start,
                    self.current().kind
                ),
            })
        }
    }

    fn parse_root(&mut self) -> GsResult<Expr> {
        let expr = self.parse_or()?;
        if self.current().kind != TokenKind::Eof {
            return Err(GsError::Filter {
                message: format!(
                    "unexpected trailing token {:?} at byte offset {}",
                    self.current().kind,
                    self.current().start
                ),
            });
        }
        expr.validate_limits(&self.limits)?;
        Ok(expr)
    }

    fn parse_or(&mut self) -> GsResult<Expr> {
        let mut left = self.parse_and()?;
        while self.eat_keyword("OR") {
            let right = self.parse_and()?;
            self.bump_node()?;
            left = Expr::binary(BinaryOp::Or, left, right);
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> GsResult<Expr> {
        let mut left = self.parse_not()?;
        while self.eat_keyword("AND") {
            let right = self.parse_not()?;
            self.bump_node()?;
            left = Expr::binary(BinaryOp::And, left, right);
        }
        Ok(left)
    }

    fn parse_not(&mut self) -> GsResult<Expr> {
        if self.eat_keyword("NOT") {
            self.enter()?;
            let res = (|| {
                let inner = self.parse_not()?;
                self.bump_node()?;
                Ok(Expr::Not(Box::new(inner)))
            })();
            self.leave();
            res
        } else {
            self.parse_predicate()
        }
    }

    fn parse_predicate(&mut self) -> GsResult<Expr> {
        // ECQL standalone feature ID filter: `IN ('fid.1', 'fid.2')`
        if self.dialect == FilterDialect::Ecql
            && self.is_keyword("IN")
            && self.peek_next().kind == TokenKind::LParen
        {
            self.advance(); // IN
            self.expect_token(&TokenKind::LParen, "'('")?;
            let mut ids = Vec::new();
            if self.current().kind != TokenKind::RParen {
                loop {
                    match self.advance().kind {
                        TokenKind::String(s) => ids.push(s),
                        TokenKind::Int(i) => ids.push(i.to_string()),
                        other => {
                            return Err(GsError::Filter {
                                message: format!(
                                    "expected feature ID string in ECQL IN(...), found {other:?}"
                                ),
                            });
                        }
                    }
                    if self.current().kind == TokenKind::Comma {
                        self.advance();
                    } else {
                        break;
                    }
                }
            }
            self.expect_token(&TokenKind::RParen, "')'")?;
            self.bump_node()?;
            return Ok(Expr::ResourceId(ids));
        }

        let left = self.parse_additive()?;

        // IS [NOT] NULL
        if self.eat_keyword("IS") {
            let negated = self.eat_keyword("NOT");
            if !self.eat_keyword("NULL") {
                return Err(GsError::Filter {
                    message: format!(
                        "expected NULL after IS at byte offset {}",
                        self.current().start
                    ),
                });
            }
            self.bump_node()?;
            return Ok(Expr::IsNull {
                expr: Box::new(left),
                negated,
            });
        }

        // [NOT] LIKE / ILIKE / BETWEEN / IN
        if self.is_keyword("NOT") {
            let next_is_pred = matches!(
                &self.peek_next().kind,
                TokenKind::Ident(s)
                    if s.eq_ignore_ascii_case("LIKE")
                        || s.eq_ignore_ascii_case("ILIKE")
                        || s.eq_ignore_ascii_case("BETWEEN")
                        || s.eq_ignore_ascii_case("IN")
            );
            if next_is_pred {
                self.advance(); // consume NOT
                return self.parse_postfix_predicate(left, true);
            }
        }

        if self.is_keyword("LIKE")
            || self.is_keyword("ILIKE")
            || self.is_keyword("BETWEEN")
            || self.is_keyword("IN")
        {
            return self.parse_postfix_predicate(left, false);
        }

        // Classic CQL / ECQL infix temporal predicates: BEFORE, AFTER, DURING,
        // BEFORE OR DURING, DURING OR AFTER
        if self.is_cql_legacy() {
            if self.eat_keyword("BEFORE") {
                if self.is_keyword("OR")
                    && matches!(&self.peek_next().kind, TokenKind::Ident(s) if s.eq_ignore_ascii_case("DURING"))
                {
                    self.advance(); // OR
                    self.advance(); // DURING
                    let rhs = self.parse_additive()?;
                    self.bump_node()?;
                    let a = Expr::Temporal {
                        op: TemporalOp::TBefore,
                        left: Box::new(left.clone()),
                        right: Box::new(rhs.clone()),
                    };
                    let b = Expr::Temporal {
                        op: TemporalOp::TDuring,
                        left: Box::new(left),
                        right: Box::new(rhs),
                    };
                    self.bump_node()?;
                    return Ok(a.or(b));
                }
                let rhs = self.parse_additive()?;
                self.bump_node()?;
                return Ok(Expr::Temporal {
                    op: TemporalOp::TBefore,
                    left: Box::new(left),
                    right: Box::new(rhs),
                });
            }
            if self.eat_keyword("AFTER") {
                let rhs = self.parse_additive()?;
                self.bump_node()?;
                return Ok(Expr::Temporal {
                    op: TemporalOp::TAfter,
                    left: Box::new(left),
                    right: Box::new(rhs),
                });
            }
            if self.eat_keyword("DURING") {
                if self.is_keyword("OR")
                    && matches!(&self.peek_next().kind, TokenKind::Ident(s) if s.eq_ignore_ascii_case("AFTER"))
                {
                    self.advance(); // OR
                    self.advance(); // AFTER
                    let rhs = self.parse_additive()?;
                    self.bump_node()?;
                    let a = Expr::Temporal {
                        op: TemporalOp::TDuring,
                        left: Box::new(left.clone()),
                        right: Box::new(rhs.clone()),
                    };
                    let b = Expr::Temporal {
                        op: TemporalOp::TAfter,
                        left: Box::new(left),
                        right: Box::new(rhs),
                    };
                    self.bump_node()?;
                    return Ok(a.or(b));
                }
                let rhs = self.parse_additive()?;
                self.bump_node()?;
                return Ok(Expr::Temporal {
                    op: TemporalOp::TDuring,
                    left: Box::new(left),
                    right: Box::new(rhs),
                });
            }
        }

        // Comparison operators: =, <>, !=, <, <=, >, >=
        let cmp_op = match self.current().kind {
            TokenKind::Eq => Some(BinaryOp::Eq),
            TokenKind::Neq => Some(BinaryOp::Neq),
            TokenKind::Lt => Some(BinaryOp::Lt),
            TokenKind::Lte => Some(BinaryOp::Lte),
            TokenKind::Gt => Some(BinaryOp::Gt),
            TokenKind::Gte => Some(BinaryOp::Gte),
            _ => None,
        };
        if let Some(op) = cmp_op {
            self.advance();
            let right = self.parse_additive()?;
            self.bump_node()?;
            return Ok(Expr::binary(op, left, right));
        }

        Ok(left)
    }

    fn parse_postfix_predicate(&mut self, left: Expr, negated: bool) -> GsResult<Expr> {
        if self.eat_keyword("LIKE") || self.is_keyword("ILIKE") {
            let mut case_insensitive = false;
            if self.eat_keyword("ILIKE") {
                case_insensitive = true;
            }
            let (pattern, rhs_casei) = self.parse_like_pattern()?;
            if rhs_casei {
                case_insensitive = true;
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
            let escape = if self.eat_keyword("ESCAPE") {
                match self.advance().kind {
                    TokenKind::String(s) if s.chars().count() == 1 => s.chars().next(),
                    other => {
                        return Err(GsError::Filter {
                            message: format!(
                                "ESCAPE requires a single-character string literal, found {other:?}"
                            ),
                        });
                    }
                }
            } else {
                None
            };
            self.bump_node()?;
            let node = Expr::Like {
                expr: Box::new(left),
                pattern,
                case_insensitive,
                escape,
            };
            if negated {
                self.bump_node()?;
                Ok(Expr::Not(Box::new(node)))
            } else {
                Ok(node)
            }
        } else if self.eat_keyword("BETWEEN") {
            let low = self.parse_additive()?;
            if !self.eat_keyword("AND") {
                return Err(GsError::Filter {
                    message: format!(
                        "expected AND in BETWEEN predicate at byte offset {}",
                        self.current().start
                    ),
                });
            }
            let high = self.parse_additive()?;
            self.bump_node()?;
            Ok(Expr::Between {
                expr: Box::new(left),
                low: Box::new(low),
                high: Box::new(high),
                negated,
            })
        } else if self.eat_keyword("IN") {
            self.enter()?;
            let res = (|| {
                self.expect_token(&TokenKind::LParen, "'('")?;
                let mut items = Vec::new();
                if self.current().kind != TokenKind::RParen {
                    loop {
                        items.push(self.parse_additive()?);
                        if self.current().kind == TokenKind::Comma {
                            self.advance();
                        } else {
                            break;
                        }
                    }
                }
                self.expect_token(&TokenKind::RParen, "')'")?;
                self.bump_node()?;
                Ok(Expr::InList {
                    expr: Box::new(left),
                    items,
                    negated,
                })
            })();
            self.leave();
            res
        } else {
            Err(GsError::Filter {
                message: format!(
                    "expected LIKE, ILIKE, BETWEEN, or IN at byte offset {}",
                    self.current().start
                ),
            })
        }
    }

    fn parse_like_pattern(&mut self) -> GsResult<(String, bool)> {
        if self.is_keyword("CASEI") && self.peek_next().kind == TokenKind::LParen {
            self.advance(); // CASEI
            self.expect_token(&TokenKind::LParen, "'('")?;
            let pat = match self.advance().kind {
                TokenKind::String(s) => s,
                other => {
                    return Err(GsError::Filter {
                        message: format!(
                            "expected string pattern inside CASEI(...), found {other:?}"
                        ),
                    });
                }
            };
            self.expect_token(&TokenKind::RParen, "')'")?;
            return Ok((pat, true));
        }
        match self.advance().kind {
            TokenKind::String(s) => Ok((s, false)),
            other => Err(GsError::Filter {
                message: format!("expected string pattern after LIKE/ILIKE, found {other:?}"),
            }),
        }
    }

    fn parse_additive(&mut self) -> GsResult<Expr> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = match self.current().kind {
                TokenKind::Plus => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.advance();
            let right = self.parse_multiplicative()?;
            self.bump_node()?;
            left = Expr::binary(op, left, right);
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> GsResult<Expr> {
        let mut left = self.parse_power()?;
        loop {
            let op = match &self.current().kind {
                TokenKind::Star => BinaryOp::Mul,
                TokenKind::Slash => BinaryOp::Div,
                TokenKind::Percent => BinaryOp::Mod,
                TokenKind::Ident(s) if s.eq_ignore_ascii_case("DIV") => BinaryOp::IntDiv,
                _ => break,
            };
            self.advance();
            let right = self.parse_power()?;
            self.bump_node()?;
            left = Expr::binary(op, left, right);
        }
        Ok(left)
    }

    fn parse_power(&mut self) -> GsResult<Expr> {
        let base = self.parse_unary()?;
        if self.current().kind == TokenKind::Caret {
            self.advance();
            self.enter()?;
            let res = (|| {
                let exp = self.parse_power()?;
                self.bump_node()?;
                Ok(Expr::binary(BinaryOp::Pow, base, exp))
            })();
            self.leave();
            res
        } else {
            Ok(base)
        }
    }

    fn parse_unary(&mut self) -> GsResult<Expr> {
        match self.current().kind {
            TokenKind::Minus => {
                self.advance();
                self.enter()?;
                let res = (|| {
                    let inner = self.parse_unary()?;
                    self.bump_node()?;
                    match inner {
                        Expr::Literal(Literal::Int(i)) if i != i64::MIN => {
                            Ok(Expr::Literal(Literal::Int(-i)))
                        }
                        Expr::Literal(Literal::Float(f)) => Ok(Expr::Literal(Literal::Float(-f))),
                        other => Ok(Expr::Neg(Box::new(other))),
                    }
                })();
                self.leave();
                res
            }
            TokenKind::Plus => {
                self.advance();
                self.enter()?;
                let res = self.parse_unary();
                self.leave();
                res
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> GsResult<Expr> {
        let tok = self.current().clone();
        match tok.kind {
            TokenKind::LParen => {
                self.advance();
                self.enter()?;
                let res = (|| {
                    let inner = self.parse_or()?;
                    self.expect_token(&TokenKind::RParen, "')'")?;
                    Ok(inner)
                })();
                self.leave();
                res
            }
            TokenKind::LBracket => self.parse_array_literal(),
            TokenKind::Int(i) => {
                self.advance();
                self.bump_node()?;
                Ok(Expr::Literal(Literal::Int(i)))
            }
            TokenKind::Float(f) => {
                self.advance();
                self.bump_node()?;
                Ok(Expr::Literal(Literal::Float(f)))
            }
            TokenKind::String(s) => {
                self.advance();
                self.bump_node()?;
                Ok(Expr::Literal(Literal::String(s)))
            }
            TokenKind::IsoTemporal(raw) => {
                self.advance();
                self.bump_node()?;
                Ok(Expr::Literal(parse_cql_iso_temporal(&raw)?))
            }
            TokenKind::QuotedIdent(name) => {
                self.advance();
                self.bump_node()?;
                Ok(Expr::Property(name))
            }
            TokenKind::Ident(ident) => self.parse_ident_or_call(ident, tok.start),
            other => Err(GsError::Filter {
                message: format!("unexpected token {other:?} at byte offset {}", tok.start),
            }),
        }
    }

    fn parse_array_literal(&mut self) -> GsResult<Expr> {
        self.enter()?;
        let res = (|| {
            self.expect_token(&TokenKind::LBracket, "'['")?;
            let mut items = Vec::new();
            if self.current().kind != TokenKind::RBracket {
                loop {
                    items.push(self.parse_or()?);
                    if self.current().kind == TokenKind::Comma {
                        self.advance();
                    } else {
                        break;
                    }
                }
            }
            self.expect_token(&TokenKind::RBracket, "']'")?;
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
        })();
        self.leave();
        res
    }

    fn parse_ident_or_call(&mut self, ident: String, start_byte: usize) -> GsResult<Expr> {
        let upper = ident.to_ascii_uppercase();

        // Boolean & null keywords (only when NOT followed by '(')
        if self.peek_next().kind != TokenKind::LParen {
            match upper.as_str() {
                "TRUE" => {
                    self.advance();
                    self.bump_node()?;
                    return Ok(Expr::Literal(Literal::Bool(true)));
                }
                "FALSE" => {
                    self.advance();
                    self.bump_node()?;
                    return Ok(Expr::Literal(Literal::Bool(false)));
                }
                "NULL" => {
                    self.advance();
                    self.bump_node()?;
                    return Ok(Expr::Literal(Literal::Null));
                }
                "INCLUDE" if self.is_cql_legacy() => {
                    self.advance();
                    self.bump_node()?;
                    return Ok(Expr::Literal(Literal::Bool(true)));
                }
                "EXCLUDE" if self.is_cql_legacy() => {
                    self.advance();
                    self.bump_node()?;
                    return Ok(Expr::Literal(Literal::Bool(false)));
                }
                "CASE" => {
                    self.advance();
                    return self.parse_case_expr();
                }
                _ => {}
            }
        }

        // WKT geometry literal (e.g. POINT(1 2), POLYGON((...)), POINT EMPTY, POINT Z (1 2 3))
        if is_wkt_type_keyword(&upper) && self.looks_like_wkt_literal() {
            return self.parse_wkt_literal(start_byte);
        }

        // Function / predicate call: `name(...)`
        if self.peek_next().kind == TokenKind::LParen {
            self.advance(); // consume ident
            return self.parse_call(ident, &upper);
        }

        // Plain property reference
        self.advance();
        self.bump_node()?;
        Ok(Expr::Property(ident))
    }

    fn looks_like_wkt_literal(&self) -> bool {
        match &self.peek_next().kind {
            TokenKind::LParen => true,
            TokenKind::Ident(s) => {
                s.eq_ignore_ascii_case("EMPTY")
                    || s.eq_ignore_ascii_case("Z")
                    || s.eq_ignore_ascii_case("M")
                    || s.eq_ignore_ascii_case("ZM")
            }
            _ => false,
        }
    }

    fn parse_wkt_literal(&mut self, start_byte: usize) -> GsResult<Expr> {
        self.advance(); // geometry type keyword

        // Optional dimension modifier Z / M / ZM
        if let TokenKind::Ident(s) = &self.current().kind {
            if s.eq_ignore_ascii_case("Z")
                || s.eq_ignore_ascii_case("M")
                || s.eq_ignore_ascii_case("ZM")
            {
                self.advance();
            }
        }

        let end_byte = if self.eat_keyword("EMPTY") {
            self.tokens[self.idx - 1].end
        } else {
            self.expect_token(&TokenKind::LParen, "'(' in WKT geometry")?;
            let mut paren_depth: usize = 1;
            let mut last_end = self.tokens[self.idx - 1].end;
            while paren_depth > 0 {
                let tok = self.advance();
                last_end = tok.end;
                match tok.kind {
                    TokenKind::LParen => {
                        paren_depth += 1;
                        if paren_depth > self.limits.max_depth {
                            return Err(GsError::Filter {
                                message: "WKT geometry parentheses nesting exceeded limit"
                                    .to_owned(),
                            });
                        }
                    }
                    TokenKind::RParen => paren_depth -= 1,
                    TokenKind::Eof => {
                        return Err(GsError::Filter {
                            message: format!(
                                "unterminated WKT geometry starting at byte offset {start_byte}"
                            ),
                        });
                    }
                    _ => {}
                }
            }
            last_end
        };

        let raw_wkt = &self.src[start_byte..end_byte];
        let geom = parse_wkt(raw_wkt)?;
        self.bump_node()?;
        Ok(Expr::Literal(Literal::Geometry(geom)))
    }

    fn parse_case_expr(&mut self) -> GsResult<Expr> {
        self.enter()?;
        let res = (|| {
            // Supports both `CASE WHEN cond THEN val ... ELSE def END`
            // and simple `CASE expr WHEN val1 THEN res1 ... ELSE def END`
            let subject = if !self.is_keyword("WHEN") {
                Some(self.parse_additive()?)
            } else {
                None
            };

            let mut args = Vec::new();
            let mut saw_when = false;
            while self.eat_keyword("WHEN") {
                saw_when = true;
                let cond = if let Some(ref subj) = subject {
                    let target = self.parse_additive()?;
                    self.bump_node()?;
                    Expr::binary(BinaryOp::Eq, subj.clone(), target)
                } else {
                    self.parse_or()?
                };
                if !self.eat_keyword("THEN") {
                    return Err(GsError::Filter {
                        message: format!(
                            "expected THEN in CASE expression at byte offset {}",
                            self.current().start
                        ),
                    });
                }
                let then_val = self.parse_or()?;
                args.push(cond);
                args.push(then_val);
            }
            if !saw_when {
                return Err(GsError::Filter {
                    message: "CASE expression requires at least one WHEN clause".to_owned(),
                });
            }
            if self.eat_keyword("ELSE") {
                args.push(self.parse_or()?);
            }
            if !self.eat_keyword("END") {
                return Err(GsError::Filter {
                    message: format!(
                        "expected END to close CASE expression at byte offset {}",
                        self.current().start
                    ),
                });
            }
            self.bump_node()?;
            Ok(Expr::Function {
                name: "case".to_owned(),
                args,
            })
        })();
        self.leave();
        res
    }

    fn parse_call(&mut self, orig_name: String, upper: &str) -> GsResult<Expr> {
        // Special handling for DWITHIN / BEYOND / S_DWITHIN / S_BEYOND because CQL allows unquoted multi-word units
        if matches!(upper, "DWITHIN" | "S_DWITHIN" | "BEYOND" | "S_BEYOND") {
            let op = if upper.ends_with("DWITHIN") {
                SpatialOp::DWithin
            } else {
                SpatialOp::Beyond
            };
            return self.parse_distance_spatial_call(op);
        }

        let args = self.parse_arg_list()?;

        // Temporal literal constructors: DATE('...'), TIMESTAMP('...'), INTERVAL('...', '...')
        match upper {
            "DATE" if args.len() == 1 => {
                if let Expr::Literal(Literal::String(s)) = &args[0] {
                    let d = parse_date_literal(s)?;
                    self.bump_node()?;
                    return Ok(Expr::Literal(Literal::Date(d)));
                }
            }
            "TIMESTAMP" if args.len() == 1 => {
                if let Expr::Literal(Literal::String(s)) = &args[0] {
                    let ts = parse_timestamp_literal(s)?;
                    self.bump_node()?;
                    return Ok(Expr::Literal(Literal::Timestamp(ts)));
                }
            }
            "INTERVAL" if args.len() == 2 => {
                if let (Some(start), Some(end)) = (
                    extract_interval_bound(&args[0], false)?,
                    extract_interval_bound(&args[1], true)?,
                ) {
                    let interval = make_interval(start, end)?;
                    self.bump_node()?;
                    return Ok(Expr::Literal(interval));
                }
            }
            "BBOX" | "S_BBOX" | "ENVELOPE" => {
                return self.build_bbox_expr(args);
            }
            _ => {}
        }

        // Spatial predicates (CQL2 `S_*`, plus CQL/ECQL unprefixed spatial predicates)
        if let Some(sp) = parse_spatial_op_name(upper, self.is_cql_legacy()) {
            if args.len() != 2 {
                return Err(GsError::Filter {
                    message: format!("{orig_name} expects 2 arguments, got {}", args.len()),
                });
            }
            let mut iter = args.into_iter();
            let left = iter.next().expect("2 args");
            let right = iter.next().expect("2 args");
            self.bump_node()?;
            return Ok(Expr::Spatial {
                op: sp,
                left: Box::new(left),
                right: Box::new(right),
                distance: None,
                units: None,
            });
        }

        // Temporal predicates (`T_BEFORE`..`T_DISJOINT`)
        if let Some(tp) = TemporalOp::from_cql2_name(upper) {
            if args.len() != 2 {
                return Err(GsError::Filter {
                    message: format!("{orig_name} expects 2 arguments, got {}", args.len()),
                });
            }
            let mut iter = args.into_iter();
            let left = iter.next().expect("2 args");
            let right = iter.next().expect("2 args");
            self.bump_node()?;
            return Ok(Expr::Temporal {
                op: tp,
                left: Box::new(left),
                right: Box::new(right),
            });
        }

        // Array predicates (`A_EQUALS`, `A_CONTAINS`, `A_CONTAINEDBY`, `A_OVERLAPS`)
        if let Some(ap) = ArrayOp::from_cql2_name(upper) {
            if args.len() != 2 {
                return Err(GsError::Filter {
                    message: format!("{orig_name} expects 2 arguments, got {}", args.len()),
                });
            }
            let mut iter = args.into_iter();
            let left = iter.next().expect("2 args");
            let right = iter.next().expect("2 args");
            self.bump_node()?;
            return Ok(Expr::Array {
                op: ap,
                left: Box::new(left),
                right: Box::new(right),
            });
        }

        // General function call
        self.bump_node()?;
        Ok(Expr::Function {
            name: orig_name,
            args,
        })
    }

    fn parse_arg_list(&mut self) -> GsResult<Vec<Expr>> {
        self.enter()?;
        let res = (|| {
            self.expect_token(&TokenKind::LParen, "'('")?;
            let mut args = Vec::new();
            if self.current().kind != TokenKind::RParen {
                loop {
                    args.push(self.parse_or()?);
                    if self.current().kind == TokenKind::Comma {
                        self.advance();
                    } else {
                        break;
                    }
                }
            }
            self.expect_token(&TokenKind::RParen, "')'")?;
            Ok(args)
        })();
        self.leave();
        res
    }

    fn parse_distance_spatial_call(&mut self, op: SpatialOp) -> GsResult<Expr> {
        self.enter()?;
        let res = (|| {
            self.expect_token(&TokenKind::LParen, "'('")?;
            let left = self.parse_or()?;
            self.expect_token(&TokenKind::Comma, "','")?;
            let right = self.parse_or()?;
            self.expect_token(&TokenKind::Comma, "','")?;
            let dist_expr = self.parse_additive()?;
            let distance = extract_numeric_literal(&dist_expr).ok_or_else(|| GsError::Filter {
                message: format!(
                    "{} distance argument must be a numeric literal",
                    op.fes_name()
                ),
            })?;
            let units = if self.current().kind == TokenKind::Comma {
                self.advance();
                let unit_str = match self.advance().kind {
                    TokenKind::String(s) => s,
                    TokenKind::Ident(first) => {
                        // Handle two-word CQL units like `statute miles` / `nautical miles`
                        if let TokenKind::Ident(second) = &self.current().kind {
                            if second.eq_ignore_ascii_case("miles")
                                || second.eq_ignore_ascii_case("mile")
                            {
                                let second_owned = second.clone();
                                self.advance();
                                format!("{first} {second_owned}")
                            } else {
                                first
                            }
                        } else {
                            first
                        }
                    }
                    other => {
                        return Err(GsError::Filter {
                            message: format!(
                                "expected unit name or string in {}, found {other:?}",
                                op.fes_name()
                            ),
                        });
                    }
                };
                Some(unit_str)
            } else {
                None
            };
            self.expect_token(&TokenKind::RParen, "')'")?;
            self.bump_node()?;
            Ok(Expr::Spatial {
                op,
                left: Box::new(left),
                right: Box::new(right),
                distance: Some(distance),
                units,
            })
        })();
        self.leave();
        res
    }

    fn build_bbox_expr(&mut self, args: Vec<Expr>) -> GsResult<Expr> {
        match args.len() {
            // CQL2-Text 2D BBOX literal: BBOX(minx, miny, maxx, maxy)
            4 => {
                let nums: Option<Vec<f64>> = args.iter().map(extract_numeric_literal).collect();
                let Some(nums) = nums else {
                    return Err(GsError::Filter {
                        message: "4-argument BBOX literal requires 4 numeric coordinates"
                            .to_owned(),
                    });
                };
                let bbox = BBox2D::new(nums[0], nums[1], nums[2], nums[3]).ok_or_else(|| {
                    GsError::Filter {
                        message: format!("invalid BBOX bounds: {nums:?}"),
                    }
                })?;
                self.bump_node()?;
                Ok(Expr::Literal(Literal::BBox(bbox)))
            }
            // CQL2-Text 3D BBOX literal (6 numbers) OR CQL/ECQL BBOX(geom, minx, miny, maxx, maxy, 'EPSG:4326')
            6 => {
                if let Some(nums) = args
                    .iter()
                    .map(extract_numeric_literal)
                    .collect::<Option<Vec<f64>>>()
                {
                    let bbox =
                        BBox2D::new(nums[0], nums[1], nums[3], nums[4]).ok_or_else(|| {
                            GsError::Filter {
                                message: format!("invalid 3D BBOX bounds: {nums:?}"),
                            }
                        })?;
                    self.bump_node()?;
                    return Ok(Expr::Literal(Literal::BBox(bbox)));
                }
                let mut iter = args.into_iter();
                let geom_expr = iter.next().expect("6 args");
                let min_x =
                    extract_numeric_literal(&iter.next().expect("arg 2")).ok_or_else(|| {
                        GsError::Filter {
                            message: "BBOX min_x must be numeric".to_owned(),
                        }
                    })?;
                let min_y =
                    extract_numeric_literal(&iter.next().expect("arg 3")).ok_or_else(|| {
                        GsError::Filter {
                            message: "BBOX min_y must be numeric".to_owned(),
                        }
                    })?;
                let max_x =
                    extract_numeric_literal(&iter.next().expect("arg 4")).ok_or_else(|| {
                        GsError::Filter {
                            message: "BBOX max_x must be numeric".to_owned(),
                        }
                    })?;
                let max_y =
                    extract_numeric_literal(&iter.next().expect("arg 5")).ok_or_else(|| {
                        GsError::Filter {
                            message: "BBOX max_y must be numeric".to_owned(),
                        }
                    })?;
                let crs = match iter.next().expect("arg 6") {
                    Expr::Literal(Literal::String(s)) => Some(s),
                    other => {
                        return Err(GsError::Filter {
                            message: format!(
                                "BBOX 6th CRS argument must be string, found {other:?}"
                            ),
                        });
                    }
                };
                let bbox =
                    BBox2D::new(min_x, min_y, max_x, max_y).ok_or_else(|| GsError::Filter {
                        message: format!(
                            "invalid BBOX bounds ({min_x}, {min_y}, {max_x}, {max_y})"
                        ),
                    })?;
                self.bump_node()?;
                Ok(Expr::Spatial {
                    op: SpatialOp::BBox,
                    left: Box::new(geom_expr),
                    right: Box::new(Expr::Literal(Literal::BBox(bbox))),
                    distance: None,
                    units: crs,
                })
            }
            // CQL/ECQL BBOX(geom, minx, miny, maxx, maxy)
            5 => {
                let mut iter = args.into_iter();
                let geom_expr = iter.next().expect("5 args");
                let min_x =
                    extract_numeric_literal(&iter.next().expect("arg 2")).ok_or_else(|| {
                        GsError::Filter {
                            message: "BBOX min_x must be numeric".to_owned(),
                        }
                    })?;
                let min_y =
                    extract_numeric_literal(&iter.next().expect("arg 3")).ok_or_else(|| {
                        GsError::Filter {
                            message: "BBOX min_y must be numeric".to_owned(),
                        }
                    })?;
                let max_x =
                    extract_numeric_literal(&iter.next().expect("arg 4")).ok_or_else(|| {
                        GsError::Filter {
                            message: "BBOX max_x must be numeric".to_owned(),
                        }
                    })?;
                let max_y =
                    extract_numeric_literal(&iter.next().expect("arg 5")).ok_or_else(|| {
                        GsError::Filter {
                            message: "BBOX max_y must be numeric".to_owned(),
                        }
                    })?;
                let bbox =
                    BBox2D::new(min_x, min_y, max_x, max_y).ok_or_else(|| GsError::Filter {
                        message: format!(
                            "invalid BBOX bounds ({min_x}, {min_y}, {max_x}, {max_y})"
                        ),
                    })?;
                self.bump_node()?;
                Ok(Expr::Spatial {
                    op: SpatialOp::BBox,
                    left: Box::new(geom_expr),
                    right: Box::new(Expr::Literal(Literal::BBox(bbox))),
                    distance: None,
                    units: None,
                })
            }
            // 2-argument predicate BBOX(geom, bbox_expr)
            2 => {
                let mut iter = args.into_iter();
                let left = iter.next().expect("2 args");
                let right = iter.next().expect("2 args");
                self.bump_node()?;
                Ok(Expr::Spatial {
                    op: SpatialOp::BBox,
                    left: Box::new(left),
                    right: Box::new(right),
                    distance: None,
                    units: None,
                })
            }
            n => Err(GsError::Filter {
                message: format!("BBOX expects 2, 4, 5, or 6 arguments, got {n}"),
            }),
        }
    }
}

fn is_wkt_type_keyword(upper: &str) -> bool {
    matches!(
        upper,
        "POINT"
            | "LINESTRING"
            | "POLYGON"
            | "MULTIPOINT"
            | "MULTILINESTRING"
            | "MULTIPOLYGON"
            | "GEOMETRYCOLLECTION"
    )
}

fn parse_spatial_op_name(upper: &str, allow_unprefixed: bool) -> Option<SpatialOp> {
    match upper {
        "S_INTERSECTS" => Some(SpatialOp::Intersects),
        "S_CONTAINS" => Some(SpatialOp::Contains),
        "S_WITHIN" => Some(SpatialOp::Within),
        "S_DISJOINT" => Some(SpatialOp::Disjoint),
        "S_TOUCHES" => Some(SpatialOp::Touches),
        "S_OVERLAPS" => Some(SpatialOp::Overlaps),
        "S_CROSSES" => Some(SpatialOp::Crosses),
        "S_EQUALS" => Some(SpatialOp::Equals),
        "INTERSECTS" if allow_unprefixed => Some(SpatialOp::Intersects),
        "CONTAINS" if allow_unprefixed => Some(SpatialOp::Contains),
        "WITHIN" if allow_unprefixed => Some(SpatialOp::Within),
        "DISJOINT" if allow_unprefixed => Some(SpatialOp::Disjoint),
        "TOUCHES" if allow_unprefixed => Some(SpatialOp::Touches),
        "OVERLAPS" if allow_unprefixed => Some(SpatialOp::Overlaps),
        "CROSSES" if allow_unprefixed => Some(SpatialOp::Crosses),
        "EQUALS" if allow_unprefixed => Some(SpatialOp::Equals),
        _ => None,
    }
}

fn extract_numeric_literal(expr: &Expr) -> Option<f64> {
    match expr {
        Expr::Literal(Literal::Int(i)) => Some(*i as f64),
        Expr::Literal(Literal::Float(f)) if f.is_finite() => Some(*f),
        Expr::Neg(inner) => extract_numeric_literal(inner).map(|v| -v),
        _ => None,
    }
}

fn extract_interval_bound(
    expr: &Expr,
    is_end: bool,
) -> GsResult<Option<Option<chrono::DateTime<Utc>>>> {
    match expr {
        Expr::Literal(Literal::String(s)) => parse_interval_bound(s, is_end).map(Some),
        Expr::Literal(Literal::Timestamp(dt)) => Ok(Some(Some(*dt))),
        Expr::Literal(Literal::Date(d)) => {
            let naive = if is_end {
                d.and_hms_nano_opt(23, 59, 59, 999_999_999)
                    .expect("valid end of day")
            } else {
                d.and_hms_opt(0, 0, 0).expect("valid midnight")
            };
            Ok(Some(Some(Utc.from_utc_datetime(&naive))))
        }
        _ => Ok(None),
    }
}

fn parse_cql_iso_temporal(raw: &str) -> GsResult<Literal> {
    if let Some((left, right)) = raw.split_once('/') {
        if right.starts_with('P') {
            let start = parse_timestamp_literal(left)?;
            let dur = IsoDuration::parse(right).map_err(|e| GsError::Filter {
                message: format!("invalid CQL duration in '{raw}': {e}"),
            })?;
            let end = start + Duration::seconds(dur.approx_seconds() as i64);
            return make_interval(Some(start), Some(end));
        }
        if left.starts_with('P') {
            let end = parse_timestamp_literal(right)?;
            let dur = IsoDuration::parse(left).map_err(|e| GsError::Filter {
                message: format!("invalid CQL duration in '{raw}': {e}"),
            })?;
            let start = end - Duration::seconds(dur.approx_seconds() as i64);
            return make_interval(Some(start), Some(end));
        }
        let parsed = Iso8601Temporal::parse(raw).map_err(|e| GsError::Filter {
            message: format!("invalid ISO temporal interval '{raw}': {e}"),
        })?;
        return match parsed {
            Iso8601Temporal::Instant(dt) => Ok(Literal::Timestamp(dt)),
            Iso8601Temporal::Interval { start, end } => make_interval(start, end),
            Iso8601Temporal::Periodic { start, end, .. } => make_interval(Some(start), Some(end)),
        };
    }
    Ok(Literal::Timestamp(parse_timestamp_literal(raw)?))
}

/// Parse CQL2-Text, Classic CQL, or ECQL into an [`Expr`] with DoS caps enforced.
pub fn parse_text(input: &str, dialect: FilterDialect, limits: &ParserLimits) -> GsResult<Expr> {
    limits.check_input_size(input)?;
    if input.trim().is_empty() {
        return Err(GsError::Filter {
            message: "filter expression must not be empty".to_owned(),
        });
    }
    let max_tokens = limits.max_nodes.saturating_mul(16).max(256);
    let mut lexer = Lexer::new(input, dialect);
    let tokens = lexer.tokenize_all(max_tokens)?;
    let mut parser = TextParser::new(input, tokens, dialect, *limits);
    parser.parse_root()
}
