//! RFC 7807 `application/problem+json` error responder for OGC API - Styles.
//! Shares runtime-error classification with the XML-shaped WMS / WMTS path
//! via [`crate::errors::classify_runtime_error`] so a given runtime failure
//! maps to the same HTTP status on both surfaces.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mars_ogc_styles::OgcStylesError;
use mars_runtime::RuntimeError;
use serde::Serialize;
use utoipa::ToSchema;

use crate::errors::classify_runtime_error;

const PROBLEM_JSON: &str = "application/problem+json";

/// RFC 7807 problem details. `r#type` defaults to `"about:blank"` until we
/// publish stable documentation URLs.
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
pub(crate) fn ogc_styles_error_response(err: &OgcStylesError) -> Response {
    let (status, title) = match err {
        OgcStylesError::MissingParam(_) => (StatusCode::BAD_REQUEST, "Missing parameter"),
        OgcStylesError::InvalidParam { .. } => (StatusCode::BAD_REQUEST, "Invalid parameter"),
        OgcStylesError::StyleNotFound(_) => (StatusCode::NOT_FOUND, "Style not found"),
        OgcStylesError::UnsupportedMediaType(_) => (StatusCode::NOT_ACCEPTABLE, "Not acceptable"),
    };
    problem_response(status, title, err.to_string())
}

/// Map a runtime-side failure to a `problem+json` response. Wraps the shared
/// `classify_runtime_error` mapping so HTTP status stays consistent with the
/// XML responders.
pub(crate) fn ogc_styles_runtime_error_response(err: &RuntimeError) -> Response {
    let (status, code) = classify_runtime_error(err);
    let title = match status {
        StatusCode::SERVICE_UNAVAILABLE => "Service unavailable",
        StatusCode::NOT_IMPLEMENTED => "Not implemented",
        StatusCode::BAD_REQUEST => code.unwrap_or("Bad request"),
        _ => "Internal server error",
    };
    let detail = match err {
        RuntimeError::NotReady => "Service temporarily unavailable".to_owned(),
        _ => err.to_string(),
    };
    problem_response(status, title, detail)
}

/// 404 for "style not found" without leaking the underlying reason. Used by
/// handlers that need to translate a denied / absent style into a 404 (per
/// the existence-leak-protection contract used everywhere else in MARS).
pub(crate) fn ogc_styles_style_not_found(style_id: &str) -> Response {
    problem_response(
        StatusCode::NOT_FOUND,
        "Style not found",
        format!("style not found: {style_id}"),
    )
}

fn problem_response(status: StatusCode, title: &'static str, detail: String) -> Response {
    let body = ProblemDetails {
        r#type: "about:blank",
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
