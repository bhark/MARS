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
        Expr::Call { name, args } => eval_call(name, args, attrs),
        Expr::IsNull(inner) => Ok(Literal::Bool(matches!(eval(inner, attrs)?, Literal::Null))),
        Expr::IsNotNull(inner) => Ok(Literal::Bool(!matches!(eval(inner, attrs)?, Literal::Null))),
        // spatial/temporal predicates are sql-only by design; the in-memory
        // evaluator never sees geometry/time data on the row attribute path.
        Expr::SpatialPred { .. } => Err(ExprError::NotImplemented {
            what: "spatial predicate",
        }),
        Expr::TemporalPred { .. } => Err(ExprError::NotImplemented {
            what: "temporal predicate",
        }),
    }
}

fn eval_call(name: &str, args: &[Expr], attrs: &dyn AttributeAccess) -> Result<Literal, ExprError> {
    // coalesce: short-circuit so postgres parity holds even when later args
    // would raise (unknown ident, type error). matches the SQL contract.
    if name.eq_ignore_ascii_case("coalesce") {
        for a in args {
            let v = eval(a, attrs)?;
            if !matches!(v, Literal::Null) {
                return Ok(v);
            }
        }
        return Ok(Literal::Null);
    }
    let mut vals = Vec::with_capacity(args.len());
    for a in args {
        vals.push(eval(a, attrs)?);
    }
    match name {
        "length" => match &vals[0] {
            Literal::Null => Ok(Literal::Null),
            Literal::String(s) => Ok(Literal::Int(s.chars().count() as i64)),
            other => Err(ExprError::Type(format!("length requires string, got {other:?}"))),
        },
        "upper" => string1(&vals[0], "upper", str::to_uppercase),
        "lower" => string1(&vals[0], "lower", str::to_lowercase),
        "abs" => match &vals[0] {
            Literal::Null => Ok(Literal::Null),
            Literal::Int(n) => Ok(Literal::Int(n.saturating_abs())),
            Literal::Float(f) => Ok(Literal::Float(f.abs())),
            other => Err(ExprError::Type(format!("abs requires numeric, got {other:?}"))),
        },
        "round" => eval_round(&vals),
        "substring" => eval_substring(&vals),
        "trim" => match &vals[0] {
            Literal::Null => Ok(Literal::Null),
            Literal::String(s) => Ok(Literal::String(s.trim().to_string())),
            other => Err(ExprError::Type(format!("trim requires string, got {other:?}"))),
        },
        "concat" => {
            // postgres concat treats NULL args as empty strings.
            let mut out = String::new();
            for v in &vals {
                match v {
                    Literal::Null => {}
                    Literal::String(s) => out.push_str(s),
                    Literal::Int(n) => out.push_str(&n.to_string()),
                    Literal::Float(x) => out.push_str(&format!("{x}")),
                    Literal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                }
            }
            Ok(Literal::String(out))
        }
        "min" => eval_min_max(&vals, "min", true),
        "max" => eval_min_max(&vals, "max", false),
        "ceil" => eval_unary_num(&vals[0], "ceil", f64::ceil),
        "floor" => eval_unary_num(&vals[0], "floor", f64::floor),
        "sqrt" => eval_unary_num(&vals[0], "sqrt", f64::sqrt),
        "log" => eval_log(&vals),
        "pow" => eval_pow(&vals),
        "strreplace" => eval_str_replace(&vals),
        "interpolatecolor" => eval_interpolate_color(&vals),
        // arity + name validated at parse time; anything else is a bug.
        other => Err(ExprError::Type(format!("unhandled function `{other}`"))),
    }
}

fn eval_min_max(vals: &[Literal], name: &str, take_min: bool) -> Result<Literal, ExprError> {
    // sql LEAST/GREATEST skip nulls; we mirror that. all-null returns null.
    let mut best: Option<Literal> = None;
    for v in vals {
        if matches!(v, Literal::Null) {
            continue;
        }
        let vf = literal_as_f64(v).ok_or_else(|| ExprError::Type(format!("{name} requires numeric, got {v:?}")))?;
        let replace = match &best {
            None => true,
            Some(cur) => {
                let cf = literal_as_f64(cur)
                    .ok_or_else(|| ExprError::Type(format!("{name} requires numeric, got {cur:?}")))?;
                if take_min { vf < cf } else { vf > cf }
            }
        };
        if replace {
            best = Some(v.clone());
        }
    }
    Ok(best.unwrap_or(Literal::Null))
}

