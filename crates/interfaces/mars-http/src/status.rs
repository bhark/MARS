//! `/status` diagnostic endpoint.
//!
//! Returns the per-request resolved public URL plus its provenance, so
//! operators can sanity-check forwarded-header wiring without tailing
//! logs. Disable via `observability.status_endpoint = false` when the
//! payload is considered sensitive (it isn't, by default).

use axum::Json;
use axum::extract::Extension;
use serde::Serialize;

use crate::middleware::{PublicUrlSource, ResolvedPublicUrl};

#[derive(Debug, Serialize)]
pub(crate) struct StatusResponse {
    public_url: PublicUrlPayload,
    source: &'static str,
    trusted_peer: bool,
}

#[derive(Debug, Serialize)]
struct PublicUrlPayload {
    scheme: String,
    host: String,
    prefix: String,
    base: String,
}

pub(crate) async fn handle_status(Extension(resolved): Extension<ResolvedPublicUrl>) -> Json<StatusResponse> {
    let base = resolved.url.to_string();
    Json(StatusResponse {
        public_url: PublicUrlPayload {
            scheme: resolved.url.scheme.clone(),
            host: resolved.url.host.clone(),
            prefix: resolved.url.prefix.clone(),
            base,
        },
        source: source_label(resolved.source),
        trusted_peer: resolved.trusted_peer,
    })
}

fn source_label(source: PublicUrlSource) -> &'static str {
    match source {
        PublicUrlSource::Override => "override",
        PublicUrlSource::Forwarded => "forwarded",
        PublicUrlSource::HostHeader => "host_header",
    }
}

#[cfg(test)]
mod tests;
