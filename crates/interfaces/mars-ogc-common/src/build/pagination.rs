//! OGC API - Common Part 2 pagination primitives. `clamp_limit` bounds the
//! `limit` query param to `[1, MAX_LIMIT]` with [`DEFAULT_LIMIT`] as the
//! fallback; `collections_self_href` produces the canonical bare URL when
//! paging is at defaults and an explicit `?limit=&offset=` form otherwise.

/// default per-page count for `/collections` listings.
pub const DEFAULT_LIMIT: usize = 10;
/// upper bound on `limit`; values above are silently clamped rather than
/// rejected so a misconfigured client still receives a usable response.
pub const MAX_LIMIT: usize = 1000;

/// Clamp the requested `limit` into `[1, MAX_LIMIT]`, defaulting to
/// [`DEFAULT_LIMIT`] when absent. Mirrors the OGC API - Common Part 2
/// guidance: never error on out-of-range, always cap.
#[must_use]
pub fn clamp_limit(limit: Option<u32>) -> usize {
    let raw = limit.map_or(DEFAULT_LIMIT, |n| n as usize);
    raw.clamp(1, MAX_LIMIT)
}

/// Self href for a paginated `/collections` listing. Returns the canonical
/// bare `{base_url}/collections` when paging is at defaults so the link
/// matches what clients see in a no-query request; otherwise emits the
/// `?limit=&offset=` form callers can reuse for `rel=next`/`rel=prev`.
#[must_use]
pub fn collections_self_href(base_url: &str, limit: usize, offset: usize) -> String {
    if offset == 0 && limit == DEFAULT_LIMIT {
        return format!("{base_url}/collections");
    }
    format!("{base_url}/collections?limit={limit}&offset={offset}")
}
