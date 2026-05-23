#![allow(clippy::unwrap_used)]

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use mars_observability::Metrics;
use tower::ServiceExt;

use super::router;

#[tokio::test]
async fn healthz_ok() {
    let metrics = Metrics::new().unwrap();
    let app = router(metrics);
    let resp = app
        .oneshot(Request::builder().uri("/healthz").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    assert_eq!(body.as_ref(), b"ok");
}

#[tokio::test]
async fn metrics_emits_prometheus_text() {
    let metrics = Metrics::new().unwrap();
    metrics.observe_render_stage(
        mars_observability::render_stage::PARSE,
        std::time::Duration::from_millis(1),
    );
    let app = router(metrics);
    let resp = app
        .oneshot(Request::builder().uri("/metrics").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert!(ct.to_str().unwrap().starts_with("text/plain"));
    let body = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    let text = String::from_utf8_lossy(&body);
    assert!(text.contains("mars_"), "expected mars_* family in body: {text}");
}

#[tokio::test]
async fn readyz_not_declared() {
    // the slim router intentionally omits /readyz - the compiler has no
    // manifest semantics to gate on.
    let metrics = Metrics::new().unwrap();
    let app = router(metrics);
    let resp = app
        .oneshot(Request::builder().uri("/readyz").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}
