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

use mars_expr::{
    ArithOp, CmpOp, DistanceTerm, Expr, GeomExpr, GeometryLit, GeometryRef, Literal, LogicOp,
    SpatialOp as ExprSpatialOp,
};

use crate::ast::{
    BetweenOp, BinaryArith, BinaryCmp, Boundary, Filter, FilterExpr, FilterOperand, FunctionCall, GmlBox, GmlEnvelope,
    GmlLineString, GmlLinearRing, GmlPoint, GmlPolygon, LikeOp, LogicOp as AstLogicOp, NotOp, NullOp,
    SpatialOp as AstSpatialOp,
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
    ("min", "min"),
    ("max", "max"),
    ("ceil", "ceil"),
    ("floor", "floor"),
    ("log", "log"),
    ("sqrt", "sqrt"),
    ("pow", "pow"),
    // string
    ("strconcat", "concat"),
    ("strsubstring", "substring"),
    ("strtoupper", "upper"),
    ("strtolower", "lower"),
    ("strlength", "length"),
    ("strreplace", "strreplace"),
    // color
    ("interpolatecolor", "interpolatecolor"),
];

fn lookup_function(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    FUNCTION_MAP
        .iter()
        .find(|(sld, _)| *sld == lower)
        .map(|(_, mars)| *mars)
}

fn lower_function(fc: &FunctionCall) -> Result<Expr, SldError> {
    let mars_name = lookup_function(&fc.name).ok_or_else(|| SldError::UnsupportedFunction { name: fc.name.clone() })?;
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
        FilterExpr::Bbox(op) => lower_spatial(SpatialKind::Bbox, op, warnings),
        FilterExpr::Intersects(op) => lower_spatial(SpatialKind::Intersects, op, warnings),
        FilterExpr::Contains(op) => lower_spatial(SpatialKind::Contains, op, warnings),
        FilterExpr::Crosses(op) => lower_spatial(SpatialKind::Crosses, op, warnings),
        FilterExpr::Disjoint(op) => lower_spatial(SpatialKind::Disjoint, op, warnings),
        FilterExpr::Equals(op) => lower_spatial(SpatialKind::Equals, op, warnings),
        FilterExpr::Overlaps(op) => lower_spatial(SpatialKind::Overlaps, op, warnings),
        FilterExpr::Touches(op) => lower_spatial(SpatialKind::Touches, op, warnings),
        FilterExpr::Within(op) => lower_spatial(SpatialKind::Within, op, warnings),
        FilterExpr::DWithin(op) => lower_spatial(SpatialKind::DWithin, op, warnings),
        FilterExpr::Beyond(op) => lower_spatial(SpatialKind::Beyond, op, warnings),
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

#[derive(Debug, Clone, Copy)]
enum SpatialKind {
    Bbox,
    Intersects,
    Contains,
    Crosses,
    Disjoint,
    Equals,
    Overlaps,
    Touches,
    Within,
    DWithin,
    Beyond,
}

impl SpatialKind {
    fn tag(self) -> &'static str {
        match self {
            SpatialKind::Bbox => "ogc:BBOX",
            SpatialKind::Intersects => "ogc:Intersects",
            SpatialKind::Contains => "ogc:Contains",
            SpatialKind::Crosses => "ogc:Crosses",
            SpatialKind::Disjoint => "ogc:Disjoint",
            SpatialKind::Equals => "ogc:Equals",
            SpatialKind::Overlaps => "ogc:Overlaps",
            SpatialKind::Touches => "ogc:Touches",
            SpatialKind::Within => "ogc:Within",
            SpatialKind::DWithin => "ogc:DWithin",
            SpatialKind::Beyond => "ogc:Beyond",
        }
    }

    // ogc:BBOX is cheaper as the bbox-overlap predicate. all other ops map 1:1.
    fn expr_op(self) -> ExprSpatialOp {
        match self {
            SpatialKind::Bbox => ExprSpatialOp::BBoxOverlaps,
            SpatialKind::Intersects => ExprSpatialOp::Intersects,
            SpatialKind::Contains => ExprSpatialOp::Contains,
            SpatialKind::Crosses => ExprSpatialOp::Crosses,
            SpatialKind::Disjoint => ExprSpatialOp::Disjoint,
            SpatialKind::Equals => ExprSpatialOp::Equals,
            SpatialKind::Overlaps => ExprSpatialOp::Overlaps,
            SpatialKind::Touches => ExprSpatialOp::Touches,
            SpatialKind::Within => ExprSpatialOp::Within,
            SpatialKind::DWithin => ExprSpatialOp::DWithin,
            SpatialKind::Beyond => ExprSpatialOp::Beyond,
        }
    }

    fn needs_distance(self) -> bool {
        matches!(self, SpatialKind::DWithin | SpatialKind::Beyond)
    }
}

