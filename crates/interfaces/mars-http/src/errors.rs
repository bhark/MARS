use std::sync::Arc;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mars_observability::Metrics;
use mars_render_plan::RenderPlan;
use mars_runtime::{Runtime, RuntimeError};
use mars_wms::{ExceptionsFormat, WmsError, WmsVersion};
use mars_wmts::WmtsError;

/// Service-agnostic exception payload. The same fields drive both the WMS
/// `ServiceExceptionReport` and the OWS `ExceptionReport` envelopes; only the
/// XML wrapping differs.
///
/// `code` is optional for WMS (omitted attribute) but required by OWS, where
/// `None` is rendered as `"NoApplicableCode"` per OWS Annex A.
struct EdgeException {
    status: StatusCode,
    code: Option<&'static str>,
    /// OWS `locator` attribute. Ignored by the WMS emitter.
    locator: Option<&'static str>,
    message: String,
}

fn wms_exception_response(version: WmsVersion, exc: EdgeException) -> Response {
    let xml = mars_wms::service_exception_report(version, exc.code, &exc.message);
    let mut resp = (exc.status, xml).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/xml; charset=utf-8"),
    );
    resp
}

/// Wrap a pre-built `ServiceExceptionReport` body. Used by the UPDATESEQUENCE
/// branch, whose `Current`/`Invalid` exceptions answer a well-formed request
/// and so carry 200 OK rather than a 4xx.
pub fn wms_capabilities_exception_response(xml: String) -> Response {
    let mut resp = (StatusCode::OK, xml).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/xml; charset=utf-8"),
    );
    resp
}

pub fn wms_error_response(version: WmsVersion, metrics: &Metrics, e: WmsError) -> Response {
    metrics.inc_wms_error(e.code());
    let exc = match e {
        WmsError::MissingParam(name) => EdgeException {
            status: StatusCode::BAD_REQUEST,
            code: Some("MissingParameterValue"),
            locator: Some(name),
            message: format!("Missing required parameter: {name}"),
        },
        WmsError::InvalidParam { name, reason } => EdgeException {
            status: StatusCode::BAD_REQUEST,
            code: Some("InvalidParameterValue"),
            locator: Some(name),
            message: format!("Invalid parameter '{name}': {reason}"),
        },
        WmsError::NotImplemented { what } => EdgeException {
            status: StatusCode::NOT_IMPLEMENTED,
            code: Some("OperationNotSupported"),
            locator: None,
            message: format!("Operation not supported: {what}"),
        },
        WmsError::OperationNotPermitted { layer, op } => EdgeException {
            status: StatusCode::FORBIDDEN,
            code: Some("OperationNotSupported"),
            locator: None,
            message: format!("Operation {} not permitted on layer '{layer}'", op.as_str()),
        },
        WmsError::StyleNotDefined { layer, style } => EdgeException {
            status: StatusCode::BAD_REQUEST,
            code: Some("StyleNotDefined"),
            locator: Some("styles"),
            message: format!("Style '{style}' not defined for layer '{layer}'"),
        },
        WmsError::InvalidDimensionValue { name, value, reason } => EdgeException {
            status: StatusCode::BAD_REQUEST,
            code: Some("InvalidDimensionValue"),
            // locator carries the wms wire name (TIME/ELEVATION/DIM); pin to
            // the 'static set the EdgeException type accepts.
            locator: Some(static_dim_locator(&name)),
            message: format!("Invalid dimension value for '{name}': '{value}' ({reason})"),
        },
    };
    wms_exception_response(version, exc)
}

/// XML-only WMS error response for paths that have no EXCEPTIONS= contract
/// (GetFeatureInfo, GetLegendGraphic). Mirrors `runtime_error_response` but
/// without the BLANK image branch.
pub fn wms_runtime_xml_response(version: WmsVersion, e: RuntimeError, plan: &RenderPlan) -> Response {
    log_render_failure(&e, plan);
    wms_exception_response(version, map_runtime_error(&e))
}