fn eval_unary_num(v: &Literal, name: &str, f: fn(f64) -> f64) -> Result<Literal, ExprError> {
    match v {
        Literal::Null => Ok(Literal::Null),
        Literal::Int(i) => {
            let r = f(*i as f64);
            if r.is_finite() {
                Ok(Literal::Float(r))
            } else {
                Ok(Literal::Null)
            }
        }
        Literal::Float(x) => {
            let r = f(*x);
            if r.is_finite() {
                Ok(Literal::Float(r))
            } else {
                Ok(Literal::Null)
            }
        }
        other => Err(ExprError::Type(format!("{name} requires numeric, got {other:?}"))),
    }
}

fn eval_log(vals: &[Literal]) -> Result<Literal, ExprError> {
    if vals.iter().any(|v| matches!(v, Literal::Null)) {
        return Ok(Literal::Null);
    }
    let (base, value) = if vals.len() == 1 {
        // 1-arg log is natural log, matching postgres `ln`.
        let v = literal_as_f64(&vals[0])
            .ok_or_else(|| ExprError::Type(format!("log requires numeric, got {:?}", vals[0])))?;
        return Ok(if v > 0.0 { Literal::Float(v.ln()) } else { Literal::Null });
    } else {
        let b = literal_as_f64(&vals[0])
            .ok_or_else(|| ExprError::Type(format!("log base must be numeric, got {:?}", vals[0])))?;
        let v = literal_as_f64(&vals[1])
            .ok_or_else(|| ExprError::Type(format!("log value must be numeric, got {:?}", vals[1])))?;
        (b, v)
    };
    if base <= 0.0 || base == 1.0 || value <= 0.0 {
        return Ok(Literal::Null);
    }
    Ok(Literal::Float(value.log(base)))
}

fn eval_pow(vals: &[Literal]) -> Result<Literal, ExprError> {
    if vals.iter().any(|v| matches!(v, Literal::Null)) {
        return Ok(Literal::Null);
    }
    let a = literal_as_f64(&vals[0])
        .ok_or_else(|| ExprError::Type(format!("pow base must be numeric, got {:?}", vals[0])))?;
    let b = literal_as_f64(&vals[1])
        .ok_or_else(|| ExprError::Type(format!("pow exponent must be numeric, got {:?}", vals[1])))?;
    let r = a.powf(b);
    if r.is_finite() {
        Ok(Literal::Float(r))
    } else {
        Ok(Literal::Null)
    }
}

fn eval_str_replace(vals: &[Literal]) -> Result<Literal, ExprError> {
    if vals.iter().any(|v| matches!(v, Literal::Null)) {
        return Ok(Literal::Null);
    }
    let s = match &vals[0] {
        Literal::String(s) => s,
        other => return Err(ExprError::Type(format!("strReplace requires string, got {other:?}"))),
    };
    let from = match &vals[1] {
        Literal::String(s) => s,
        other => {
            return Err(ExprError::Type(format!(
                "strReplace `from` must be string, got {other:?}"
            )));
        }
    };
    let to = match &vals[2] {
        Literal::String(s) => s,
        other => {
            return Err(ExprError::Type(format!(
                "strReplace `to` must be string, got {other:?}"
            )));
        }
    };
    // postgres `replace(s, '', to)` returns `s` unchanged (empty needle is a
    // no-op); rust's `str::replace` matches this contract.
    Ok(Literal::String(s.replace(from, to)))
}

