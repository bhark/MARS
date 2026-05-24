//! lower ogc:Filter / fes:Filter trees into [`mars_expr::Expr`] and return
//! the `Display`-formatted source ready for `mars_config::Class.when`.
//!
//! signature is `lower_filter(filter, element_path, warnings) -> Result<String, SldError>`:
//! - the outer `Option<Filter>` (absent or explicit `ElseFilter` → "match
//!   everything") is handled at the rule layer; callers pass a present
//!   filter and store `Some(returned_string)` into `RuleImport.when`.
//! - lossy mappings (`matchCase="false"` on equality / like) push
//!   [`SldWarning`] into the shared collector instead of failing.
//! - unsupported branches (spatial ops, id ops, functions outside the curated
//!   vocabulary) surface as [`SldError::Unsupported`] /
//!   [`SldError::UnsupportedFunction`] with a stable `what` tag so the caller
//!   can demote to a warning if it wants lenient mode.

use mars_expr::{ArithOp, CmpOp, Expr, Literal, LogicOp};

use crate::ast::{
    BetweenOp, BinaryArith, BinaryCmp, Boundary, Filter, FilterExpr, FilterOperand, FunctionCall,
    LikeOp, LogicOp as AstLogicOp, NotOp, NullOp,
};
use crate::error::{SldError, SldWarning};

// curated ogc:Function vocabulary. each entry maps a SE/SLD function name
// (case-insensitive) to its mars-expr `functions::REGISTRY` counterpart.
// arity is re-validated at mars-expr parse time on round-trip, so this
// table only carries the name mapping; mismatches surface as a typed
// `Expr::Parse` error from the bin layer's later reparse.
const FUNCTION_MAP: &[(&str, &str)] = &[
    // mathematical
    ("abs", "abs"),
    ("round", "round"),
    // string
    ("strconcat", "concat"),
    ("strsubstring", "substring"),
    ("strtoupper", "upper"),
    ("strtolower", "lower"),
    ("strlength", "length"),
];

fn lookup_function(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    FUNCTION_MAP
        .iter()
        .find(|(sld, _)| *sld == lower)
        .map(|(_, mars)| *mars)
}

fn lower_function(fc: &FunctionCall) -> Result<Expr, SldError> {
    let mars_name = lookup_function(&fc.name).ok_or_else(|| SldError::UnsupportedFunction {
        name: fc.name.clone(),
    })?;
    let mut args = Vec::with_capacity(fc.args.len());
    for arg in &fc.args {
        args.push(lower_operand(arg)?);
    }
    Ok(Expr::Call {
        name: mars_name.to_string(),
        args,
    })
}

pub(crate) fn lower_filter(
    filter: &Filter,
    element_path: &str,
    warnings: &mut Vec<SldWarning>,
) -> Result<String, SldError> {
    let expr = lower_expr(&filter.expr, element_path, warnings)?;
    Ok(expr.to_string())
}

fn lower_expr(node: &FilterExpr, element_path: &str, warnings: &mut Vec<SldWarning>) -> Result<Expr, SldError> {
    match node {
        FilterExpr::And(op) => lower_logic(LogicOp::And, op, element_path, warnings),
        FilterExpr::Or(op) => lower_logic(LogicOp::Or, op, element_path, warnings),
        FilterExpr::Not(op) => lower_not(op, element_path, warnings),
        FilterExpr::PropertyIsEqualTo(cmp) => lower_cmp(CmpOp::Eq, cmp, element_path, warnings),
        FilterExpr::PropertyIsNotEqualTo(cmp) => lower_cmp(CmpOp::Ne, cmp, element_path, warnings),
        FilterExpr::PropertyIsLessThan(cmp) => lower_cmp(CmpOp::Lt, cmp, element_path, warnings),
        FilterExpr::PropertyIsLessThanOrEqualTo(cmp) => lower_cmp(CmpOp::Le, cmp, element_path, warnings),
        FilterExpr::PropertyIsGreaterThan(cmp) => lower_cmp(CmpOp::Gt, cmp, element_path, warnings),
        FilterExpr::PropertyIsGreaterThanOrEqualTo(cmp) => lower_cmp(CmpOp::Ge, cmp, element_path, warnings),
        FilterExpr::PropertyIsBetween(b) => lower_between(b),
        FilterExpr::PropertyIsLike(like) => lower_like(like, element_path, warnings),
        FilterExpr::PropertyIsNull(n) => lower_null(n),
        FilterExpr::Function(fc) => lower_function(fc),
        FilterExpr::Bbox(_) => unsupported("ogc:BBOX"),
        FilterExpr::Intersects(_) => unsupported("ogc:Intersects"),
        FilterExpr::Contains(_) => unsupported("ogc:Contains"),
        FilterExpr::Crosses(_) => unsupported("ogc:Crosses"),
        FilterExpr::Disjoint(_) => unsupported("ogc:Disjoint"),
        FilterExpr::Equals(_) => unsupported("ogc:Equals"),
        FilterExpr::Overlaps(_) => unsupported("ogc:Overlaps"),
        FilterExpr::Touches(_) => unsupported("ogc:Touches"),
        FilterExpr::Within(_) => unsupported("ogc:Within"),
        FilterExpr::DWithin(_) => unsupported("ogc:DWithin"),
        FilterExpr::Beyond(_) => unsupported("ogc:Beyond"),
        FilterExpr::FeatureId(_) => unsupported("ogc:FeatureId"),
        FilterExpr::GmlObjectId(_) => unsupported("ogc:GmlObjectId"),
        FilterExpr::ResourceId(_) => unsupported("fes:ResourceId"),
    }
}

