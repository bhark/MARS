//! Parser for the value-producing sibling AST.
//!
//! Shape:
//!   value      := primary
//!   primary    := literal | ident | call | '(' value ')'
//!   call       := function '(' value (',' value)* ')'
//!   function   := categorize | interpolate | recode
//!
//! `categorize(value, t1, o1, t2, o2, ..., default)` — odd arg count.
//! `interpolate(value, mode_ident, s1, o1, s2, o2, ...)` — even arg count.
//! `recode(value, in1, out1, in2, out2, ..., default)` — odd arg count.

use crate::{ExprError, InterpolateMode, Literal, ValueExpr};

use super::lexer::{Spanned, Tok};
use super::parse_err;

const MAX_VALUE_DEPTH: u32 = 64;

pub(super) fn parse_value_top(toks: Vec<Spanned>, end_pos: usize) -> Result<ValueExpr, ExprError> {
    let mut p = ValueParser {
        toks,
        i: 0,
        end_pos,
        depth: 0,
    };
    let expr = p.parse_value()?;
    if p.i < p.toks.len() {
        return Err(parse_err(p.pos(), "trailing tokens after expression"));
    }
    Ok(expr)
}

struct ValueParser {
    toks: Vec<Spanned>,
    i: usize,
    end_pos: usize,
    depth: u32,
}

impl ValueParser {
    fn pos(&self) -> usize {
        self.toks.get(self.i).map_or(self.end_pos, |s| s.pos)
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i).map(|s| &s.tok)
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
        if self.depth >= MAX_VALUE_DEPTH {
            return Err(ExprError::TooDeep { max: MAX_VALUE_DEPTH });
        }
        self.depth += 1;
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    fn parse_value(&mut self) -> Result<ValueExpr, ExprError> {
        self.enter()?;
        let r = self.parse_value_inner();
        self.leave();
        r
    }

    fn parse_value_inner(&mut self) -> Result<ValueExpr, ExprError> {
        let pos = self.pos();
        match self.peek().cloned() {
            Some(Tok::LParen) => {
                self.bump();
                let e = self.parse_value()?;
                self.expect(&Tok::RParen, "')'")?;
                Ok(e)
            }
            Some(Tok::KwNull) => {
                self.bump();
                Ok(ValueExpr::Literal(Literal::Null))
            }
            Some(Tok::KwTrue) => {
                self.bump();
                Ok(ValueExpr::Literal(Literal::Bool(true)))
            }
            Some(Tok::KwFalse) => {
                self.bump();
                Ok(ValueExpr::Literal(Literal::Bool(false)))
            }
            Some(Tok::Int(n)) => {
                self.bump();
                Ok(ValueExpr::Literal(Literal::Int(n)))
            }
            Some(Tok::Float(f)) => {
                self.bump();
                Ok(ValueExpr::Literal(Literal::Float(f)))
            }
            Some(Tok::Str(s)) => {
                self.bump();
                Ok(ValueExpr::Literal(Literal::String(s)))
            }
            Some(Tok::Ident(name)) => {
                self.bump();
                if matches!(self.peek(), Some(Tok::LParen)) {
                    self.parse_call(&name, pos)
                } else {
                    Ok(ValueExpr::Ident(name))
                }
            }
            Some(_) => Err(parse_err(pos, "expected value expression")),
            None => Err(parse_err(pos, "unexpected end of input")),
        }
    }

    fn parse_call(&mut self, name: &str, pos: usize) -> Result<ValueExpr, ExprError> {
        self.expect(&Tok::LParen, "'(' to open call")?;
        let mut args = Vec::new();
        if !self.eat(&Tok::RParen) {
            loop {
                args.push(self.parse_value()?);
                if self.eat(&Tok::Comma) {
                    continue;
                }
                self.expect(&Tok::RParen, "')' or ',' in call")?;
                break;
            }
        }
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "categorize" => build_categorize(args, pos),
            "interpolate" => build_interpolate(args, pos),
            "recode" => build_recode(args, pos),
            other => Err(parse_err(pos, &format!("unknown function `{other}`"))),
        }
    }
}

// expects: value, t1, o1, t2, o2, ..., default. arg count even, >= 4.
fn build_categorize(args: Vec<ValueExpr>, pos: usize) -> Result<ValueExpr, ExprError> {
    if args.len() < 4 || !args.len().is_multiple_of(2) {
        return Err(parse_err(
            pos,
            "categorize: expected (value, t1, o1, ..., default) — even-count args, >= 4",
        ));
    }
    let mut args = args.into_iter();
    let value = Box::new(pop_first(&mut args, pos, "categorize value")?);
    let rest: Vec<ValueExpr> = args.collect();
    let mut last_iter = rest.into_iter();
    // walk pairs until one element remains as the default.
    let mut breaks = Vec::new();
    while let Some(t) = last_iter.next() {
        let Some(o) = last_iter.next() else {
            // odd remainder = `t` is the default literal.
            let default = as_literal(&t, pos, "categorize default")?;
            check_breaks_non_descending(&breaks, pos, "categorize")?;
            return Ok(ValueExpr::Categorize { value, breaks, default });
        };
        let t = as_numeric_literal(&t, pos, "categorize threshold")?;
        let o = as_literal(&o, pos, "categorize output")?;
        breaks.push((t, o));
    }
    Err(parse_err(pos, "categorize: missing default"))
}

