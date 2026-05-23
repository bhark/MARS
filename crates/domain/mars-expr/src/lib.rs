//! MARS embedded expression language. Used in `when:` filters and `text:`
//! interpolations. Maps 1:1 to PostgreSQL `WHERE` semantics so the same AST
//! can be lowered into a parameterised SQL query (in `mars-source-postgres`)
//! and evaluated in-memory at render time.
//!
//! This crate owns the AST, parser, validator,
//! and in-memory evaluator. SQL lowering lives with the database adapter that
//! owns the database vocabulary; that boundary keeps SQL parameterisation
//! enforceable.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::fmt;

pub mod cql2;
mod eval;
pub mod functions;
pub mod interpolate;
mod parser;

pub use interpolate::{Segment, Template, eval_template, parse_template};

#[derive(Debug, thiserror::Error)]
pub enum ExprError {
    #[error("parse error: {0}")]
    Parse(String),
    #[error("type error: {0}")]
    Type(String),
    #[error("unknown identifier: {0}")]
    UnknownIdent(String),
    #[error("not implemented: {what}")]
    NotImplemented { what: &'static str },
    #[error("expression nesting too deep (max {max})")]
    TooDeep { max: u32 },
    #[error("invalid regex `{pattern}`: {msg}")]
    InvalidRegex { pattern: String, msg: String },
}

/// Value-producing AST sibling to [`Expr`]. Returns a [`Literal`] rather
/// than a boolean and is used in style attributes that may take a function
/// of feature attributes (e.g. `fill: categorize(population, ...)`). Sharing
/// the same lexer + literal/ident core keeps the grammar coherent while the
/// distinct top-level keeps boolean-vs-value confusion impossible at the
/// type level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ValueExpr {
    /// A literal value of any [`Literal`] kind.
    Literal(Literal),
    /// Read the named attribute from the row.
    Ident(String),
    /// `categorize(value, t1, o1, t2, o2, ..., default)` — return the first
    /// output `o_i` whose threshold satisfies `value < t_i`; fall through to
    /// `default` if no threshold matched. Thresholds must be in non-strict
    /// ascending order (validation at parse time).
    Categorize {
        value: Box<ValueExpr>,
        breaks: Vec<(Literal, Literal)>,
        default: Literal,
    },
    /// `interpolate(value, mode, s1, o1, s2, o2, ...)` — piecewise
    /// interpolation between numeric stops. `mode` selects the curve shape
    /// (`linear` or `cubic`). Outputs are numeric for `linear`; literals are
    /// preserved as-is when the input falls on a stop. Outside the stop
    /// range the function clamps to the nearest endpoint.
    Interpolate {
        value: Box<ValueExpr>,
        mode: InterpolateMode,
        stops: Vec<(Literal, Literal)>,
    },
    /// `recode(value, in1, out1, in2, out2, ..., default)` — discrete
    /// lookup; the first input that compares equal to `value` returns its
    /// paired output. Falls through to `default`.
    Recode {
        value: Box<ValueExpr>,
        cases: Vec<(Literal, Literal)>,
        default: Literal,
    },
}

/// Interpolation curve shape for [`ValueExpr::Interpolate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InterpolateMode {
    /// Piecewise linear between adjacent stops.
    Linear,
    /// Monotone cubic between adjacent stops (Catmull-Rom-style, clamped).
    Cubic,
}

/// Filter-expression AST. Scope is intentionally narrow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Expr {
    Literal(Literal),
    Ident(String),
    Cmp {
        op: CmpOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Logic {
        op: LogicOp,
        args: Vec<Expr>,
    },
    Not(Box<Expr>),
    In {
        lhs: Box<Expr>,
        list: Vec<Literal>,
    },
    Like {
        lhs: Box<Expr>,
        pattern: String,
    },
    // postgres-style regex match. `~` is case-sensitive, `~*` case-insensitive.
    // pattern flavor follows the `regex` crate (rust regex, similar to RE2);
    // it is not a verbatim posix superset of postgres `~`, but covers the
    // mapfile CLASSITEM `/pat/` form we lift from importers.
    Regex {
        lhs: Box<Expr>,
        pattern: String,
        case_insensitive: bool,
    },
    // numeric arithmetic. mixed int/float follows SQL: int+int stays int with
    // saturating overflow, any float operand promotes to float. divzero and
    // non-finite results lower to Literal::Null so eval stays total.
    Arith {
        op: ArithOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    // function call against the shared `functions::REGISTRY`. names are stored
    // lowercased on the AST; arity is validated at parse time.
    Call {
        name: String,
        args: Vec<Expr>,
    },
    IsNull(Box<Expr>),
    IsNotNull(Box<Expr>),
    // spatial predicates over the canonical "geometry attribute" of a feature
    // row. evaluation lives only in sql lowering; the in-memory evaluator
    // returns NotImplemented because rendering never carries geometry through
    // the row-attribute path.
    SpatialPred {
        op: SpatialOp,
        lhs: GeometryRef,
        rhs: GeometryLit,
    },
    // temporal predicates over a named temporal dimension column. same
    // sql-only semantic as spatial predicates.
    TemporalPred {
        op: TemporalOp,
        lhs: TemporalRef,
        rhs: TemporalLit,
    },
}

/// CQL2 spatial predicate operator. Names map 1:1 to PostGIS `ST_*`
/// functions; `BBoxOverlaps` is the cheap envelope-overlap operator (`&&`
/// in PostGIS) and is kept distinct from `Intersects` so the adapter can
/// pick the cheaper plan when callers explicitly want bbox-only matching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpatialOp {
    Intersects,
    Within,
    Contains,
    Disjoint,
    Touches,
    Crosses,
    Overlaps,
    Equals,
    BBoxOverlaps,
}

