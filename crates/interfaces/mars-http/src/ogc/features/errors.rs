//! RFC 7807 `application/problem+json` error responder for OGC API -
//! Features. Mirrors `ogc::tiles::errors` / `ogc::styles::errors`: per-variant
//! stable `type` URIs, existence-leak-free 404 for denied-vs-absent
//! collections.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mars_features::FeatureError;
use mars_observability::Metrics;
use mars_ogc_features::OgcFeaturesError;
use serde::Serialize;
use utoipa::ToSchema;

const PROBLEM_JSON: &str = "application/problem+json";

// neutral 404 URI used by both the absent-collection helper and the
// denied-operation / raster-only mapping; keeps the 404 wire shape identical.
const TYPE_URI_FEATURES_COLLECTION_NOT_FOUND: &str = "https://mars.example/errors/ogc-features/collection-not-found";
const TYPE_URI_FEATURES_FEATURE_NOT_FOUND: &str = "https://mars.example/errors/ogc-features/feature-not-found";
const TYPE_URI_FEATURES_SERVICE_UNAVAILABLE: &str = "https://mars.example/errors/ogc-features/service-unavailable";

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

/// Map [`OgcFeaturesError`] to a `problem+json` response.
pub(crate) fn ogc_features_error_response(metrics: &Metrics, err: &OgcFeaturesError) -> Response {
    metrics.inc_ogc_features_error(err.code());
    // existence-leak protection: denied / raster-only collapse to the same
    // 404 shape a plain absent-collection produces.
    match err {
        OgcFeaturesError::CollectionNotFound(id) => return ogc_features_collection_not_found(id),
        OgcFeaturesError::RasterOnlyCollection { collection } => {
            return ogc_features_collection_not_found(collection);
        }
        OgcFeaturesError::OperationNotPermitted { layer, .. } => {
            return ogc_features_collection_not_found(layer.as_str());
        }
        OgcFeaturesError::FeatureNotFound { collection, feature_id } => {
            return ogc_features_feature_not_found(collection, feature_id);
        }
        _ => {}
    }
    let (status, title) = match err {
        OgcFeaturesError::MissingParam(_) => (StatusCode::BAD_REQUEST, "Missing parameter"),
        OgcFeaturesError::InvalidParam { .. } => (StatusCode::BAD_REQUEST, "Invalid parameter"),
        OgcFeaturesError::InvalidFeatureId { .. } => (StatusCode::BAD_REQUEST, "Invalid feature id"),
        OgcFeaturesError::UnsupportedMediaType(_) => (StatusCode::NOT_ACCEPTABLE, "Not acceptable"),
        OgcFeaturesError::FilterParseError { .. } => (StatusCode::BAD_REQUEST, "Filter parse error"),
        OgcFeaturesError::NotImplemented { .. } => (StatusCode::NOT_IMPLEMENTED, "Not implemented"),
        // handled above via early return.
        OgcFeaturesError::CollectionNotFound(_)
        | OgcFeaturesError::RasterOnlyCollection { .. }
        | OgcFeaturesError::OperationNotPermitted { .. }
        | OgcFeaturesError::FeatureNotFound { .. } => (StatusCode::NOT_FOUND, "Not found"),
    };
    problem_response(status, err.type_uri(), title, err.to_string())
}

/// Map a backend [`FeatureError`] to a `problem+json` response. Request-shape
/// faults (unknown sort/filter ident, bad binding, unsupported crs, oversized
/// limit) are client errors and surface as 400 via `InvalidParam`; transport
/// and unimplemented faults retain their server-error semantics.
pub(crate) fn feature_error_response(metrics: &Metrics, err: &FeatureError) -> Response {
    let mapped = match err {
        FeatureError::UnknownIdent { name } => OgcFeaturesError::InvalidParam {
            name: "sortby",
            reason: format!("unknown property `{name}`"),
        },
        FeatureError::InvalidBinding(msg) => OgcFeaturesError::InvalidParam {
            name: "collection",
            reason: msg.clone(),
        },
        FeatureError::UnsupportedCrs { crs } => OgcFeaturesError::InvalidParam {
            name: "crs",
            reason: format!("unsupported crs `{crs}`"),
        },
        FeatureError::LimitTooLarge { requested, cap } => OgcFeaturesError::InvalidParam {
            name: "limit",
            reason: format!("limit {requested} exceeds adapter cap {cap}"),
        },
        FeatureError::Backend { .. } | FeatureError::NotImplemented { .. } => OgcFeaturesError::NotImplemented {
            what: format!("feature backend: {err}"),
        },
    };
    ogc_features_error_response(metrics, &mapped)
}

/// 404 for "collection not found" without leaking the underlying reason.
pub(crate) fn ogc_features_collection_not_found(collection_id: &str) -> Response {
    problem_response(
        StatusCode::NOT_FOUND,
        TYPE_URI_FEATURES_COLLECTION_NOT_FOUND,
        "Collection not found",
        format!("collection not found: {collection_id}"),
    )
}

/// 404 for an absent feature within a known collection.
pub(crate) fn ogc_features_feature_not_found(collection_id: &str, feature_id: &str) -> Response {
    problem_response(
        StatusCode::NOT_FOUND,
        TYPE_URI_FEATURES_FEATURE_NOT_FOUND,
        "Feature not found",
        format!("feature not found: {collection_id}/{feature_id}"),
    )
}

/// 503 short-circuit when the OGC Features endpoint is mounted but the
/// backing `FeatureSource` is absent. Under normal config the routes are
/// not mounted in the first place; this is the last-resort safe response.
pub(crate) fn ogc_features_service_unavailable(detail: &str) -> Response {
    problem_response(
        StatusCode::SERVICE_UNAVAILABLE,
        TYPE_URI_FEATURES_SERVICE_UNAVAILABLE,
        "Service unavailable",
        detail.to_owned(),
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