// expects: value, mode_ident, s1, o1, s2, o2, .... mode ident is `linear`
// or `cubic`. arg count even (>= 4).
fn build_interpolate(args: Vec<ValueExpr>, pos: usize) -> Result<ValueExpr, ExprError> {
    if args.len() < 4 || !args.len().is_multiple_of(2) {
        return Err(parse_err(
            pos,
            "interpolate: expected (value, mode, s1, o1, s2, o2, ...) — even-count args, >= 4",
        ));
    }
    let mut iter = args.into_iter();
    let value = Box::new(pop_first(&mut iter, pos, "interpolate value")?);
    let mode_expr = pop_first(&mut iter, pos, "interpolate mode")?;
    let mode = match mode_expr {
        ValueExpr::Ident(n) => match n.to_ascii_lowercase().as_str() {
            "linear" => InterpolateMode::Linear,
            "cubic" => InterpolateMode::Cubic,
            other => {
                return Err(parse_err(
                    pos,
                    &format!("interpolate: unknown mode `{other}` (expected linear or cubic)"),
                ));
            }
        },
        _ => return Err(parse_err(pos, "interpolate: mode must be `linear` or `cubic`")),
    };
    let rest: Vec<ValueExpr> = iter.collect();
    let mut stops = Vec::with_capacity(rest.len() / 2);
    let mut pair = rest.into_iter();
    while let (Some(s), Some(o)) = (pair.next(), pair.next()) {
        let s = as_numeric_literal(&s, pos, "interpolate stop")?;
        let o = as_literal(&o, pos, "interpolate output")?;
        stops.push((s, o));
    }
    for w in stops.windows(2) {
        if cmp_numeric(&w[0].0, &w[1].0).ok_or_else(|| parse_err(pos, "interpolate: stops must be comparable"))?
            != std::cmp::Ordering::Less
        {
            return Err(parse_err(pos, "interpolate: stops must strictly ascend"));
        }
    }
    Ok(ValueExpr::Interpolate { value, mode, stops })
}

// expects: value, in1, out1, in2, out2, ..., default. arg count even, >= 4.
fn build_recode(args: Vec<ValueExpr>, pos: usize) -> Result<ValueExpr, ExprError> {
    if args.len() < 4 || !args.len().is_multiple_of(2) {
        return Err(parse_err(
            pos,
            "recode: expected (value, in1, out1, ..., default) — even-count args, >= 4",
        ));
    }
    let mut iter = args.into_iter();
    let value = Box::new(pop_first(&mut iter, pos, "recode value")?);
    let rest: Vec<ValueExpr> = iter.collect();
    let mut cases = Vec::new();
    let mut walk = rest.into_iter();
    while let Some(k) = walk.next() {
        let Some(v) = walk.next() else {
            let default = as_literal(&k, pos, "recode default")?;
            return Ok(ValueExpr::Recode { value, cases, default });
        };
        let k = as_literal(&k, pos, "recode input")?;
        let v = as_literal(&v, pos, "recode output")?;
        cases.push((k, v));
    }
    Err(parse_err(pos, "recode: missing default"))
}

fn pop_first(iter: &mut std::vec::IntoIter<ValueExpr>, pos: usize, what: &str) -> Result<ValueExpr, ExprError> {
    iter.next().ok_or_else(|| parse_err(pos, &format!("missing {what}")))
}

fn check_breaks_non_descending(breaks: &[(Literal, Literal)], pos: usize, what: &'static str) -> Result<(), ExprError> {
    for w in breaks.windows(2) {
        if cmp_numeric(&w[0].0, &w[1].0)
            .ok_or_else(|| parse_err(pos, &format!("{what}: thresholds must be comparable")))?
            == std::cmp::Ordering::Greater
        {
            return Err(parse_err(pos, &format!("{what}: thresholds must be non-descending")));
        }
    }
    Ok(())
}

fn as_literal(e: &ValueExpr, pos: usize, what: &str) -> Result<Literal, ExprError> {
    match e {
        ValueExpr::Literal(l) => Ok(l.clone()),
        _ => Err(parse_err(pos, &format!("{what} must be a literal"))),
    }
}

fn as_numeric_literal(e: &ValueExpr, pos: usize, what: &str) -> Result<Literal, ExprError> {
    match e {
        ValueExpr::Literal(l @ (Literal::Int(_) | Literal::Float(_))) => Ok(l.clone()),
        _ => Err(parse_err(pos, &format!("{what} must be a numeric literal"))),
    }
}

fn cmp_numeric(a: &Literal, b: &Literal) -> Option<std::cmp::Ordering> {
    let af = literal_as_f64(a)?;
    let bf = literal_as_f64(b)?;
    af.partial_cmp(&bf)
}

fn literal_as_f64(l: &Literal) -> Option<f64> {
    match l {
        Literal::Int(i) => Some(*i as f64),
        Literal::Float(f) => Some(*f),
        _ => None,
    }
}