// lower an ogc spatial predicate. emits an `Expr::SpatialPred` whose Display
// form is the CQL2-style `S_FOO(geom, WKT|BBOX(...))`; `mars_expr::parse`
// accepts this form natively, so downstream `when:` parsing requires no
// special routing.
fn lower_spatial(kind: SpatialKind, op: &AstSpatialOp, warnings: &mut Vec<SldWarning>) -> Result<Expr, SldError> {
    if op
        .property_name
        .as_deref()
        .map(|n| {
            let norm = normalize_property_name(n);
            !norm.is_empty() && !norm.eq_ignore_ascii_case("geom") && !norm.eq_ignore_ascii_case("geometry")
        })
        .unwrap_or(false)
    {
        // mars-expr's SpatialPred refers to the binding's canonical geometry
        // attribute; we preserve the author's intent as a warning rather than
        // silently retargeting an attribute the runtime does not address.
        warnings.push(SldWarning {
            kind: "spatial-property-name-retargeted",
            message: format!(
                "{}: PropertyName `{}` retargeted to the binding's canonical geometry attribute",
                kind.tag(),
                op.property_name.as_deref().unwrap_or("")
            ),
            element_path: kind.tag().into(),
        });
    }

    let rhs = extract_geometry_lit(kind, op)?;
    let distance = if kind.needs_distance() {
        Some(extract_distance(kind, op)?)
    } else {
        None
    };
    Ok(Expr::SpatialPred {
        op: kind.expr_op(),
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(rhs),
        distance,
    })
}

fn extract_distance(kind: SpatialKind, op: &AstSpatialOp) -> Result<DistanceTerm, SldError> {
    let d = op
        .distance
        .as_ref()
        .ok_or_else(|| SldError::Malformed(format!("{}: missing ogc:Distance", kind.tag())))?;
    let raw = d
        .value
        .as_deref()
        .ok_or_else(|| SldError::Malformed(format!("{}: ogc:Distance has empty body", kind.tag())))?;
    let value: f64 = raw
        .trim()
        .parse()
        .map_err(|_| SldError::Malformed(format!("{}: ogc:Distance `{raw}` is not numeric", kind.tag())))?;
    let units = d.units.as_deref().unwrap_or("").trim().to_ascii_lowercase();
    Ok(DistanceTerm { value, units })
}

fn extract_geometry_lit(kind: SpatialKind, op: &AstSpatialOp) -> Result<GeometryLit, SldError> {
    // BBOX prefers the rectangular forms; geometric ops prefer point/line/polygon.
    // either is acceptable for either kind in practice, so we try in priority
    // order and accept whichever shape the author supplied.
    if let Some(b) = op.gml_box.as_ref() {
        return gml_box_to_lit(b, kind.tag());
    }
    if let Some(e) = op.envelope.as_ref() {
        return gml_envelope_to_lit(e, kind.tag());
    }
    if let Some(p) = op.point.as_ref() {
        return gml_point_to_lit(p, kind.tag()).map(GeometryLit::Wkt);
    }
    if let Some(l) = op.line_string.as_ref() {
        return gml_line_string_to_lit(l, kind.tag()).map(GeometryLit::Wkt);
    }
    if let Some(p) = op.polygon.as_ref() {
        return gml_polygon_to_lit(p, kind.tag()).map(GeometryLit::Wkt);
    }
    Err(SldError::Malformed(format!(
        "{}: missing geometry operand (expected gml:Box/Envelope/Point/LineString/Polygon)",
        kind.tag()
    )))
}

fn gml_box_to_lit(b: &GmlBox, ctx: &str) -> Result<GeometryLit, SldError> {
    let raw = b
        .coordinates
        .as_deref()
        .ok_or_else(|| SldError::Malformed(format!("{ctx}: gml:Box missing coordinates")))?;
    let coords = parse_coordinate_list(raw)?;
    if coords.len() != 2 {
        return Err(SldError::Malformed(format!(
            "{ctx}: gml:Box requires exactly two coordinate pairs, got {}",
            coords.len()
        )));
    }
    Ok(GeometryLit::Bbox {
        coords: [coords[0][0], coords[0][1], coords[1][0], coords[1][1]],
        crs: srs_to_crs(b.srs_name.as_deref()),
    })
}

