//! Axum handlers for the OGC API - Maps surface. Each handler hands off to
//! the pure builder / resolver in `mars-ogc-maps` and wraps the result in the
//! appropriate `application/json`, `application/vnd.oai.openapi+json` or
//! image response. Errors map to RFC 7807 `application/problem+json` via
//! `ogc::maps::errors`.

use axum::extract::{Extension, Path, Query, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use mars_ogc_maps as ogc;
use mars_ows_common::parse_kvp;
use mars_runtime::RuntimeError;
use serde::Deserialize;
use tracing::Instrument;

use crate::cache_support::{apply_validators, body_etag as metadata_etag, if_none_match_hits, not_modified_response};
use crate::middleware::{ResolvedPublicUrl, request_id};
use crate::ogc::maps::cache::map_etag;
use crate::ogc::maps::errors::{
    ogc_maps_collection_not_found, ogc_maps_error_response, ogc_maps_runtime_error_response,
};
use crate::state::AppState;

const OPENAPI_JSON: &str = "application/vnd.oai.openapi+json;version=3.0";

/// Optional `?f=` selector. The real parse path uses the full KVP via
/// `RawQuery`; this struct only exists so utoipa can document the marker
/// query param.
#[derive(Debug, Deserialize)]
pub struct OpenApiGetMapQuery {
    #[serde(default)]
    pub f: Option<String>,
}

/// Pagination knobs for the `/ogc/maps/collections` listing.
#[derive(Debug, Deserialize)]
pub struct CollectionsPageQuery {
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
}

/// 308 redirect from `/ogc/maps` to `/ogc/maps/`.
pub async fn handle_ogc_maps_landing_redirect() -> Redirect {
    Redirect::permanent("/ogc/maps/")
}

#[utoipa::path(
    get,
    path = "/ogc/maps/",
    tag = "maps",
    responses(
        (status = 200, description = "Landing page", body = mars_ogc_maps::dto::landing::LandingPage),
        (status = 503, description = "Service not ready", body = crate::ogc::maps::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_maps_landing(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_maps_landing", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_maps_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_maps_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/maps");
        let body = ogc::build_landing_json(cfg, &base);
        metadata_json_response(&state, &headers, body)
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/maps/conformance",
    tag = "maps",
    responses(
        (status = 200, description = "Conformance declaration", body = mars_ogc_maps::dto::conformance::ConformanceDeclaration),
    ),
)]
pub async fn handle_ogc_maps_conformance(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_maps_conformance", req_id = %req_id);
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
    path = "/ogc/maps/api",
    tag = "maps",
    responses(
        (status = 200, description = "OpenAPI 3.0 service description", content_type = "application/vnd.oai.openapi+json;version=3.0"),
    ),
)]
pub async fn handle_ogc_maps_openapi(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_maps_openapi", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let doc = <crate::openapi::OgcMapsApiDoc as utoipa::OpenApi>::openapi();
        let bytes = serde_json::to_vec(&doc).unwrap_or_else(|_| b"{}".to_vec());
        let etag = metadata_etag(&bytes);
        let max_age = state.ogc_maps_cfg.metadata_cache_max_age_seconds;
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
    path = "/ogc/maps/collections",
    tag = "maps",
    params(
        ("limit" = Option<u32>, Query, description = "Maximum number of collections per page (default 10, max 1000)"),
        ("offset" = Option<u32>, Query, description = "Number of collections to skip before the page starts (default 0)"),
    ),
    responses(
        (status = 200, description = "Collections list", body = mars_ogc_maps::dto::collections::Collections),
        (status = 503, description = "Service not ready", body = crate::ogc::maps::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_maps_collections(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Query(page): Query<CollectionsPageQuery>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_maps_collections", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_maps_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_maps_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/maps");
        let body =
            ogc::build_collections_json_paged(cfg, &state.ogc_maps_cfg, &rs.manifest, &base, page.limit, page.offset);
        metadata_json_response(&state, &headers, body)
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/maps/collections/{collectionId}",
    tag = "maps",
    params(
        ("collectionId" = String, Path, description = "Collection identifier (layer name)"),
    ),
    responses(
        (status = 200, description = "Collection metadata", body = mars_ogc_maps::dto::collections::Collection),
        (status = 404, description = "Collection not found", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::maps::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_maps_collection(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_maps_collection", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_maps_runtime_error_response(&RuntimeError::NotReady);
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(e) => return ogc_maps_runtime_error_response(&e),
        };
        let base = public.url.join("/ogc/maps");
        match ogc::build_collection_json(cfg, &state.ogc_maps_cfg, &rs.manifest, &collection_id, &base) {
            Some(body) => metadata_json_response(&state, &headers, body),
            None => ogc_maps_collection_not_found(&collection_id),
        }
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/maps/collections/{collectionId}/map",
    tag = "maps",
    params(
        ("collectionId" = String, Path, description = "Collection identifier"),
        ("bbox" = String, Query, description = "Bounding box `minx,miny,maxx,maxy` (axis order per CRS)"),
        ("bbox-crs" = Option<String>, Query, description = "CRS the bbox is in; defaults to `crs`"),
        ("crs" = Option<String>, Query, description = "Output CRS; defaults to OGC CRS84"),
        ("width" = u32, Query, description = "Output image width in pixels"),
        ("height" = u32, Query, description = "Output image height in pixels"),
        ("f" = Option<String>, Query, description = "Output format: extension (png/jpg/webp) or full MIME"),
        ("transparent" = Option<bool>, Query, description = "Transparent background (default false)"),
        ("bgcolor" = Option<String>, Query, description = "Background colour `0xRRGGBB`"),
    ),
    responses(
        (status = 200, description = "Rendered map bytes", content_type = "image/png"),
        (status = 400, description = "Invalid parameter", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 403, description = "Operation not permitted", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 404, description = "Collection not found", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 406, description = "Unsupported media type", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::maps::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_maps_get_map(
    State(state): State<AppState>,
    Path(collection_id): Path<String>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_maps_get_map", req_id = %req_id);
    async move {
        render_map(
            &state,
            &headers,
            CollectionsSource::Path(collection_id.as_str()),
            None,
            raw_query.as_deref(),
        )
        .await
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/maps/collections/{collectionId}/styles/{styleId}/map",
    tag = "maps",
    params(
        ("collectionId" = String, Path, description = "Collection identifier"),
        ("styleId" = String, Path, description = "Style identifier"),
        ("bbox" = String, Query, description = "Bounding box `minx,miny,maxx,maxy` (axis order per CRS)"),
        ("bbox-crs" = Option<String>, Query, description = "CRS the bbox is in; defaults to `crs`"),
        ("crs" = Option<String>, Query, description = "Output CRS; defaults to OGC CRS84"),
        ("width" = u32, Query, description = "Output image width in pixels"),
        ("height" = u32, Query, description = "Output image height in pixels"),
        ("f" = Option<String>, Query, description = "Output format: extension (png/jpg/webp) or full MIME"),
        ("transparent" = Option<bool>, Query, description = "Transparent background (default false)"),
        ("bgcolor" = Option<String>, Query, description = "Background colour `0xRRGGBB`"),
    ),
    responses(
        (status = 200, description = "Rendered map bytes", content_type = "image/png"),
        (status = 400, description = "Invalid parameter", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 403, description = "Operation not permitted", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 404, description = "Collection or style not found", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 406, description = "Unsupported media type", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::maps::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_maps_get_map_styled(
    State(state): State<AppState>,
    Path((collection_id, style_id)): Path<(String, String)>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_maps_get_map_styled", req_id = %req_id);
    async move {
        render_map(
            &state,
            &headers,
            CollectionsSource::Path(collection_id.as_str()),
            Some(style_id.as_str()),
            raw_query.as_deref(),
        )
        .await
    }
    .instrument(span)
    .await
}

#[utoipa::path(
    get,
    path = "/ogc/maps/map",
    tag = "maps",
    params(
        ("collections" = String, Query, description = "Comma-separated collection ids in z-order (drawing order: last on top)"),
        ("bbox" = String, Query, description = "Bounding box `minx,miny,maxx,maxy` (axis order per CRS)"),
        ("bbox-crs" = Option<String>, Query, description = "CRS the bbox is in; defaults to `crs`"),
        ("crs" = Option<String>, Query, description = "Output CRS; defaults to OGC CRS84"),
        ("width" = u32, Query, description = "Output image width in pixels"),
        ("height" = u32, Query, description = "Output image height in pixels"),
        ("f" = Option<String>, Query, description = "Output format: extension (png/jpg/webp) or full MIME"),
        ("transparent" = Option<bool>, Query, description = "Transparent background (default false)"),
        ("bgcolor" = Option<String>, Query, description = "Background colour `0xRRGGBB`"),
    ),
    responses(
        (status = 200, description = "Rendered dataset map bytes", content_type = "image/png"),
        (status = 400, description = "Invalid parameter / too many collections", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 404, description = "Collection not found", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 406, description = "Unsupported media type", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::maps::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_maps_dataset_get_map(
    State(state): State<AppState>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_maps_dataset_get_map", req_id = %req_id);
    async move { render_map(&state, &headers, CollectionsSource::Kvp, None, raw_query.as_deref()).await }
        .instrument(span)
        .await
}

#[utoipa::path(
    get,
    path = "/ogc/maps/styles/{styleId}/map",
    tag = "maps",
    params(
        ("styleId" = String, Path, description = "Style identifier applied uniformly to every collection in `collections=`"),
        ("collections" = String, Query, description = "Comma-separated collection ids in z-order"),
        ("bbox" = String, Query, description = "Bounding box `minx,miny,maxx,maxy` (axis order per CRS)"),
        ("bbox-crs" = Option<String>, Query, description = "CRS the bbox is in; defaults to `crs`"),
        ("crs" = Option<String>, Query, description = "Output CRS; defaults to OGC CRS84"),
        ("width" = u32, Query, description = "Output image width in pixels"),
        ("height" = u32, Query, description = "Output image height in pixels"),
        ("f" = Option<String>, Query, description = "Output format: extension (png/jpg/webp) or full MIME"),
        ("transparent" = Option<bool>, Query, description = "Transparent background (default false)"),
        ("bgcolor" = Option<String>, Query, description = "Background colour `0xRRGGBB`"),
    ),
    responses(
        (status = 200, description = "Rendered dataset map bytes", content_type = "image/png"),
        (status = 400, description = "Invalid parameter / too many collections", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 404, description = "Collection or style not found", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 406, description = "Unsupported media type", body = crate::ogc::maps::errors::ProblemDetails),
        (status = 503, description = "Service not ready", body = crate::ogc::maps::errors::ProblemDetails),
    ),
)]
pub async fn handle_ogc_maps_dataset_get_map_styled(
    State(state): State<AppState>,
    Path(style_id): Path<String>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_maps_dataset_get_map_styled", req_id = %req_id);
    async move {
        render_map(
            &state,
            &headers,
            CollectionsSource::Kvp,
            Some(style_id.as_str()),
            raw_query.as_deref(),
        )
        .await
    }
    .instrument(span)
    .await
}

/// Where the collection list originates: from a single URL path segment
/// (`/collections/{id}/map`) or from the dataset-level `?collections=` query
/// (`/map?collections=a,b,c`). Keeps the shared render path single-flavour
/// while the two URL shapes remain distinct routes.
enum CollectionsSource<'a> {
    Path(&'a str),
    Kvp,
}

/// Shared render path for the per-collection and dataset-level URL variants.
/// Parses, resolves, short-circuits on 304, calls the runtime, and writes
/// the image bytes with the appropriate MIME + validators.
async fn render_map(
    state: &AppState,
    headers: &HeaderMap,
    source: CollectionsSource<'_>,
    style_id: Option<&str>,
    raw_query: Option<&str>,
) -> Response {
    if let Some(r) = disabled_response(state) {
        return r;
    }
    let kvp = parse_kvp(raw_query.unwrap_or(""));
    // resolve the collection list before delegating to the pure parser.
    let owned: Vec<String> = match source {
        CollectionsSource::Path(id) => vec![id.to_owned()],
        CollectionsSource::Kvp => match ogc::parse_collections_kvp(&kvp) {
            Ok(v) => v,
            Err(e) => return ogc_maps_error_response(&state.metrics, &e),
        },
    };
    let collection_refs: Vec<&str> = owned.iter().map(String::as_str).collect();
    let parsed = match ogc::parse_get_map(&collection_refs, style_id, &kvp) {
        Ok(p) => p,
        Err(e) => return ogc_maps_error_response(&state.metrics, &e),
    };
    let Some(rs) = state.runtime.current_state() else {
        return ogc_maps_runtime_error_response(&RuntimeError::NotReady);
    };
    let cfg = match rs.config_or_err() {
        Ok(c) => c,
        Err(e) => return ogc_maps_runtime_error_response(&e),
    };
    // copy the fields we need post-resolve before parsed is moved.
    let bbox_crs_str = parsed.bbox_crs.clone().or_else(|| parsed.crs.clone());
    let transparent = parsed.transparent;
    let bgcolor = parsed.bgcolor;
    let resolved = match ogc::resolve_get_map(parsed, &state.ogc_maps_cfg, cfg) {
        Ok(r) => r,
        Err(e) => return ogc_maps_error_response(&state.metrics, &e),
    };
    let plan = resolved.plan;
    let fmt = plan.format;
    let bbox_crs_effective = bbox_crs_str.unwrap_or_else(|| plan.crs.as_str().to_owned());
    let etag = map_etag(
        state,
        &collection_refs,
        style_id,
        plan.bbox,
        &plan.crs,
        &bbox_crs_effective,
        plan.width,
        plan.height,
        fmt,
        transparent,
        bgcolor,
        &plan.overrides.dimensions,
    );
    let max_age = state.ogc_maps_cfg.map_cache_max_age_seconds;
    if if_none_match_hits(headers, &etag) {
        return not_modified_response(&etag, max_age);
    }
    match state.runtime.render(&plan).await {
        Ok(bytes) => {
            let mut h = HeaderMap::new();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static(fmt.mime()));
            apply_validators(&mut h, &etag, max_age);
            (StatusCode::OK, h, bytes).into_response()
        }
        Err(e) => ogc_maps_runtime_error_response(&e),
    }
}

fn metadata_json_response(state: &AppState, headers: &HeaderMap, body: serde_json::Value) -> Response {
    let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"null".to_vec());
    let etag = metadata_etag(&bytes);
    let max_age = state.ogc_maps_cfg.metadata_cache_max_age_seconds;
    if if_none_match_hits(headers, &etag) {
        return not_modified_response(&etag, max_age);
    }
    let mut resp = (StatusCode::OK, bytes).into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    apply_validators(h, &etag, max_age);
    resp
}

/// 503 short-circuit for every maps route when `interfaces.ogc_maps` is
/// absent or `enabled: false`. Wire shape is shared with the other OGC API
/// surfaces via `crate::disabled::interface_disabled`.
fn disabled_response(state: &AppState) -> Option<Response> {
    (!state.ogc_maps_cfg.enabled).then(|| crate::disabled::interface_disabled("ogc-maps", "Maps"))
}

/// Unused but referenced by utoipa surface; keeps the type accessible if a
/// future caller wants a typed Query extractor on the styled handler.
#[allow(dead_code)]
fn _typed_query_marker(_: Query<OpenApiGetMapQuery>) {}
