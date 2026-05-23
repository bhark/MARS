//! sql three-valued-logic evaluator over `&dyn AttributeAccess`.

use crate::{ArithOp, AttributeAccess, CmpOp, Expr, ExprError, InterpolateMode, Literal, LogicOp, ValueExpr};

pub(crate) fn eval(expr: &Expr, attrs: &dyn AttributeAccess) -> Result<Literal, ExprError> {
    match expr {
        Expr::Literal(l) => Ok(l.clone()),
        Expr::Ident(name) => attrs.get(name).ok_or_else(|| ExprError::UnknownIdent(name.clone())),
        Expr::Cmp { op, lhs, rhs } => {
            let l = eval(lhs, attrs)?;
            let r = eval(rhs, attrs)?;
            cmp(*op, &l, &r)
        }
        Expr::Logic { op, args } => match op {
            LogicOp::And => {
                let mut any_null = false;
                for a in args {
                    match eval(a, attrs)? {
                        Literal::Bool(false) => return Ok(Literal::Bool(false)),
                        Literal::Bool(true) => {}
                        Literal::Null => any_null = true,
                        other => {
                            return Err(ExprError::Type(format!("AND requires boolean operands, got {other:?}")));
                        }
                    }
                }
                Ok(if any_null { Literal::Null } else { Literal::Bool(true) })
            }
            LogicOp::Or => {
                let mut any_null = false;
                for a in args {
                    match eval(a, attrs)? {
                        Literal::Bool(true) => return Ok(Literal::Bool(true)),
                        Literal::Bool(false) => {}
                        Literal::Null => any_null = true,
                        other => {
                            return Err(ExprError::Type(format!("OR requires boolean operands, got {other:?}")));
                        }
                    }
                }
                Ok(if any_null { Literal::Null } else { Literal::Bool(false) })
            }
        },
        Expr::Not(inner) => match eval(inner, attrs)? {
            Literal::Bool(b) => Ok(Literal::Bool(!b)),
            Literal::Null => Ok(Literal::Null),
            other => Err(ExprError::Type(format!("NOT requires boolean operand, got {other:?}"))),
        },
        Expr::In { lhs, list } => {
            let v = eval(lhs, attrs)?;
            if matches!(v, Literal::Null) {
                return Ok(Literal::Null);
            }
            if list.is_empty() {
                // sql: `x IN ()` is false
                return Ok(Literal::Bool(false));
            }
            let mut any_null = false;
            for cand in list {
                if matches!(cand, Literal::Null) {
                    any_null = true;
                    continue;
                }
                match cmp(CmpOp::Eq, &v, cand)? {
                    Literal::Bool(true) => return Ok(Literal::Bool(true)),
                    Literal::Null => any_null = true,
                    _ => {}
                }
            }
            Ok(if any_null { Literal::Null } else { Literal::Bool(false) })
        }
        Expr::Like { lhs, pattern } => {
            let v = eval(lhs, attrs)?;
            match v {
                Literal::Null => Ok(Literal::Null),
                Literal::String(s) => Ok(Literal::Bool(like_match(&s, pattern))),
                other => Err(ExprError::Type(format!("LIKE requires string operand, got {other:?}"))),
            }
        }
        Expr::Regex {
            lhs,
            pattern,
            case_insensitive,
        } => {
            let v = eval(lhs, attrs)?;
            match v {
                Literal::Null => Ok(Literal::Null),
                Literal::String(s) => {
                    let re = compile_regex(pattern, *case_insensitive)?;
                    Ok(Literal::Bool(re.is_match(&s)))
                }
                other => Err(ExprError::Type(format!("~ requires string operand, got {other:?}"))),
            }
        }
        Expr::Arith { op, lhs, rhs } => {
            let l = eval(lhs, attrs)?;
            let r = eval(rhs, attrs)?;
            arith(*op, &l, &r)
        }
        Expr::IsNull(inner) => Ok(Literal::Bool(matches!(eval(inner, attrs)?, Literal::Null))),
        Expr::IsNotNull(inner) => Ok(Literal::Bool(!matches!(eval(inner, attrs)?, Literal::Null))),
    }
}

fn arith(op: ArithOp, l: &Literal, r: &Literal) -> Result<Literal, ExprError> {
    if matches!(l, Literal::Null) || matches!(r, Literal::Null) {
        return Ok(Literal::Null);
    }
    match (l, r) {
        (Literal::Int(a), Literal::Int(b)) => Ok(arith_int(op, *a, *b)),
        (Literal::Float(a), Literal::Float(b)) => Ok(arith_float(op, *a, *b)),
        (Literal::Int(a), Literal::Float(b)) => Ok(arith_float(op, *a as f64, *b)),
        (Literal::Float(a), Literal::Int(b)) => Ok(arith_float(op, *a, *b as f64)),
        (a, b) => Err(ExprError::Type(format!(
            "arithmetic requires numeric operands, got {a:?} and {b:?}"
        ))),
    }
}

