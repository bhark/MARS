//! RFC 7807 `application/problem+json` error responder for OGC API - Tiles.
//! Shares runtime-error classification with the XML-shaped WMS / WMTS path
//! via [`crate::errors::classify_runtime_error`] so a given runtime failure
//! maps to the same HTTP status on both surfaces.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mars_observability::Metrics;
use mars_ogc_tiles::OgcTilesError;
use mars_runtime::RuntimeError;
use serde::Serialize;
use utoipa::ToSchema;

use crate::errors::classify_runtime_error;

const PROBLEM_JSON: &str = "application/problem+json";

// neutral collection-not-found URI used by both the absent-collection helper
// and the denied-operation mapping, so 404 responses are byte-identical and
// do not leak existence via the `type` field.
const TYPE_URI_TILES_COLLECTION_NOT_FOUND: &str = "https://mars.example/errors/ogc-tiles/collection-not-found";
const TYPE_URI_TILES_TMS_NOT_FOUND: &str = "https://mars.example/errors/ogc-tiles/tile-matrix-set-not-found";
const TYPE_URI_TILES_STYLE_NOT_FOUND: &str = "https://mars.example/errors/ogc-tiles/style-not-found";
// runtime-side responses are not produced by OgcTilesError variants, so they
// need their own URI family.
const TYPE_URI_RUNTIME_SERVICE_UNAVAILABLE: &str = "https://mars.example/errors/ogc-tiles/runtime-service-unavailable";
const TYPE_URI_RUNTIME_NOT_IMPLEMENTED: &str = "https://mars.example/errors/ogc-tiles/runtime-not-implemented";
const TYPE_URI_RUNTIME_BAD_REQUEST: &str = "https://mars.example/errors/ogc-tiles/runtime-bad-request";
const TYPE_URI_RUNTIME_INTERNAL: &str = "https://mars.example/errors/ogc-tiles/runtime-internal";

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

/// Map [`OgcTilesError`] to a `problem+json` response. Status mapping is
/// independent of the XML/WMTS responder; this is the protocol-native shape.
///
/// Note: `OperationNotPermitted` collapses to a 404 with the same shape as
/// an absent collection so denied-vs-absent cannot be distinguished on the
/// wire. The internal variant is retained for logs and metrics.
pub(crate) fn ogc_tiles_error_response(metrics: &Metrics, err: &OgcTilesError) -> Response {
    metrics.inc_ogc_tiles_error(err.code());
    match err {
        OgcTilesError::OperationNotPermitted { layer, .. } => {
            return ogc_tiles_collection_not_found(layer.as_str());
        }
        OgcTilesError::CollectionNotFound(id) => return ogc_tiles_collection_not_found(id),
        OgcTilesError::TileMatrixSetNotFound(id) => return ogc_tiles_tms_not_found(id),
        _ => {}
    }
    let (status, title) = match err {
        OgcTilesError::MissingParam(_) => (StatusCode::BAD_REQUEST, "Missing parameter"),
        OgcTilesError::InvalidParam { .. } => (StatusCode::BAD_REQUEST, "Invalid parameter"),
        OgcTilesError::UnsupportedMediaType(_) => (StatusCode::NOT_ACCEPTABLE, "Not acceptable"),
        OgcTilesError::NotImplemented { .. } => (StatusCode::NOT_IMPLEMENTED, "Not implemented"),
        // these three are handled above; unreachable via the early returns.
        OgcTilesError::CollectionNotFound(_)
        | OgcTilesError::TileMatrixSetNotFound(_)
        | OgcTilesError::OperationNotPermitted { .. } => (StatusCode::NOT_FOUND, "Not found"),
    };
    problem_response(status, err.type_uri(), title, err.to_string())
}

/// Map a runtime-side failure to a `problem+json` response. Wraps the shared
/// `classify_runtime_error` mapping so HTTP status stays consistent with the
/// XML responders.
pub(crate) fn ogc_tiles_runtime_error_response(err: &RuntimeError) -> Response {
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
/// Used by handlers that need to translate a denied / absent collection into
/// an existence-leak-free 404 (per the per-layer gating contract).
pub(crate) fn ogc_tiles_collection_not_found(collection_id: &str) -> Response {
    problem_response(
        StatusCode::NOT_FOUND,
        TYPE_URI_TILES_COLLECTION_NOT_FOUND,
        "Collection not found",
        format!("collection not found: {collection_id}"),
    )
}

/// 404 for an absent or unexposed TileMatrixSet.
pub(crate) fn ogc_tiles_tms_not_found(tms_id: &str) -> Response {
    problem_response(
        StatusCode::NOT_FOUND,
        TYPE_URI_TILES_TMS_NOT_FOUND,
        "Tile matrix set not found",
        format!("tile matrix set not found: {tms_id}"),
    )
}

/// 404 for an absent or unexposed style on the styled-tileset paths. Absent
/// and allowlist-denied collapse to the same shape so exposure cannot leak.
pub(crate) fn ogc_tiles_style_not_found(style_id: &str) -> Response {
    problem_response(
        StatusCode::NOT_FOUND,
        TYPE_URI_TILES_STYLE_NOT_FOUND,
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
    // body is finite and well-typed; serde_json::to_vec on a primitive struct
    // cannot fail outside oom. fall back to a static placeholder if it does.
    let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
    let mut resp = (status, bytes).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(PROBLEM_JSON));
    resp
}

#[cfg(test)]
mod tests;
