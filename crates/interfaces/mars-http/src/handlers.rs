use axum::extract::{Extension, Path, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tracing::Instrument;

use mars_wms::WmsRequest;
use mars_wmts::WmtsRequest;

use crate::capabilities::serve_capabilities;
use crate::middleware::{ResolvedPublicUrl, request_id};
use crate::state::AppState;
use crate::{
    runtime_error_response, wms_capabilities_exception_response, wms_error_response, wms_runtime_xml_response,
    wms_runtime_xml_response_plain, wmts_error_response, wmts_runtime_error_response,
};

// `Accept` participates in WMS/WMTS KVP format negotiation (see
// `negotiate_default_format`); responses whose content-type depends on it
// must advertise that to shared caches.
fn insert_vary_accept(h: &mut HeaderMap) {
    h.insert(header::VARY, HeaderValue::from_static("accept"));
}

// WMS owns the GFI response formatter (`format_feature_info` + the
// per-layer template index in `state.gfi_templates`); WMTS GFI shares the
// same output shape, so we cross the protocol boundary here rather than
// duplicating template handling.
fn wmts_info_format_to_wms(fmt: mars_wmts::InfoFormat) -> mars_wms::InfoFormat {
    match fmt {
        mars_wmts::InfoFormat::TextPlain => mars_wms::InfoFormat::TextPlain,
        mars_wmts::InfoFormat::TextHtml => mars_wms::InfoFormat::TextHtml,
        mars_wmts::InfoFormat::ApplicationJson => mars_wms::InfoFormat::ApplicationJson,
    }
}

pub async fn handle_wms(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    headers: HeaderMap,
    raw_query: RawQuery,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("wms", req_id = %req_id);

    async move {
        let raw = raw_query.0.unwrap_or_default();
        let default_fmt = mars_ows_common::negotiate_default_format(
            headers.get(header::ACCEPT).and_then(|v| v.to_str().ok()),
            &state.wms_cfg.formats,
            state.wms_cfg.default_format,
            state.wms_cfg.prefer_webp_when_accepted,
        );
        let raw = mars_ows_common::inject_default_format(&raw, default_fmt);

        let parse_started = std::time::Instant::now();
        let parse_result = mars_wms::parse_request(&raw, &state.wms_cfg);
        state
            .metrics
            .observe_render_stage(mars_observability::render_stage::PARSE, parse_started.elapsed());
        let (version, parsed) = match parse_result {
            Ok(r) => r,
            // recover the version from the raw query so the error response
            // is tagged with the version the client appeared to request.
            Err(e) => return wms_error_response(mars_wms::version_for_error_response(&raw), &state.metrics, e),
        };

        match parsed {
            WmsRequest::GetCapabilities(params) => {
                let current = state.runtime.current_manifest_version().unwrap_or(0).to_string();
                match mars_wms::update_sequence_exception(version, params.update_sequence.as_deref(), &current) {
                    Some(xml) => wms_capabilities_exception_response(xml),
                    None => serve_capabilities(state.wms_capabilities.for_version(version), &public.url, &headers),
                }
            }
            WmsRequest::DescribeLayer(req) => {
                match mars_wms::describe_layer_xml(&state.wms_cfg, version, &public.url, &req) {
                    Ok(body) => {
                        let mut h = HeaderMap::new();
                        h.insert(
                            header::CONTENT_TYPE,
                            HeaderValue::from_static("application/vnd.ogc.wms_xml; charset=utf-8"),
                        );
                        (StatusCode::OK, h, body).into_response()
                    }
                    Err(e) => wms_error_response(version, &state.metrics, e),
                }
            }
            WmsRequest::GetMap(mars_wms::ResolvedGetMap { plan, exceptions }) => {
                let mime = plan.format.mime();
                match state.runtime.render(&plan).await {
                    Ok(bytes) => {
                        let mut h = HeaderMap::new();
                        h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
                        insert_vary_accept(&mut h);
                        (StatusCode::OK, h, bytes).into_response()
                    }
                    Err(e) => runtime_error_response(version, e, &plan, exceptions, &state.runtime),
                }
            }
            WmsRequest::GetLegendGraphic(mars_wms::ResolvedGetLegend { plan }) => {
                let mime = plan.format.mime();
                match state.runtime.render_legend(&plan) {
                    Ok(bytes) => {
                        let mut h = HeaderMap::new();
                        h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
                        insert_vary_accept(&mut h);
                        (StatusCode::OK, h, bytes).into_response()
                    }
                    Err(e) => wms_runtime_xml_response_plain(version, e, "GetLegendGraphic"),
                }
            }
            WmsRequest::GetFeatureInfo(gfi) => {
                let mime = gfi.info_format.mime();
                match state.runtime.get_feature_info(&gfi.plan, (gfi.i, gfi.j)).await {
                    Ok(hits) => {
                        let count = gfi.feature_count as usize;
                        let trimmed: Vec<_> = hits.into_iter().take(count).collect();
                        let body = mars_wms::format_feature_info(&trimmed, gfi.info_format, &state.gfi_templates);
                        let mut h = HeaderMap::new();
                        // mime strings carry charset where applicable; the
                        // gfi formatter contract pre-sets it for text/*.
                        match HeaderValue::from_str(mime) {
                            Ok(v) => {
                                h.insert(header::CONTENT_TYPE, v);
                            }
                            Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, "bad mime").into_response(),
                        }
                        (StatusCode::OK, h, body).into_response()
                    }
                    Err(e) => wms_runtime_xml_response(version, e, &gfi.plan),
                }
            }
        }
    }
    .instrument(span)
    .await
}

