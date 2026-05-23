//! RFC 7807 `application/problem+json` error responder for OGC API - Maps.
//! Shares runtime-error classification with the XML-shaped WMS / WMTS path
//! via [`crate::errors::classify_runtime_error`] so a given runtime failure
//! maps to the same HTTP status on both surfaces.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mars_observability::Metrics;
use mars_ogc_maps::OgcMapsError;
use mars_runtime::RuntimeError;
use serde::Serialize;
use utoipa::ToSchema;

use crate::errors::classify_runtime_error;

const PROBLEM_JSON: &str = "application/problem+json";

// neutral collection-not-found URI used by both the absent-collection helper
// and the denied-operation mapping, so 404 responses are byte-identical and
// do not leak existence via the `type` field.
const TYPE_URI_MAPS_COLLECTION_NOT_FOUND: &str = "https://mars.example/errors/ogc-maps/collection-not-found";
// runtime-side responses are not produced by OgcMapsError variants.
const TYPE_URI_RUNTIME_SERVICE_UNAVAILABLE: &str = "https://mars.example/errors/ogc-maps/runtime-service-unavailable";
const TYPE_URI_RUNTIME_NOT_IMPLEMENTED: &str = "https://mars.example/errors/ogc-maps/runtime-not-implemented";
const TYPE_URI_RUNTIME_BAD_REQUEST: &str = "https://mars.example/errors/ogc-maps/runtime-bad-request";
const TYPE_URI_RUNTIME_INTERNAL: &str = "https://mars.example/errors/ogc-maps/runtime-internal";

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

/// Map [`OgcMapsError`] to a `problem+json` response.
///
/// Note: `OperationNotPermitted` collapses to a 404 with the same shape as
/// an absent collection so denied-vs-absent cannot be distinguished on the
/// wire. The internal variant is retained for logs and metrics.
pub(crate) fn ogc_maps_error_response(metrics: &Metrics, err: &OgcMapsError) -> Response {
    metrics.inc_ogc_maps_error(err.code());
    match err {
        OgcMapsError::OperationNotPermitted { layer, .. } => {
            return ogc_maps_collection_not_found(layer.as_str());
        }
        OgcMapsError::CollectionNotFound(id) => return ogc_maps_collection_not_found(id),
        _ => {}
    }
    let (status, title) = match err {
        OgcMapsError::MissingParam(_) => (StatusCode::BAD_REQUEST, "Missing parameter"),
        OgcMapsError::InvalidParam { .. } => (StatusCode::BAD_REQUEST, "Invalid parameter"),
        OgcMapsError::StyleNotFound { .. } => (StatusCode::NOT_FOUND, "Style not found"),
        OgcMapsError::UnsupportedMediaType(_) => (StatusCode::NOT_ACCEPTABLE, "Not acceptable"),
        OgcMapsError::TooManyCollections { .. } => (StatusCode::BAD_REQUEST, "Too many collections"),
        // handled above via the early returns.
        OgcMapsError::CollectionNotFound(_) | OgcMapsError::OperationNotPermitted { .. } => {
            (StatusCode::NOT_FOUND, "Not found")
        }
    };
    problem_response(status, err.type_uri(), title, err.to_string())
}

/// Map a runtime-side failure to a `problem+json` response.
pub(crate) fn ogc_maps_runtime_error_response(err: &RuntimeError) -> Response {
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

/// 404 for "collection not found" without leaking the underlying reason.
pub(crate) fn ogc_maps_collection_not_found(collection_id: &str) -> Response {
    problem_response(
        StatusCode::NOT_FOUND,
        TYPE_URI_MAPS_COLLECTION_NOT_FOUND,
        "Collection not found",
        format!("collection not found: {collection_id}"),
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
