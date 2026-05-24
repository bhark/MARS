use crate::{
    ArithOp, CmpOp, DistanceTerm, Expr, GeomArg, GeomExpr, GeometryLit, GeometryRef, Literal, LogicOp, SpatialOp,
    TemporalLit, TemporalOp, TemporalRef,
};
use std::fmt;

// `Display` re-emits valid grammar so a parsed `Expr` can round-trip through
// `parse(format!("{e}"))`. Comparison precedence is below logic-not, so cmp
// and friends do not need parens; logic ops do.

impl fmt::Display for CmpOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CmpOp::Eq => "=",
            CmpOp::Ne => "!=",
            CmpOp::Lt => "<",
            CmpOp::Le => "<=",
            CmpOp::Gt => ">",
            CmpOp::Ge => ">=",
        })
    }
}

impl fmt::Display for ArithOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ArithOp::Add => "+",
            ArithOp::Sub => "-",
            ArithOp::Mul => "*",
            ArithOp::Div => "/",
            ArithOp::Mod => "%",
        })
    }
}

impl fmt::Display for Literal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Literal::Null => f.write_str("NULL"),
            Literal::Bool(true) => f.write_str("TRUE"),
            Literal::Bool(false) => f.write_str("FALSE"),
            Literal::Int(n) => write!(f, "{n}"),
            Literal::Float(v) => {
                // must always emit '.' or 'e' so the lexer reparses as Float, not Int.
                // bare `{v}` for 1e20 yields "100000000000000000000" which round-trips
                // as Int and silently loses the Float type.
                if !v.is_finite() {
                    return Err(fmt::Error);
                }
                if v.fract() == 0.0 {
                    write!(f, "{v:.1}")
                } else {
                    let s = format!("{v}");
                    if s.contains('.') || s.contains('e') || s.contains('E') {
                        f.write_str(&s)
                    } else {
                        write!(f, "{s}.0")
                    }
                }
            }
            Literal::String(s) => write_quoted(f, s),
        }
    }
}

fn write_quoted(f: &mut fmt::Formatter<'_>, s: &str) -> fmt::Result {
    use std::fmt::Write as _;
    f.write_str("'")?;
    for c in s.chars() {
        if c == '\'' {
            f.write_str("''")?;
        } else {
            f.write_char(c)?;
        }
    }
    f.write_str("'")
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Expr::Literal(l) => write!(f, "{l}"),
            Expr::Ident(name) => f.write_str(name),
            Expr::Cmp { op, lhs, rhs } => write!(f, "{lhs} {op} {rhs}"),
            Expr::Logic { op, args } => {
                let sep = match op {
                    LogicOp::And => " AND ",
                    LogicOp::Or => " OR ",
                };
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        f.write_str(sep)?;
                    }
                    write_logic_arg(f, op, a)?;
                }
                Ok(())
            }
            Expr::Not(inner) => {
                f.write_str("NOT ")?;
                write_not_arg(f, inner)
            }
            Expr::In { lhs, list } => {
                write!(f, "{lhs} IN (")?;
                for (i, lit) in list.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{lit}")?;
                }
                f.write_str(")")
            }
            Expr::Like { lhs, pattern } => {
                write!(f, "{lhs} LIKE ")?;
                write_quoted(f, pattern)
            }
            Expr::Regex {
                lhs,
                pattern,
                case_insensitive,
            } => {
                let op = if *case_insensitive { "~*" } else { "~" };
                write!(f, "{lhs} {op} ")?;
                write_quoted(f, pattern)
            }
            Expr::Arith { op, lhs, rhs } => {
                write_arith_arg(f, *op, lhs, ArithSide::Left)?;
                write!(f, " {op} ")?;
                write_arith_arg(f, *op, rhs, ArithSide::Right)
            }
            Expr::Call { name, args } => {
                f.write_str(name)?;
                f.write_str("(")?;
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{a}")?;
                }
                f.write_str(")")
            }
            Expr::IsNull(inner) => write!(f, "{inner} IS NULL"),
            Expr::IsNotNull(inner) => write!(f, "{inner} IS NOT NULL"),
            Expr::SpatialPred { op, lhs, rhs, distance } => {
                let GeometryRef::AttrGeom = lhs;
                write!(f, "{}(geom, ", spatial_fn(*op))?;
                write_geom_expr(f, rhs)?;
                if let Some(d) = distance {
                    write!(f, ", ")?;
                    write_distance(f, d)?;
                }
                f.write_str(")")
            }
            Expr::TemporalPred { op, lhs, rhs } => {
                let TemporalRef::AttrTime(name) = lhs;
                write!(f, "{}({name}, ", temporal_fn(*op))?;
                write_temporal_lit(f, rhs)?;
                f.write_str(")")
            }
        }
    }
}