fn arith_int(op: ArithOp, a: i64, b: i64) -> Literal {
    // saturating overflow keeps eval total. divzero -> Null mirrors the SQL
    // story (postgres raises; parity tests catch any case where one backend
    // succeeds and the other does not).
    match op {
        ArithOp::Add => Literal::Int(a.saturating_add(b)),
        ArithOp::Sub => Literal::Int(a.saturating_sub(b)),
        ArithOp::Mul => Literal::Int(a.saturating_mul(b)),
        ArithOp::Div => {
            if b == 0 {
                Literal::Null
            } else {
                // i64::MIN / -1 overflows; saturate to MAX as we do for *.
                match a.checked_div(b) {
                    Some(q) => Literal::Int(q),
                    None => Literal::Int(i64::MAX),
                }
            }
        }
        ArithOp::Mod => {
            if b == 0 {
                Literal::Null
            } else {
                // i64::MIN % -1 overflows; mathematically zero.
                match a.checked_rem(b) {
                    Some(r) => Literal::Int(r),
                    None => Literal::Int(0),
                }
            }
        }
    }
}

fn arith_float(op: ArithOp, a: f64, b: f64) -> Literal {
    let v = match op {
        ArithOp::Add => a + b,
        ArithOp::Sub => a - b,
        ArithOp::Mul => a * b,
        ArithOp::Div => a / b,
        ArithOp::Mod => a % b,
    };
    if v.is_finite() { Literal::Float(v) } else { Literal::Null }
}

pub(crate) fn eval_value(expr: &ValueExpr, attrs: &dyn AttributeAccess) -> Result<Literal, ExprError> {
    match expr {
        ValueExpr::Literal(l) => Ok(l.clone()),
        ValueExpr::Ident(name) => Ok(attrs.get(name).unwrap_or(Literal::Null)),
        ValueExpr::Categorize { value, breaks, default } => {
            let v = eval_value(value, attrs)?;
            let v_f = match literal_as_f64(&v) {
                Some(f) => f,
                None => return Ok(default.clone()),
            };
            for (t, o) in breaks {
                let tf = literal_as_f64(t).ok_or_else(|| ExprError::Type("categorize threshold non-numeric".into()))?;
                if v_f < tf {
                    return Ok(o.clone());
                }
            }
            Ok(default.clone())
        }
        ValueExpr::Interpolate { value, mode, stops } => {
            let v = eval_value(value, attrs)?;
            let Some(v_f) = literal_as_f64(&v) else {
                // null / non-numeric input clamps to the first stop's output;
                // matches sql `CASE` fall-through to a defined value rather
                // than propagating null into a paint colour.
                return Ok(stops.first().map(|(_, o)| o.clone()).unwrap_or(Literal::Null));
            };
            interpolate_at(v_f, *mode, stops)
        }
        ValueExpr::Recode { value, cases, default } => {
            let v = eval_value(value, attrs)?;
            for (k, o) in cases {
                if literal_eq(&v, k) {
                    return Ok(o.clone());
                }
            }
            Ok(default.clone())
        }
    }
}

fn interpolate_at(v: f64, mode: InterpolateMode, stops: &[(Literal, Literal)]) -> Result<Literal, ExprError> {
    if stops.is_empty() {
        return Ok(Literal::Null);
    }
    // resolve neighbouring stops; outside range, clamp to nearest endpoint.
    let mut lo_idx = 0usize;
    for (i, (s, _)) in stops.iter().enumerate() {
        let sf = literal_as_f64(s).ok_or_else(|| ExprError::Type("interpolate stop non-numeric".into()))?;
        if sf <= v {
            lo_idx = i;
        } else {
            break;
        }
    }
    let lo = &stops[lo_idx];
    // already validated as numeric by the loop above; fall back to Null on the
    // structurally impossible None to satisfy the clippy ban on `expect`.
    let Some(lo_s) = literal_as_f64(&lo.0) else {
        return Ok(Literal::Null);
    };
    // out-of-range clamp on either side.
    if v <= lo_s {
        return Ok(lo.1.clone());
    }
    let Some(hi) = stops.get(lo_idx + 1) else {
        return Ok(lo.1.clone());
    };
    let hi_s = literal_as_f64(&hi.0).ok_or_else(|| ExprError::Type("interpolate stop non-numeric".into()))?;
    if v >= hi_s {
        return Ok(hi.1.clone());
    }
    let lo_o = literal_as_f64(&lo.1).ok_or_else(|| ExprError::Type("interpolate output non-numeric".into()))?;
    let hi_o = literal_as_f64(&hi.1).ok_or_else(|| ExprError::Type("interpolate output non-numeric".into()))?;
    let t = (v - lo_s) / (hi_s - lo_s);
    let interp = match mode {
        InterpolateMode::Linear => lo_o + (hi_o - lo_o) * t,
        InterpolateMode::Cubic => {
            // hermite smoothstep with zero endpoint derivatives - matches the
            // visually-natural "ease-in-out" curve mapbox-gl uses for stops.
            let s = t * t * (3.0 - 2.0 * t);
            lo_o + (hi_o - lo_o) * s
        }
    };
    Ok(Literal::Float(interp))
}