fn lower_logic(
    op: LogicOp,
    node: &AstLogicOp,
    element_path: &str,
    warnings: &mut Vec<SldWarning>,
) -> Result<Expr, SldError> {
    if node.children.is_empty() {
        return Err(SldError::Malformed(format!(
            "{element_path}: logical operator with no children"
        )));
    }
    let mut args = Vec::with_capacity(node.children.len());
    for child in &node.children {
        args.push(lower_expr(child, element_path, warnings)?);
    }
    Ok(Expr::Logic { op, args })
}

fn lower_not(node: &NotOp, element_path: &str, warnings: &mut Vec<SldWarning>) -> Result<Expr, SldError> {
    // recognise NOT(PropertyIsNull(x)) as IS NOT NULL for a more idiomatic lowering.
    if let FilterExpr::PropertyIsNull(n) = node.child.as_ref() {
        let ident = require_ident(&n.property_name, "ogc:Not/ogc:PropertyIsNull")?;
        return Ok(Expr::IsNotNull(Box::new(Expr::Ident(ident))));
    }
    let inner = lower_expr(&node.child, element_path, warnings)?;
    Ok(Expr::Not(Box::new(inner)))
}

fn lower_cmp(
    op: CmpOp,
    node: &BinaryCmp,
    element_path: &str,
    warnings: &mut Vec<SldWarning>,
) -> Result<Expr, SldError> {
    if let Some(false) = parse_bool_attr(&node.match_case) {
        // ascii-case-insensitive equality is not in the mars-expr surface;
        // drop the attribute and continue as case-sensitive.
        warnings.push(SldWarning {
            kind: "match-case-dropped",
            message: format!("{op:?} matchCase=\"false\" dropped; mars-expr has no case-insensitive equality"),
            element_path: element_path.to_string(),
        });
    }
    let (lhs_op, rhs_op) = match node.operands.as_slice() {
        [a, b] => (a, b),
        _ => {
            return Err(SldError::Malformed(format!(
                "{element_path}: binary comparison needs exactly two operands, got {}",
                node.operands.len()
            )));
        }
    };
    let lhs = lower_operand(lhs_op)?;
    let rhs = lower_operand(rhs_op)?;
    Ok(Expr::Cmp {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    })
}

fn lower_between(node: &BetweenOp) -> Result<Expr, SldError> {
    let ident = require_ident(&node.property_name, "ogc:PropertyIsBetween")?;
    let lower = node
        .lower
        .as_ref()
        .ok_or_else(|| SldError::Malformed("ogc:PropertyIsBetween: missing LowerBoundary".into()))?;
    let upper = node
        .upper
        .as_ref()
        .ok_or_else(|| SldError::Malformed("ogc:PropertyIsBetween: missing UpperBoundary".into()))?;
    let lower_expr = boundary_to_expr(lower, "LowerBoundary")?;
    let upper_expr = boundary_to_expr(upper, "UpperBoundary")?;
    let prop = Expr::Ident(ident);
    Ok(Expr::Logic {
        op: LogicOp::And,
        args: vec![
            Expr::Cmp {
                op: CmpOp::Ge,
                lhs: Box::new(prop.clone()),
                rhs: Box::new(lower_expr),
            },
            Expr::Cmp {
                op: CmpOp::Le,
                lhs: Box::new(prop),
                rhs: Box::new(upper_expr),
            },
        ],
    })
}

