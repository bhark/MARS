//! Axum handlers for the OGC API - Styles surface. Each handler hands off
//! to the pure builder / resolver in `mars-ogc-styles` and wraps the result
//! in the appropriate `application/json`, `application/vnd.oai.openapi+json`
//! or `application/vnd.mars.style+json` response. Errors map to RFC 7807
//! `application/problem+json` via `errors_ogc_styles`.

use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use mars_ogc_styles as ogc;
use mars_runtime::RuntimeError;
use serde::Deserialize;
use tracing::Instrument;

use crate::errors_ogc_styles::{
    ogc_styles_error_response, ogc_styles_runtime_error_response, ogc_styles_style_not_found,
};
use crate::middleware::{ResolvedPublicUrl, request_id};
use crate::ogc_styles_cache::{apply_validators, if_none_match_hits, metadata_etag, not_modified_response};
use crate::state::AppState;

const OPENAPI_JSON: &str = "application/vnd.oai.openapi+json;version=3.0";
const STYLE_NATIVE_JSON: &str = "application/vnd.mars.style+json";

/// Optional `?f=` selector for the style document encoding.
#[derive(Debug, Deserialize)]
pub struct GetStyleQuery {
    #[serde(default)]
    f: Option<String>,
}

/// 308 redirect from `/ogc/styles` to `/ogc/styles/`. RFC 9110 §15.4.9
/// requires the trailing slash on a collection-style resource.
pub async fn handle_ogc_styles_landing_redirect() -> Redirect {
    Redirect::permanent("/ogc/styles/")
}

