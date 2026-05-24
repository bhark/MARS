use crate::functions;
use crate::{ArithOp, CmpOp, Expr, ExprError, Literal, LogicOp};

use super::lexer::{Spanned, Tok};
use super::{MAX_DEPTH, parse_err};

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

fn is_spatial_kw(name: &str) -> bool {
    matches!(
        name.to_ascii_uppercase().as_str(),
        "S_INTERSECTS"
            | "S_WITHIN"
            | "S_CONTAINS"
            | "S_DISJOINT"
            | "S_TOUCHES"
            | "S_CROSSES"
            | "S_OVERLAPS"
            | "S_EQUALS"
            | "S_DWITHIN"
            | "S_BEYOND"
    )
}

/// `=`/`!=` against `NULL` is silently always-NULL in SQL - never matches.
/// reject at parse time and steer authors to `IS NULL` / `IS NOT NULL`.
fn reject_null_compare(lhs: &Expr, rhs: &Expr, op: CmpOp) -> Result<(), ExprError> {
    if matches!(lhs, Expr::Literal(Literal::Null)) || matches!(rhs, Expr::Literal(Literal::Null)) {
        return Err(ExprError::Parse(format!(
            "{op} NULL never matches in SQL; use IS NULL / IS NOT NULL"
        )));
    }
    Ok(())
}

pub(super) struct Parser<'a> {
    toks: Vec<Spanned>,
    i: usize,
    end_pos: usize,
    depth: u32,
    source: &'a str,
}

impl<'a> Parser<'a> {
    pub(super) fn new(toks: Vec<Spanned>, end_pos: usize, source: &'a str) -> Self {
        Self {
            toks,
            i: 0,
            end_pos,
            depth: 0,
            source,
        }
    }

