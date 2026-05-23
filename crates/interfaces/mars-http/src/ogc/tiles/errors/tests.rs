#![allow(clippy::unwrap_used)]

use axum::http::{StatusCode, header};
use mars_config::ServiceOp;
use mars_ogc_tiles::OgcTilesError;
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
    let resp = ogc_tiles_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcTilesError::MissingParam("f"),
    );
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json",
    );
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-tiles/missing-param"),
    );
    assert_ne!(body.get("type").and_then(Value::as_str), Some("about:blank"));
}

#[tokio::test]
async fn invalid_param_carries_stable_type_uri() {
    let resp = ogc_tiles_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcTilesError::InvalidParam {
            name: "bbox",
            reason: "bad".into(),
        },
    );
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-tiles/invalid-param"),
    );
}

#[tokio::test]
async fn unsupported_media_type_carries_stable_type_uri() {
    let resp = ogc_tiles_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcTilesError::UnsupportedMediaType("xyz".into()),
    );
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-tiles/unsupported-media-type"),
    );
}

#[tokio::test]
async fn not_implemented_carries_stable_type_uri() {
    let resp = ogc_tiles_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcTilesError::NotImplemented { what: "tbd".into() },
    );
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-tiles/not-implemented"),
    );
}

#[tokio::test]
async fn collection_not_found_helper_uses_stable_type_uri() {
    let resp = ogc_tiles_collection_not_found("demo");
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-tiles/collection-not-found"),
    );
}

#[tokio::test]
async fn tms_not_found_helper_uses_stable_type_uri() {
    let resp = ogc_tiles_tms_not_found("WorldMercatorWGS84Quad");
    let body = body_json(resp).await;
    assert_eq!(
        body.get("type").and_then(Value::as_str),
        Some("https://mars.example/errors/ogc-tiles/tile-matrix-set-not-found"),
    );
}

// denied-vs-absent: the wire response for an operation denied on an existing
// layer must be byte-identical to the response for an absent collection of
// the same id, including status, content-type, and full body.
#[tokio::test]
async fn denied_operation_indistinguishable_from_absent_collection() {
    let layer_id = "secret";
    let denied = ogc_tiles_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcTilesError::OperationNotPermitted {
            layer: LayerId::new(layer_id),
            op: ServiceOp::OgcTilesGetCollection,
        },
    );
    let absent = ogc_tiles_collection_not_found(layer_id);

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

// the CollectionNotFound variant must also route through the helper so its
// body matches the denied path exactly.
#[tokio::test]
async fn collection_not_found_variant_matches_helper() {
    let id = "demo";
    let from_variant = ogc_tiles_error_response(
        &mars_observability::Metrics::new().unwrap(),
        &OgcTilesError::CollectionNotFound(id.into()),
    );
    let from_helper = ogc_tiles_collection_not_found(id);
    assert_eq!(from_variant.status(), from_helper.status());
    let v = body_bytes(from_variant).await;
    let h = body_bytes(from_helper).await;
    assert_eq!(v, h);
}
