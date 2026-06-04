//! OGC API - Features 1.0 handlers. Each handler hands off to the pure
//! builder / resolver in `mars-ogc-features`, then frames the response with
//! the right MIME (GeoJSON, GML 3.2, HTML, problem+json) and applies
//! ETag + Cache-Control validators.
//!
//! Items + Item are the read paths that touch the live `FeatureSource`;
//! the POST/PUT/PATCH/DELETE handlers drive the Part 4 `FeatureWriteSource`.
//! Metadata endpoints render straight from `Config` + `Manifest`.
//!
//! Freshness: a Part 4 write lands in the source DB and is durable on a 2xx,
//! but it is NOT reflected in rendered tiles/maps - or even in the read items
//! responses above - until the next compiler pass materialises a fresh
//! artifact. See [`mars_features::FeatureWriteSource`] for the contract.

use axum::body::Bytes;
use axum::extract::{Extension, Path, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use mars_config::{BindingKind, Config};
use mars_features::RowBytes;
use mars_ogc_features as ogc;
use mars_ogc_features::WriteOp;
use mars_runtime::RuntimeError;
use mars_types::{CrsCode, FeatureIdKind, LayerId, Manifest};
use tracing::Instrument;

use crate::middleware::{ResolvedPublicUrl, request_id};
use crate::ogc::features::cache::{apply_validators, body_etag, if_none_match_hits, not_modified_response};
use crate::ogc::features::errors::{
    feature_error_response, ogc_features_collection_not_found, ogc_features_error_response,
    ogc_features_feature_not_found, ogc_features_service_unavailable,
};
use crate::state::AppState;
use crate::wfs::handlers::{reproject_rows, resolve_port_binding};

/// 308 redirect from `/ogc/features` to `/ogc/features/`.
pub async fn handle_ogc_features_landing_redirect() -> Redirect {
    Redirect::permanent("/ogc/features/")
}

pub async fn handle_ogc_features_landing(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_features_landing", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_features_service_unavailable("service not ready");
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(_) => return ogc_features_service_unavailable("service not ready"),
        };
        let base = public.url.join("/ogc/features");
        let body = ogc::build_landing_json(cfg, &state.ogc_features_cfg, &base);
        metadata_json_response(
            &state,
            &headers,
            body,
            state.ogc_features_cfg.metadata_cache_max_age_seconds,
        )
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_features_conformance(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_features_conformance", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_features_service_unavailable("service not ready");
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(_) => return ogc_features_service_unavailable("service not ready"),
        };
        let body = ogc::build_conformance_json(cfg, &state.ogc_features_cfg);
        metadata_json_response(
            &state,
            &headers,
            body,
            state.ogc_features_cfg.metadata_cache_max_age_seconds,
        )
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_features_collections(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_features_collections", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_features_service_unavailable("service not ready");
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(_) => return ogc_features_service_unavailable("service not ready"),
        };
        let base = public.url.join("/ogc/features");
        let body = ogc::build_collections_json(cfg, &state.ogc_features_cfg, &rs.manifest, &base);
        metadata_json_response(
            &state,
            &headers,
            body,
            state.ogc_features_cfg.metadata_cache_max_age_seconds,
        )
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_features_collection(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_features_collection", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_features_service_unavailable("service not ready");
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(_) => return ogc_features_service_unavailable("service not ready"),
        };
        let base = public.url.join("/ogc/features");
        match ogc::build_collection_json(cfg, &state.ogc_features_cfg, &rs.manifest, &base, &collection_id) {
            Some(body) => metadata_json_response(
                &state,
                &headers,
                body,
                state.ogc_features_cfg.metadata_cache_max_age_seconds,
            ),
            None => ogc_features_collection_not_found(&collection_id),
        }
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_features_queryables(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_features_queryables", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_features_service_unavailable("service not ready");
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(_) => return ogc_features_service_unavailable("service not ready"),
        };
        let base = public.url.join("/ogc/features");
        match ogc::build_queryables_json(cfg, &rs.manifest, &base, &collection_id) {
            Some(body) => metadata_json_response(
                &state,
                &headers,
                body,
                state.ogc_features_cfg.metadata_cache_max_age_seconds,
            ),
            None => ogc_features_collection_not_found(&collection_id),
        }
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_features_schema(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_features_schema", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let Some(rs) = state.runtime.current_state() else {
            return ogc_features_service_unavailable("service not ready");
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(_) => return ogc_features_service_unavailable("service not ready"),
        };
        let base = public.url.join("/ogc/features");
        match ogc::build_schema_json(cfg, &rs.manifest, &base, &collection_id) {
            Some(body) => metadata_json_response(
                &state,
                &headers,
                body,
                state.ogc_features_cfg.metadata_cache_max_age_seconds,
            ),
            None => ogc_features_collection_not_found(&collection_id),
        }
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_features_items(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(collection_id): Path<String>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_features_items", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let raw = raw_query.unwrap_or_default();
        let path = match ogc::parse_items_path(&collection_id) {
            Ok(p) => p,
            Err(e) => return ogc_features_error_response(&state.metrics, &e),
        };
        let query = match ogc::parse_items_query(&raw) {
            Ok(q) => q,
            Err(e) => return ogc_features_error_response(&state.metrics, &e),
        };
        let Some(rs) = state.runtime.current_state() else {
            return ogc_features_service_unavailable("service not ready");
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(_) => return ogc_features_service_unavailable("service not ready"),
        };
        let base = public.url.join("/ogc/features");
        let resolved = match ogc::resolve_items(&path, query, cfg, &state.ogc_features_cfg, &base) {
            Ok(r) => r,
            Err(e) => return ogc_features_error_response(&state.metrics, &e),
        };

        let Some(feature_source) = state.feature_source.as_ref() else {
            return ogc_features_service_unavailable("features endpoint not enabled");
        };

        let (binding, native_crs) = match resolve_port_binding(cfg, &resolved.layer) {
            Ok(b) => b,
            Err(_) => return ogc_features_collection_not_found(&collection_id),
        };

        let started = std::time::Instant::now();
        let mut page = match feature_source.query_items(&binding, &resolved.query).await {
            Ok(p) => p,
            Err(e) => {
                tracing::error!(error = %e, "ogc_features query_items failed");
                return feature_error_response(&state.metrics, &e);
            }
        };
        let _query_duration = started.elapsed();

        // numberMatched is opt-in: extra COUNT(*) round-trip per request
        if state.ogc_features_cfg.count_matched {
            match feature_source.count_matched(&binding, &resolved.query.filter).await {
                Ok(total) => page.matched_total = total,
                Err(e) => tracing::warn!(error = %e, "ogc_features count_matched failed; omitting numberMatched"),
            }
        }

        let rows = match reproject_rows(page.rows, &native_crs, &resolved.query.crs_out) {
            Ok(r) => r,
            Err(detail) => {
                tracing::error!(detail, "ogc_features reproject failed");
                return ogc_features_error_response(
                    &state.metrics,
                    &ogc::OgcFeaturesError::NotImplemented {
                        what: format!("reproject: {detail}"),
                    },
                );
            }
        };

        match resolved.format {
            ogc::parse::FeaturesOutputFormat::GeoJson => emit_items_geojson(
                &state,
                &headers,
                rows,
                page.matched_total,
                &resolved.query.crs_out,
                &resolved.links,
            ),
            ogc::parse::FeaturesOutputFormat::Gml32 => {
                let type_name = mars_wfs::namespace::qualified_name(cfg, &resolved.layer);
                emit_items_gml32(
                    &state,
                    &headers,
                    &type_name,
                    ns_pair(cfg),
                    rows,
                    page.matched_total,
                    &resolved.query.crs_out,
                )
            }
            ogc::parse::FeaturesOutputFormat::Html => {
                let body = ogc::html::render_items_html(&base, &collection_id, &rows);
                html_response(&state, &headers, body)
            }
        }
    }
    .instrument(span)
    .await
}