    pub(super) fn at_end(&self) -> bool {
        self.i >= self.toks.len()
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i).map(|s| &s.tok)
    }
    pub(super) fn pos(&self) -> usize {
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

    pub(super) fn parse_or(&mut self) -> Result<Expr, ExprError> {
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
        let lhs = self.parse_additive()?;
        if let Some(op) = self.peek().and_then(tok_to_cmp) {
            self.bump();
            let rhs = self.parse_additive()?;
            if matches!(op, CmpOp::Eq | CmpOp::Ne) {
                reject_null_compare(&lhs, &rhs, op)?;
            }
            return Ok(Expr::Cmp {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            });
        }
        // postfix predicate operators
        match self.peek() {
            Some(Tok::KwIs) => {
                self.bump();
                let negate = self.eat(&Tok::KwNot);
                self.expect(&Tok::KwNull, "NULL after IS")?;
                if negate {
                    Ok(Expr::IsNotNull(Box::new(lhs)))
                } else {
                    Ok(Expr::IsNull(Box::new(lhs)))
                }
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
            Some(Tok::Tilde) => {
                self.bump();
                let pat = self.expect_string("string after ~")?;
                Ok(Expr::Regex {
                    lhs: Box::new(lhs),
                    pattern: pat,
                    case_insensitive: false,
                })
            }
            Some(Tok::TildeStar) => {
                self.bump();
                let pat = self.expect_string("string after ~*")?;
                Ok(Expr::Regex {
                    lhs: Box::new(lhs),
                    pattern: pat,
                    case_insensitive: true,
                })
            }
            Some(Tok::KwNot) => {
                // NOT IN / NOT LIKE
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

    // delegate spatial-call parsing to the cql2 sub-parser by slicing the
    // source from the spatial keyword through its matching `)`. keeps the
    // spatial grammar single-sourced in `crate::cql2`.
    fn parse_spatial_call_via_cql2(&mut self, start_pos: usize) -> Result<Expr, ExprError> {
        let end = self.find_matching_close(start_pos)?;
        let slice = &self.source[start_pos..=end];
        // advance our cursor past the consumed tokens.
        while self.i < self.toks.len() && self.toks[self.i].pos <= end {
            self.i += 1;
        }
        crate::cql2::parse_cql2_text(slice)
    }

    // walk the token stream from `start_pos` to find the byte offset of the `)`
    // that closes the spatial call. token positions are byte offsets into the
    // source string; nested parens nest one level (e.g. POLYGON((...))).
    fn find_matching_close(&self, start_pos: usize) -> Result<usize, ExprError> {
        let first =
            self.toks.iter().position(|s| s.pos == start_pos).ok_or_else(|| {
                ExprError::Parse(format!("spatial call start position {start_pos} not in token stream"))
            })?;
        // first token is the ident; second is the opening LParen.
        let lparen_idx = first + 1;
        if self.toks.get(lparen_idx).map(|s| &s.tok) != Some(&Tok::LParen) {
            return Err(parse_err(start_pos, "expected '(' after spatial function name"));
        }
        let mut depth = 1u32;
        let mut i = lparen_idx + 1;
        while i < self.toks.len() {
            match &self.toks[i].tok {
                Tok::LParen => depth += 1,
                Tok::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(self.toks[i].pos);
                    }
                }
                _ => {}
            }
            i += 1;
        }
        Err(parse_err(self.end_pos, "unterminated spatial call"))
    }

    fn parse_call(&mut self, name: &str, pos: usize) -> Result<Expr, ExprError> {
        self.expect(&Tok::LParen, "'(' to open call")?;
        let mut args = Vec::new();
        if !self.eat(&Tok::RParen) {
            loop {
                args.push(self.parse_or()?);
                if self.eat(&Tok::Comma) {
                    continue;
                }
                self.expect(&Tok::RParen, "')' or ',' in call")?;
                break;
            }
        }
        let lower = name.to_ascii_lowercase();
        match functions::lookup(&lower) {
            None => Err(parse_err(pos, &format!("unknown function `{name}`"))),
            Some(desc) => {
                if !desc.arity.accepts(args.len()) {
                    return Err(parse_err(
                        pos,
                        &format!(
                            "wrong arity for `{name}`: expected {}, got {}",
                            desc.arity.describe(),
                            args.len()
                        ),
                    ));
                }
                Ok(Expr::Call { name: lower, args })
            }
        }
    }

    fn parse_additive(&mut self) -> Result<Expr, ExprError> {
        self.enter()?;
        let r = self.parse_additive_inner();
        self.leave();
        r
    }

    fn parse_additive_inner(&mut self) -> Result<Expr, ExprError> {
        let mut lhs = self.parse_multiplicative()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Plus) => ArithOp::Add,
                Some(Tok::Minus) => ArithOp::Sub,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_multiplicative()?;
            lhs = Expr::Arith {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, ExprError> {
        self.enter()?;
        let r = self.parse_multiplicative_inner();
        self.leave();
        r
    }

    fn parse_multiplicative_inner(&mut self) -> Result<Expr, ExprError> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Star) => ArithOp::Mul,
                Some(Tok::Slash) => ArithOp::Div,
                Some(Tok::Percent) => ArithOp::Mod,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_unary()?;
            lhs = Expr::Arith {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, ExprError> {
        self.enter()?;
        let r = self.parse_unary_inner();
        self.leave();
        r
    }

    fn parse_unary_inner(&mut self) -> Result<Expr, ExprError> {
        if self.eat(&Tok::Plus) {
            return self.parse_unary();
        }
        if self.eat(&Tok::Minus) {
            let inner = self.parse_unary()?;
            // constant-fold negation of int/float literals so `-5` stays a
            // plain literal in the AST; otherwise wrap as `0 - inner`.
            return Ok(match inner {
                Expr::Literal(Literal::Int(n)) => Expr::Literal(Literal::Int(n.wrapping_neg())),
                Expr::Literal(Literal::Float(f)) => Expr::Literal(Literal::Float(-f)),
                other => Expr::Arith {
                    op: ArithOp::Sub,
                    lhs: Box::new(Expr::Literal(Literal::Int(0))),
                    rhs: Box::new(other),
                },
            });
        }
        self.parse_primary()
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
            Some(Tok::Ident(name)) => {
                // delegate cql2-style spatial call syntax (`S_INTERSECTS(geom, ...)`)
                // to the shared cql2 parser. unifies grammar so authors can write
                // spatial predicates inside any `when:` without routing through
                // the cql2 parsing seam.
                if is_spatial_kw(&name) && matches!(self.toks.get(self.i + 1).map(|s| &s.tok), Some(Tok::LParen)) {
                    return self.parse_spatial_call_via_cql2(pos);
                }
                self.bump();
                if matches!(self.peek(), Some(Tok::LParen)) {
                    return self.parse_call(&name, pos);
                }
                Ok(Expr::Ident(name))
            }
            Some(Tok::KwNull) => {
                self.bump();
                Ok(Expr::Literal(Literal::Null))
            }
            Some(Tok::KwTrue) => {
                self.bump();
                Ok(Expr::Literal(Literal::Bool(true)))
            }
            Some(Tok::KwFalse) => {
                self.bump();
                Ok(Expr::Literal(Literal::Bool(false)))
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
            Some(_) => Err(parse_err(pos, "expected primary expression")),
            None => Err(parse_err(pos, "unexpected end of input")),
        }
    }
}
