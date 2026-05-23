//! Prometheus output surface tests and the bench-feature gate around the
//! `mars_render_stage_seconds` cardinality.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use mars_observability::Metrics;
use tower::ServiceExt;

use crate::test_support::*;

#[tokio::test]
async fn metrics_emits_prometheus_text() {
    let app = empty_router();
    // first request populates a counter line
    let _ = app
        .clone()
        .oneshot(Request::builder().uri("/healthz").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let resp = app
        .oneshot(Request::builder().uri("/metrics").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert!(ct.to_str().unwrap().starts_with("text/plain"));
    let body = body_str(resp).await;
    assert!(body.contains("mars_request_total"));
    assert!(body.contains("interface=\"health\""));
}

/// production builds MUST NOT add a `case` label to `mars_render_stage_seconds`
/// (high cardinality without the bench harness's fixed case set). T5.1 gates
/// the label behind the bench-only `mars-observability/bench` feature; mars-http
/// never enables it, so the production /metrics output should be case-free.
#[tokio::test]
async fn metrics_render_stage_has_no_case_label_in_production() {
    let metrics = Metrics::new().unwrap();
    metrics.observe_render_stage(
        mars_observability::render_stage::PARSE,
        std::time::Duration::from_millis(1),
    );
    let body = metrics.encode_text().unwrap();
    let stage_lines: Vec<&str> = body
        .lines()
        .filter(|l| l.starts_with("mars_render_stage_seconds"))
        .collect();
    assert!(!stage_lines.is_empty(), "expected at least one stage line");
    for line in &stage_lines {
        assert!(!line.contains("case="), "production metric carries case label: {line}");
    }
}
