//! Axum handlers for the OGC API - Tiles surface. Each handler hands off
//! to the pure builder / resolver in `mars-ogc-tiles` and wraps the result
//! in the appropriate `application/json`, `application/vnd.oai.openapi+json`
//! or image response. Errors map to RFC 7807 `application/problem+json` via
//! `ogc::tiles::errors`.

use axum::extract::{Extension, Path, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use mars_ogc_tiles as ogc;
use mars_ows_common::parse::parse_kvp;
use mars_runtime::RuntimeError;
use serde::Deserialize;
use tracing::Instrument;

use crate::middleware::{ResolvedPublicUrl, request_id};
use crate::ogc::tiles::cache::{apply_validators, if_none_match_hits, metadata_etag, not_modified_response, tile_etag};
use crate::ogc::tiles::errors::{
    ogc_tiles_collection_not_found, ogc_tiles_error_response, ogc_tiles_runtime_error_response,
    ogc_tiles_style_not_found, ogc_tiles_tms_not_found,
};
use crate::state::AppState;

const OPENAPI_JSON: &str = "application/vnd.oai.openapi+json;version=3.0";

/// utoipa-only documentation marker for the GetTile query surface. axum
/// handlers extract the raw query string and lower it via `parse_kvp` to
/// pick up `f` plus dimension axes (`datetime`, `elevation`, custom).
#[derive(Debug, Deserialize)]
#[allow(dead_code)]
pub struct OpenApiGetTileQuery {
    f: Option<String>,
    datetime: Option<String>,
    elevation: Option<String>,
}

/// utoipa-only documentation marker for the collections list pagination.
#[derive(Debug, Deserialize)]
#[allow(dead_code)]
pub struct OpenApiCollectionsQuery {
    limit: Option<u32>,
    offset: Option<u32>,
}

/// 308 redirect from `/ogc/tiles` to `/ogc/tiles/`. RFC 9110 §15.4.9 requires
/// the trailing slash on a collection-style resource; we honour it so clients
/// that omit it land on the canonical landing page.
pub async fn handle_ogc_tiles_landing_redirect() -> Redirect {
    Redirect::permanent("/ogc/tiles/")
}

#[utoipa::path(
    get,
    path = "/ogc/tiles/",
    tag = "tiles",
    responses(
        (status = 200, description = "Landing page", body = mars_ogc_tiles::dto::landing::LandingPage),
        (status = 503, description = "Service not ready", body = crate::ogc::tiles::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_tiles_landing(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_landing", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        let body = ogc::build_landing_json(cfg, &base);
        metadata_json_response(&state, &headers, body)
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/tiles/conformance",
    tag = "tiles",
    responses(
        (status = 200, description = "Conformance declaration", body = mars_ogc_tiles::dto::conformance::ConformanceDeclaration),
    ),
)]
pub async fn handle_ogc_tiles_conformance(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_conformance", req_id = %req_id);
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
    path = "/ogc/tiles/api",
    tag = "tiles",
    responses(
        (status = 200, description = "OpenAPI 3.0 service description", content_type = "application/vnd.oai.openapi+json;version=3.0"),
    ),
)]
pub async fn handle_ogc_tiles_openapi(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_openapi", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let doc = <crate::openapi::OgcTilesApiDoc as utoipa::OpenApi>::openapi();
        let bytes = serde_json::to_vec(&doc).unwrap_or_else(|_| b"{}".to_vec());
        let etag = metadata_etag(&bytes);
        let max_age = state.ogc_tiles_cfg.metadata_cache_max_age_seconds;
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
    path = "/ogc/tiles/collections",
    tag = "tiles",
    params(
        ("limit" = Option<u32>, Query, description = "Maximum collections per page (default 10, max 1000)"),
        ("offset" = Option<u32>, Query, description = "Starting offset for pagination"),
    ),
    responses(
        (status = 200, description = "Collections list", body = mars_ogc_tiles::dto::collections::Collections),
        (status = 503, description = "Service not ready", body = crate::ogc::tiles::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_tiles_collections(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_collections", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        let kvp = parse_kvp(raw_query.as_deref().unwrap_or(""));
        let limit = kvp.get("limit").and_then(|s| s.parse::<u32>().ok());
        let offset = kvp.get("offset").and_then(|s| s.parse::<u32>().ok());
        let body = ogc::build_collections_json_paged(cfg, &rs.manifest, &base, limit, offset);
        metadata_json_response(&state, &headers, body)
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/tiles/collections/{collectionId}",
    tag = "tiles",
    params(
        ("collectionId" = String, Path, description = "Collection identifier (layer name)"),
    ),
    responses(
        (status = 200, description = "Collection metadata", body = mars_ogc_tiles::dto::collections::Collection),
        (status = 404, description = "Collection not found", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::tiles::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_tiles_collection(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_collection", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        match ogc::build_collection_json(cfg, &rs.manifest, &base, &collection_id) {
            Some(body) => metadata_json_response(&state, &headers, body),
            None => ogc_tiles_collection_not_found(&collection_id),
        }
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/tiles/collections/{collectionId}/queryables",
    tag = "tiles",
    params(
        ("collectionId" = String, Path, description = "Collection identifier (layer name)"),
    ),
    responses(
        (status = 200, description = "Queryable attributes (JSON Schema)", body = mars_ogc_tiles::dto::queryables::Queryables),
        (status = 404, description = "Collection not found", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::tiles::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_tiles_queryables(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_queryables", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        match ogc::build_queryables_json(cfg, &rs.manifest, &base, &collection_id) {
            Some(body) => metadata_json_response(&state, &headers, body),
            None => ogc_tiles_collection_not_found(&collection_id),
        }
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/tiles/collections/{collectionId}/map/tiles",
    tag = "tiles",
    params(
        ("collectionId" = String, Path, description = "Collection identifier"),
    ),
    responses(
        (status = 200, description = "Tilesets list", body = mars_ogc_tiles::dto::tilesets::TilesetsList),
        (status = 404, description = "Collection not found", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::tiles::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_tiles_tilesets(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_tilesets", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        match ogc::build_tilesets_json(cfg, &base, &collection_id) {
            Some(body) => metadata_json_response(&state, &headers, body),
            None => ogc_tiles_collection_not_found(&collection_id),
        }
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/tiles/collections/{collectionId}/map/tiles/{tileMatrixSetId}",
    tag = "tiles",
    params(
        ("collectionId" = String, Path, description = "Collection identifier"),
        ("tileMatrixSetId" = String, Path, description = "TileMatrixSet identifier"),
    ),
    responses(
        (status = 200, description = "Tileset metadata", body = mars_ogc_tiles::dto::tilesets::Tileset),
        (status = 404, description = "Collection or TMS not found", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::tiles::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_tiles_tileset(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path((collection_id, tms_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_tileset", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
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
        if !collection_visible(cfg, &collection_id) {
            return ogc_tiles_collection_not_found(&collection_id);
        }
        match ogc::build_tileset_json(cfg, &rs.manifest, &base, &collection_id, &tms_id) {
            Some(body) => metadata_json_response(&state, &headers, body),
            None => ogc_tiles_tms_not_found(&tms_id),
        }
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/tiles/collections/{collectionId}/styles/{styleId}/map/tiles",
    tag = "tiles",
    params(
        ("collectionId" = String, Path, description = "Collection identifier"),
        ("styleId" = String, Path, description = "Style identifier"),
    ),
    responses(
        (status = 200, description = "Styled tilesets list", body = mars_ogc_tiles::dto::tilesets::TilesetsList),
        (status = 404, description = "Collection or style not found", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::tiles::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_tiles_styled_tilesets(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path((collection_id, style_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_styled_tilesets", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        // collection existence before style, so each missing resource maps to
        // its own neutral 404 without leaking the other.
        if !collection_visible(cfg, &collection_id) {
            return ogc_tiles_collection_not_found(&collection_id);
        }
        if !style_visible(&state, cfg, &style_id) {
            return ogc_tiles_style_not_found(&style_id);
        }
        let base = public.url.join("/ogc/tiles");
        match ogc::build_styled_tilesets_json(cfg, &base, &collection_id, &style_id) {
            Some(body) => metadata_json_response(&state, &headers, body),
            None => ogc_tiles_collection_not_found(&collection_id),
        }
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/tiles/collections/{collectionId}/styles/{styleId}/map/tiles/{tileMatrixSetId}",
    tag = "tiles",
    params(
        ("collectionId" = String, Path, description = "Collection identifier"),
        ("styleId" = String, Path, description = "Style identifier"),
        ("tileMatrixSetId" = String, Path, description = "TileMatrixSet identifier"),
    ),
    responses(
        (status = 200, description = "Styled tileset metadata", body = mars_ogc_tiles::dto::tilesets::Tileset),
        (status = 404, description = "Collection, style, or TMS not found", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::tiles::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_tiles_styled_tileset(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path((collection_id, style_id, tms_id)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_styled_tileset", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        // collection existence first, then style, then tms - each missing
        // resource collapses to its own neutral 404 without leaking the others.
        if !collection_visible(cfg, &collection_id) {
            return ogc_tiles_collection_not_found(&collection_id);
        }
        if !style_visible(&state, cfg, &style_id) {
            return ogc_tiles_style_not_found(&style_id);
        }
        let base = public.url.join("/ogc/tiles");
        match ogc::build_styled_tileset_json(cfg, &rs.manifest, &base, &collection_id, &style_id, &tms_id) {
            Some(body) => metadata_json_response(&state, &headers, body),
            None => ogc_tiles_tms_not_found(&tms_id),
        }
    }
    .instrument(span)
    .await
}

/// A collection is reachable when its layer exists and permits the tiles
/// get-collection op. Absent and denied collapse to `false` so the 404 cannot
/// leak existence.
fn collection_visible(cfg: &mars_config::Config, collection_id: &str) -> bool {
    cfg.layers
        .iter()
        .find(|l| l.name.as_str() == collection_id)
        .is_some_and(|l| l.permits_op(mars_config::ServiceOp::OgcTilesGetCollection))
}

/// A style is reachable on the tiles surface only when it is declared in
/// config and exposed by the Styles allowlist. Absent and denied collapse to
/// the same `false` so the styled-tileset 404 cannot leak exposure.
fn style_visible(state: &AppState, cfg: &mars_config::Config, style_id: &str) -> bool {
    cfg.styles.contains_key(style_id) && state.ogc_styles_cfg.is_exposed(style_id)
}

#[utoipa::path(
    get,
    path = "/ogc/tiles/tileMatrixSets",
    tag = "tiles",
    responses(
        (status = 200, description = "TileMatrixSets catalog"),
        (status = 503, description = "Service not ready", body = crate::ogc::tiles::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_tiles_tilematrixsets(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_tilematrixsets", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        let body = ogc::build_tilematrixsets_json(cfg, &base);
        metadata_json_response(&state, &headers, body)
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/tiles/tileMatrixSets/{tileMatrixSetId}",
    tag = "tiles",
    params(
        ("tileMatrixSetId" = String, Path, description = "TileMatrixSet identifier"),
    ),
    responses(
        (status = 200, description = "TileMatrixSet 2.0 JSON", body = mars_ogc_tiles::dto::tilematrixsets::TileMatrixSetDoc),
        (status = 404, description = "TMS not found", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::tiles::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_tiles_tilematrixset(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(tms_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_tilematrixset", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_tiles_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_tiles_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/tiles");
        match ogc::build_tilematrixset_json(cfg, &base, &tms_id) {
            Some(body) => metadata_json_response(&state, &headers, body),
            None => ogc_tiles_tms_not_found(&tms_id),
        }
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/tiles/collections/{collectionId}/map/tiles/{tileMatrixSetId}/{tileMatrix}/{tileRow}/{tileCol}",
    tag = "tiles",
    params(
        ("collectionId" = String, Path, description = "Collection identifier"),
        ("tileMatrixSetId" = String, Path, description = "TileMatrixSet identifier"),
        ("tileMatrix" = String, Path, description = "TileMatrix (zoom level) identifier"),
        ("tileRow" = u32, Path, description = "Tile row index"),
        ("tileCol" = u32, Path, description = "Tile column index"),
        ("f" = Option<String>, Query, description = "Output format: extension (png/jpg/webp) or full MIME"),
    ),
    responses(
        (status = 200, description = "Rendered tile bytes", content_type = "image/png"),
        (status = 400, description = "Invalid parameter", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 403, description = "Operation not permitted", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 404, description = "Collection or TMS not found", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 406, description = "Unsupported media type", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::tiles::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_tiles_get_tile(
    State(state): State<AppState>,
    Path((collection_id, tms_id, z, row, col)): Path<(String, String, String, String, String)>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_get_tile", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let kvp = parse_kvp(raw_query.as_deref().unwrap_or(""));
        let parsed = match ogc::parse_get_tile_path(&collection_id, &tms_id, &z, &row, &col, &kvp) {
            Ok(p) => p,
            Err(e) => return ogc_tiles_error_response(&state.metrics, &e),
        };
        let row_u = parsed.tilerow;
        let col_u = parsed.tilecol;
        let resolved = match ogc::resolve_get_tile(parsed, &state.ogc_tiles_cfg) {
            Ok(r) => r,
            Err(e) => return ogc_tiles_error_response(&state.metrics, &e),
        };
        let plan = resolved.plan;
        let fmt = plan.format;
        // etag is request-deterministic: short-circuit before paying for render.
        let etag = tile_etag(
            &state,
            &collection_id,
            &tms_id,
            &z,
            row_u,
            col_u,
            fmt,
            &plan.overrides.dimensions,
        );
        let max_age = state.ogc_tiles_cfg.tile_cache_max_age_seconds;
        if if_none_match_hits(&headers, &etag) {
            return not_modified_response(&etag, max_age);
        }
        let mime = fmt.mime();
        match state.runtime.render(&plan).await {
            Ok(bytes) => {
                let mut h = HeaderMap::new();
                h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
                apply_validators(&mut h, &etag, max_age);
                (StatusCode::OK, h, bytes).into_response()
            }
            Err(e) => ogc_tiles_runtime_error_response(&e),
        }
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/tiles/collections/{collectionId}/map/tiles/{tileMatrixSetId}/{tileMatrix}/{tileRow}/{tileCol}/info",
    tag = "tiles",
    params(
        ("collectionId" = String, Path, description = "Collection identifier"),
        ("tileMatrixSetId" = String, Path, description = "TileMatrixSet identifier"),
        ("tileMatrix" = String, Path, description = "TileMatrix (zoom level) identifier"),
        ("tileRow" = u32, Path, description = "Tile row index"),
        ("tileCol" = u32, Path, description = "Tile column index"),
        ("i" = u32, Query, description = "Query point x within the tile (pixels, origin top-left)"),
        ("j" = u32, Query, description = "Query point y within the tile (pixels, origin top-left)"),
        ("f" = Option<String>, Query, description = "Info output format: json (default), html, text, or full MIME"),
        ("featureCount" = Option<u32>, Query, description = "Maximum feature hits to return (default 1)"),
    ),
    responses(
        (status = 200, description = "Feature info for the query point", content_type = "application/json"),
        (status = 400, description = "Invalid parameter", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 404, description = "Collection or TMS not found", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 406, description = "Unsupported info format", body = crate::ogc::tiles::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::tiles::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_tiles_get_feature_info(
    State(state): State<AppState>,
    Path((collection_id, tms_id, z, row, col)): Path<(String, String, String, String, String)>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_tiles_get_feature_info", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let kvp = parse_kvp(raw_query.as_deref().unwrap_or(""));
        let parsed = match ogc::parse_get_feature_info_path(&collection_id, &tms_id, &z, &row, &col, &kvp) {
            Ok(p) => p,
            Err(e) => return ogc_tiles_error_response(&state.metrics, &e),
        };
        let resolved = match ogc::resolve_get_feature_info(parsed, &state.ogc_tiles_cfg) {
            Ok(r) => r,
            Err(e) => return ogc_tiles_error_response(&state.metrics, &e),
        };
        let mime = resolved.info_format.mime();
        match state
            .runtime
            .get_feature_info(&resolved.plan, (resolved.i, resolved.j))
            .await
        {
            Ok(hits) => {
                let trimmed: Vec<_> = hits.into_iter().take(resolved.feature_count as usize).collect();
                let body = mars_wms::format_feature_info(
                    &trimmed,
                    info_format_to_wms(resolved.info_format),
                    &state.gfi_templates,
                );
                let mut h = HeaderMap::new();
                match HeaderValue::from_str(mime) {
                    Ok(v) => {
                        h.insert(header::CONTENT_TYPE, v);
                    }
                    Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, "bad mime").into_response(),
                }
                (StatusCode::OK, h, body).into_response()
            }
            Err(e) => ogc_tiles_runtime_error_response(&e),
        }
    }
    .instrument(span)
    .await
}

// the gfi response formatter is WMS-owned (`format_feature_info` + the
// per-layer template index); the tiles info sub-resource shares its output
// shape, so we cross to the WMS info-format enum here rather than duplicating
// template handling. `ogc::InfoFormat` is re-exported from `mars-wmts`.
fn info_format_to_wms(fmt: ogc::InfoFormat) -> mars_wms::InfoFormat {
    match fmt {
        ogc::InfoFormat::TextPlain => mars_wms::InfoFormat::TextPlain,
        ogc::InfoFormat::TextHtml => mars_wms::InfoFormat::TextHtml,
        ogc::InfoFormat::ApplicationJson => mars_wms::InfoFormat::ApplicationJson,
    }
}

/// Wrap a JSON metadata body in a 200 response with `application/json`,
/// strong ETag (hash of the body), and the metadata Cache-Control max-age
/// from cfg. Short-circuits to 304 when `If-None-Match` matches.
fn metadata_json_response(state: &AppState, headers: &HeaderMap, body: serde_json::Value) -> Response {
    let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"null".to_vec());
    let etag = metadata_etag(&bytes);
    let max_age = state.ogc_tiles_cfg.metadata_cache_max_age_seconds;
    if if_none_match_hits(headers, &etag) {
        return not_modified_response(&etag, max_age);
    }
    let mut resp = (StatusCode::OK, bytes).into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    apply_validators(h, &etag, max_age);
    resp
}

/// 503 short-circuit for every tiles route when `interfaces.ogc_tiles` is
/// `enabled: false`. Wire shape is shared with the other OGC API surfaces
/// via `crate::disabled::interface_disabled`.
fn disabled_response(state: &AppState) -> Option<Response> {
    (!state.ogc_tiles_cfg.enabled).then(|| crate::disabled::interface_disabled("ogc-tiles", "Tiles"))
}
