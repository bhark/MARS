//! ETag + Cache-Control helpers for the OGC API - Features surface.
//!
//! Body-hash strong ETags - every Features endpoint serialises a
//! deterministic JSON (or GML / HTML) body, so a hash over the rendered
//! bytes is a stable validator without needing a per-config seed.
//! Items-side responses use a shorter max-age (`items_cache_max_age_seconds`)
//! than the metadata responses (`metadata_cache_max_age_seconds`).

use axum::http::HeaderMap;
use axum::response::Response;

use crate::cache_support;

pub(crate) use crate::cache_support::{body_etag, if_none_match_hits};

/// 304 Not Modified with the same `ETag` + `Cache-Control` headers a 200
/// would carry. Body is empty per spec. Features cfg uses `u32` for max-age;
/// widen to the shared `u64` signature.
pub(crate) fn not_modified_response(etag: &str, max_age: u32) -> Response {
    cache_support::not_modified_response(etag, u64::from(max_age))
}

/// Attach `ETag` + `Cache-Control: public, max-age=N` headers. Features cfg
/// uses `u32` for max-age; widen to the shared `u64` signature.
pub(crate) fn apply_validators(headers: &mut HeaderMap, etag: &str, max_age: u32) {
    cache_support::apply_validators(headers, etag, u64::from(max_age));
}
