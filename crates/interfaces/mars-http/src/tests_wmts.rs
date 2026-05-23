//! WMTS surface tests: GetCapabilities (KVP + ETag), GetTile (KVP + REST),
//! and the BAD_REQUEST shapes around tilematrixset / format validation.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use tower::ServiceExt;

use crate::test_support::*;

#[tokio::test]
async fn wmts_no_request_param_is_400() {
    // a bare /wmts hit with no `request=` is a missing-parameter error,
    // returned as an OWS ExceptionReport (not a WMS ServiceExceptionReport).
    let app = empty_router();
    let resp = app
        .oneshot(Request::builder().uri("/wmts").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_str(resp).await;
    assert!(body.contains("ExceptionReport"));
    assert!(!body.contains("ServiceExceptionReport"));
    assert!(body.contains(r#"exceptionCode="MissingParameterValue""#));
}

#[tokio::test]
async fn wmts_get_capabilities_200() {
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wmts?service=WMTS&version=1.0.0&request=GetCapabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert_eq!(ct, "application/xml");
    assert!(resp.headers().get(header::ETAG).is_some(), "etag header expected");
    let body = body_str(resp).await;
    // empty_router seeds with literal "<wmtscaps/>"; the WMS handle holds
    // a different body so this confirms the right handle was selected.
    assert!(body.contains("<wmtscaps/>"));
    assert!(!body.contains("<wmscaps/>"));
}

#[tokio::test]
async fn wmts_capabilities_304_on_matching_etag() {
    let app = empty_router();
    let first = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/wmts?service=WMTS&version=1.0.0&request=GetCapabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let etag = first.headers().get(header::ETAG).cloned().unwrap();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wmts?service=WMTS&version=1.0.0&request=GetCapabilities")
                .header(header::IF_NONE_MATCH, etag.clone())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(resp.headers().get(header::ETAG).cloned().unwrap(), etag);
    assert!(body_str(resp).await.is_empty());
}

#[tokio::test]
async fn wmts_get_tile_503_without_manifest() {
    // a syntactically valid GetTile parses cleanly; the runtime then
    // responds 503 because no manifest is loaded.
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri(
                    "/wmts?service=WMTS&version=1.0.0&request=GetTile&layer=a&style=&\
                     format=image/png&tilematrixset=dk_25832&tilematrix=0&tilecol=0&tilerow=0",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = body_str(resp).await;
    assert!(body.contains("ExceptionReport"));
    assert!(!body.contains("ServiceExceptionReport"));
}

#[tokio::test]
async fn wmts_rest_get_tile_503_without_manifest() {
    // a syntactically valid REST GetTile parses cleanly; the runtime then
    // responds 503 because no manifest is loaded.
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wmts/a/default/dk_25832/0/0/0.png")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = body_str(resp).await;
    assert!(body.contains("ExceptionReport"));
}

#[tokio::test]
async fn wmts_rest_invalid_ext_400() {
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wmts/a/default/dk_25832/0/0/0.tiff")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_str(resp).await;
    assert!(body.contains(r#"exceptionCode="InvalidParameterValue""#));
    assert!(body.contains(r#"locator="format""#));
}

#[tokio::test]
async fn wmts_rest_missing_ext_400() {
    // path captures a final segment without a `.`; the handler rejects
    // before reaching the parser.
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wmts/a/default/dk_25832/0/0/0")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn wmts_rest_unknown_tms_400_with_locator() {
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wmts/a/default/nope/0/0/0.png")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_str(resp).await;
    assert!(body.contains(r#"locator="tilematrixset""#));
}

#[tokio::test]
async fn wmts_invalid_tms_is_400_with_locator() {
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri(
                    "/wmts?request=GetTile&layer=a&format=image/png&tilematrixset=nope&\
                     tilematrix=0&tilecol=0&tilerow=0",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_str(resp).await;
    assert!(body.contains(r#"exceptionCode="InvalidParameterValue""#));
    assert!(body.contains(r#"locator="tilematrixset""#));
}
