//! Lower a `mars-expr::Expr` to a parameterised SQL `WHERE` fragment.
//!
//! Identifiers are checked against the binding's allowlist
//! (`attributes ∪ {id_field}`) and emitted via `quote_ident`. Values are
//! always parameterised as `$N`; the caller offsets `N` past the spatial
//! params.

use mars_expr::functions;
use mars_expr::{ArithOp, CmpOp, Expr, InterpolateMode, Literal, LogicOp, ValueExpr};
use mars_source::{SourceBinding, SourceError};

use crate::SqlParam;
use crate::quote::quote_ident;

/// Lower the AST. Returned SQL emits placeholders numbered starting at
/// `$start_index` (so callers that have already-bound parameters can pass the
/// next free slot directly; no post-hoc renumbering is needed).
pub(crate) fn lower_to_sql(
    expr: &Expr,
    binding: &SourceBinding,
    start_index: usize,
) -> Result<(String, Vec<SqlParam>), SourceError> {
    let mut ctx = LowerCtx {
        binding,
        params: Vec::new(),
        start_index,
    };
    let sql = lower(expr, &mut ctx)?;
    Ok((sql, ctx.params))
}

/// Lower a value-producing expression into a parameterised SQL SELECT-list
/// expression. Used when a style attribute (e.g. `fill`) is driven by a
/// `ValueExpr` and the compiler wants to bake the resolved value into the
/// per-feature output directly in SQL rather than running the in-memory
/// evaluator per row.
#[allow(dead_code)]
pub(crate) fn lower_value_to_sql(
    expr: &ValueExpr,
    binding: &SourceBinding,
    start_index: usize,
) -> Result<(String, Vec<SqlParam>), SourceError> {
    let mut ctx = LowerCtx {
        binding,
        params: Vec::new(),
        start_index,
    };
    let sql = lower_value(expr, &mut ctx)?;
    Ok((sql, ctx.params))
}

struct LowerCtx<'a> {
    binding: &'a SourceBinding,
    params: Vec<SqlParam>,
    start_index: usize,
}

impl<'a> LowerCtx<'a> {
    fn push_param(&mut self, p: SqlParam) -> String {
        self.params.push(p);
        format!("${}", self.start_index + self.params.len() - 1)
    }

    fn check_ident(&self, name: &str) -> Result<String, SourceError> {
        let allowed = self.binding.id_field == name || self.binding.attributes.iter().any(|a| a == name);
        if !allowed {
            return Err(SourceError::UnknownIdent { name: name.to_string() });
        }
        quote_ident(name)
    }
}