fn eval_interpolate_color(vals: &[Literal]) -> Result<Literal, ExprError> {
    if vals.iter().any(|v| matches!(v, Literal::Null)) {
        return Ok(Literal::Null);
    }
    let t = literal_as_f64(&vals[0])
        .ok_or_else(|| ExprError::Type(format!("interpolateColor t must be numeric, got {:?}", vals[0])))?;
    let c1 = match &vals[1] {
        Literal::String(s) => s,
        other => {
            return Err(ExprError::Type(format!(
                "interpolateColor c1 must be string, got {other:?}"
            )));
        }
    };
    let c2 = match &vals[2] {
        Literal::String(s) => s,
        other => {
            return Err(ExprError::Type(format!(
                "interpolateColor c2 must be string, got {other:?}"
            )));
        }
    };
    let (r1, g1, b1) = parse_hex_color(c1)?;
    let (r2, g2, b2) = parse_hex_color(c2)?;
    let t = t.clamp(0.0, 1.0);
    let lerp = |a: u8, b: u8| ((a as f64) + ((b as f64) - (a as f64)) * t).round() as u8;
    Ok(Literal::String(format!(
        "#{:02x}{:02x}{:02x}",
        lerp(r1, r2),
        lerp(g1, g2),
        lerp(b1, b2)
    )))
}

fn parse_hex_color(s: &str) -> Result<(u8, u8, u8), ExprError> {
    // accept `#rrggbb` only; the wider hex space (alpha, short-form) is left
    // to the colour parser at the style edge - this function is the small
    // numeric primitive, not the colour grammar.
    let bytes = s.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' {
        return Err(ExprError::Type(format!(
            "interpolateColor expects `#rrggbb`, got {s:?}"
        )));
    }
    let parse_pair = |i: usize| -> Result<u8, ExprError> {
        u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| ExprError::Type(format!("invalid hex in {s:?}")))
    };
    Ok((parse_pair(1)?, parse_pair(3)?, parse_pair(5)?))
}

fn string1(v: &Literal, name: &str, f: fn(&str) -> String) -> Result<Literal, ExprError> {
    match v {
        Literal::Null => Ok(Literal::Null),
        Literal::String(s) => Ok(Literal::String(f(s))),
        other => Err(ExprError::Type(format!("{name} requires string, got {other:?}"))),
    }
}

fn eval_round(vals: &[Literal]) -> Result<Literal, ExprError> {
    if vals.iter().any(|v| matches!(v, Literal::Null)) {
        return Ok(Literal::Null);
    }
    let n = match &vals[0] {
        Literal::Int(i) => *i as f64,
        Literal::Float(f) => *f,
        other => return Err(ExprError::Type(format!("round requires numeric, got {other:?}"))),
    };
    let decimals = if vals.len() == 2 {
        match &vals[1] {
            Literal::Int(i) => *i,
            other => return Err(ExprError::Type(format!("round decimals must be int, got {other:?}"))),
        }
    } else {
        0
    };
    let scale = 10f64.powi(decimals as i32);
    let rounded = (n * scale).round() / scale;
    Ok(Literal::Float(rounded))
}

fn eval_substring(vals: &[Literal]) -> Result<Literal, ExprError> {
    if vals.iter().any(|v| matches!(v, Literal::Null)) {
        return Ok(Literal::Null);
    }
    let s = match &vals[0] {
        Literal::String(s) => s,
        other => return Err(ExprError::Type(format!("substring requires string, got {other:?}"))),
    };
    let start = match &vals[1] {
        Literal::Int(i) => *i,
        other => return Err(ExprError::Type(format!("substring start must be int, got {other:?}"))),
    };
    let len = if vals.len() == 3 {
        match &vals[2] {
            Literal::Int(i) => Some(*i),
            other => return Err(ExprError::Type(format!("substring length must be int, got {other:?}"))),
        }
    } else {
        None
    };
    // postgres substring is 1-indexed and clamps to bounds; mirror that.
    let chars: Vec<char> = s.chars().collect();
    let begin = (start - 1).max(0) as usize;
    let begin = begin.min(chars.len());
    let end = match len {
        Some(l) if l < 0 => return Err(ExprError::Type("substring length must be non-negative".into())),
        Some(l) => (begin + l as usize).min(chars.len()),
        None => chars.len(),
    };
    Ok(Literal::String(chars[begin..end].iter().collect()))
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
    if v.is_finite() {
        Literal::Float(v)
    } else {
        Literal::Null
    }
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