/// Plan-less XML error response. Used by GetLegendGraphic, which has no
/// RenderPlan; logs the op name instead of layer/bbox.
pub fn wms_runtime_xml_response_plain(version: WmsVersion, e: RuntimeError, op: &'static str) -> Response {
    match &e {
        RuntimeError::NotReady => tracing::warn!(error = %e, op, "wms op failed"),
        _ => tracing::error!(error = %e, op, "wms op failed"),
    }
    wms_exception_response(version, map_runtime_error(&e))
}

pub fn runtime_error_response(
    version: WmsVersion,
    e: RuntimeError,
    plan: &RenderPlan,
    exceptions: ExceptionsFormat,
    runtime: &Arc<Runtime>,
) -> Response {
    log_render_failure(&e, plan);
    match exceptions {
        ExceptionsFormat::Xml => wms_exception_response(version, map_runtime_error(&e)),
        ExceptionsFormat::Blank => match runtime.blank_image(plan) {
            Ok(bytes) => image_response(plan.format.mime(), bytes),
            // last-resort fallback: if the encoder fails for some bizarre
            // reason, surface as XML rather than a zero-byte image. the
            // operator gets a proper signal.
            Err(encode_err) => wms_exception_response(version, map_runtime_error(&encode_err)),
        },
        ExceptionsFormat::Inimage => {
            let message = map_runtime_error(&e).message;
            match runtime.inimage_error(plan, &message) {
                Ok(bytes) => image_response(plan.format.mime(), bytes),
                Err(render_err) => wms_exception_response(version, map_runtime_error(&render_err)),
            }
        }
    }
}

fn image_response(mime: &'static str, bytes: Vec<u8>) -> Response {
    let mut h = axum::http::HeaderMap::new();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    // mime came from Accept-driven format negotiation; advertise to shared
    // caches, same as the happy-path GetMap response.
    h.insert(header::VARY, HeaderValue::from_static("accept"));
    (StatusCode::OK, h, bytes).into_response()
}

fn wmts_exception_response(exc: EdgeException) -> Response {
    let xml = mars_wmts::ows_exception_report(exc.code.unwrap_or("NoApplicableCode"), exc.locator, &exc.message);
    let mut resp = (exc.status, xml).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/xml; charset=utf-8"),
    );
    resp
}

pub fn wmts_error_response(metrics: &Metrics, e: WmtsError) -> Response {
    metrics.inc_wmts_error(e.code());
    let exc = match e {
        WmtsError::MissingParam(name) => EdgeException {
            status: StatusCode::BAD_REQUEST,
            code: Some("MissingParameterValue"),
            locator: Some(name),
            message: format!("Missing required parameter: {name}"),
        },
        WmtsError::InvalidParam { name, reason } => EdgeException {
            status: StatusCode::BAD_REQUEST,
            code: Some("InvalidParameterValue"),
            locator: Some(name),
            message: format!("Invalid parameter '{name}': {reason}"),
        },
        WmtsError::NotImplemented { what } => EdgeException {
            status: StatusCode::NOT_IMPLEMENTED,
            code: Some("OperationNotSupported"),
            locator: None,
            message: format!("Operation not supported: {what}"),
        },
        WmtsError::OperationNotPermitted { layer, op } => EdgeException {
            status: StatusCode::FORBIDDEN,
            code: Some("OperationNotSupported"),
            locator: None,
            message: format!("Operation {} not permitted on layer '{layer}'", op.as_str()),
        },
    };
    wmts_exception_response(exc)
}

pub fn wmts_runtime_error_response(e: RuntimeError, plan: &RenderPlan) -> Response {
    log_render_failure(&e, plan);
    wmts_exception_response(map_runtime_error(&e))
}

