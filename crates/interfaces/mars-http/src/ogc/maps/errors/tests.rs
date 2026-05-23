#![allow(clippy::unwrap_used)]

use axum::http::{StatusCode, header};
use mars_config::ServiceOp;
use mars_ogc_maps::OgcMapsError;
use mars_types::LayerId;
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
    let resp = ogc_maps_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcMapsError::MissingParam("bbox"),
    );
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json",
    );
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-maps/missing-param"),
    );
    assert_ne!(body.get("type").and_then(Value::as_str), Some("about:blank"));
}

#[tokio::test]
async fn invalid_param_carries_stable_type_uri() {
    let resp = ogc_maps_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcMapsError::InvalidParam {
            name: "width",
            reason: "negative".into(),
        },
    );
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-maps/invalid-param"),
    );
}

#[tokio::test]
async fn style_not_found_carries_stable_type_uri() {
    let resp = ogc_maps_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcMapsError::StyleNotFound {
            collection: "demo".into(),
            style: "vintage".into(),
        },
    );
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-maps/style-not-found"),
    );
}

#[tokio::test]
async fn unsupported_media_type_carries_stable_type_uri() {
    let resp = ogc_maps_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcMapsError::UnsupportedMediaType("xyz".into()),
    );
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-maps/unsupported-media-type"),
    );
}

#[tokio::test]
async fn collection_not_found_helper_uses_stable_type_uri() {
    let resp = ogc_maps_collection_not_found("demo");
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-maps/collection-not-found"),
    );
}

// denied-vs-absent: the wire response for an operation denied on an existing
// layer must be byte-identical to the response for an absent collection of
// the same id, including status, content-type, and full body.
#[tokio::test]
async fn denied_operation_indistinguishable_from_absent_collection() {
    let layer_id = "secret";
    let denied = ogc_maps_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcMapsError::OperationNotPermitted {
            layer: LayerId::new(layer_id),
            op: ServiceOp::OgcMapsGetMap,
        },
    );
    let absent = ogc_maps_collection_not_found(layer_id);

    assert_eq!(denied.status(), absent.status());
    assert_eq!(denied.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        denied.headers().get(header::CONTENT_TYPE),
        absent.headers().get(header::CONTENT_TYPE),
    );

    let denied_bytes = body_bytes(denied).await;
    let absent_bytes = body_bytes(absent).await;
    assert_eq!(
        denied_bytes, absent_bytes,
        "denied vs absent must be byte-identical on the wire",
    );
}

#[tokio::test]
async fn too_many_collections_carries_stable_type_uri() {
    let resp = ogc_maps_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcMapsError::TooManyCollections { got: 12, max: 8 },
    );
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-maps/too-many-collections"),
    );
    assert_eq!(body.get("title").and_then(Value::as_str), Some("Too many collections"));
}

// the CollectionNotFound variant must also route through the helper so its
// body matches the denied path exactly.
#[tokio::test]
async fn collection_not_found_variant_matches_helper() {
    let id = "demo";
    let from_variant = ogc_maps_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcMapsError::CollectionNotFound(id.into()),
    );
    let from_helper = ogc_maps_collection_not_found(id);
    assert_eq!(from_variant.status(), from_helper.status());
    let v = body_bytes(from_variant).await;
    let h = body_bytes(from_helper).await;
    assert_eq!(v, h);
}
