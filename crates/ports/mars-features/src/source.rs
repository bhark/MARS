//! `FeatureSource` trait: live-data read port for WFS / OGC API Features.

use async_trait::async_trait;
use mars_source::{FeatureId, RowBytes, SourceBinding};

use crate::{FeatureError, FeatureFilter, FeaturePage, FeatureQuery};

/// Live-data read port for feature delivery protocols.
///
/// Distinct from `mars_source::Source`: that trait drives compile-time
/// bag streaming under snapshot isolation; `FeatureSource` drives bounded
/// per-request reads with optional `COUNT(*)` for protocol metadata.
/// Keeping the traits separate avoids polluting compile semantics with
/// HTTP concerns and matches the hexagonal review.
///
/// Adapters are expected to:
///
/// - Apply `binding.filter` in addition to `query.filter` (binding-level
///   filter is the gating predicate; request filter is the user predicate).
/// - Surface rows in the binding's native CRS; reprojection to
///   `query.crs_out` happens upstream via `mars-proj`.
/// - Reject unknown identifiers in `sort` / `cql2` / `eq_props` with
///   `FeatureError::UnknownIdent` rather than silently dropping them.
/// - Return `FeatureError::NotImplemented` for surfaces they have not
///   wired yet, matching the stub-friendly contract of `SourceError`.
#[async_trait]
pub trait FeatureSource: Send + Sync + 'static {
    /// Fetch one page of items matching `query`. Adapters honour
    /// `query.limit` / `query.offset` and populate `FeaturePage.returned`
    /// from the actual row count. `matched_total` is `None` unless the
    /// adapter ran a separate count; callers needing the value go through
    /// `count_matched` (typically only when the protocol asks for it).
    async fn query_items<'a>(
        &'a self,
        binding: &'a SourceBinding,
        query: &'a FeatureQuery,
    ) -> Result<FeaturePage, FeatureError>;

    /// Fetch a single feature by its stable id. Returns `Ok(None)` when
    /// no row matches; `Err` is reserved for backend / validation
    /// failures. The id field is `binding.id_field` on the backend side.
    async fn get_item<'a>(
        &'a self,
        binding: &'a SourceBinding,
        feature_id: &'a FeatureId,
    ) -> Result<Option<RowBytes>, FeatureError>;

    /// Cheap `COUNT(*)` honouring the same filter as `query_items`.
    /// Adapters return `Ok(None)` for filters that defeat the planner
    /// (so the protocol layer can skip emitting `numberMatched` rather
    /// than blocking on an unbounded count). `Err` is reserved for
    /// failures that should fail the request.
    async fn count_matched<'a>(
        &'a self,
        binding: &'a SourceBinding,
        filter: &'a FeatureFilter,
    ) -> Result<Option<u64>, FeatureError>;
}