pub async fn handle_ogc_features_item(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path((collection_id, feature_id)): Path<(String, String)>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_features_item", req_id = %req_id);
    async move {
        if let Some(r) = disabled_response(&state) {
            return r;
        }
        let raw = raw_query.unwrap_or_default();
        let path = match ogc::parse_item_path(&collection_id, &feature_id) {
            Ok(p) => p,
            Err(e) => return ogc_features_error_response(&state.metrics, &e),
        };
        let query = match ogc::parse_items_query(&raw) {
            Ok(q) => q,
            Err(e) => return ogc_features_error_response(&state.metrics, &e),
        };
        let Some(rs) = state.runtime.current_state() else {
            return ogc_features_service_unavailable("service not ready");
        };
        let cfg = match rs.config_or_err() {
            Ok(c) => c,
            Err(_) => return ogc_features_service_unavailable("service not ready"),
        };
        let resolved = match ogc::resolve_item(&path, query.format, cfg, &state.ogc_features_cfg) {
            Ok(r) => r,
            Err(e) => return ogc_features_error_response(&state.metrics, &e),
        };

        let Some(feature_source) = state.feature_source.as_ref() else {
            return ogc_features_service_unavailable("features endpoint not enabled");
        };

        let (binding, native_crs) = match resolve_port_binding(cfg, &resolved.layer) {
            Ok(b) => b,
            Err(_) => return ogc_features_collection_not_found(&collection_id),
        };

        let kind = layer_feature_id_kind(cfg, &rs.manifest, &resolved.layer);
        let id_fid = match ogc::parse_feature_id(&resolved.feature_id, kind, &collection_id) {
            Ok(fid) => fid,
            Err(e) => return ogc_features_error_response(&state.metrics, &e),
        };

        let row = match feature_source.get_item(&binding, &id_fid).await {
            Ok(Some(r)) => r,
            Ok(None) => return ogc_features_feature_not_found(&collection_id, &feature_id),
            Err(e) => {
                tracing::error!(error = %e, "ogc_features get_item failed");
                return feature_error_response(&state.metrics, &e);
            }
        };

        let crs_out = query.crs.clone().unwrap_or_else(|| native_crs.clone());
        let rows = match reproject_rows(vec![row], &native_crs, &crs_out) {
            Ok(r) => r,
            Err(detail) => {
                tracing::error!(detail, "ogc_features reproject failed");
                return ogc_features_error_response(
                    &state.metrics,
                    &ogc::OgcFeaturesError::NotImplemented {
                        what: format!("reproject: {detail}"),
                    },
                );
            }
        };
        let row = match rows.into_iter().next() {
            Some(r) => r,
            None => return ogc_features_feature_not_found(&collection_id, &feature_id),
        };

        // resolve format the same way items does so f=html / accept negotiation
        // stays consistent.
        let base = public.url.join("/ogc/features");
        match resolved.format {
            ogc::parse::FeaturesOutputFormat::GeoJson => emit_single_feature_geojson(&state, &headers, &row),
            ogc::parse::FeaturesOutputFormat::Gml32 => {
                let type_name = mars_wfs::namespace::qualified_name(cfg, &resolved.layer);
                emit_single_feature_gml32(&state, &headers, &type_name, ns_pair(cfg), &row, &crs_out)
            }
            ogc::parse::FeaturesOutputFormat::Html => {
                let body = ogc::html::render_items_html(&base, &collection_id, &[row]);
                html_response(&state, &headers, body)
            }
        }
    }
    .instrument(span)
    .await
}

