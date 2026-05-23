//! Page DTO returned by `FeatureSource::query_items`.

use mars_source::RowBytes;

/// One page of feature rows plus paging metadata.
///
/// `matched_total` is `None` when `count_matched` was not run (the common
/// case: GeoJSON responses include `numberMatched` only when the adapter
/// can serve it cheaply). The protocol layer is free to call
/// `count_matched` separately when it needs the value.
#[derive(Debug, Clone)]
pub struct FeaturePage {
    /// Materialised rows in result order.
    pub rows: Vec<RowBytes>,
    /// Optional total matched count for the same filter. Populated only
    /// when `count_matched` ran; otherwise `None`.
    pub matched_total: Option<u64>,
    /// Number of rows actually returned in this page (`rows.len()` as
    /// `u32`). Carried explicitly so callers don't have to cast.
    pub returned: u32,
    /// Effective limit honoured for this page.
    pub limit: u32,
    /// Effective offset honoured for this page.
    pub offset: u32,
}

impl FeaturePage {
    /// Build a page from a vector of rows. `returned` is filled from
    /// `rows.len()`; pass `matched_total = None` when COUNT was not run.
    #[must_use]
    pub fn new(rows: Vec<RowBytes>, matched_total: Option<u64>, limit: u32, offset: u32) -> Self {
        // saturating cast: 4_294_967_295 rows in a single page is well
        // beyond any sane request cap. callers enforce the real cap.
        let returned = u32::try_from(rows.len()).unwrap_or(u32::MAX);
        Self {
            rows,
            matched_total,
            returned,
            limit,
            offset,
        }
    }

    /// True when this page contains zero rows.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}