fn lower(e: &Expr, ctx: &mut LowerCtx<'_>) -> Result<String, SourceError> {
    match e {
        Expr::Literal(l) => Ok(lower_literal(l, ctx)),
        Expr::Ident(name) => ctx.check_ident(name),
        Expr::Cmp { op, lhs, rhs } => {
            let l = lower(lhs, ctx)?;
            let r = lower(rhs, ctx)?;
            Ok(format!("{l} {} {r}", cmp_sql(*op)))
        }
        Expr::Logic { op, args } => {
            let sep = match op {
                LogicOp::And => " AND ",
                LogicOp::Or => " OR ",
            };
            let mut parts = Vec::with_capacity(args.len());
            for a in args {
                parts.push(lower_logic_arg(*op, a, ctx)?);
            }
            Ok(parts.join(sep))
        }
        Expr::Not(inner) => {
            let s = lower(inner, ctx)?;
            // wrap to make precedence explicit
            Ok(format!("NOT ({s})"))
        }
        Expr::In { lhs, list } => {
            let l = lower(lhs, ctx)?;
            if list.is_empty() {
                // empty IN list is always false; emit a constant rather than
                // invalid sql `IN ()`.
                return Ok(format!("({l} IN (NULL) AND FALSE)"));
            }
            let mut placeholders = Vec::with_capacity(list.len());
            for lit in list {
                placeholders.push(lower_literal(lit, ctx));
            }
            Ok(format!("{l} IN ({})", placeholders.join(", ")))
        }
        Expr::Like { lhs, pattern } => {
            let l = lower(lhs, ctx)?;
            let p = ctx.push_param(SqlParam::Text(pattern.clone()));
            Ok(format!("{l} LIKE {p}"))
        }
        Expr::Regex {
            lhs,
            pattern,
            case_insensitive,
        } => {
            // postgres' `~` is posix-flavoured; rust's `regex` crate is rust-flavoured.
            // overlap is sufficient for the patterns we emit from the mapfile importer
            // (`/pat/` -> Regex). callers writing exotic patterns in `when:` should
            // expect the same caveat as anywhere the dialect borrows postgres syntax.
            let l = lower(lhs, ctx)?;
            let p = ctx.push_param(SqlParam::Text(pattern.clone()));
            let op = if *case_insensitive { "~*" } else { "~" };
            Ok(format!("{l} {op} {p}"))
        }
        Expr::Arith { op, lhs, rhs } => {
            // postgres raises on divzero where our eval returns NULL; wrap div
            // and mod in NULLIF so both backends agree on null-propagation.
            let l = lower(lhs, ctx)?;
            let r = lower(rhs, ctx)?;
            Ok(arith_sql(*op, &l, &r))
        }
        Expr::Call { name, args } => {
            let desc = functions::lookup(name).ok_or_else(|| SourceError::UnknownIdent {
                name: format!("function `{name}`"),
            })?;
            let mut frags = Vec::with_capacity(args.len());
            for a in args {
                frags.push(lower(a, ctx)?);
            }
            Ok((desc.sql)(&frags))
        }
        Expr::IsNull(inner) => {
            let s = lower(inner, ctx)?;
            Ok(format!("{s} IS NULL"))
        }
        Expr::IsNotNull(inner) => {
            let s = lower(inner, ctx)?;
            Ok(format!("{s} IS NOT NULL"))
        }
        // spatial/temporal sql lowering lands with the FeatureSource adapter
        // (plan §4). compile-time filters never carry these.
        Expr::SpatialPred { .. } => Err(SourceError::NotImplemented {
            what: "spatial predicate sql lowering",
        }),
        Expr::TemporalPred { .. } => Err(SourceError::NotImplemented {
            what: "temporal predicate sql lowering",
        }),
    }
}

fn arith_sql(op: ArithOp, l: &str, r: &str) -> String {
    match op {
        ArithOp::Add => format!("({l} + {r})"),
        ArithOp::Sub => format!("({l} - {r})"),
        ArithOp::Mul => format!("({l} * {r})"),
        // NULLIF(rhs, 0) -> NULL on divzero so postgres returns NULL instead
        // of raising, matching the eval contract.
        ArithOp::Div => format!("({l} / NULLIF({r}, 0))"),
        ArithOp::Mod => format!("({l} % NULLIF({r}, 0))"),
    }
}

fn lower_logic_arg(parent: LogicOp, e: &Expr, ctx: &mut LowerCtx<'_>) -> Result<String, SourceError> {
    // parens around mixed-precedence children mirror the Display impl
    let needs_paren = matches!((parent, e), (LogicOp::And, Expr::Logic { op: LogicOp::Or, .. }));
    let s = lower(e, ctx)?;
    if needs_paren { Ok(format!("({s})")) } else { Ok(s) }
}

fn lower_literal(l: &Literal, ctx: &mut LowerCtx<'_>) -> String {
    match l {
        // NULL is a keyword, not a parameter - postgres can't bind a typed
        // NULL via `$N` in arbitrary positions without explicit casts.
        Literal::Null => "NULL".to_string(),
        // params carry an explicit type cast so postgres can resolve operators
        // even when both operands are bare params (literal-vs-literal arith)
        // or the call is polymorphic (concat/coalesce). without the cast
        // postgres infers from the other operand and bindings mismatch (e.g.
        // char_length returns int4 but we bind i64).
        Literal::Bool(b) => format!("{}::boolean", ctx.push_param(SqlParam::Bool(*b))),
        Literal::Int(i) => format!("{}::bigint", ctx.push_param(SqlParam::Int(*i))),
        Literal::Float(f) => format!("{}::double precision", ctx.push_param(SqlParam::Float(*f))),
        Literal::String(s) => format!("{}::text", ctx.push_param(SqlParam::Text(s.clone()))),
    }
}

fn cmp_sql(op: CmpOp) -> &'static str {
    match op {
        CmpOp::Eq => "=",
        CmpOp::Ne => "<>",
        CmpOp::Lt => "<",
        CmpOp::Le => "<=",
        CmpOp::Gt => ">",
        CmpOp::Ge => ">=",
    }
}