fn boundary_to_expr(b: &Boundary, label: &str) -> Result<Expr, SldError> {
    if let Some(lit) = b.literal.as_deref() {
        return Ok(Expr::Literal(infer_literal(lit)));
    }
    if let Some(name) = b.property_name.as_deref() {
        let ident = parse_ident(name)?;
        return Ok(Expr::Ident(ident));
    }
    Err(SldError::Malformed(format!(
        "ogc:PropertyIsBetween/{label}: missing Literal or PropertyName"
    )))
}

fn lower_like(node: &LikeOp, element_path: &str, warnings: &mut Vec<SldWarning>) -> Result<Expr, SldError> {
    if let Some(false) = parse_bool_attr(&node.match_case) {
        warnings.push(SldWarning {
            kind: "match-case-dropped",
            message: "ogc:PropertyIsLike matchCase=\"false\" dropped; mars-expr LIKE is case-sensitive".into(),
            element_path: element_path.to_string(),
        });
    }
    let ident = require_ident(&node.property_name, "ogc:PropertyIsLike")?;
    let source = node
        .literal
        .as_deref()
        .ok_or_else(|| SldError::Malformed("ogc:PropertyIsLike: missing Literal".into()))?;
    let pattern = rewrite_like_pattern(
        source,
        node.wild_card.as_deref(),
        node.single_char.as_deref(),
        node.escape_char.as_deref(),
    )?;
    Ok(Expr::Like {
        lhs: Box::new(Expr::Ident(ident)),
        pattern,
    })
}

fn lower_null(node: &NullOp) -> Result<Expr, SldError> {
    let ident = require_ident(&node.property_name, "ogc:PropertyIsNull")?;
    Ok(Expr::IsNull(Box::new(Expr::Ident(ident))))
}

fn lower_operand(op: &FilterOperand) -> Result<Expr, SldError> {
    match op {
        FilterOperand::PropertyName(name) => Ok(Expr::Ident(parse_ident(name)?)),
        FilterOperand::Literal(lit) => Ok(Expr::Literal(infer_literal(lit))),
        FilterOperand::Function(fc) => lower_function(fc),
        FilterOperand::Add(b) => lower_arith(ArithOp::Add, b, "ogc:Add"),
        FilterOperand::Sub(b) => lower_arith(ArithOp::Sub, b, "ogc:Sub"),
        FilterOperand::Mul(b) => lower_arith(ArithOp::Mul, b, "ogc:Mul"),
        FilterOperand::Div(b) => lower_arith(ArithOp::Div, b, "ogc:Div"),
    }
}

fn lower_arith(op: ArithOp, node: &BinaryArith, tag: &'static str) -> Result<Expr, SldError> {
    let (lhs_op, rhs_op) = match node.operands.as_slice() {
        [a, b] => (a, b),
        _ => {
            return Err(SldError::Malformed(format!(
                "{tag}: binary arithmetic needs exactly two operands, got {}",
                node.operands.len()
            )));
        }
    };
    let lhs = lower_operand(lhs_op)?;
    let rhs = lower_operand(rhs_op)?;
    Ok(Expr::Arith {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    })
}

fn require_ident(name: &Option<String>, ctx: &'static str) -> Result<String, SldError> {
    let raw = name
        .as_deref()
        .ok_or_else(|| SldError::Malformed(format!("{ctx}: missing PropertyName")))?;
    parse_ident(raw)
}

// validate PropertyName text into a mars-expr-safe identifier. mars-expr lexes
// ASCII alpha/underscore + alnum only; reject anything that survives normalisation
// but is still unsafe so the downstream parse never fails.
fn parse_ident(raw: &str) -> Result<String, SldError> {
    let name = normalize_property_name(raw);
    let mut chars = name.chars();
    let first = chars.next().ok_or_else(|| SldError::InvalidIdent(raw.to_string()))?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return Err(SldError::InvalidIdent(raw.to_string()));
    }
    for c in chars {
        if !(c.is_ascii_alphanumeric() || c == '_') {
            return Err(SldError::InvalidIdent(raw.to_string()));
        }
    }
    Ok(name.to_string())
}