fn log_render_failure(e: &RuntimeError, plan: &RenderPlan) {
    match e {
        RuntimeError::NotReady => {
            tracing::warn!(error = %e, layers = ?plan.layers, bbox = ?plan.bbox, "render failed")
        }
        _ => {
            tracing::error!(error = %e, layers = ?plan.layers, bbox = ?plan.bbox, "render failed")
        }
    }
}

fn map_runtime_error(e: &RuntimeError) -> EdgeException {
    let (status, code) = classify_runtime_error(e);
    let (locator, message) = match e {
        RuntimeError::NotReady => (None, "Service temporarily unavailable".into()),
        RuntimeError::NotImplemented { what } => (None, format!("Operation not supported: {what}")),
        RuntimeError::LayerNotDefined { layer } => (Some("LAYERS"), format!("Layer '{layer}' is not defined")),
        RuntimeError::PixelBudgetExceeded { requested, budget } => (
            None,
            format!("Request requires {requested} pixels but server budget is {budget}"),
        ),
        RuntimeError::DimensionNotAvailable { name, value, .. } => (
            Some(dimension_locator(name)),
            format!("Dimension '{name}' value '{value}' is not available for the requested layer"),
        ),
        RuntimeError::Config(_)
        | RuntimeError::Store(_)
        | RuntimeError::Render(_)
        | RuntimeError::Encode(_)
        | RuntimeError::InvalidManifest { .. }
        | RuntimeError::ConfigManifestMismatch { .. }
        | RuntimeError::StylesheetDrift { .. }
        | RuntimeError::RasterSourceNotRegistered { .. }
        | RuntimeError::RasterSource(_) => (None, "Internal server error".into()),
    };
    EdgeException {
        status,
        code,
        locator,
        message,
    }
}

/// status + OWS exception code for a runtime error. Shared between the XML
/// responder (WMS / WMTS) and the JSON responder (OGC API - Tiles) so both
/// surfaces map a given runtime failure to the same HTTP status.
pub(crate) fn classify_runtime_error(e: &RuntimeError) -> (StatusCode, Option<&'static str>) {
    match e {
        RuntimeError::NotReady => (StatusCode::SERVICE_UNAVAILABLE, None),
        RuntimeError::NotImplemented { .. } => (StatusCode::NOT_IMPLEMENTED, Some("OperationNotSupported")),
        RuntimeError::LayerNotDefined { .. } => (StatusCode::BAD_REQUEST, Some("LayerNotDefined")),
        RuntimeError::PixelBudgetExceeded { .. } => (StatusCode::BAD_REQUEST, Some("InvalidParameterValue")),
        RuntimeError::DimensionNotAvailable { .. } => (StatusCode::BAD_REQUEST, Some("InvalidDimensionValue")),
        RuntimeError::Config(_)
        | RuntimeError::Store(_)
        | RuntimeError::Render(_)
        | RuntimeError::Encode(_)
        | RuntimeError::InvalidManifest { .. }
        | RuntimeError::ConfigManifestMismatch { .. }
        | RuntimeError::StylesheetDrift { .. }
        | RuntimeError::RasterSourceNotRegistered { .. }
        | RuntimeError::RasterSource(_) => (StatusCode::INTERNAL_SERVER_ERROR, None),
    }
}

fn dimension_locator(name: &mars_types::DimensionName) -> &'static str {
    // wms maps TIME/ELEVATION as their own kvp param; DIM_* shares one bucket.
    match name {
        mars_types::DimensionName::Time => "TIME",
        mars_types::DimensionName::Elevation => "ELEVATION",
        mars_types::DimensionName::Custom(_) => "DIM",
    }
}

/// 'static-locator dispatch from the WmsError-side dim string ("TIME" /
/// "ELEVATION" / anything starting with "DIM_"). collapses to the same set
/// the runtime path uses so the wire surface stays consistent regardless of
/// where the error originates.
fn static_dim_locator(name: &str) -> &'static str {
    match name {
        "TIME" => "TIME",
        "ELEVATION" => "ELEVATION",
        _ => "DIM",
    }
}

#[cfg(test)]
mod tests;
