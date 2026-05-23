//! Shared ETag + Cache-Control helpers used by every OGC API surface
//! (Maps / Tiles / Styles / Features). The protocol-specific etag *seeds*
//! and the request-shape folding stay in each `ogc_*_cache.rs`; only the
//! validator + response plumbing is centralised here.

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

/// Strong ETag for a serialised body. blake3-truncated to 64 bits; builders
/// are deterministic so identical inputs produce identical validators across
/// replicas. Collision-safe for the cache-key space we serve.
pub(crate) fn body_etag(body: &[u8]) -> String {
    let hash = blake3::hash(body);
    format!("\"{}\"", &hash.to_hex().as_str()[..16])
}
