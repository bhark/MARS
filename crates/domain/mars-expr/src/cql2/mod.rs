//! CQL2-text parser per OGC 21-065 Part 3 Annex A (subset for phase 1).
//!
//! Out of scope: array functions, casts, complex expressions inside spatial
//! arguments. Spatial functions accept only `geom` (the canonical geometry
//! attribute) and a literal `BBOX(...)`/`POINT(...)`/`POLYGON(...)`/... WKT
//! geometry. Temporal functions accept a property identifier and a
//! `DATE(...)`, `TIMESTAMP(...)`, or `INTERVAL(...)` literal.
//!
//! The grammar overlaps with the existing `mars-expr` parser for booleans,
//! comparison, logic, IN, LIKE, IS NULL and property refs - but CQL2 keywords
//! (`S_INTERSECTS`, `BBOX`, `TIMESTAMP`, `INTERVAL`, ...) and double-quoted
//! identifiers require their own lexer. Sharing the boolean / comparison
//! shape with the native parser keeps the AST identical; the two parsers
//! produce the same `Expr` for the overlap and diverge only on spatial /
//! temporal predicates.
//!
//! References:
//! - OGC 21-065 Part 3 (CQL2 BNF, Annex A)
//! - OGC 17-069r4 (API - Features Part 1)

use crate::{
    CmpOp, DistanceTerm, Expr, ExprError, GeomArg, GeomExpr, GeometryLit, GeometryRef, Literal, LogicOp, SpatialOp,
    TemporalLit, TemporalOp, TemporalRef,
    functions::{self, GeomArgKind},
};

mod json;
mod lexer;

pub use json::parse_cql2_json;

use lexer::{Spanned, Tok, tokenize};

/// Parse a CQL2-text expression into the shared `Expr` AST.
pub fn parse_cql2_text(input: &str) -> Result<Expr, ExprError> {
    if input.trim().is_empty() {
        return Err(parse_err(0, "empty cql2 expression"));
    }
    let toks = tokenize(input)?;
    let end_pos = input.len();
    let mut p = Parser::new(toks, end_pos);
    let expr = p.parse_or()?;
    if !p.at_end() {
        return Err(parse_err(p.pos(), "trailing tokens after expression"));
    }
    Ok(expr)
}

const MAX_DEPTH: u32 = 64;

fn parse_err(pos: usize, msg: &str) -> ExprError {
    ExprError::Parse(format!("cql2 at position {pos}: {msg}"))
}

struct Parser {
    toks: Vec<Spanned>,
    i: usize,
    end_pos: usize,
    depth: u32,
}

impl Parser {
    fn new(toks: Vec<Spanned>, end_pos: usize) -> Self {
        Self {
            toks,
            i: 0,
            end_pos,
            depth: 0,
        }
    }

