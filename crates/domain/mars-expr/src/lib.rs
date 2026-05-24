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

pub mod cql2;
mod display;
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
    // the row-attribute path. `rhs` is a geometry-typed sub-expression so
    // forms like `S_INTERSECTS(geom, geomFromWkt('POINT(0 0)'))` or
    // `S_INTERSECTS(geom, centroid(geom))` are representable; a bare literal
    // lives at `GeomExpr::Lit(GeometryLit::*)`.
    SpatialPred {
        op: SpatialOp,
        lhs: GeometryRef,
        rhs: GeomExpr,
        /// Required when `op.needs_distance()` is true (i.e. `DWithin` /
        /// `Beyond`); must be `None` for purely geometric ops. Parsers enforce
        /// this invariant.
        distance: Option<DistanceTerm>,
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
///
/// `DWithin` and `Beyond` need a distance term that does not fit the rhs
/// geometry slot; it lives in [`Expr::SpatialPred::distance`] alongside the
/// operator. Parsers must populate `distance` whenever the op is one of
/// `DWithin` / `Beyond`; eval/lowering treats the field absent as a parse
/// bug rather than silently degrading to a geometric op.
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
    DWithin,
    Beyond,
}

impl SpatialOp {
    pub fn needs_distance(self) -> bool {
        matches!(self, SpatialOp::DWithin | SpatialOp::Beyond)
    }
}

/// Distance term carried by `DWithin` / `Beyond` spatial predicates. The unit
/// is preserved verbatim from the source grammar; the SQL adapter decides
/// whether to use `ST_DWithin` (planar/geometry) or
/// `ST_DWithin(geog, geog, m)` (geography), so divergent unit handling is
/// confined to the postgis lowering site.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DistanceTerm {
    pub value: f64,
    /// Unit string, lowercased. `meters` / `m` map to PostGIS geography meters;
    /// `degrees` / `deg` map to planar degrees. Empty defaults to the binding's
    /// native CRS units.
    pub units: String,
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

/// Geometry-typed sub-expression. Sits inside [`Expr::SpatialPred`] so spatial
/// predicates can take either a bare literal or a geometry-returning function
/// call. Kept as its own AST (not folded into [`Expr`] or [`Literal`]) to keep
/// the boolean/scalar/geometry types separate at the type level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GeomExpr {
    /// A geometry literal (WKT or BBOX), as accepted by the existing grammar.
    Lit(GeometryLit),
    /// Reference to the feature's canonical geometry column.
    AttrGeom,
    /// Geometry-returning function call. Names are stored lowercased; arity
    /// and arg shape are validated at parse time. Eval lives only in SQL
    /// lowering (PostGIS); the in-memory evaluator returns `NotImplemented`.
    Call { name: String, args: Vec<GeomArg> },
}

/// Argument to a [`GeomExpr::Call`]. A geometry-returning function may take
/// either a geometry-typed argument (`centroid(geom)`) or a scalar argument
/// (`geomFromWkt('POINT(0 0)')`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GeomArg {
    Geom(GeomExpr),
    Scalar(Expr),
}

impl From<GeometryLit> for GeomExpr {
    fn from(lit: GeometryLit) -> Self {
        GeomExpr::Lit(lit)
    }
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
        // attribute name to whitelist. distance/units are literal scalars.
        Expr::SpatialPred { rhs, .. } => collect_idents_geom(rhs, out),
        Expr::TemporalPred { lhs, .. } => {
            let TemporalRef::AttrTime(name) = lhs;
            out.insert(name.clone());
        }
    }
}

fn collect_idents_geom(g: &GeomExpr, out: &mut std::collections::BTreeSet<String>) {
    match g {
        GeomExpr::Lit(_) | GeomExpr::AttrGeom => {}
        GeomExpr::Call { args, .. } => {
            for a in args {
                match a {
                    GeomArg::Geom(g) => collect_idents_geom(g, out),
                    GeomArg::Scalar(e) => collect_idents(e, out),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod proptests;