/// CQL2 temporal predicate operator (subset). Phase-1 covers the predicates
/// callers actually need for OGC Features `datetime` and CQL2 filters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TemporalOp {
    TEquals,
    TBefore,
    TAfter,
    TDuring,
    TOverlaps,
}

/// Reference to a feature's geometry. OGC API Features assumes a single
/// geometry per feature, so there is no attribute name to disambiguate; the
/// adapter resolves this to the binding's geometry column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GeometryRef {
    AttrGeom,
}

/// Geometry literal in a spatial predicate. `Wkt` carries the source WKT
/// verbatim; SRID/CRS interpretation is the adapter's responsibility.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GeometryLit {
    Wkt(String),
    Bbox {
        coords: [f64; 4],
        // crs as authority code (e.g. "EPSG:4326"). empty means "binding's
        // native crs" - the adapter resolves at lowering time.
        crs: String,
    },
}

/// Reference to a temporal attribute by name. Validators check the name
/// against the binding's declared temporal dimensions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TemporalRef {
    AttrTime(String),
}

/// Temporal literal. Strings are RFC 3339 timestamps or `..` for open
/// interval ends (matches OGC API Features `datetime` parameter).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TemporalLit {
    Instant(String),
    Interval { start: Option<String>, end: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Literal {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogicOp {
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArithOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

impl ArithOp {
    // higher number = tighter binding. `*`,`/`,`%` bind tighter than `+`,`-`.
    pub(crate) fn precedence(self) -> u8 {
        match self {
            ArithOp::Add | ArithOp::Sub => 1,
            ArithOp::Mul | ArithOp::Div | ArithOp::Mod => 2,
        }
    }
}

/// Parser entry point for boolean filter expressions.
pub fn parse(input: &str) -> Result<Expr, ExprError> {
    parser::parse(input)
}

/// Parser entry point for value-producing expressions (style-attribute side).
pub fn parse_value(input: &str) -> Result<ValueExpr, ExprError> {
    parser::parse_value(input)
}

/// In-memory evaluator. `attrs` is the row's attribute map.
pub fn eval(expr: &Expr, attrs: &dyn AttributeAccess) -> Result<Literal, ExprError> {
    eval::eval(expr, attrs)
}

/// In-memory evaluator for a [`ValueExpr`]. Returns the resolved
/// [`Literal`] for the given row.
pub fn eval_value(expr: &ValueExpr, attrs: &dyn AttributeAccess) -> Result<Literal, ExprError> {
    eval::eval_value(expr, attrs)
}

/// Attribute access for the in-memory evaluator. The runtime feeds this from
/// the artifact's columnar attribute block.
pub trait AttributeAccess {
    fn get(&self, name: &str) -> Option<Literal>;
}

/// Zero-sized attribute access that returns `None` for every column. Useful
/// at seams that resolve sizes / angles without a feature in scope (legends,
/// error overlays, tests).
#[derive(Debug, Clone, Copy, Default)]
pub struct NullAttributes;

impl AttributeAccess for NullAttributes {
    fn get(&self, _: &str) -> Option<Literal> {
        None
    }
}

/// Collect every identifier name referenced by `expr` into `out`. Used by
/// config validation to confirm each binding materialises the attributes its
/// layers consume.
pub fn collect_idents(expr: &Expr, out: &mut std::collections::BTreeSet<String>) {
    match expr {
        Expr::Literal(_) => {}
        Expr::Ident(name) => {
            out.insert(name.clone());
        }
        Expr::Cmp { lhs, rhs, .. } => {
            collect_idents(lhs, out);
            collect_idents(rhs, out);
        }
        Expr::Logic { args, .. } => {
            for a in args {
                collect_idents(a, out);
            }
        }
        Expr::Not(inner) | Expr::IsNull(inner) | Expr::IsNotNull(inner) => collect_idents(inner, out),
        Expr::In { lhs, .. } | Expr::Like { lhs, .. } | Expr::Regex { lhs, .. } => collect_idents(lhs, out),
        Expr::Arith { lhs, rhs, .. } => {
            collect_idents(lhs, out);
            collect_idents(rhs, out);
        }
        Expr::Call { args, .. } => {
            for a in args {
                collect_idents(a, out);
            }
        }
        // spatial lhs is the canonical geometry attribute; it carries no
        // attribute name to whitelist. literals never reference idents.
        Expr::SpatialPred { .. } => {}
        Expr::TemporalPred { lhs, .. } => {
            let TemporalRef::AttrTime(name) = lhs;
            out.insert(name.clone());
        }
    }
}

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
            Expr::SpatialPred { op, lhs, rhs } => {
                let GeometryRef::AttrGeom = lhs;
                write!(f, "{}(geom, ", spatial_fn(*op))?;
                write_geom_lit(f, rhs)?;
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
    }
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

#[cfg(test)]
mod tests;

#[cfg(test)]
mod proptests;
