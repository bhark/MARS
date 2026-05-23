//! ETag + Cache-Control helpers for the OGC API - Styles surface.
//!
//! All OGC API - Styles endpoints are metadata-only: ETags hash the rendered
//! body bytes (≤10 KB; blake3 is sub-microsecond at that size). No
//! per-config seed is needed because every body already encodes the full
//! configured surface.

use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

/// 304 short-circuit. RFC 9110 §13.1.2 says `If-None-Match: *` matches any
/// existing representation. Exact-match comparison is byte-equal against the
/// quoted-strong validator we emit.
pub(crate) fn if_none_match_hits(headers: &HeaderMap, etag: &str) -> bool {
    let Some(h) = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let trimmed = h.trim();
    if trimmed == "*" {
        return true;
    }
    trimmed.split(',').map(str::trim).any(|candidate| candidate == etag)
}

/// 304 Not Modified with the same `ETag` + `Cache-Control` headers a 200
/// would carry. Body is empty per spec.
pub(crate) fn not_modified_response(etag: &str, max_age: u64) -> Response {
    let mut resp = (StatusCode::NOT_MODIFIED, ()).into_response();
    apply_validators(resp.headers_mut(), etag, max_age);
    resp
}

/// Attach `ETag` + `Cache-Control: public, max-age=N` headers. Pre-validated
/// (`etag` already quoted, `max_age` is the configured tunable).
pub(crate) fn apply_validators(headers: &mut HeaderMap, etag: &str, max_age: u64) {
    if let Ok(v) = HeaderValue::from_str(etag) {
        headers.insert(header::ETAG, v);
    }
    if let Ok(v) = HeaderValue::from_str(&format!("public, max-age={max_age}")) {
        headers.insert(header::CACHE_CONTROL, v);
    }
}

/// Strong ETag for a metadata body. Hash the bytes we just serialised; the
/// builders are deterministic so identical inputs produce identical bytes
/// and therefore identical validators across replicas.
pub(crate) fn metadata_etag(body: &[u8]) -> String {
    let hash = blake3::hash(body);
    format!("\"{}\"", &hash.to_hex().as_str()[..16])
}