    fn at_end(&self) -> bool {
        self.i >= self.toks.len()
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i).map(|s| &s.tok)
    }

    fn pos(&self) -> usize {
        self.toks.get(self.i).map_or(self.end_pos, |s| s.pos)
    }

    fn bump(&mut self) -> Option<Spanned> {
        let t = self.toks.get(self.i).cloned();
        if t.is_some() {
            self.i += 1;
        }
        t
    }

    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == Some(t) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, t: &Tok, what: &str) -> Result<(), ExprError> {
        if self.eat(t) {
            Ok(())
        } else {
            Err(parse_err(self.pos(), &format!("expected {what}")))
        }
    }

    fn enter(&mut self) -> Result<(), ExprError> {
        if self.depth >= MAX_DEPTH {
            return Err(ExprError::TooDeep { max: MAX_DEPTH });
        }
        self.depth += 1;
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    fn parse_or(&mut self) -> Result<Expr, ExprError> {
        self.enter()?;
        let r = self.parse_or_inner();
        self.leave();
        r
    }

    fn parse_or_inner(&mut self) -> Result<Expr, ExprError> {
        let mut lhs = self.parse_and()?;
        while self.eat(&Tok::KwOr) {
            let rhs = self.parse_and()?;
            lhs = match lhs {
                Expr::Logic {
                    op: LogicOp::Or,
                    mut args,
                } => {
                    args.push(rhs);
                    Expr::Logic { op: LogicOp::Or, args }
                }
                other => Expr::Logic {
                    op: LogicOp::Or,
                    args: vec![other, rhs],
                },
            };
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<Expr, ExprError> {
        let mut lhs = self.parse_not()?;
        while self.eat(&Tok::KwAnd) {
            let rhs = self.parse_not()?;
            lhs = match lhs {
                Expr::Logic {
                    op: LogicOp::And,
                    mut args,
                } => {
                    args.push(rhs);
                    Expr::Logic { op: LogicOp::And, args }
                }
                other => Expr::Logic {
                    op: LogicOp::And,
                    args: vec![other, rhs],
                },
            };
        }
        Ok(lhs)
    }

    fn parse_not(&mut self) -> Result<Expr, ExprError> {
        self.enter()?;
        let r = if self.eat(&Tok::KwNot) {
            self.parse_not().map(|inner| Expr::Not(Box::new(inner)))
        } else {
            self.parse_predicate()
        };
        self.leave();
        r
    }

    fn parse_predicate(&mut self) -> Result<Expr, ExprError> {
        // recognise spatial / temporal function-call predicates before the
        // generic primary path so the bare identifier in `S_INTERSECTS(...)`
        // isn't consumed as a property reference.
        if let Some(Tok::Ident(name)) = self.peek().cloned() {
            if let Some(op) = spatial_kw(&name) {
                self.bump();
                return self.parse_spatial_call(op);
            }
            if let Some(op) = temporal_kw(&name) {
                self.bump();
                return self.parse_temporal_call(op);
            }
        }

        let lhs = self.parse_primary()?;

        // comparison
        if let Some(op) = self.peek().and_then(tok_to_cmp) {
            self.bump();
            let rhs = self.parse_primary()?;
            return Ok(Expr::Cmp {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            });
        }

        // postfix predicates: IS [NOT] NULL, [NOT] IN (...), [NOT] LIKE '...'
        match self.peek() {
            Some(Tok::KwIs) => {
                self.bump();
                let negate = self.eat(&Tok::KwNot);
                self.expect(&Tok::KwNull, "NULL after IS")?;
                Ok(if negate {
                    Expr::IsNotNull(Box::new(lhs))
                } else {
                    Expr::IsNull(Box::new(lhs))
                })
            }
            Some(Tok::KwIn) => {
                self.bump();
                let list = self.parse_literal_list()?;
                Ok(Expr::In {
                    lhs: Box::new(lhs),
                    list,
                })
            }
            Some(Tok::KwLike) => {
                self.bump();
                let pat = self.expect_string("string after LIKE")?;
                Ok(Expr::Like {
                    lhs: Box::new(lhs),
                    pattern: pat,
                })
            }
            Some(Tok::KwNot) => {
                self.bump();
                match self.peek() {
                    Some(Tok::KwIn) => {
                        self.bump();
                        let list = self.parse_literal_list()?;
                        Ok(Expr::Not(Box::new(Expr::In {
                            lhs: Box::new(lhs),
                            list,
                        })))
                    }
                    Some(Tok::KwLike) => {
                        self.bump();
                        let pat = self.expect_string("string after NOT LIKE")?;
                        Ok(Expr::Not(Box::new(Expr::Like {
                            lhs: Box::new(lhs),
                            pattern: pat,
                        })))
                    }
                    _ => Err(parse_err(self.pos(), "expected IN or LIKE after NOT")),
                }
            }
            _ => Ok(lhs),
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, ExprError> {
        self.enter()?;
        let r = self.parse_primary_inner();
        self.leave();
        r
    }

    fn parse_primary_inner(&mut self) -> Result<Expr, ExprError> {
        let pos = self.pos();
        match self.peek().cloned() {
            Some(Tok::LParen) => {
                self.bump();
                let e = self.parse_or()?;
                self.expect(&Tok::RParen, "')'")?;
                Ok(e)
            }
            Some(Tok::KwTrue) => {
                self.bump();
                Ok(Expr::Literal(Literal::Bool(true)))
            }
            Some(Tok::KwFalse) => {
                self.bump();
                Ok(Expr::Literal(Literal::Bool(false)))
            }
            Some(Tok::KwNull) => {
                self.bump();
                Ok(Expr::Literal(Literal::Null))
            }
            Some(Tok::Int(n)) => {
                self.bump();
                Ok(Expr::Literal(Literal::Int(n)))
            }
            Some(Tok::Float(f)) => {
                self.bump();
                Ok(Expr::Literal(Literal::Float(f)))
            }
            Some(Tok::Str(s)) => {
                self.bump();
                Ok(Expr::Literal(Literal::String(s)))
            }
            Some(Tok::Ident(name)) => {
                self.bump();
                Ok(Expr::Ident(name))
            }
            Some(_) => Err(parse_err(pos, "expected primary expression")),
            None => Err(parse_err(pos, "unexpected end of input")),
        }
    }

    fn parse_literal_list(&mut self) -> Result<Vec<Literal>, ExprError> {
        self.expect(&Tok::LParen, "'(' to open IN list")?;
        let mut out = Vec::new();
        if self.eat(&Tok::RParen) {
            return Ok(out);
        }
        loop {
            out.push(self.parse_literal()?);
            if self.eat(&Tok::Comma) {
                continue;
            }
            self.expect(&Tok::RParen, "')' to close IN list")?;
            break;
        }
        Ok(out)
    }

    fn parse_literal(&mut self) -> Result<Literal, ExprError> {
        let pos = self.pos();
        match self.bump().map(|s| s.tok) {
            Some(Tok::KwNull) => Ok(Literal::Null),
            Some(Tok::KwTrue) => Ok(Literal::Bool(true)),
            Some(Tok::KwFalse) => Ok(Literal::Bool(false)),
            Some(Tok::Int(n)) => Ok(Literal::Int(n)),
            Some(Tok::Float(f)) => Ok(Literal::Float(f)),
            Some(Tok::Str(s)) => Ok(Literal::String(s)),
            _ => Err(parse_err(pos, "expected literal")),
        }
    }

    fn expect_string(&mut self, what: &str) -> Result<String, ExprError> {
        let pos = self.pos();
        match self.bump().map(|s| s.tok) {
            Some(Tok::Str(s)) => Ok(s),
            _ => Err(parse_err(pos, &format!("expected {what}"))),
        }
    }

    /// `S_<op>(geom, <geom-literal>)` for purely geometric ops, or
    /// `S_DWITHIN(geom, <geom-literal>, <distance>[, '<units>'])` /
    /// `S_BEYOND(...)` for distance-bearing ops.
    fn parse_spatial_call(&mut self, op: SpatialOp) -> Result<Expr, ExprError> {
        self.expect(&Tok::LParen, "'(' after spatial function")?;
        let geom_pos = self.pos();
        let lhs_name = match self.bump().map(|s| s.tok) {
            Some(Tok::Ident(n)) => n,
            _ => return Err(parse_err(geom_pos, "expected geometry property in spatial arg")),
        };
        if !lhs_name.eq_ignore_ascii_case("geom") {
            return Err(parse_err(
                geom_pos,
                "only the canonical `geom` property is supported as spatial lhs",
            ));
        }
        self.expect(&Tok::Comma, "',' between spatial args")?;
        let rhs = self.parse_geom_expr()?;
        let distance = if op.needs_distance() {
            self.expect(&Tok::Comma, "',' before distance term")?;
            let value = self.parse_signed_number()?;
            let units = if self.eat(&Tok::Comma) {
                self.expect_string("units string in distance term")?
            } else {
                String::new()
            };
            Some(DistanceTerm { value, units })
        } else {
            None
        };
        self.expect(&Tok::RParen, "')' to close spatial call")?;
        Ok(Expr::SpatialPred {
            op,
            lhs: GeometryRef::AttrGeom,
            rhs,
            distance,
        })
    }

    // geometry-typed rhs: BBOX/WKT literal, `geom` attribute, or a
    // GEOM_REGISTRY function call (geomFromWkt/centroid/...). dispatch on
    // the leading identifier so callers don't need to disambiguate.
    fn parse_geom_expr(&mut self) -> Result<GeomExpr, ExprError> {
        self.enter()?;
        let r = self.parse_geom_expr_inner();
        self.leave();
        r
    }

    fn parse_geom_expr_inner(&mut self) -> Result<GeomExpr, ExprError> {
        let pos = self.pos();
        let name = match self.peek().cloned() {
            Some(Tok::Ident(n)) => n,
            _ => return Err(parse_err(pos, "expected geometry expression")),
        };
        let upper = name.to_ascii_uppercase();
        if upper == "BBOX" || is_wkt_keyword(&upper) {
            return self.parse_geometry_literal().map(GeomExpr::Lit);
        }
        if name.eq_ignore_ascii_case("geom") {
            self.bump();
            return Ok(GeomExpr::AttrGeom);
        }
        if let Some(desc) = functions::lookup_geom(&name) {
            self.bump();
            self.expect(&Tok::LParen, "'(' after geometry function")?;
            let mut args = Vec::with_capacity(desc.args.len());
            for (i, kind) in desc.args.iter().enumerate() {
                if i > 0 {
                    self.expect(&Tok::Comma, "',' between geometry-function args")?;
                }
                let a = match kind {
                    GeomArgKind::Geom => GeomArg::Geom(self.parse_geom_expr()?),
                    GeomArgKind::String => GeomArg::Scalar(Expr::Literal(self.parse_literal()?)),
                };
                args.push(a);
            }
            self.expect(&Tok::RParen, "')' to close geometry function")?;
            return Ok(GeomExpr::Call {
                name: name.to_ascii_lowercase(),
                args,
            });
        }
        Err(parse_err(
            pos,
            "expected BBOX, WKT, `geom`, or geometry function (geomFromWkt/centroid/...)",
        ))
    }

    fn parse_geometry_literal(&mut self) -> Result<GeometryLit, ExprError> {
        let pos = self.pos();
        let name = match self.peek().cloned() {
            Some(Tok::Ident(n)) => n,
            _ => return Err(parse_err(pos, "expected geometry literal (BBOX or WKT)")),
        };
        let upper = name.to_ascii_uppercase();
        if upper == "BBOX" {
            self.bump();
            self.expect(&Tok::LParen, "'(' after BBOX")?;
            let a = self.parse_signed_number()?;
            self.expect(&Tok::Comma, "','")?;
            let b = self.parse_signed_number()?;
            self.expect(&Tok::Comma, "','")?;
            let c = self.parse_signed_number()?;
            self.expect(&Tok::Comma, "','")?;
            let d = self.parse_signed_number()?;
            // optional crs suffix as a trailing string literal
            let crs = if self.eat(&Tok::Comma) {
                self.expect_string("CRS string in BBOX")?
            } else {
                String::new()
            };
            self.expect(&Tok::RParen, "')' to close BBOX")?;
            return Ok(GeometryLit::Bbox {
                coords: [a, b, c, d],
                crs,
            });
        }
        if is_wkt_keyword(&upper) {
            // collect the raw wkt source so we can hand it to the adapter
            // verbatim. accept identifier + parens + numbers + commas + Z/M/EMPTY.
            let start_pos = pos;
            self.bump();
            let wkt = self.collect_wkt_source(&name, start_pos)?;
            return Ok(GeometryLit::Wkt(wkt));
        }
        Err(parse_err(pos, "expected BBOX(...) or WKT geometry"))
    }

    fn collect_wkt_source(&mut self, head: &str, _start_pos: usize) -> Result<String, ExprError> {
        // assemble a textual wkt by re-serialising tokens until the matching
        // top-level ')' closes. parens nest one level (e.g. POLYGON((...))).
        // we accept Z/M/ZM modifiers and EMPTY as bare identifier tokens.
        let mut out = String::new();
        out.push_str(&head.to_ascii_uppercase());

        // optional Z / M / ZM modifier before the opening paren
        if let Some(Tok::Ident(m)) = self.peek() {
            let mu = m.to_ascii_uppercase();
            if matches!(mu.as_str(), "Z" | "M" | "ZM") {
                self.bump();
                out.push(' ');
                out.push_str(&mu);
            } else if mu == "EMPTY" {
                self.bump();
                out.push(' ');
                out.push_str(&mu);
                return Ok(out);
            }
        }

        self.expect(&Tok::LParen, "'(' to open WKT body")?;
        out.push('(');
        let mut depth = 1u32;
        while depth > 0 {
            let pos = self.pos();
            match self.bump().map(|s| s.tok) {
                Some(Tok::LParen) => {
                    depth += 1;
                    out.push('(');
                }
                Some(Tok::RParen) => {
                    depth -= 1;
                    out.push(')');
                }
                Some(Tok::Comma) => out.push(','),
                Some(Tok::Int(n)) => {
                    use std::fmt::Write as _;
                    let _ = write!(out, " {n}");
                }
                Some(Tok::Float(f)) => {
                    use std::fmt::Write as _;
                    let _ = write!(out, " {f}");
                }
                Some(Tok::Ident(s)) => {
                    out.push(' ');
                    out.push_str(&s.to_ascii_uppercase());
                }
                Some(Tok::Minus) => out.push_str(" -"),
                Some(_) | None => return Err(parse_err(pos, "unterminated WKT geometry")),
            }
        }
        Ok(out)
    }

    fn parse_signed_number(&mut self) -> Result<f64, ExprError> {
        let pos = self.pos();
        let neg = self.eat(&Tok::Minus);
        let v = match self.bump().map(|s| s.tok) {
            Some(Tok::Int(n)) => n as f64,
            Some(Tok::Float(f)) => f,
            _ => return Err(parse_err(pos, "expected number")),
        };
        Ok(if neg { -v } else { v })
    }

    /// `T_<op>(<prop>, <temporal-literal>)`
    fn parse_temporal_call(&mut self, op: TemporalOp) -> Result<Expr, ExprError> {
        self.expect(&Tok::LParen, "'(' after temporal function")?;
        let pos = self.pos();
        let prop = match self.bump().map(|s| s.tok) {
            Some(Tok::Ident(n)) => n,
            _ => return Err(parse_err(pos, "expected temporal property name")),
        };
        self.expect(&Tok::Comma, "',' between temporal args")?;
        let rhs = self.parse_temporal_literal()?;
        self.expect(&Tok::RParen, "')' to close temporal call")?;
        Ok(Expr::TemporalPred {
            op,
            lhs: TemporalRef::AttrTime(prop),
            rhs,
        })
    }

    fn parse_temporal_literal(&mut self) -> Result<TemporalLit, ExprError> {
        let pos = self.pos();
        let name = match self.peek().cloned() {
            Some(Tok::Ident(n)) => n,
            _ => return Err(parse_err(pos, "expected DATE / TIMESTAMP / INTERVAL")),
        };
        let upper = name.to_ascii_uppercase();
        match upper.as_str() {
            "DATE" | "TIMESTAMP" => {
                self.bump();
                self.expect(&Tok::LParen, "'(' after DATE/TIMESTAMP")?;
                let s = self.expect_string("RFC 3339 string")?;
                self.expect(&Tok::RParen, "')' to close DATE/TIMESTAMP")?;
                Ok(TemporalLit::Instant(s))
            }
            "INTERVAL" => {
                self.bump();
                self.expect(&Tok::LParen, "'(' after INTERVAL")?;
                let a = self.expect_string("start of interval")?;
                self.expect(&Tok::Comma, "',' between interval ends")?;
                let b = self.expect_string("end of interval")?;
                self.expect(&Tok::RParen, "')' to close INTERVAL")?;
                let start = (a != "..").then_some(a);
                let end = (b != "..").then_some(b);
                Ok(TemporalLit::Interval { start, end })
            }
            _ => Err(parse_err(pos, "expected DATE / TIMESTAMP / INTERVAL")),
        }
    }
}

fn tok_to_cmp(t: &Tok) -> Option<CmpOp> {
    match t {
        Tok::Eq => Some(CmpOp::Eq),
        Tok::Ne => Some(CmpOp::Ne),
        Tok::Lt => Some(CmpOp::Lt),
        Tok::Le => Some(CmpOp::Le),
        Tok::Gt => Some(CmpOp::Gt),
        Tok::Ge => Some(CmpOp::Ge),
        _ => None,
    }
}

fn spatial_kw(name: &str) -> Option<SpatialOp> {
    match name.to_ascii_uppercase().as_str() {
        "S_INTERSECTS" => Some(SpatialOp::Intersects),
        "S_WITHIN" => Some(SpatialOp::Within),
        "S_CONTAINS" => Some(SpatialOp::Contains),
        "S_DISJOINT" => Some(SpatialOp::Disjoint),
        "S_TOUCHES" => Some(SpatialOp::Touches),
        "S_CROSSES" => Some(SpatialOp::Crosses),
        "S_OVERLAPS" => Some(SpatialOp::Overlaps),
        "S_EQUALS" => Some(SpatialOp::Equals),
        "S_DWITHIN" => Some(SpatialOp::DWithin),
        "S_BEYOND" => Some(SpatialOp::Beyond),
        _ => None,
    }
}

fn temporal_kw(name: &str) -> Option<TemporalOp> {
    match name.to_ascii_uppercase().as_str() {
        "T_EQUALS" => Some(TemporalOp::TEquals),
        "T_BEFORE" => Some(TemporalOp::TBefore),
        "T_AFTER" => Some(TemporalOp::TAfter),
        "T_DURING" => Some(TemporalOp::TDuring),
        "T_OVERLAPS" => Some(TemporalOp::TOverlaps),
        _ => None,
    }
}

fn is_wkt_keyword(upper: &str) -> bool {
    matches!(
        upper,
        "POINT"
            | "LINESTRING"
            | "POLYGON"
            | "MULTIPOINT"
            | "MULTILINESTRING"
            | "MULTIPOLYGON"
            | "GEOMETRYCOLLECTION"
            | "TRIANGLE"
            | "TIN"
            | "POLYHEDRALSURFACE"
            | "CIRCULARSTRING"
            | "COMPOUNDCURVE"
            | "CURVEPOLYGON"
            | "MULTICURVE"
            | "MULTISURFACE"
    )
}

#[cfg(test)]
mod tests;
