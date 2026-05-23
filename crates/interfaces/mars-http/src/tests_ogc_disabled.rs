//! cross-protocol shape of the `application/problem+json` body emitted when
//! an OGC API surface is disabled in config.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use tower::ServiceExt;

use crate::test_support::*;

/// All four OGC API surfaces share one `application/problem+json` body shape
/// when their interface is disabled in config: 503, namespaced `type` URI,
/// fixed slug. Lock that contract here so future per-protocol edits cannot
/// drift the wire shape apart.
#[tokio::test]
async fn disabled_ogc_interfaces_share_problem_json_shape() {
    let app = empty_router();
    let cases: &[(&str, &str)] = &[
        ("/ogc/maps/", "ogc-maps"),
        ("/ogc/styles/", "ogc-styles"),
        ("/ogc/tiles/", "ogc-tiles"),
        ("/ogc/features/", "ogc-features"),
    ];
    for (path, namespace) in cases {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(*path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE, "path {path}");
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/problem+json",
            "path {path}",
        );
        let body = body_str(resp).await;
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["status"].as_u64(), Some(503), "path {path}");
        assert_eq!(v["title"].as_str(), Some("Interface disabled"), "path {path}");
        let type_uri = v["type"].as_str().unwrap_or_default();
        assert!(
            type_uri.contains(&format!("/{namespace}/interface-disabled")),
            "path {path}: type {type_uri} missing namespace {namespace}",
        );
        assert!(v["detail"].is_string(), "path {path}: detail missing");
    }
}