#[utoipa::path(
    get,
    path = "/ogc/styles/",
    tag = "styles",
    responses(
        (status = 200, description = "Landing page", body = mars_ogc_styles::dto::LandingPage),
        (status = 503, description = "Service not ready", body = crate::errors_ogc_styles::ProblemDetails),
    ),
)]
pub async fn handle_ogc_styles_landing(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_styles_landing", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_styles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_styles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/styles");
        let body = ogc::build_landing_json(cfg, &base);
        metadata_json_response(&state, &headers, body)
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/styles/conformance",
    tag = "styles",
    responses(
        (status = 200, description = "Conformance declaration", body = mars_ogc_styles::dto::ConformanceDeclaration),
    ),
)]
pub async fn handle_ogc_styles_conformance(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_styles_conformance", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let body = ogc::build_conformance_json();
        metadata_json_response(&state, &headers, body)
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/styles/api",
    tag = "styles",
    responses(
        (status = 200, description = "OpenAPI 3.0 service description", content_type = "application/vnd.oai.openapi+json;version=3.0"),
    ),
)]
pub async fn handle_ogc_styles_openapi(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_styles_openapi", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let doc = <crate::openapi::OgcStylesApiDoc as utoipa::OpenApi>::openapi();
        let bytes = serde_json::to_vec(&doc).unwrap_or_else(|_| b"{}".to_vec());
        let etag = metadata_etag(&bytes);
        let max_age = state.ogc_styles_cfg.metadata_cache_max_age_seconds;
        if if_none_match_hits(&headers, &etag) {
            return not_modified_response(&etag, max_age);
        }
        let mut resp = (StatusCode::OK, bytes).into_response();
        let h = resp.headers_mut();
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static(OPENAPI_JSON));
        apply_validators(h, &etag, max_age);
        resp
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/styles/styles",
    tag = "styles",
    responses(
        (status = 200, description = "Styles list", body = mars_ogc_styles::dto::styles_list::StylesList),
        (status = 503, description = "Service not ready", body = crate::errors_ogc_styles::ProblemDetails),
    ),
)]
pub async fn handle_ogc_styles_list(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_styles_list", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_styles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_styles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/styles");
        let body = ogc::build_styles_list_json(cfg, &state.ogc_styles_cfg, &base);
        metadata_json_response(&state, &headers, body)
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/styles/styles/{styleId}",
    tag = "styles",
    params(
        ("styleId" = String, Path, description = "Style identifier"),
        ("f" = Option<String>, Query, description = "Encoding selector (today only the native MARS encoding is shipped)"),
    ),
    responses(
        (status = 200, description = "Style document", content_type = "application/vnd.mars.style+json"),
        (status = 400, description = "Invalid parameter", body = crate::errors_ogc_styles::ProblemDetails),
        (status = 404, description = "Style not found", body = crate::errors_ogc_styles::ProblemDetails),
        (status = 406, description = "Unsupported media type", body = crate::errors_ogc_styles::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::errors_ogc_styles::ProblemDetails),
    ),
)]
pub async fn handle_ogc_styles_style_doc(
    State(state): State<AppState>,
    Path(style_id): Path<String>,
    Query(q): Query<GetStyleQuery>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_styles_style_doc", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let parsed = match ogc::parse_get_style_path(&style_id, q.f.as_deref()) {
            Ok(p) => p,
            Err(e) => return ogc_styles_error_response(&e),
        };
        let Some(rs) = state.runtime.current_state() else {
            return ogc_styles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_styles_runtime_error_response(&e),
        };
        let resolved = match ogc::resolve_get_style(parsed, cfg, &state.ogc_styles_cfg) {
            Ok(r) => r,
            // existence-leak protection: 404 without the underlying reason
            // (denied-by-allowlist and id-absent collapse to the same shape).
            Err(mars_ogc_styles::OgcStylesError::StyleNotFound(id)) => return ogc_styles_style_not_found(&id),
            Err(e) => return ogc_styles_error_response(&e),
        };
        let body = match ogc::build_style_doc_json(cfg, &resolved.style_id) {
            Some(b) => b,
            None => return ogc_styles_style_not_found(&resolved.style_id),
        };
        let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"null".to_vec());
        let etag = metadata_etag(&bytes);
        let max_age = state.ogc_styles_cfg.metadata_cache_max_age_seconds;
        if if_none_match_hits(&headers, &etag) {
            return not_modified_response(&etag, max_age);
        }
        let mut resp = (StatusCode::OK, bytes).into_response();
        let h = resp.headers_mut();
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static(STYLE_NATIVE_JSON));
        apply_validators(h, &etag, max_age);
        resp
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/styles/styles/{styleId}/metadata",
    tag = "styles",
    params(
        ("styleId" = String, Path, description = "Style identifier"),
    ),
    responses(
        (status = 200, description = "Style metadata", body = mars_ogc_styles::dto::style_metadata::StyleMetadata),
        (status = 404, description = "Style not found", body = crate::errors_ogc_styles::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::errors_ogc_styles::ProblemDetails),
    ),
)]
pub async fn handle_ogc_styles_style_metadata(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(style_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_styles_style_metadata", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_styles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_styles_runtime_error_response(&e),
        };
        if !state.ogc_styles_cfg.is_exposed(&style_id) {
            return ogc_styles_style_not_found(&style_id);
        }
        let base = public.url.join("/ogc/styles");
        match ogc::build_style_metadata_json(cfg, &style_id, &base) {
            Some(body) => metadata_json_response(&state, &headers, body),
            None => ogc_styles_style_not_found(&style_id),
        }
    }
    .instrument(span)
    .await
}

/// Wrap a JSON metadata body in a 200 response with `application/json`,
/// strong ETag (hash of the body), and the metadata Cache-Control max-age
/// from cfg. Short-circuits to 304 when `If-None-Match` matches.
fn metadata_json_response(state: &AppState, headers: &HeaderMap, body: serde_json::Value) -> Response {
    let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"null".to_vec());
    let etag = metadata_etag(&bytes);
    let max_age = state.ogc_styles_cfg.metadata_cache_max_age_seconds;
    if if_none_match_hits(headers, &etag) {
        return not_modified_response(&etag, max_age);
    }
    let mut resp = (StatusCode::OK, bytes).into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    apply_validators(h, &etag, max_age);
    resp
}

/// 503 short-circuit for every styles route when `interfaces.ogc_styles` is
/// absent or `enabled: false`. Returns `Some(response)` to emit, or `None`
/// to continue. Keeps the disabled-endpoint contract explicit so a caller
/// reading the handlers sees the policy in one place.
fn disabled_response(state: &AppState) -> Option<Response> {
    if state.ogc_styles_cfg.enabled {
        return None;
    }
    Some(ogc_styles_runtime_error_response(&RuntimeError::NotReady))
}
