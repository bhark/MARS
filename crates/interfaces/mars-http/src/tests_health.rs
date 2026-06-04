//! health / readiness / status surface tests.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use mars_observability::Metrics;
use mars_runtime::Runtime;
use mars_wms::GfiTemplates;
use tower::ServiceExt;

use crate::test_support::*;
use crate::{CapabilitiesBundle, InterfacesConfig, WmsCapabilitiesCache, router};

#[tokio::test]
async fn healthz_ok() {
    let app = empty_router();
    let resp = app
        .oneshot(Request::builder().uri("/healthz").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_str(resp).await, "ok");
}

#[tokio::test]
async fn status_reports_request_uri_inference_when_no_forwarded_headers() {
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/status")
                .header("host", "client.example:8080")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    assert!(body.contains(r#""source":"host_header""#), "got: {body}");
    assert!(body.contains(r#""host":"client.example:8080""#), "got: {body}");
}

#[tokio::test]
async fn readyz_503_without_manifest() {
    let app = empty_router();
    let resp = app
        .oneshot(Request::builder().uri("/readyz").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn readyz_200_after_swap_state() {
    let metrics = Metrics::new().unwrap();
    let runtime: Arc<Runtime> = empty_runtime(&metrics);
    let app: Router = router(
        runtime.clone(),
        CapabilitiesBundle {
            wms: WmsCapabilitiesCache {
                v111: fixed_cache("<wmscaps111/>"),
                v130: fixed_cache("<wmscaps/>"),
            },
            wmts: fixed_cache("<wmtscaps/>"),
            wfs: None,
        },
        InterfacesConfig {
            wms: test_wms_cfg(),
            wmts: test_wmts_cfg_with("dk_25832"),
            ogc_tiles: test_ogc_tiles_cfg_disabled(),
            ogc_maps: test_ogc_maps_cfg_disabled(),
            ogc_styles: test_ogc_styles_cfg_disabled(),
            ogc_features: test_ogc_features_cfg_disabled(),
            wfs: test_wfs_cfg_disabled(),
            feature_source: None,
            feature_write_source: None,
            cors: None,
            rate_limit: None,
            gfi_templates: GfiTemplates::default(),
            resolver: test_resolver(),
        },
        metrics,
    );
    runtime.swap_state(Arc::new(ready_state()));

    let resp = app
        .oneshot(Request::builder().uri("/readyz").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}
