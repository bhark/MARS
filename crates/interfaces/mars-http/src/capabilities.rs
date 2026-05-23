//! Capabilities-document serving with ETag + Cache-Control negotiation.
//! The per-request `ResolvedPublicUrl` is read from request extensions and
//! used to key the cache lookup. Cache misses render synchronously inside
//! the handler; cardinality is bounded so the latency cost is paid once per
//! ingress.

use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mars_ows_common::PublicUrl;

use crate::cache_support::{apply_validators, if_none_match_hits};
use crate::capabilities_cache::CapabilitiesCache;

// matches the OGC API metadata default; capability docs are derived from
// the manifest and refresh on every reload, so 5 minutes balances staleness
// against per-ingress render cost.
const CAPABILITIES_MAX_AGE_SECS: u64 = 300;

pub(crate) fn serve_capabilities(cache: &CapabilitiesCache, public: &PublicUrl, headers: &HeaderMap) -> Response {
    let doc = match cache.resolve(public) {
        Ok(doc) => doc,
        Err(e) => {
            tracing::error!(error = %e, "capabilities: render failed");
            return (StatusCode::INTERNAL_SERVER_ERROR, "capabilities render failed").into_response();
        }
    };
    if HeaderValue::from_str(&doc.etag).is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR, "bad etag").into_response();
    }
    if if_none_match_hits(headers, &doc.etag) {
        let mut h = HeaderMap::new();
        apply_validators(&mut h, &doc.etag, CAPABILITIES_MAX_AGE_SECS);
        return (StatusCode::NOT_MODIFIED, h).into_response();
    }
    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/xml"));
    apply_validators(&mut h, &doc.etag, CAPABILITIES_MAX_AGE_SECS);
    (StatusCode::OK, h, doc.body.clone()).into_response()
}