fn gml_envelope_to_lit(e: &GmlEnvelope, ctx: &str) -> Result<GeometryLit, SldError> {
    if let (Some(lo), Some(hi)) = (e.lower_corner.as_deref(), e.upper_corner.as_deref()) {
        let lo = parse_pos_pair(lo, ctx, "lowerCorner")?;
        let hi = parse_pos_pair(hi, ctx, "upperCorner")?;
        return Ok(GeometryLit::Bbox {
            coords: [lo[0], lo[1], hi[0], hi[1]],
            crs: srs_to_crs(e.srs_name.as_deref()),
        });
    }
    if let Some(raw) = e.coordinates.as_deref() {
        let coords = parse_coordinate_list(raw)?;
        if coords.len() != 2 {
            return Err(SldError::Malformed(format!(
                "{ctx}: gml:Envelope coordinates needs two pairs, got {}",
                coords.len()
            )));
        }
        return Ok(GeometryLit::Bbox {
            coords: [coords[0][0], coords[0][1], coords[1][0], coords[1][1]],
            crs: srs_to_crs(e.srs_name.as_deref()),
        });
    }
    Err(SldError::Malformed(format!(
        "{ctx}: gml:Envelope needs either lowerCorner/upperCorner or coordinates"
    )))
}

fn gml_point_to_lit(p: &GmlPoint, ctx: &str) -> Result<String, SldError> {
    let pair = if let Some(raw) = p.pos.as_deref() {
        parse_pos_pair(raw, ctx, "pos")?
    } else if let Some(raw) = p.coordinates.as_deref() {
        let coords = parse_coordinate_list(raw)?;
        if coords.len() != 1 {
            return Err(SldError::Malformed(format!(
                "{ctx}: gml:Point coordinates needs exactly one pair, got {}",
                coords.len()
            )));
        }
        coords[0]
    } else {
        return Err(SldError::Malformed(format!(
            "{ctx}: gml:Point missing coordinates or pos"
        )));
    };
    Ok(format!("POINT({} {})", format_f64(pair[0]), format_f64(pair[1])))
}

fn gml_line_string_to_lit(l: &GmlLineString, ctx: &str) -> Result<String, SldError> {
    let pairs = read_pos_or_coords(l.pos_list.as_deref(), l.coordinates.as_deref(), ctx, "gml:LineString")?;
    if pairs.len() < 2 {
        return Err(SldError::Malformed(format!(
            "{ctx}: gml:LineString requires at least two coordinate pairs, got {}",
            pairs.len()
        )));
    }
    Ok(format!("LINESTRING({})", join_wkt_pairs(&pairs)))
}

fn gml_polygon_to_lit(p: &GmlPolygon, ctx: &str) -> Result<String, SldError> {
    let ring = p
        .exterior
        .as_ref()
        .or(p.outer_boundary_is.as_ref())
        .and_then(|h| h.linear_ring.as_ref())
        .ok_or_else(|| SldError::Malformed(format!("{ctx}: gml:Polygon missing exterior LinearRing")))?;
    let pairs = ring_to_pairs(ring, ctx)?;
    if pairs.len() < 4 {
        return Err(SldError::Malformed(format!(
            "{ctx}: gml:Polygon exterior ring needs at least 4 pairs, got {}",
            pairs.len()
        )));
    }
    if pairs.first() != pairs.last() {
        return Err(SldError::Malformed(format!(
            "{ctx}: gml:Polygon exterior ring is not closed"
        )));
    }
    Ok(format!("POLYGON(({}))", join_wkt_pairs(&pairs)))
}

fn ring_to_pairs(r: &GmlLinearRing, ctx: &str) -> Result<Vec<[f64; 2]>, SldError> {
    read_pos_or_coords(r.pos_list.as_deref(), r.coordinates.as_deref(), ctx, "gml:LinearRing")
}

fn read_pos_or_coords(
    pos_list: Option<&str>,
    coordinates: Option<&str>,
    ctx: &str,
    tag: &str,
) -> Result<Vec<[f64; 2]>, SldError> {
    if let Some(raw) = pos_list {
        return parse_pos_list(raw, ctx, tag);
    }
    if let Some(raw) = coordinates {
        return parse_coordinate_list(raw);
    }
    Err(SldError::Malformed(format!(
        "{ctx}: {tag} missing coordinates or posList"
    )))
}

