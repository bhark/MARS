//! RFC 7807 `application/problem+json` error responder for OGC API - Styles.
//! Shares runtime-error classification with the XML-shaped WMS / WMTS path
//! via [`crate::errors::classify_runtime_error`] so a given runtime failure
//! maps to the same HTTP status on both surfaces.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mars_observability::Metrics;
use mars_ogc_styles::OgcStylesError;
use mars_runtime::RuntimeError;
use serde::Serialize;
use utoipa::ToSchema;

use crate::errors::classify_runtime_error;

const PROBLEM_JSON: &str = "application/problem+json";

// neutral style-not-found URI used by both the absent-style helper and the
// `StyleNotFound` variant, so 404 responses are byte-identical and do not
// leak existence via the `type` field.
const TYPE_URI_STYLES_STYLE_NOT_FOUND: &str = "https://mars.example/errors/ogc-styles/style-not-found";
// runtime-side responses are not produced by OgcStylesError variants.
const TYPE_URI_RUNTIME_SERVICE_UNAVAILABLE: &str = "https://mars.example/errors/ogc-styles/runtime-service-unavailable";
const TYPE_URI_RUNTIME_NOT_IMPLEMENTED: &str = "https://mars.example/errors/ogc-styles/runtime-not-implemented";
const TYPE_URI_RUNTIME_BAD_REQUEST: &str = "https://mars.example/errors/ogc-styles/runtime-bad-request";
const TYPE_URI_RUNTIME_INTERNAL: &str = "https://mars.example/errors/ogc-styles/runtime-internal";

/// RFC 7807 problem details. The `type` field carries a stable per-variant
/// URI; operators can later 301 these to their own documentation site.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ProblemDetails {
    pub(crate) r#type: &'static str,
    pub(crate) title: &'static str,
    pub(crate) status: u16,
    pub(crate) detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) instance: Option<String>,
}

/// Map [`OgcStylesError`] to a `problem+json` response.
pub(crate) fn ogc_styles_error_response(metrics: &Metrics, err: &OgcStylesError) -> Response {
    metrics.inc_ogc_styles_error(err.code());
    if let OgcStylesError::StyleNotFound(id) = err {
        return ogc_styles_style_not_found(id);
    }
    let (status, title) = match err {
        OgcStylesError::MissingParam(_) => (StatusCode::BAD_REQUEST, "Missing parameter"),
        OgcStylesError::InvalidParam { .. } => (StatusCode::BAD_REQUEST, "Invalid parameter"),
        OgcStylesError::UnsupportedMediaType(_) => (StatusCode::NOT_ACCEPTABLE, "Not acceptable"),
        // handled above via the early return.
        OgcStylesError::StyleNotFound(_) => (StatusCode::NOT_FOUND, "Style not found"),
    };
    problem_response(status, err.type_uri(), title, err.to_string())
}

/// Map a runtime-side failure to a `problem+json` response. Wraps the shared
/// `classify_runtime_error` mapping so HTTP status stays consistent with the
/// XML responders.
pub(crate) fn ogc_styles_runtime_error_response(err: &RuntimeError) -> Response {
    let (status, code) = classify_runtime_error(err);
    let (title, type_uri) = match status {
        StatusCode::SERVICE_UNAVAILABLE => ("Service unavailable", TYPE_URI_RUNTIME_SERVICE_UNAVAILABLE),
        StatusCode::NOT_IMPLEMENTED => ("Not implemented", TYPE_URI_RUNTIME_NOT_IMPLEMENTED),
        StatusCode::BAD_REQUEST => (code.unwrap_or("Bad request"), TYPE_URI_RUNTIME_BAD_REQUEST),
        _ => ("Internal server error", TYPE_URI_RUNTIME_INTERNAL),
    };
    let detail = match err {
        RuntimeError::NotReady => "Service temporarily unavailable".to_owned(),
        _ => err.to_string(),
    };
    problem_response(status, type_uri, title, detail)
}

/// 404 for "style not found" without leaking the underlying reason. Used by
/// handlers that need to translate a denied / absent style into a 404 (per
/// the existence-leak-protection contract used everywhere else in MARS).
pub(crate) fn ogc_styles_style_not_found(style_id: &str) -> Response {
    problem_response(
        StatusCode::NOT_FOUND,
        TYPE_URI_STYLES_STYLE_NOT_FOUND,
        "Style not found",
        format!("style not found: {style_id}"),
    )
}

fn problem_response(status: StatusCode, type_uri: &'static str, title: &'static str, detail: String) -> Response {
    let body = ProblemDetails {
        r#type: type_uri,
        title,
        status: status.as_u16(),
        detail,
        instance: None,
    };
    let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
    let mut resp = (status, bytes).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(PROBLEM_JSON));
    resp
}

#[cfg(test)]
mod tests;
