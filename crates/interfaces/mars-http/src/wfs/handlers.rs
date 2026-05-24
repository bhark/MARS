//! WFS 2.0 KVP entry handler.
//!
//! Dispatches on `request=` and hands off to pure-protocol parse / prepare
//! routines in `mars-wfs`. `GetCapabilities` is served from the cached XML
//! document; `GetFeature` is the only path that contacts the live
//! `FeatureSource`. Other operations either render from the static config
//! (DescribeFeatureType) or return a typed not-implemented exception
//! (GetPropertyValue, stored queries).
//!
//! Phase 1 simplification: the handler picks the layer's first
//! `SourceBinding` and lifts it into a port-level binding inline. A future
//! refactor can lift this lift onto a shared helper as more callers need it.

use axum::extract::{Extension, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mars_config::{BindingKind, Config, Layer, SourceBinding as CfgBinding};
use mars_features::{FeatureSource, SourceBinding as PortBinding};
use mars_runtime::RuntimeError;
use mars_source::SourceCollectionId;
use mars_types::{CrsCode, LayerId};
use mars_wfs::{
    OutputFormat, ResolvedGetFeature, ResolvedLayerQuery, WfsRequest, WfsVersion, parse_request, resolve_get_feature,
    version_for_error_response,
};
use tracing::Instrument;

use crate::capabilities::serve_capabilities;
use crate::middleware::{ResolvedPublicUrl, request_id};
use crate::state::AppState;
use crate::wfs::errors::{wfs_error_response, wfs_service_unavailable};

const XML: &str = "application/xml; charset=utf-8";

pub async fn handle_wfs(
    State(state): State<AppState>,
    Extension(public): Extension<ResolvedPublicUrl>,
    headers: HeaderMap,
    raw_query: RawQuery,
) -> Response {
    let req_id = request_id(&state, &headers);
    let span = tracing::info_span!("wfs", req_id = %req_id);

    async move {
        let raw = raw_query.0.unwrap_or_default();

        let (version, parsed) = match parse_request(&raw, &state.wfs_cfg) {
            Ok(r) => r,
            Err(e) => return wfs_error_response(version_for_error_response(&raw), &state.metrics, &e),
        };

        match parsed {
            WfsRequest::GetCapabilities(_) => match &state.wfs_capabilities {
                Some(caps) => serve_capabilities(caps.for_version(version), &public.url, &headers),
                None => wfs_service_unavailable(version, "WFS feature endpoint not enabled"),
            },
            WfsRequest::DescribeFeatureType(params) => describe_feature_type(&state, version, &params.type_names),
            WfsRequest::GetFeature(params) => get_feature(state.clone(), version, params).await,
            WfsRequest::GetPropertyValue(_) => wfs_error_response(
                version,
                &state.metrics,
                &mars_wfs::WfsError::NotImplemented {
                    what: "GetPropertyValue".to_owned(),
                },
            ),
            WfsRequest::ListStoredQueries | WfsRequest::DescribeStoredQueries(_) => wfs_error_response(
                version,
                &state.metrics,
                &mars_wfs::WfsError::NotImplemented {
                    what: "stored queries".to_owned(),
                },
            ),
        }
    }
    .instrument(span)
    .await
}

/// XSD-emit path. Renders directly from the runtime's current Config.
fn describe_feature_type(state: &AppState, version: WfsVersion, type_names: &[String]) -> Response {
    let Some(rs) = state.runtime.current_state() else {
        return wfs_service_unavailable(version, "service not ready");
    };
    let cfg = match rs.config_or_err() {
        Ok(c) => c,
        Err(_) => return wfs_service_unavailable(version, "service not ready"),
    };
    match mars_wfs::describe_feature_type_xsd(cfg, &rs.manifest, type_names) {
        Ok(xsd) => xml_response(StatusCode::OK, xsd),
        Err(e) => wfs_error_response(version, &state.metrics, &e),
    }
}

/// `GetFeature` dispatch. Resolves the layer query, fans out per typeName,
/// and emits a unified FeatureCollection in the negotiated output format.
async fn get_feature(state: AppState, version: WfsVersion, params: mars_wfs::GetFeatureParams) -> Response {
    let Some(rs) = state.runtime.current_state() else {
        return wfs_service_unavailable(version, "service not ready");
    };
    let cfg = match rs.config_or_err() {
        Ok(c) => c,
        Err(_) => return wfs_service_unavailable(version, "service not ready"),
    };

    let resolved: ResolvedGetFeature = match resolve_get_feature(params, cfg, &state.wfs_cfg) {
        Ok(r) => r,
        Err(e) => return wfs_error_response(version, &state.metrics, &e),
    };

    let Some(feature_source) = state.feature_source.as_ref() else {
        return wfs_service_unavailable(version, "WFS feature endpoint not enabled");
    };

    // hits_only -> empty rows envelope with numberMatched only. for phase 1
    // count_matched is None in the postgres adapter, so the envelope reports
    // numberMatched="unknown" for GML or omits it for GeoJSON.
    if resolved.hits_only {
        let total = compute_total(feature_source.as_ref(), &resolved, cfg).await;
        return hits_only_envelope(cfg, resolved.output_format, &resolved.queries, total);
    }

    // collect rows across every requested typeName. native_crs per binding;
    // reproject to crs_out per layer when they differ.
    let mut typed_rows: Vec<(LayerId, Vec<mars_features::RowBytes>, CrsCode)> =
        Vec::with_capacity(resolved.queries.len());
    let mut total_matched: Option<u64> = None;
    for q in &resolved.queries {
        let (binding, native_crs) = match resolve_port_binding(cfg, &q.layer) {
            Ok(b) => b,
            Err(e) => return wfs_error_response(version, &state.metrics, &e),
        };
        let page = match feature_source.query_items(&binding, &q.query).await {
            Ok(p) => p,
            Err(e) => {
                return wfs_error_response(
                    version,
                    &state.metrics,
                    &mars_wfs::WfsError::Backend {
                        what: "query_items",
                        reason: e.to_string(),
                    },
                );
            }
        };
        if let Some(t) = page.matched_total {
            total_matched = Some(total_matched.unwrap_or(0).saturating_add(t));
        }
        // reproject geom payload if crs_out differs from native.
        let crs_out = q.query.crs_out.clone();
        let rows = match reproject_rows(page.rows, &native_crs, &crs_out) {
            Ok(r) => r,
            Err(detail) => {
                return wfs_error_response(
                    version,
                    &state.metrics,
                    &mars_wfs::WfsError::Backend {
                        what: "reproject",
                        reason: detail,
                    },
                );
            }
        };
        typed_rows.push((q.layer.clone(), rows, crs_out));
    }

    match resolved.output_format {
        OutputFormat::GeoJson => emit_geojson(typed_rows, total_matched),
        OutputFormat::Gml32 => emit_gml32(cfg, typed_rows, total_matched),
    }
}

/// `hits_only` skeleton. Phase 1 emits an empty FeatureCollection with the
/// metadata only; geometry-free responses are valid per WFS 2.0 §7.9.3.4.
fn hits_only_envelope(
    cfg: &Config,
    format: OutputFormat,
    queries: &[ResolvedLayerQuery],
    total: Option<u64>,
) -> Response {
    let primary = queries.first();
    match format {
        OutputFormat::GeoJson => {
            let mut buf = Vec::new();
            let crs = primary
                .map(|q| q.query.crs_out.clone())
                .unwrap_or_else(|| CrsCode::new("EPSG:4326"));
            if let Err(e) = mars_wfs::encode::geojson::write_feature_collection_geojson(
                &mut buf,
                Vec::<mars_features::RowBytes>::new(),
                total,
                &crs,
                &[],
            ) {
                tracing::error!(error = %e, "wfs hits geojson encode failed");
                return (StatusCode::INTERNAL_SERVER_ERROR, "encode failed").into_response();
            }
            json_response(buf)
        }
        OutputFormat::Gml32 => {
            let mut buf = Vec::new();
            let type_name = primary
                .map(|q| mars_wfs::namespace::qualified_name(cfg, &q.layer))
                .unwrap_or_default();
            let crs = primary
                .map(|q| q.query.crs_out.clone())
                .unwrap_or_else(|| CrsCode::new("EPSG:4326"));
            if let Err(e) = mars_wfs::encode::gml32::write_feature_collection_gml32(
                &mut buf,
                &type_name,
                ns_pair(cfg),
                Vec::<mars_features::RowBytes>::new(),
                total,
                &crs,
            ) {
                tracing::error!(error = %e, "wfs hits gml encode failed");
                return (StatusCode::INTERNAL_SERVER_ERROR, "encode failed").into_response();
            }
            xml_bytes_response(buf, OutputFormat::Gml32.mime())
        }
    }
}

/// Look up the total matched count when callers ask for `resultType=hits`.
/// Sums adapter-reported totals; returns None when the adapter cannot give
/// a count for any layer (phase 1 default).
async fn compute_total(feature_source: &dyn FeatureSource, resolved: &ResolvedGetFeature, cfg: &Config) -> Option<u64> {
    let mut acc: Option<u64> = None;
    for q in &resolved.queries {
        let Ok((binding, _native)) = resolve_port_binding(cfg, &q.layer) else {
            return None;
        };
        let Ok(Some(n)) = feature_source.count_matched(&binding, &q.query.filter).await else {
            return None;
        };
        acc = Some(acc.unwrap_or(0).saturating_add(n));
    }
    acc
}

/// Emit a single-layer or merged-layer GeoJSON FeatureCollection.
fn emit_geojson(typed: Vec<(LayerId, Vec<mars_features::RowBytes>, CrsCode)>, total: Option<u64>) -> Response {
    // simple union: concat rows; crs comes from the first layer's crs_out.
    let crs = typed
        .first()
        .map(|(_, _, c)| c.clone())
        .unwrap_or_else(|| CrsCode::new("EPSG:4326"));
    let rows: Vec<mars_features::RowBytes> = typed.into_iter().flat_map(|(_, r, _)| r).collect();
    let mut buf = Vec::with_capacity(rows.len() * 256);
    if let Err(e) = mars_wfs::encode::geojson::write_feature_collection_geojson(&mut buf, rows, total, &crs, &[]) {
        tracing::error!(error = %e, "wfs geojson encode failed");
        return (StatusCode::INTERNAL_SERVER_ERROR, "encode failed").into_response();
    }
    json_response(buf)
}

/// Emit a GML 3.2 FeatureCollection. Multi-layer requests still share one
/// envelope; element name follows the first layer's id.
fn emit_gml32(
    cfg: &Config,
    typed: Vec<(LayerId, Vec<mars_features::RowBytes>, CrsCode)>,
    total: Option<u64>,
) -> Response {
    let primary = typed.first();
    let type_name = primary
        .map(|(l, _, _)| mars_wfs::namespace::qualified_name(cfg, l))
        .unwrap_or_default();
    let crs = primary
        .map(|(_, _, c)| c.clone())
        .unwrap_or_else(|| CrsCode::new("EPSG:4326"));
    let rows: Vec<mars_features::RowBytes> = typed.into_iter().flat_map(|(_, r, _)| r).collect();
    let mut buf = Vec::with_capacity(rows.len() * 256);
    if let Err(e) =
        mars_wfs::encode::gml32::write_feature_collection_gml32(&mut buf, &type_name, ns_pair(cfg), rows, total, &crs)
    {
        tracing::error!(error = %e, "wfs gml32 encode failed");
        return (StatusCode::INTERNAL_SERVER_ERROR, "encode failed").into_response();
    }
    xml_bytes_response(buf, OutputFormat::Gml32.mime())
}

/// xmlns prefix/uri pair for the wfs default namespace, threaded into the
/// encoders so the qualified feature elements resolve.
fn ns_pair(cfg: &Config) -> Option<(&str, &str)> {
    cfg.interfaces
        .wfs
        .default_namespace
        .as_ref()
        .map(|n| (n.prefix.as_str(), n.uri.as_str()))
}

/// Reproject every row's geometry from `from` to `to`. No-op when CRS match.
pub(crate) fn reproject_rows(
    rows: Vec<mars_features::RowBytes>,
    from: &CrsCode,
    to: &CrsCode,
) -> Result<Vec<mars_features::RowBytes>, String> {
    if from == to {
        return Ok(rows);
    }
    let mut out = Vec::with_capacity(rows.len());
    for mut row in rows {
        if !row.geometry.is_empty() {
            let new_wkb = mars_proj::transform_wkb(row.geometry.as_ref(), from, to).map_err(|e| e.to_string())?;
            row.geometry = bytes::Bytes::from(new_wkb);
        }
        out.push(row);
    }
    Ok(out)
}

/// Map a layer (config-side) to a port-level `SourceBinding`. Picks the
/// layer's first SourceBinding entry (sufficient for phase 1 single-binding
/// vector layers); raster-only and zero-binding layers are filtered out
/// upstream by `resolve_get_feature` so this should never happen.
pub(crate) fn resolve_port_binding(
    cfg: &Config,
    layer_id: &LayerId,
) -> Result<(PortBinding, CrsCode), mars_wfs::WfsError> {
    let layer = cfg
        .layers
        .iter()
        .find(|l| &l.name == layer_id)
        .ok_or_else(|| mars_wfs::WfsError::UnknownTypeName {
            type_name: layer_id.as_str().to_owned(),
        })?;
    let binding = layer
        .sources
        .first()
        .ok_or_else(|| mars_wfs::WfsError::RasterOnlyType {
            type_name: layer_id.as_str().to_owned(),
        })?;
    let source = cfg
        .sources
        .iter()
        .find(|s| s.id == binding.source)
        .ok_or_else(|| mars_wfs::WfsError::Backend {
            what: "source_lookup",
            reason: format!("source `{}` not found", binding.source.as_str()),
        })?;
    let native_crs = source.native_crs.clone();
    let port = build_port_binding(layer, binding, &native_crs).map_err(|reason| mars_wfs::WfsError::Backend {
        what: "binding_construct",
        reason,
    })?;
    Ok((port, native_crs))
}

fn build_port_binding(layer: &Layer, binding: &CfgBinding, native_crs: &CrsCode) -> Result<PortBinding, String> {
    let (from, geometry_field, dsn) = match &binding.kind {
        BindingKind::PostgisTable {
            from,
            geometry_column,
            dsn,
        } => (from.clone(), geometry_column.clone(), dsn.clone()),
        BindingKind::PostgisSql {
            sql,
            geometry_column,
            dsn,
        } => (sql.clone(), geometry_column.clone(), dsn.clone()),
        BindingKind::Vectorfile { .. } => {
            return Err(format!(
                "layer `{}` is backed by a vector file; not supported for live feature delivery",
                layer.name.as_str()
            ));
        }
    };
    let id_field = binding.id_column.clone().unwrap_or_else(|| "id".to_owned());
    let attributes = binding.attributes.clone();
    let collection = SourceCollectionId::new(layer.name.as_str());
    let port = PortBinding::new(
        collection,
        from,
        geometry_field,
        id_field,
        attributes,
        native_crs.clone(),
    )
    .map_err(|e| e.to_string())?
    .with_dsn(dsn);
    Ok(port)
}

fn xml_response(status: StatusCode, body: String) -> Response {
    let mut resp = (status, body).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(XML));
    resp
}

fn xml_bytes_response(body: Vec<u8>, mime: &'static str) -> Response {
    let mut resp = (StatusCode::OK, body).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    resp
}

fn json_response(body: Vec<u8>) -> Response {
    let mut resp = (StatusCode::OK, body).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(mars_ogc_common::media::MEDIA_GEOJSON),
    );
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
