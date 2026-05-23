//! CORS policy at the router boundary: no policy emits no header; wildcard
//! and explicit-origin policies reflect their respective Origin values.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use axum::body::Body;
use axum::http::Request;
use mars_config::CorsConfig;
use tower::ServiceExt;

use crate::test_support::*;

#[tokio::test]
async fn cors_absent_means_no_header() {
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .header("Origin", "https://example.org")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(resp.headers().get("access-control-allow-origin").is_none());
}

#[tokio::test]
async fn cors_wildcard_reflects_any_origin() {
    let app = router_with_cors(Some(CorsConfig {
        allow_origins: vec!["*".to_owned()],
        allow_methods: vec!["GET".to_owned(), "HEAD".to_owned()],
        max_age_seconds: Some(600),
    }));
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .header("Origin", "https://example.org")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let allow = resp.headers().get("access-control-allow-origin").cloned();
    assert_eq!(allow.as_ref().map(|v| v.to_str().unwrap()), Some("*"));
}

#[tokio::test]
async fn cors_explicit_origin_reflects_match() {
    let app = router_with_cors(Some(CorsConfig {
        allow_origins: vec!["https://maps.example.org".to_owned()],
        allow_methods: vec!["GET".to_owned()],
        max_age_seconds: None,
    }));
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .header("Origin", "https://maps.example.org")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let allow = resp.headers().get("access-control-allow-origin").cloned();
    assert_eq!(
        allow.as_ref().map(|v| v.to_str().unwrap()),
        Some("https://maps.example.org")
    );
}
