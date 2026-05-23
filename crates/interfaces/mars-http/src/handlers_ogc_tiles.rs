//! Axum handlers for the OGC API - Tiles surface. Each handler hands off
//! to the pure builder / resolver in `mars-ogc-tiles` and wraps the result
//! in the appropriate `application/json`, `application/vnd.oai.openapi+json`
//! or image response. Errors map to RFC 7807 `application/problem+json` via
//! `errors_ogc_tiles`.

use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use mars_ogc_tiles as ogc;
use mars_runtime::RuntimeError;
use serde::Deserialize;
use tracing::Instrument;

use crate::errors_ogc_tiles::{
    ogc_tiles_collection_not_found, ogc_tiles_error_response, ogc_tiles_runtime_error_response, ogc_tiles_tms_not_found,
};
use crate::middleware::{ResolvedPublicUrl, request_id};
use crate::state::AppState;

const OPENAPI_JSON: &str = "application/vnd.oai.openapi+json;version=3.0";

/// Optional `?f=` selector. Both extensions (`png`, `webp`) and full MIME
/// strings (`image/png`) are accepted by the parser.
#[derive(Debug, Deserialize)]
pub struct GetTileQuery {
    #[serde(default)]
    f: Option<String>,
}

/// 308 redirect from `/ogc/tiles` to `/ogc/tiles/`. RFC 9110 §15.4.9 requires
/// the trailing slash on a collection-style resource; we honour it so clients
/// that omit it land on the canonical landing page.
pub async fn handle_ogc_tiles_landing_redirect() -> Redirect {
    Redirect::permanent("/ogc/tiles/")
}

pub async fn handle_ogc_tiles_landing(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_landing", req_id = %req_id);
    async move {
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        let body = ogc::build_landing_json(cfg, &base);
        json_response(body)
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_tiles_conformance(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_conformance", req_id = %req_id);
    async move {
        let body = ogc::build_conformance_json();
        json_response(body)
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_tiles_openapi(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_openapi", req_id = %req_id);
    async move {
        // stub until the utoipa-generated document is wired in.
        let body = serde_json::json!({ "openapi": "3.0.3" });
        let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
        let mut resp = (StatusCode::OK, bytes).into_response();
        resp.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(OPENAPI_JSON));
        resp
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_tiles_collections(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_collections", req_id = %req_id);
    async move {
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        let body = ogc::build_collections_json(cfg, &rs.manifest, &base);
        json_response(body)
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_tiles_collection(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_collection", req_id = %req_id);
    async move {
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        match ogc::build_collection_json(cfg, &rs.manifest, &base, &collection_id) {
            Some(body) => json_response(body),
            None => ogc_tiles_collection_not_found(&collection_id),
        }
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_tiles_tilesets(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_tilesets", req_id = %req_id);
    async move {
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        match ogc::build_tilesets_json(cfg, &base, &collection_id) {
            Some(body) => json_response(body),
            None => ogc_tiles_collection_not_found(&collection_id),
        }
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_tiles_tileset(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path((collection_id, tms_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_tileset", req_id = %req_id);
    async move {
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        // missing layer => 404 collection (existence-leak protection); the
        // tms-not-found branch only triggers when the collection itself is
        // visible but the requested tms is not exposed.
        if cfg
            .layers
            .iter()
            .find(|l| l.name.as_str() == collection_id)
            .filter(|l| l.permits_op(mars_config::ServiceOp::OgcTilesGetCollection))
            .is_none()
        {
            return ogc_tiles_collection_not_found(&collection_id);
        }
        match ogc::build_tileset_json(cfg, &base, &collection_id, &tms_id) {
            Some(body) => json_response(body),
            None => ogc_tiles_tms_not_found(&tms_id),
        }
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_tiles_tilematrixsets(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_tilematrixsets", req_id = %req_id);
    async move {
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        let body = ogc::build_tilematrixsets_json(cfg, &base);
        json_response(body)
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_tiles_tilematrixset(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(tms_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_tilematrixset", req_id = %req_id);
    async move {
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        match ogc::build_tilematrixset_json(cfg, &base, &tms_id) {
            Some(body) => json_response(body),
            None => ogc_tiles_tms_not_found(&tms_id),
        }
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_tiles_get_tile(
    State(state): State<AppState>,
    Path((collection_id, tms_id, z, row, col)): Path<(String, String, String, String, String)>,
    Query(q): Query<GetTileQuery>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_get_tile", req_id = %req_id);
    async move {
        let parsed = match ogc::parse_get_tile_path(&collection_id, &tms_id, &z, &row, &col, q.f.as_deref()) {
            Ok(p) => p,
            Err(e) => return ogc_tiles_error_response(&e),
        };
        let resolved = match ogc::resolve_get_tile(parsed, &state.ogc_tiles_cfg) {
            Ok(r) => r,
            Err(e) => return ogc_tiles_error_response(&e),
        };
        let plan = resolved.plan;
        let mime = plan.format.mime();
        match state.runtime.render(&plan).await {
            Ok(bytes) => {
                let mut h = HeaderMap::new();
                h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
                (StatusCode::OK, h, bytes).into_response()
            }
            Err(e) => ogc_tiles_runtime_error_response(&e),
        }
    }
    .instrument(span)
    .await
}

fn json_response(body: serde_json::Value) -> Response {
    let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"null".to_vec());
    let mut resp = (StatusCode::OK, bytes).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    resp
}