// reduce a raw OGC PropertyName body to a flat mars-row column reference.
// mars-style does not carry xml namespaces, so any namespace prefix (`ns:foo`)
// is dropped. dotted xpath-style paths (`parent.child`) collapse to the leaf
// segment because the row schema is flat. trimming happens once on the input;
// downstream validators decide whether the result is a usable identifier.
pub(crate) fn normalize_property_name(raw: &str) -> &str {
    let trimmed = raw.trim();
    let after_ns = trimmed.rsplit(':').next().unwrap_or(trimmed);
    after_ns.rsplit('.').next().unwrap_or(after_ns)
}

// SLD Literal elements have no type tag; infer int → float → string in that
// order. matches the str::parse cascade used elsewhere in the codebase.
fn infer_literal(raw: &str) -> Literal {
    let trimmed = raw.trim();
    if let Ok(n) = trimmed.parse::<i64>() {
        return Literal::Int(n);
    }
    if let Ok(f) = trimmed.parse::<f64>()
        && f.is_finite()
    {
        return Literal::Float(f);
    }
    Literal::String(raw.to_string())
}

fn parse_bool_attr(v: &Option<String>) -> Option<bool> {
    let s = v.as_deref()?.trim();
    match s.to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

// rewrite SLD-style wildcards into mars-expr LIKE form (`%`, `_`).
// preserve escapeChar semantics: a literal `%` / `_` in the source pattern,
// escaped via the user-supplied escape char, must come through as a literal
// `\%` / `\_` in the output. mars-expr LIKE follows postgres LIKE semantics,
// where `\` is the default escape. when authors pick characters that collide
// with postgres escapes (`\`) we fall back to a verbatim copy and warn upstream
// if it matters; here we just preserve the textual translation.
fn rewrite_like_pattern(
    source: &str,
    wild_card: Option<&str>,
    single_char: Option<&str>,
    escape_char: Option<&str>,
) -> Result<String, SldError> {
    let wild = single_char_attr(wild_card, "wildCard")?.unwrap_or('%');
    let single = single_char_attr(single_char, "singleChar")?.unwrap_or('_');
    let escape = single_char_attr(escape_char, "escapeChar")?.unwrap_or('\\');

    if wild == single {
        return Err(SldError::Malformed(format!(
            "ogc:PropertyIsLike: wildCard and singleChar must differ ('{wild}')"
        )));
    }
    if escape == wild || escape == single {
        return Err(SldError::Malformed(format!(
            "ogc:PropertyIsLike: escapeChar '{escape}' collides with wildCard / singleChar"
        )));
    }

    let mut out = String::with_capacity(source.len());
    let mut iter = source.chars();
    while let Some(c) = iter.next() {
        if c == escape {
            // escape sequence: next char is literal regardless of wild/single/escape.
            match iter.next() {
                Some(next) if next == '%' || next == '_' || next == '\\' => {
                    out.push('\\');
                    out.push(next);
                }
                Some(next) => out.push(next),
                None => {
                    return Err(SldError::Malformed(
                        "ogc:PropertyIsLike: dangling escapeChar at end of pattern".into(),
                    ));
                }
            }
        } else if c == wild {
            out.push('%');
        } else if c == single {
            out.push('_');
        } else if c == '%' || c == '_' || c == '\\' {
            // postgres LIKE meta-chars that the author wrote literally;
            // escape so the pattern matches the same string the SLD author meant.
            out.push('\\');
            out.push(c);
        } else {
            out.push(c);
        }
    }
    Ok(out)
}

fn single_char_attr(raw: Option<&str>, name: &'static str) -> Result<Option<char>, SldError> {
    match raw {
        None => Ok(None),
        Some(s) => {
            let mut chars = s.chars();
            let first = chars.next();
            match (first, chars.next()) {
                (Some(c), None) => Ok(Some(c)),
                _ => Err(SldError::Malformed(format!(
                    "ogc:PropertyIsLike: {name}=\"{s}\" must be exactly one character"
                ))),
            }
        }
    }
}

fn unsupported(what: &str) -> Result<Expr, SldError> {
    Err(SldError::Unsupported { what: what.to_string() })
}

#[cfg(test)]
mod tests;
