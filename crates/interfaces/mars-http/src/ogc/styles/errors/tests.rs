#![allow(clippy::unwrap_used)]

use axum::http::{StatusCode, header};
use mars_ogc_styles::OgcStylesError;
use serde_json::Value;

use super::*;

async fn body_json(resp: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn body_bytes(resp: axum::response::Response) -> Vec<u8> {
    axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap().to_vec()
}

#[tokio::test]
async fn missing_param_carries_stable_type_uri() {
    let resp = ogc_styles_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcStylesError::MissingParam("f"),
    );
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json",
    );
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-styles/missing-param"),
    );
    assert_ne!(body.get("type").and_then(Value::as_str), Some("about:blank"));
}

#[tokio::test]
async fn invalid_param_carries_stable_type_uri() {
    let resp = ogc_styles_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcStylesError::InvalidParam {
            name: "f",
            reason: "bad".into(),
        },
    );
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-styles/invalid-param"),
    );
}

#[tokio::test]
async fn unsupported_media_type_carries_stable_type_uri() {
    let resp = ogc_styles_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcStylesError::UnsupportedMediaType("xyz".into()),
    );
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-styles/unsupported-media-type"),
    );
}

#[tokio::test]
async fn style_not_found_helper_uses_stable_type_uri() {
    let resp = ogc_styles_style_not_found("vintage");
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-styles/style-not-found"),
    );
}

// denied-vs-absent (styles): the existing contract was already that denied
// and absent both produce identical 404 bodies via the StyleNotFound shape.
// confirm the StyleNotFound variant routes through the helper byte-for-byte.
#[tokio::test]
async fn style_not_found_variant_matches_helper() {
    let id = "vintage";
    let from_variant = ogc_styles_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcStylesError::StyleNotFound(id.into()),
    );
    let from_helper = ogc_styles_style_not_found(id);
    assert_eq!(from_variant.status(), from_helper.status());
    let v = body_bytes(from_variant).await;
    let h = body_bytes(from_helper).await;
    assert_eq!(v, h);
}
