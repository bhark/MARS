//! Shared 503 `application/problem+json` response for routes whose owning
//! OGC API interface is disabled in config. Keeps the wire shape identical
//! across maps / styles / tiles / features so clients can dispatch on the
//! namespaced `type` URI alone.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;

const PROBLEM_JSON: &str = "application/problem+json";
const TYPE_URI_BASE: &str = "https://mars.example/errors";
const SLUG: &str = "interface-disabled";

#[derive(Debug, Serialize)]
struct Body {
    r#type: String,
    title: &'static str,
    status: u16,
    detail: String,
}

/// Build a 503 problem+json response indicating the named interface is
/// disabled on this service. `namespace` is the protocol slug used in the
/// type URI (`ogc-maps`, `ogc-styles`, `ogc-tiles`, `ogc-features`);
/// `protocol_label` is the human-readable name (`Maps`, `Styles`, ...).
pub(crate) fn interface_disabled(namespace: &'static str, protocol_label: &'static str) -> Response {
    let body = Body {
        r#type: format!("{TYPE_URI_BASE}/{namespace}/{SLUG}"),
        title: "Interface disabled",
        status: StatusCode::SERVICE_UNAVAILABLE.as_u16(),
        detail: format!("{protocol_label} API is disabled on this service"),
    };
    let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
    let mut resp = (StatusCode::SERVICE_UNAVAILABLE, bytes).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(PROBLEM_JSON));
    resp
}