fn spatial_fn(op: SpatialOp) -> &'static str {
    match op {
        SpatialOp::Intersects => "S_INTERSECTS",
        SpatialOp::Within => "S_WITHIN",
        SpatialOp::Contains => "S_CONTAINS",
        SpatialOp::Disjoint => "S_DISJOINT",
        SpatialOp::Touches => "S_TOUCHES",
        SpatialOp::Crosses => "S_CROSSES",
        SpatialOp::Overlaps => "S_OVERLAPS",
        SpatialOp::Equals => "S_EQUALS",
        SpatialOp::BBoxOverlaps => "S_BBOX_OVERLAPS",
        SpatialOp::DWithin => "S_DWITHIN",
        SpatialOp::Beyond => "S_BEYOND",
    }
}

fn write_distance(f: &mut fmt::Formatter<'_>, d: &DistanceTerm) -> fmt::Result {
    // emit a numeric distance followed by an optional units string literal so
    // the cql2 spatial-call parser can re-lex it as positional args.
    write!(f, "{}", Literal::Float(d.value))?;
    if !d.units.is_empty() {
        write!(f, ", '{}'", d.units)?;
    }
    Ok(())
}

fn temporal_fn(op: TemporalOp) -> &'static str {
    match op {
        TemporalOp::TEquals => "T_EQUALS",
        TemporalOp::TBefore => "T_BEFORE",
        TemporalOp::TAfter => "T_AFTER",
        TemporalOp::TDuring => "T_DURING",
        TemporalOp::TOverlaps => "T_OVERLAPS",
    }
}

fn write_geom_lit(f: &mut fmt::Formatter<'_>, lit: &GeometryLit) -> fmt::Result {
    match lit {
        GeometryLit::Wkt(s) => f.write_str(s),
        GeometryLit::Bbox { coords, crs } => {
            write!(f, "BBOX({},{},{},{}", coords[0], coords[1], coords[2], coords[3])?;
            if !crs.is_empty() {
                write!(f, ",'{crs}'")?;
            }
            f.write_str(")")
        }
    }
}

fn write_geom_expr(f: &mut fmt::Formatter<'_>, g: &GeomExpr) -> fmt::Result {
    match g {
        GeomExpr::Lit(lit) => write_geom_lit(f, lit),
        GeomExpr::AttrGeom => f.write_str("geom"),
        GeomExpr::Call { name, args } => {
            f.write_str(name)?;
            f.write_str("(")?;
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    f.write_str(", ")?;
                }
                match a {
                    GeomArg::Geom(g) => write_geom_expr(f, g)?,
                    GeomArg::Scalar(e) => write!(f, "{e}")?,
                }
            }
            f.write_str(")")
        }
    }
}

fn write_temporal_lit(f: &mut fmt::Formatter<'_>, lit: &TemporalLit) -> fmt::Result {
    match lit {
        TemporalLit::Instant(s) => {
            // emit TIMESTAMP() when the string carries a time component, DATE() otherwise.
            // this keeps the round-trip lossless against the cql2 parser.
            if s.contains('T') {
                write!(f, "TIMESTAMP('{s}')")
            } else {
                write!(f, "DATE('{s}')")
            }
        }
        TemporalLit::Interval { start, end } => {
            let s = start.as_deref().unwrap_or("..");
            let e = end.as_deref().unwrap_or("..");
            write!(f, "INTERVAL('{s}','{e}')")
        }
    }
}

#[derive(Clone, Copy)]
enum ArithSide {
    Left,
    Right,
}

fn write_arith_arg(f: &mut fmt::Formatter<'_>, parent: ArithOp, child: &Expr, side: ArithSide) -> fmt::Result {
    // parenthesise a child arith node whose precedence is strictly lower than
    // the parent, or equal but on the right side of a non-commutative op
    // (`-`,`/`,`%`) to preserve grouping on round-trip.
    let needs_paren = match child {
        Expr::Arith { op: child_op, .. } => {
            let pp = parent.precedence();
            let cp = child_op.precedence();
            cp < pp
                || (cp == pp
                    && matches!(side, ArithSide::Right)
                    && matches!(parent, ArithOp::Sub | ArithOp::Div | ArithOp::Mod))
        }
        _ => false,
    };
    if needs_paren {
        write!(f, "({child})")
    } else {
        write!(f, "{child}")
    }
}

fn write_logic_arg(f: &mut fmt::Formatter<'_>, parent: &LogicOp, e: &Expr) -> fmt::Result {
    // parenthesise children of lower or equal precedence to preserve grouping.
    // OR is lowest, AND is above OR. NOT binds tighter than both, so NOT never
    // needs parens here. Same op needs no parens (left-assoc / flattened).
    let needs_paren = matches!((parent, e), (LogicOp::And, Expr::Logic { op: LogicOp::Or, .. }));
    if needs_paren {
        write!(f, "({e})")
    } else {
        write!(f, "{e}")
    }
}

fn write_not_arg(f: &mut fmt::Formatter<'_>, e: &Expr) -> fmt::Result {
    // NOT binds tighter than AND/OR, so wrap any logic expr.
    if matches!(e, Expr::Logic { .. }) {
        write!(f, "({e})")
    } else {
        write!(f, "{e}")
    }
}
