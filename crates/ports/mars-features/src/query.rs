//! Request-side query DTO and sort primitives.

use mars_types::CrsCode;

use crate::filter::{AttrProjection, FeatureFilter};

/// A single feature query. Combines the composite filter, sort order,
/// paging window, requested output CRS, and attribute projection.
///
/// `crs_out` is informational at this layer - adapters do not reproject;
/// the request path runs the rows through `mars-proj` on the way out.
/// Carrying it on the query keeps adapter implementations from having to
/// reach back into the request context to find out what was asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct FeatureQuery {
    /// Composite filter (bbox / temporal / cql2 / property-eq).
    pub filter: FeatureFilter,
    /// Sort keys, applied in order. Empty for adapter-native order.
    pub sort: Vec<SortKey>,
    /// Max rows to return. Capped by adapter / config policy via
    /// `FeatureError::LimitTooLarge`.
    pub limit: u32,
    /// Page offset (cursor-less paging). Phase 1 keeps OFFSET; cursor
    /// support is a future optimisation.
    pub offset: u32,
    /// Requested output CRS. Adapters surface the binding native CRS
    /// untransformed; reprojection happens upstream.
    pub crs_out: CrsCode,
    /// Attribute projection.
    pub attributes: AttrProjection,
}

/// Single sort key. Maps to `ORDER BY <property> [DESC]` at the SQL
/// boundary; `descending = true` for the `-name` form, false for
/// `+name` / bare `name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortKey {
    /// Property name to sort by. Validated against the binding's
    /// attribute allowlist by the adapter.
    pub property: String,
    /// Direction; `true` for descending, `false` for ascending.
    pub descending: bool,
}

impl SortKey {
    /// Construct an ascending sort key.
    #[must_use]
    pub fn asc(property: impl Into<String>) -> Self {
        Self {
            property: property.into(),
            descending: false,
        }
    }

    /// Construct a descending sort key.
    #[must_use]
    pub fn desc(property: impl Into<String>) -> Self {
        Self {
            property: property.into(),
            descending: true,
        }
    }
}