fn literal_eq(a: &Literal, b: &Literal) -> bool {
    match (a, b) {
        (Literal::Null, Literal::Null) => true,
        (Literal::Bool(x), Literal::Bool(y)) => x == y,
        (Literal::Int(x), Literal::Int(y)) => x == y,
        (Literal::Float(x), Literal::Float(y)) => x == y,
        (Literal::String(x), Literal::String(y)) => x == y,
        (Literal::Int(x), Literal::Float(y)) | (Literal::Float(y), Literal::Int(x)) => (*x as f64) == *y,
        _ => false,
    }
}

fn literal_as_f64(l: &Literal) -> Option<f64> {
    match l {
        Literal::Int(i) => Some(*i as f64),
        Literal::Float(f) => Some(*f),
        _ => None,
    }
}

fn compile_regex(pattern: &str, case_insensitive: bool) -> Result<regex::Regex, ExprError> {
    regex::RegexBuilder::new(pattern)
        .case_insensitive(case_insensitive)
        .build()
        .map_err(|e| ExprError::InvalidRegex {
            pattern: pattern.to_string(),
            msg: e.to_string(),
        })
}

/// Three-valued-logic comparator used by both `Expr::Cmp` and `Expr::In`.
///
/// Mixed Int/Float comparisons cast the int to f64. For ints whose magnitude
/// exceeds 2^53 this loses precision: e.g. `i64::MAX` and `i64::MAX - 1` both
/// promote to the same f64 and compare equal. The dialect does not pin mixed-
/// type comparison semantics, so the lossy cast is accepted; callers needing
/// exact comparison should keep both sides Int.
fn cmp(op: CmpOp, l: &Literal, r: &Literal) -> Result<Literal, ExprError> {
    if matches!(l, Literal::Null) || matches!(r, Literal::Null) {
        return Ok(Literal::Null);
    }
    let ord = match (l, r) {
        (Literal::Int(a), Literal::Int(b)) => a.cmp(b),
        (Literal::Float(a), Literal::Float(b)) => a
            .partial_cmp(b)
            .ok_or_else(|| ExprError::Type("NaN comparison".into()))?,
        (Literal::Int(a), Literal::Float(b)) => (*a as f64)
            .partial_cmp(b)
            .ok_or_else(|| ExprError::Type("NaN comparison".into()))?,
        (Literal::Float(a), Literal::Int(b)) => a
            .partial_cmp(&(*b as f64))
            .ok_or_else(|| ExprError::Type("NaN comparison".into()))?,
        (Literal::String(a), Literal::String(b)) => a.cmp(b),
        (Literal::Bool(a), Literal::Bool(b)) => a.cmp(b),
        (a, b) => {
            return Err(ExprError::Type(format!("cannot compare {a:?} and {b:?}")));
        }
    };
    use std::cmp::Ordering::*;
    let res = match (op, ord) {
        (CmpOp::Eq, Equal) => true,
        (CmpOp::Eq, _) => false,
        (CmpOp::Ne, Equal) => false,
        (CmpOp::Ne, _) => true,
        (CmpOp::Lt, Less) => true,
        (CmpOp::Lt, _) => false,
        (CmpOp::Le, Greater) => false,
        (CmpOp::Le, _) => true,
        (CmpOp::Gt, Greater) => true,
        (CmpOp::Gt, _) => false,
        (CmpOp::Ge, Less) => false,
        (CmpOp::Ge, _) => true,
    };
    Ok(Literal::Bool(res))
}

fn like_match(s: &str, pattern: &str) -> bool {
    // greedy linear scan: '%' matches any sequence, '_' matches one char.
    // O(n + m) time, O(1) space. behaves like sql LIKE (no escape char).
    let s: Vec<char> = s.chars().collect();
    let p: Vec<char> = pattern.chars().collect();
    let mut si = 0;
    let mut pi = 0;
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0;

    while si < s.len() {
        if pi < p.len() && (p[pi] == '_' || p[pi] == s[si]) {
            si += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '%' {
            star_idx = Some(pi);
            match_idx = si;
            pi += 1;
        } else if let Some(star) = star_idx {
            pi = star + 1;
            match_idx += 1;
            si = match_idx;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '%' {
        pi += 1;
    }

    pi == p.len()
}
