//! Request-side filter primitives: bbox, temporal, CQL2 expression, and
//! short-circuit property-equality pairs. All are runtime-agnostic and
//! pre-decoded so adapters can lower them straight to backend SQL.

use mars_types::CrsCode;

/// Composite filter applied to a feature query. Every component is
/// optional - the empty filter selects every row in the binding.
///
/// Components combine with logical `AND` when more than one is set;
/// adapters lower each into a parameterised `WHERE` fragment and join
/// them. The `cql2` slot already holds an `mars_expr::Expr`; the request
/// parser is responsible for going CQL2-text -> Expr, never the adapter.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeatureFilter {
    /// Optional spatial envelope. CRS is carried alongside the coords so
    /// the adapter knows whether to wrap in `ST_Transform`.
    pub bbox: Option<BboxFilter>,
    /// Optional temporal predicate against the binding's temporal
    /// dimension column. Adapters that have no temporal dimension reject
    /// with `InvalidBinding`.
    pub datetime: Option<TemporalFilter>,
    /// Optional CQL2 predicate, already parsed to the engine expression
    /// AST. Spatial / temporal CQL2 sub-predicates lower to SQL only.
    pub cql2: Option<mars_expr::Expr>,
    /// Short-circuit property-equality pairs from the bare `?prop=value`
    /// query form. The request layer keeps these out of the cql2 slot so
    /// the common case stays cheap to parse and reason about.
    pub eq_props: Vec<(String, mars_expr::Literal)>,
}

impl FeatureFilter {
    /// Build an empty filter (selects every row).
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// True if no predicate of any kind is set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bbox.is_none() && self.datetime.is_none() && self.cql2.is_none() && self.eq_props.is_empty()
    }
}

/// Axis-aligned spatial envelope. `coords` is `[xmin, ymin, xmax, ymax]`
/// in the units of `crs`. Adapters reproject to the binding's native CRS
/// before applying the predicate.
#[derive(Debug, Clone, PartialEq)]
pub struct BboxFilter {
    /// Envelope as `[xmin, ymin, xmax, ymax]`.
    pub coords: [f64; 4],
    /// CRS the envelope is expressed in.
    pub crs: CrsCode,
}

/// Temporal filter per OGC API Features Part 1 `datetime` semantics. A
/// single instant matches rows at that exact time; an interval matches
/// rows whose temporal dimension overlaps `[start, end)`. Open-ended
/// intervals (one bound `None`) are unbounded on that side.
#[derive(Debug, Clone, PartialEq)]
pub enum TemporalFilter {
    /// Single instant in RFC 3339 form (already validated by the parser).
    Instant(String),
    /// Closed-open interval. Either bound may be `None` for `..` /
    /// open-ended OGC semantics.
    Interval {
        /// Inclusive lower bound, or `None` for `-infinity`.
        start: Option<String>,
        /// Exclusive upper bound, or `None` for `+infinity`.
        end: Option<String>,
    },
}

/// Attribute projection requested for the returned features. `All`
/// returns the binding's full attribute set; `Subset` returns just the
/// listed attributes (in the listed order). Unknown attributes are
/// rejected by the adapter via `UnknownIdent`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AttrProjection {
    /// Project every attribute on the binding (default).
    #[default]
    All,
    /// Project only the listed attributes, in order.
    Subset(Vec<String>),
}
