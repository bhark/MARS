//! WFS 2.0 `ExceptionReport` XML responder. Mirrors the WMS / WMTS XML
//! error path (status + locator vocabulary in `mars_wfs::exception`);
//! produced as `application/xml`.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mars_observability::Metrics;
use mars_wfs::{WfsError, WfsVersion, exception};

const XML: &str = "application/xml; charset=utf-8";

/// Map a [`WfsError`] to a 4xx/5xx XML response carrying an OWS
/// ExceptionReport tagged with `version`.
pub(crate) fn wfs_error_response(version: WfsVersion, metrics: &Metrics, err: &WfsError) -> Response {
    metrics.inc_wfs_error(err.code());
    let status = status_for(err);
    let (code, locator) = exception::error_to_code(err);
    let xml = exception::exception_report(version, code, locator, &err.to_string());
    xml_response(status, xml)
}

/// 503 short-circuit when the feature endpoint is mounted but the backing
/// `FeatureSource` is absent. The wfs handler reaches this only via the
/// fail-safe in router config; under normal config the routes are not
/// mounted in the first place.
pub(crate) fn wfs_service_unavailable(version: WfsVersion, detail: &str) -> Response {
    let xml = exception::exception_report(version, "NoApplicableCode", None, detail);
    xml_response(StatusCode::SERVICE_UNAVAILABLE, xml)
}

fn status_for(err: &WfsError) -> StatusCode {
    match err {
        WfsError::MissingParam(_)
        | WfsError::InvalidParam { .. }
        | WfsError::UnsupportedVersion { .. }
        | WfsError::UnsupportedFormat { .. }
        | WfsError::FilterParseError { .. } => StatusCode::BAD_REQUEST,
        // 404 for unknown / denied / raster-only types so existence does not
        // leak through the denied-vs-absent distinction.
        WfsError::UnknownTypeName { .. } | WfsError::RasterOnlyType { .. } | WfsError::OperationNotPermitted { .. } => {
            StatusCode::NOT_FOUND
        }
        WfsError::NotImplemented { .. } => StatusCode::NOT_IMPLEMENTED,
        WfsError::Backend { .. } => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn xml_response(status: StatusCode, body: String) -> Response {
    let mut resp = (status, body).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(XML));
    resp
}

#[cfg(test)]
mod tests;
