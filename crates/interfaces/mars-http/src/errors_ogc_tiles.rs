//! RFC 7807 `application/problem+json` error responder for OGC API - Tiles.
//! Shares runtime-error classification with the XML-shaped WMS / WMTS path
//! via [`crate::errors::classify_runtime_error`] so a given runtime failure
//! maps to the same HTTP status on both surfaces.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mars_ogc_tiles::OgcTilesError;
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

/// Map [`OgcTilesError`] to a `problem+json` response. Status mapping is
/// independent of the XML/WMTS responder; this is the protocol-native shape.
pub(crate) fn ogc_tiles_error_response(err: &OgcTilesError) -> Response {
    let (status, title) = match err {
        OgcTilesError::MissingParam(_) => (StatusCode::BAD_REQUEST, "Missing parameter"),
        OgcTilesError::InvalidParam { .. } => (StatusCode::BAD_REQUEST, "Invalid parameter"),
        OgcTilesError::CollectionNotFound(_) => (StatusCode::NOT_FOUND, "Collection not found"),
        OgcTilesError::TileMatrixSetNotFound(_) => (StatusCode::NOT_FOUND, "Tile matrix set not found"),
        OgcTilesError::UnsupportedMediaType(_) => (StatusCode::NOT_ACCEPTABLE, "Not acceptable"),
        OgcTilesError::NotImplemented { .. } => (StatusCode::NOT_IMPLEMENTED, "Not implemented"),
        OgcTilesError::OperationNotPermitted { .. } => (StatusCode::FORBIDDEN, "Forbidden"),
    };
    problem_response(status, title, err.to_string())
}

/// Map a runtime-side failure to a `problem+json` response. Wraps the shared
/// `classify_runtime_error` mapping so HTTP status stays consistent with the
/// XML responders.
pub(crate) fn ogc_tiles_runtime_error_response(err: &RuntimeError) -> Response {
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

/// 404 for "collection not found" without leaking the underlying reason.
/// Used by handlers that need to translate a denied / absent collection into
/// an existence-leak-free 404 (per the per-layer gating contract).
pub(crate) fn ogc_tiles_collection_not_found(collection_id: &str) -> Response {
    problem_response(
        StatusCode::NOT_FOUND,
        "Collection not found",
        format!("collection not found: {collection_id}"),
    )
}

/// 404 for an absent or unexposed TileMatrixSet.
pub(crate) fn ogc_tiles_tms_not_found(tms_id: &str) -> Response {
    problem_response(
        StatusCode::NOT_FOUND,
        "Tile matrix set not found",
        format!("tile matrix set not found: {tms_id}"),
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
    // body is finite and well-typed; serde_json::to_vec on a primitive struct
    // cannot fail outside oom. fall back to a static placeholder if it does.
    let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
    let mut resp = (status, bytes).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(PROBLEM_JSON));
    resp
}
