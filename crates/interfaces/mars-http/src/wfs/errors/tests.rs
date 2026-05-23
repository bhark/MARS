#![cfg(test)]
#![allow(clippy::unwrap_used)]

use axum::body::to_bytes;
use axum::http::StatusCode;
use mars_wfs::{WfsError, WfsVersion};

use super::{wfs_error_response, wfs_service_unavailable};

#[tokio::test]
async fn missing_param_is_400_with_exception_report() {
    let metrics = mars_observability::Metrics::new().unwrap();
    let resp = wfs_error_response(WfsVersion::V200, &metrics, &WfsError::MissingParam("typeNames"));
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = String::from_utf8(to_bytes(resp.into_body(), 1 << 16).await.unwrap().to_vec()).unwrap();
    assert!(body.contains("ExceptionReport"));
    assert!(body.contains(r#"exceptionCode="MissingParameterValue""#));
    assert!(body.contains(r#"locator="typeNames""#));
    assert!(body.contains(r#"version="2.0.0""#));
}

#[tokio::test]
async fn unknown_type_is_404() {
    let metrics = mars_observability::Metrics::new().unwrap();
    let resp = wfs_error_response(
        WfsVersion::V200,
        &metrics,
        &WfsError::UnknownTypeName {
            type_name: "ghost".into(),
        },
    );
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn service_unavailable_is_503() {
    let resp = wfs_service_unavailable(WfsVersion::V200, "not enabled");
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = String::from_utf8(to_bytes(resp.into_body(), 1 << 16).await.unwrap().to_vec()).unwrap();
    assert!(body.contains("ExceptionReport"));
}