// ----- Part 4 write handlers -----

/// `POST /collections/{id}/items` - create a feature. 201 + `Location` on
/// success. The created feature lands in the source DB and is not visible in
/// rendered output until the next compile.
pub async fn handle_ogc_features_create_item(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    Path(collection_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_features_create_item", req_id = %req_id);
    async move {
        let prepared = match prepare_write(&state, &collection_id, WriteOp::Create) {
            Ok(p) => p,
            Err(r) => return *r,
        };
        let WritePrep {
            write_source, binding, ..
        } = prepared;

        let allowed = allowed_props(&binding);
        let (write, _id) = match ogc::decode_feature_write(&body, &allowed, true) {
            Ok(w) => w,
            Err(e) => return ogc_features_error_response(&state.metrics, &e),
        };

        match write_source.create_feature(&binding, &write).await {
            Ok(new_id) => {
                let location = public
                    .url
                    .join(&format!("/ogc/features/collections/{collection_id}/items/{new_id}"));
                created_response(location.as_str(), &new_id.to_string())
            }
            Err(e) => {
                tracing::error!(error = %e, "ogc_features create_feature failed");
                feature_error_response(&state.metrics, &e)
            }
        }
    }
    .instrument(span)
    .await
}

/// `PUT /collections/{id}/items/{featureId}` - full replacement. 204 on
/// success, 404 when the feature is absent.
pub async fn handle_ogc_features_replace_item(
    State(state): State<AppState>,
    Path((collection_id, feature_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_features_replace_item", req_id = %req_id);
    async move {
        let prepared = match prepare_write(&state, &collection_id, WriteOp::Replace) {
            Ok(p) => p,
            Err(r) => return *r,
        };
        let fid = match parse_path_feature_id(&state, &prepared, &collection_id, &feature_id) {
            Ok(f) => f,
            Err(r) => return *r,
        };
        let allowed = allowed_props(&prepared.binding);
        let (write, _id) = match ogc::decode_feature_write(&body, &allowed, true) {
            Ok(w) => w,
            Err(e) => return ogc_features_error_response(&state.metrics, &e),
        };

        match prepared
            .write_source
            .replace_feature(&prepared.binding, &fid, &write)
            .await
        {
            Ok(true) => StatusCode::NO_CONTENT.into_response(),
            Ok(false) => ogc_features_feature_not_found(&collection_id, &feature_id),
            Err(e) => {
                tracing::error!(error = %e, "ogc_features replace_feature failed");
                feature_error_response(&state.metrics, &e)
            }
        }
    }
    .instrument(span)
    .await
}

/// `PATCH /collections/{id}/items/{featureId}` - partial update. 204 on
/// success, 404 when the feature is absent.
pub async fn handle_ogc_features_update_item(
    State(state): State<AppState>,
    Path((collection_id, feature_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_features_update_item", req_id = %req_id);
    async move {
        let prepared = match prepare_write(&state, &collection_id, WriteOp::Update) {
            Ok(p) => p,
            Err(r) => return *r,
        };
        let fid = match parse_path_feature_id(&state, &prepared, &collection_id, &feature_id) {
            Ok(f) => f,
            Err(r) => return *r,
        };
        let allowed = allowed_props(&prepared.binding);
        // PATCH: geometry optional.
        let (write, _id) = match ogc::decode_feature_write(&body, &allowed, false) {
            Ok(w) => w,
            Err(e) => return ogc_features_error_response(&state.metrics, &e),
        };

        match prepared
            .write_source
            .update_feature(&prepared.binding, &fid, &write)
            .await
        {
            Ok(true) => StatusCode::NO_CONTENT.into_response(),
            Ok(false) => ogc_features_feature_not_found(&collection_id, &feature_id),
            Err(e) => {
                tracing::error!(error = %e, "ogc_features update_feature failed");
                feature_error_response(&state.metrics, &e)
            }
        }
    }
    .instrument(span)
    .await
}

/// `DELETE /collections/{id}/items/{featureId}`. 204 on success, 404 when
/// the feature is absent.
pub async fn handle_ogc_features_delete_item(
    State(state): State<AppState>,
    Path((collection_id, feature_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("ogc_features_delete_item", req_id = %req_id);
    async move {
        let prepared = match prepare_write(&state, &collection_id, WriteOp::Delete) {
            Ok(p) => p,
            Err(r) => return *r,
        };
        let fid = match parse_path_feature_id(&state, &prepared, &collection_id, &feature_id) {
            Ok(f) => f,
            Err(r) => return *r,
        };

        match prepared.write_source.delete_feature(&prepared.binding, &fid).await {
            Ok(true) => StatusCode::NO_CONTENT.into_response(),
            Ok(false) => ogc_features_feature_not_found(&collection_id, &feature_id),
            Err(e) => {
                tracing::error!(error = %e, "ogc_features delete_feature failed");
                feature_error_response(&state.metrics, &e)
            }
        }
    }
    .instrument(span)
    .await
}

/// Shared per-request write context: the resolved binding + native CRS, the
/// write adapter, and the layer id. Built by [`prepare_write`].
struct WritePrep {
    write_source: std::sync::Arc<dyn mars_features::FeatureWriteSource>,
    binding: mars_features::SourceBinding,
    layer: LayerId,
}

/// Boot + gate + resolve the common write prefix shared by all four handlers:
/// disabled short-circuit, runtime readiness, op gating (default deny),
/// presence of a write adapter, and binding construction. On any failure the
/// matching `Response` is returned in `Err`.
fn prepare_write(state: &AppState, collection_id: &str, op: WriteOp) -> Result<WritePrep, Box<Response>> {
    if let Some(r) = disabled_response(state) {
        return Err(Box::new(r));
    }
    let Some(rs) = state.runtime.current_state() else {
        return Err(Box::new(ogc_features_service_unavailable("service not ready")));
    };
    let cfg = match rs.config_or_err() {
        Ok(c) => c,
        Err(_) => return Err(Box::new(ogc_features_service_unavailable("service not ready"))),
    };
    let resolved = ogc::resolve_write(collection_id, op, cfg)
        .map_err(|e| Box::new(ogc_features_error_response(&state.metrics, &e)))?;

    // a writable, gated collection still needs a wired write adapter. absent
    // one, the collection is read-only - surface a typed error, never a panic.
    let Some(write_source) = state.feature_write_source.clone() else {
        return Err(Box::new(ogc_features_error_response(
            &state.metrics,
            &ogc::OgcFeaturesError::NotImplemented {
                what: "feature write backend not configured".into(),
            },
        )));
    };

    let (binding, _native_crs) = resolve_port_binding(cfg, &resolved.layer)
        .map_err(|_| Box::new(ogc_features_collection_not_found(collection_id)))?;
    Ok(WritePrep {
        write_source,
        binding,
        layer: resolved.layer,
    })
}

/// Parse the path feature-id against the layer's advertised id kind, reusing
/// the same resolver the read item handler uses so kinds stay consistent.
fn parse_path_feature_id(
    state: &AppState,
    prepared: &WritePrep,
    collection_id: &str,
    feature_id: &str,
) -> Result<mars_features::FeatureId, Box<Response>> {
    let Some(rs) = state.runtime.current_state() else {
        return Err(Box::new(ogc_features_service_unavailable("service not ready")));
    };
    let cfg = match rs.config_or_err() {
        Ok(c) => c,
        Err(_) => return Err(Box::new(ogc_features_service_unavailable("service not ready"))),
    };
    let kind = layer_feature_id_kind(cfg, &rs.manifest, &prepared.layer);
    ogc::parse_feature_id(feature_id, kind, collection_id)
        .map_err(|e| Box::new(ogc_features_error_response(&state.metrics, &e)))
}

/// Allowlist of writable property names = the binding's projected attributes.
/// The id field is set on create/replace via the path or body id, not as a
/// property, so it is intentionally excluded here.
fn allowed_props(binding: &mars_features::SourceBinding) -> Vec<String> {
    binding.attribute_names().map(str::to_owned).collect()
}

/// 201 Created with `Location` and a tiny JSON echo of the new id.
fn created_response(location: &str, new_id: &str) -> Response {
    let body = serde_json::json!({ "id": new_id });
    let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
    let mut resp = (StatusCode::CREATED, bytes).into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if let Ok(v) = HeaderValue::from_str(location) {
        h.insert(header::LOCATION, v);
    }
    resp
}

// ----- emit helpers -----

fn emit_items_geojson(
    state: &AppState,
    headers: &HeaderMap,
    rows: Vec<RowBytes>,
    total: Option<u64>,
    crs_out: &CrsCode,
    links: &[mars_ogc_features::dto::links::Link],
) -> Response {
    let mut buf = Vec::with_capacity(rows.len() * 256);
    if let Err(e) =
        mars_ogc_features::encode::geojson::write_feature_collection_geojson(&mut buf, rows, total, crs_out, links)
    {
        tracing::error!(error = %e, "ogc_features geojson encode failed");
        return (StatusCode::INTERNAL_SERVER_ERROR, "encode failed").into_response();
    }
    body_response(
        state,
        headers,
        buf,
        mars_ogc_common::media::MEDIA_GEOJSON,
        state.ogc_features_cfg.items_cache_max_age_seconds,
    )
}

fn emit_items_gml32(
    state: &AppState,
    headers: &HeaderMap,
    type_name: &str,
    namespace: Option<(&str, &str)>,
    rows: Vec<RowBytes>,
    total: Option<u64>,
    crs_out: &CrsCode,
) -> Response {
    let mut buf = Vec::with_capacity(rows.len() * 256);
    if let Err(e) = mars_ogc_features::encode::gml32::write_feature_collection_gml32(
        &mut buf, type_name, namespace, rows, total, crs_out,
    ) {
        tracing::error!(error = %e, "ogc_features gml encode failed");
        return (StatusCode::INTERNAL_SERVER_ERROR, "encode failed").into_response();
    }
    body_response(
        state,
        headers,
        buf,
        mars_ogc_common::media::MEDIA_GML32,
        state.ogc_features_cfg.items_cache_max_age_seconds,
    )
}

fn emit_single_feature_geojson(state: &AppState, headers: &HeaderMap, row: &RowBytes) -> Response {
    let mut buf: Vec<u8> = Vec::with_capacity(512);
    if let Err(e) = mars_ogc_features::encode::geojson::write_feature(&mut buf, row) {
        tracing::error!(error = %e, "ogc_features single-feature geojson encode failed");
        return (StatusCode::INTERNAL_SERVER_ERROR, "encode failed").into_response();
    }
    body_response(
        state,
        headers,
        buf,
        mars_ogc_common::media::MEDIA_GEOJSON,
        state.ogc_features_cfg.items_cache_max_age_seconds,
    )
}

fn emit_single_feature_gml32(
    state: &AppState,
    headers: &HeaderMap,
    type_name: &str,
    namespace: Option<(&str, &str)>,
    row: &RowBytes,
    crs_out: &CrsCode,
) -> Response {
    let mut buf: Vec<u8> = Vec::with_capacity(512);
    if let Err(e) = mars_wfs::encode::gml32::write_feature(&mut buf, type_name, namespace, row, crs_out) {
        tracing::error!(error = %e, "ogc_features single-feature gml encode failed");
        return (StatusCode::INTERNAL_SERVER_ERROR, "encode failed").into_response();
    }
    body_response(
        state,
        headers,
        buf,
        mars_ogc_common::media::MEDIA_GML32,
        state.ogc_features_cfg.items_cache_max_age_seconds,
    )
}

fn metadata_json_response(state: &AppState, headers: &HeaderMap, body: serde_json::Value, max_age: u32) -> Response {
    let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"null".to_vec());
    body_response(state, headers, bytes, "application/json", max_age)
}

fn html_response(state: &AppState, headers: &HeaderMap, body: String) -> Response {
    body_response(
        state,
        headers,
        body.into_bytes(),
        mars_ogc_common::media::MEDIA_HTML,
        state.ogc_features_cfg.items_cache_max_age_seconds,
    )
}

/// Frame a response body with strong body-hash ETag, content-type, and
/// Cache-Control; short-circuit 304 on If-None-Match.
fn body_response(state: &AppState, headers: &HeaderMap, body: Vec<u8>, mime: &str, max_age: u32) -> Response {
    let _ = state; // reserved for metric / observability hooks
    let etag = body_etag(&body);
    if if_none_match_hits(headers, &etag) {
        return not_modified_response(&etag, max_age);
    }
    let mut resp = (StatusCode::OK, body).into_response();
    let h = resp.headers_mut();
    if let Ok(v) = HeaderValue::from_str(mime) {
        h.insert(header::CONTENT_TYPE, v);
    }
    apply_validators(h, &etag, max_age);
    resp
}

// helper used by tests + future GFI parity if needed.
#[allow(dead_code)]
pub(crate) fn rt_err_label(e: &RuntimeError) -> &'static str {
    match e {
        RuntimeError::NotReady => "not_ready",
        _ => "other",
    }
}

/// 503 short-circuit for every features route when `interfaces.ogc_features`
/// is `enabled: false`. Wire shape is shared with the other OGC API surfaces
/// via `crate::disabled::interface_disabled`.
fn disabled_response(state: &AppState) -> Option<Response> {
    (!state.ogc_features_cfg.enabled).then(|| crate::disabled::interface_disabled("ogc-features", "Features"))
}

/// xmlns prefix/uri pair for the wfs default namespace, threaded into the
/// gml encoder so qualified feature elements resolve. JSON paths do not call
/// this - geojson has no namespaces.
fn ns_pair(cfg: &Config) -> Option<(&str, &str)> {
    cfg.interfaces
        .wfs
        .default_namespace
        .as_ref()
        .map(|n| (n.prefix.as_str(), n.uri.as_str()))
}

/// Look up the `FeatureIdKind` advertised by the layer's first binding.
/// Falls back to `I64` when the layer carries no postgis binding or the
/// manifest hasn't observed this binding yet (empty manifests in tests,
/// cold-start before the first publish). Matches the compiler's binding-id
/// derivation: for postgis-table the manifest stores `from` verbatim under
/// `BindingMetadata.source_table`; sql / vectorfile bindings hash to their
/// own derived locator and won't match here, which is fine - those adapters
/// stay on the i64 default until a real introspection path lands.
fn layer_feature_id_kind(cfg: &Config, manifest: &Manifest, layer: &LayerId) -> FeatureIdKind {
    let Some(layer) = cfg.layers.iter().find(|l| &l.name == layer) else {
        return FeatureIdKind::I64;
    };
    let Some(binding) = layer.sources.first() else {
        return FeatureIdKind::I64;
    };
    let from = match &binding.kind {
        BindingKind::PostgisTable { from, .. } => from.as_str(),
        BindingKind::PostgisSql { .. } | BindingKind::Vectorfile { .. } => return FeatureIdKind::I64,
    };
    manifest
        .bindings
        .iter()
        .find(|b| b.source_table == from)
        .map(|b| b.feature_id_kind)
        .unwrap_or(FeatureIdKind::I64)
}