pub async fn handle_wmts(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    headers: HeaderMap,
    raw_query: RawQuery,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("wmts", req_id = %req_id);

    async move {
        let raw = raw_query.0.unwrap_or_default();
        let default_fmt = mars_ows_common::negotiate_default_format(
            headers.get(header::ACCEPT).and_then(|v| v.to_str().ok()),
            &state.wmts_cfg.formats,
            state.wmts_cfg.default_format,
            state.wmts_cfg.prefer_webp_when_accepted,
        );
        let raw = mars_ows_common::inject_default_format(&raw, default_fmt);

        let parsed = match mars_wmts::parse_request(&raw, &state.wmts_cfg) {
            Ok(r) => r,
            Err(e) => return wmts_error_response(&state.metrics, e),
        };

        match parsed {
            WmtsRequest::GetCapabilities => serve_capabilities(&state.wmts_capabilities, &public.url, &headers),
            WmtsRequest::GetTile(mars_wmts::ResolvedGetTile { plan }) => {
                let mime = plan.format.mime();
                match state.runtime.render(&plan).await {
                    Ok(bytes) => {
                        let mut h = HeaderMap::new();
                        h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
                        insert_vary_accept(&mut h);
                        (StatusCode::OK, h, bytes).into_response()
                    }
                    Err(e) => wmts_runtime_error_response(e, &plan),
                }
            }
            WmtsRequest::GetFeatureInfo(gfi) => {
                let mime = gfi.info_format.mime();
                match state.runtime.get_feature_info(&gfi.plan, (gfi.i, gfi.j)).await {
                    Ok(hits) => {
                        let count = gfi.feature_count as usize;
                        let trimmed: Vec<_> = hits.into_iter().take(count).collect();
                        let body = mars_wms::format_feature_info(
                            &trimmed,
                            wmts_info_format_to_wms(gfi.info_format),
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
                    Err(e) => wmts_runtime_error_response(e, &gfi.plan),
                }
            }
        }
    }
    .instrument(span)
    .await
}

/// REST-style WMTS GetTile entry point.
///
/// URL template: `/wmts/{Layer}/{Style}/{TileMatrixSet}/{TileMatrix}/{TileRow}/{TileCol}.{ext}`.
/// Extension lives on the final path segment and selects the output format.
pub async fn handle_wmts_rest(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((layer, style, tms, z, y, x_ext)): Path<(String, String, String, String, String, String)>,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("wmts_rest", req_id = %req_id);

    async move {
        // split `x.ext` on the final `.` so layer-name dots stay untouched.
        let (x, ext) = match x_ext.rsplit_once('.') {
            Some((x, ext)) if !x.is_empty() && !ext.is_empty() => (x, ext),
            _ => {
                return wmts_error_response(
                    &state.metrics,
                    mars_wmts::WmtsError::InvalidParam {
                        name: "format",
                        reason: format!("expected `<TileCol>.<ext>`, got `{x_ext}`"),
                    },
                );
            }
        };

        let plan = match mars_wmts::parse_rest_get_tile(&layer, &style, &tms, &z, &y, x, ext, &state.wmts_cfg) {
            Ok(p) => p,
            Err(e) => return wmts_error_response(&state.metrics, e),
        };
        let mime = plan.format.mime();
        match state.runtime.render(&plan).await {
            Ok(bytes) => {
                let mut h = HeaderMap::new();
                h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
                (StatusCode::OK, h, bytes).into_response()
            }
            Err(e) => wmts_runtime_error_response(e, &plan),
        }
    }
    .instrument(span)
    .await
}

// layer, style, tms, tilematrix, tilerow, tilecol, j, i.ext
type RestFeatureInfoPath = (String, String, String, String, String, String, String, String);

/// REST-style WMTS GetFeatureInfo entry point.
///
/// URL template:
/// `/wmts/{Layer}/{Style}/{TileMatrixSet}/{TileMatrix}/{TileRow}/{TileCol}/{J}/{I}.{ext}`.
/// The extension on the final segment selects the response InfoFormat. The
/// hit-test and InfoFormat negotiation reuse the KVP GFI prepare path.
pub async fn handle_wmts_rest_feature_info(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((layer, style, tms, tm, row, col, j, i_ext)): Path<RestFeatureInfoPath>,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("wmts_rest_gfi", req_id = %req_id);

    async move {
        // split `i.ext` on the final `.` so the pixel index and extension part
        // cleanly; an `i` without an extension is a malformed resource path.
        let (i, ext) = match i_ext.rsplit_once('.') {
            Some((i, ext)) if !i.is_empty() && !ext.is_empty() => (i, ext),
            _ => {
                return wmts_error_response(
                    &state.metrics,
                    mars_wmts::WmtsError::InvalidParam {
                        name: "infoformat",
                        reason: format!("expected `<I>.<ext>`, got `{i_ext}`"),
                    },
                );
            }
        };

        let gfi = match mars_wmts::parse_rest_get_feature_info(
            &layer,
            &style,
            &tms,
            &tm,
            &row,
            &col,
            &j,
            i,
            ext,
            &state.wmts_cfg,
        ) {
            Ok(g) => g,
            Err(e) => return wmts_error_response(&state.metrics, e),
        };

        let mime = gfi.info_format.mime();
        match state.runtime.get_feature_info(&gfi.plan, (gfi.i, gfi.j)).await {
            Ok(hits) => {
                let count = gfi.feature_count as usize;
                let trimmed: Vec<_> = hits.into_iter().take(count).collect();
                let body = mars_wms::format_feature_info(
                    &trimmed,
                    wmts_info_format_to_wms(gfi.info_format),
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
            Err(e) => wmts_runtime_error_response(e, &gfi.plan),
        }
    }
    .instrument(span)
    .await
}

pub async fn handle_ready(State(state): State<AppState>) -> Response {
    if state.runtime.is_ready() {
        (StatusCode::OK, "ready").into_response()
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "no manifest").into_response()
    }
}

pub async fn handle_metrics(State(state): State<AppState>) -> Response {
    encode_metrics_response(&state.metrics)
}

/// Encode the prometheus registry into a `text/plain; version=0.0.4` response.
/// Shared between the full router's `/metrics` handler and the slim
/// metrics-only listener used by sidecar-style binaries (e.g. the compiler).
pub(crate) fn encode_metrics_response(metrics: &mars_observability::Metrics) -> Response {
    match metrics.encode_text() {
        Ok(body) => {
            let mut h = HeaderMap::new();
            h.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; version=0.0.4"),
            );
            (StatusCode::OK, h, body).into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, "metrics encode failed");
            (StatusCode::INTERNAL_SERVER_ERROR, "metrics encode failed").into_response()
        }
    }
}
