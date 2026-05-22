//! Capabilities-document serving with ETag negotiation. The per-request
//! `ResolvedPublicUrl` is read from request extensions and used to key the
//! cache lookup. Cache misses render synchronously inside the handler;
//! cardinality is bounded so the latency cost is paid once per ingress.

use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mars_ows_common::PublicUrl;

use crate::capabilities_cache::CapabilitiesCache;

pub(crate) fn serve_capabilities(cache: &CapabilitiesCache, public: &PublicUrl, headers: &HeaderMap) -> Response {
    let doc = match cache.resolve(public) {
        Ok(doc) => doc,
        Err(e) => {
            tracing::error!(error = %e, "capabilities: render failed");
            return (StatusCode::INTERNAL_SERVER_ERROR, "capabilities render failed").into_response();
        }
    };
    let etag_value = match HeaderValue::from_str(&doc.etag) {
        Ok(v) => v,
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, "bad etag").into_response(),
    };
    if let Some(req_etag) = headers.get(header::IF_NONE_MATCH)
        && *req_etag == etag_value
    {
        let mut h = HeaderMap::new();
        h.insert(header::ETAG, etag_value);
        return (StatusCode::NOT_MODIFIED, h).into_response();
    }
    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/xml"));
    h.insert(header::ETAG, etag_value);
    (StatusCode::OK, h, doc.body.clone()).into_response()
}