fn lower_value(e: &ValueExpr, ctx: &mut LowerCtx<'_>) -> Result<String, SourceError> {
    match e {
        ValueExpr::Literal(l) => Ok(lower_literal(l, ctx)),
        ValueExpr::Ident(name) => ctx.check_ident(name),
        ValueExpr::Categorize { value, breaks, default } => {
            let v = lower_value(value, ctx)?;
            let mut sql = String::from("CASE");
            for (t, o) in breaks {
                let t_sql = lower_literal(t, ctx);
                let o_sql = lower_literal(o, ctx);
                sql.push_str(&format!(" WHEN {v} < {t_sql} THEN {o_sql}"));
            }
            let d = lower_literal(default, ctx);
            sql.push_str(&format!(" ELSE {d} END"));
            Ok(sql)
        }
        ValueExpr::Recode { value, cases, default } => {
            let v = lower_value(value, ctx)?;
            let mut sql = String::from("CASE");
            for (k, o) in cases {
                let k_sql = lower_literal(k, ctx);
                let o_sql = lower_literal(o, ctx);
                sql.push_str(&format!(" WHEN {v} = {k_sql} THEN {o_sql}"));
            }
            let d = lower_literal(default, ctx);
            sql.push_str(&format!(" ELSE {d} END"));
            Ok(sql)
        }
        ValueExpr::Interpolate { value, mode, stops } => lower_interpolate(value, *mode, stops, ctx),
    }
}

fn lower_interpolate(
    value: &ValueExpr,
    mode: InterpolateMode,
    stops: &[(Literal, Literal)],
    ctx: &mut LowerCtx<'_>,
) -> Result<String, SourceError> {
    if stops.is_empty() {
        return Ok("NULL".into());
    }
    let v = lower_value(value, ctx)?;
    // single stop: constant output (no interpolation possible).
    if stops.len() == 1 {
        return Ok(lower_literal(&stops[0].1, ctx));
    }
    let mut sql = String::from("CASE");
    // clamp-below: anything `<= s0` returns first output.
    let (s0, o0) = &stops[0];
    let s0_sql = lower_literal(s0, ctx);
    let o0_sql = lower_literal(o0, ctx);
    sql.push_str(&format!(" WHEN {v} <= {s0_sql} THEN {o0_sql}"));
    // per-segment interpolation between adjacent stops.
    for win in stops.windows(2) {
        let (s_lo, o_lo) = &win[0];
        let (s_hi, o_hi) = &win[1];
        let s_lo_sql = lower_literal(s_lo, ctx);
        let s_hi_sql = lower_literal(s_hi, ctx);
        let o_lo_sql = lower_literal(o_lo, ctx);
        let o_hi_sql = lower_literal(o_hi, ctx);
        let segment = match mode {
            InterpolateMode::Linear => format!(
                "{o_lo_sql}::double precision + ({o_hi_sql}::double precision - {o_lo_sql}::double precision) * \
                 (({v}::double precision - {s_lo_sql}::double precision) / \
                 ({s_hi_sql}::double precision - {s_lo_sql}::double precision))"
            ),
            InterpolateMode::Cubic => {
                // hermite smoothstep: t*t*(3-2t)
                format!(
                    "{o_lo_sql}::double precision + ({o_hi_sql}::double precision - \
                     {o_lo_sql}::double precision) * \
                     ((({v}::double precision - {s_lo_sql}::double precision) / \
                     ({s_hi_sql}::double precision - {s_lo_sql}::double precision)) * \
                     (({v}::double precision - {s_lo_sql}::double precision) / \
                     ({s_hi_sql}::double precision - {s_lo_sql}::double precision)) * \
                     (3.0 - 2.0 * (({v}::double precision - {s_lo_sql}::double precision) / \
                     ({s_hi_sql}::double precision - {s_lo_sql}::double precision))))"
                )
            }
        };
        sql.push_str(&format!(" WHEN {v} < {s_hi_sql} THEN ({segment})"));
    }
    // clamp-above: anything `>= s_last` returns last output. ELSE is the
    // closing default for v at-or-past the last stop.
    let (_, o_last) = stops.last().ok_or_else(|| SourceError::NotImplemented {
        what: "interpolate without stops",
    })?;
    let o_last_sql = lower_literal(o_last, ctx);
    sql.push_str(&format!(" ELSE {o_last_sql} END"));
    Ok(sql)
}

#[cfg(test)]
mod tests;