// gml:coordinates: pairs separated by whitespace, components by ',' (cs/ts
// attributes are spec-defined but rare in the wild; we accept the defaults).
fn parse_coordinate_list(raw: &str) -> Result<Vec<[f64; 2]>, SldError> {
    let mut out = Vec::new();
    for tok in raw.split_whitespace() {
        let mut parts = tok.split(',');
        let x = parts
            .next()
            .ok_or_else(|| SldError::Malformed(format!("gml:coordinates empty token in `{raw}`")))?;
        let y = parts
            .next()
            .ok_or_else(|| SldError::Malformed(format!("gml:coordinates missing y in `{tok}`")))?;
        // ignore trailing z if present, per spec.
        let _ = parts.next();
        if parts.next().is_some() {
            return Err(SldError::Malformed(format!(
                "gml:coordinates too many components in `{tok}`"
            )));
        }
        let x: f64 = x
            .parse()
            .map_err(|_| SldError::Malformed(format!("gml:coordinates non-numeric x `{x}`")))?;
        let y: f64 = y
            .parse()
            .map_err(|_| SldError::Malformed(format!("gml:coordinates non-numeric y `{y}`")))?;
        out.push([x, y]);
    }
    Ok(out)
}

// gml:posList: whitespace-separated doubles in pairs (x y x y ...).
fn parse_pos_list(raw: &str, ctx: &str, tag: &str) -> Result<Vec<[f64; 2]>, SldError> {
    let nums: Result<Vec<f64>, _> = raw
        .split_whitespace()
        .map(|t| {
            t.parse::<f64>()
                .map_err(|_| SldError::Malformed(format!("{ctx}: {tag} non-numeric `{t}`")))
        })
        .collect();
    let nums = nums?;
    if nums.len() % 2 != 0 {
        return Err(SldError::Malformed(format!(
            "{ctx}: {tag} odd component count {}",
            nums.len()
        )));
    }
    Ok(nums.chunks_exact(2).map(|c| [c[0], c[1]]).collect())
}

fn parse_pos_pair(raw: &str, ctx: &str, tag: &str) -> Result<[f64; 2], SldError> {
    let pairs = parse_pos_list(raw, ctx, tag)?;
    if pairs.len() != 1 {
        return Err(SldError::Malformed(format!(
            "{ctx}: {tag} expected one coordinate pair, got {}",
            pairs.len()
        )));
    }
    Ok(pairs[0])
}

fn join_wkt_pairs(pairs: &[[f64; 2]]) -> String {
    let mut out = String::new();
    for (i, p) in pairs.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(&format_f64(p[0]));
        out.push(' ');
        out.push_str(&format_f64(p[1]));
    }
    out
}

// emit integral doubles without a trailing `.0` so common BBOX/POINT inputs
// look natural in the lowered when: string; non-integral values fall back to
// the default Display.
fn format_f64(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e16 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

// gml srsName forms: full URN (`urn:ogc:def:crs:EPSG::4326`), short URI
// (`http://www.opengis.net/gml/srs/epsg.xml#4326`), or the authority code
// directly (`EPSG:4326`). normalise to the `EPSG:<n>` form mars-expr's
// GeometryLit::Bbox expects; pass anything else through verbatim so adapters
// keep the author's text.
fn srs_to_crs(srs: Option<&str>) -> String {
    let Some(s) = srs.map(str::trim) else {
        return String::new();
    };
    if s.is_empty() {
        return String::new();
    }
    let lower = s.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("urn:ogc:def:crs:epsg:") {
        let code = rest.trim_start_matches(':');
        if !code.is_empty() && code.chars().all(|c| c.is_ascii_digit()) {
            return format!("EPSG:{code}");
        }
    }
    if let Some(rest) = lower.strip_prefix("urn:x-ogc:def:crs:epsg:") {
        let code = rest.trim_start_matches(':');
        if !code.is_empty() && code.chars().all(|c| c.is_ascii_digit()) {
            return format!("EPSG:{code}");
        }
    }
    if let Some(idx) = s.rfind('#') {
        let code = &s[idx + 1..];
        if !code.is_empty() && code.chars().all(|c| c.is_ascii_digit()) {
            return format!("EPSG:{code}");
        }
    }
    s.to_string()
}

#[cfg(test)]
mod tests;
