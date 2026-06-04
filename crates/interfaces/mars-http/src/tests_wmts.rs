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
    let cc = resp.headers().get(header::CACHE_CONTROL).cloned().unwrap();
    assert_eq!(cc, "public, max-age=300");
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
    let cc = resp.headers().get(header::CACHE_CONTROL).cloned().unwrap();
    assert_eq!(cc, "public, max-age=300");
    assert!(body_str(resp).await.is_empty());
}

#[tokio::test]
async fn wmts_capabilities_etag_stable_across_identical_requests() {
    let app = empty_router();
    let uri = "/wmts?service=WMTS&version=1.0.0&request=GetCapabilities";
    let a = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let b = app
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let ea = a.headers().get(header::ETAG).cloned().unwrap();
    let eb = b.headers().get(header::ETAG).cloned().unwrap();
    assert_eq!(ea, eb);
}

#[tokio::test]
async fn wmts_capabilities_etag_changes_with_manifest_body() {
    use std::sync::Arc;

    use mars_observability::Metrics;
    use mars_wms::GfiTemplates;
    use parking_lot::Mutex;

    use crate::{CapabilitiesBundle, InterfacesConfig, WmsCapabilitiesCache, router};

    let metrics = Metrics::new().unwrap();
    let body = Arc::new(Mutex::new("<wmtscaps>v1</wmtscaps>".to_owned()));
    let wmts = mutable_cache(body.clone());
    let app = router(
        empty_runtime(&metrics),
        CapabilitiesBundle {
            wms: WmsCapabilitiesCache {
                v111: fixed_cache("<wmscaps111/>"),
                v130: fixed_cache("<wmscaps/>"),
            },
            wmts: wmts.clone(),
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
    let uri = "/wmts?service=WMTS&version=1.0.0&request=GetCapabilities";
    let r1 = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let e1 = r1.headers().get(header::ETAG).cloned().unwrap();
    *body.lock() = "<wmtscaps>v2</wmtscaps>".to_owned();
    wmts.invalidate(test_manifest());
    let r2 = app
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let e2 = r2.headers().get(header::ETAG).cloned().unwrap();
    assert_ne!(e1, e2);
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

#[tokio::test]
async fn wmts_get_feature_info_503_without_manifest() {
    // a syntactically valid GFI parses cleanly; the runtime then responds
    // NotReady (no manifest loaded), which the handler renders as a 503
    // OWS ExceptionReport.
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri(
                    "/wmts?service=WMTS&version=1.0.0&request=GetFeatureInfo&layer=a&style=&\
                     format=image/png&tilematrixset=dk_25832&tilematrix=0&tilecol=0&tilerow=0&\
                     i=8&j=8&infoformat=text/plain",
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
async fn wmts_get_feature_info_missing_infoformat_400() {
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri(
                    "/wmts?service=WMTS&version=1.0.0&request=GetFeatureInfo&layer=a&style=&\
                     format=image/png&tilematrixset=dk_25832&tilematrix=0&tilecol=0&tilerow=0&\
                     i=4&j=4",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_str(resp).await;
    assert!(body.contains(r#"exceptionCode="MissingParameterValue""#));
    assert!(body.contains(r#"locator="infoformat""#));
}

#[tokio::test]
async fn wmts_get_feature_info_pixel_out_of_range_400() {
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri(
                    "/wmts?service=WMTS&version=1.0.0&request=GetFeatureInfo&layer=a&style=&\
                     format=image/png&tilematrixset=dk_25832&tilematrix=0&tilecol=0&tilerow=0&\
                     i=999&j=10&infoformat=text/plain",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_str(resp).await;
    assert!(body.contains(r#"exceptionCode="InvalidParameterValue""#));
}

#[tokio::test]
async fn wmts_rest_feature_info_503_without_manifest() {
    // the advertised resource URL parses cleanly; the runtime then responds
    // 503 because no manifest is loaded. proves the route is real.
    // parity_tms is a 16x16 tile, so the pixel must stay below 16.
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wmts/a/default/dk_25832/0/0/0/8/8.txt")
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
async fn wmts_rest_feature_info_unknown_ext_400() {
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wmts/a/default/dk_25832/0/0/0/8/8.xml")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_str(resp).await;
    assert!(body.contains(r#"locator="infoformat""#));
}

#[tokio::test]
async fn wmts_rest_feature_info_pixel_out_of_range_400() {
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wmts/a/default/dk_25832/0/0/0/8/99.txt")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_str(resp).await;
    assert!(body.contains(r#"exceptionCode="InvalidParameterValue""#));
}

#[tokio::test]
async fn wmts_rest_feature_info_denied_layer_4xx() {
    use std::collections::BTreeMap;

    use mars_types::LayerId;
    use mars_wmts::WmtsLayerPolicy;

    use crate::test_support::{router_with_wmts_cfg, test_wmts_cfg_with};

    let mut cfg = test_wmts_cfg_with("dk_25832");
    cfg.layer_policies = BTreeMap::from([(
        LayerId::new("a"),
        WmtsLayerPolicy {
            get_tile: true,
            get_capabilities: true,
            get_feature_info: false,
        },
    )]);
    let app = router_with_wmts_cfg(cfg);
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wmts/a/default/dk_25832/0/0/0/8/8.txt")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let body = body_str(resp).await;
    assert!(body.contains("ExceptionReport"));
}
