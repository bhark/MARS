//! WMS surface tests: GetCapabilities (per-version + ETag + swap),
//! GetMap / GetLegendGraphic / GetFeatureInfo error envelopes, exceptions
//! handling, and the 4xx-metric counter shape.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use mars_observability::Metrics;
use mars_wms::GfiTemplates;
use parking_lot::Mutex;
use tower::ServiceExt;

use crate::test_support::*;
use crate::{CapabilitiesBundle, InterfacesConfig, WmsCapabilitiesCache, router};

#[tokio::test]
async fn wms_capabilities_200() {
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wms?service=WMS&version=1.3.0&request=GetCapabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned();
    assert_eq!(ct.unwrap(), "application/xml");
    assert!(resp.headers().get(header::ETAG).is_some(), "etag header expected");
    let cc = resp.headers().get(header::CACHE_CONTROL).cloned().unwrap();
    assert_eq!(cc, "public, max-age=300");
}

#[tokio::test]
async fn wms_capabilities_etag_stable_across_identical_requests() {
    for version in WMS_VERSIONS {
        let app = empty_router();
        let uri = format!("/wms?service=WMS&version={version}&request=GetCapabilities");
        let a = app
            .clone()
            .oneshot(Request::builder().uri(uri.as_str()).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let b = app
            .oneshot(Request::builder().uri(uri.as_str()).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let ea = a.headers().get(header::ETAG).cloned().unwrap();
        let eb = b.headers().get(header::ETAG).cloned().unwrap();
        assert_eq!(ea, eb, "{version}");
    }
}

#[tokio::test]
async fn wms_capabilities_etag_changes_with_manifest_body() {
    // proxy for `manifest_version` participating in the etag: swap the
    // rendered body via the mutable cache + invalidate, and confirm the
    // strong validator differs across versions.
    let metrics = Metrics::new().unwrap();
    let body = Arc::new(Mutex::new("<caps>v1</caps>".to_owned()));
    let v130 = mutable_cache(body.clone());
    let app = router(
        empty_runtime(&metrics),
        CapabilitiesBundle {
            wms: WmsCapabilitiesCache {
                v111: fixed_cache("<caps111>v1</caps111>"),
                v130: v130.clone(),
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
    let uri = "/wms?service=WMS&version=1.3.0&request=GetCapabilities";
    let r1 = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let e1 = r1.headers().get(header::ETAG).cloned().unwrap();
    *body.lock() = "<caps>v2</caps>".to_owned();
    v130.invalidate(test_manifest());
    let r2 = app
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let e2 = r2.headers().get(header::ETAG).cloned().unwrap();
    assert_ne!(e1, e2, "etag must change when capabilities body changes");
}

#[tokio::test]
async fn wms_capabilities_304_on_matching_etag_per_version() {
    for version in WMS_VERSIONS {
        let app = empty_router();
        let uri = format!("/wms?service=WMS&version={version}&request=GetCapabilities");
        let first = app
            .clone()
            .oneshot(Request::builder().uri(uri.as_str()).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let etag = first.headers().get(header::ETAG).cloned().unwrap();
        let resp = app
            .oneshot(
                Request::builder()
                    .uri(uri.as_str())
                    .header(header::IF_NONE_MATCH, etag.clone())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_MODIFIED, "{version}");
        assert_eq!(resp.headers().get(header::ETAG).cloned().unwrap(), etag, "{version}");
        let cc = resp.headers().get(header::CACHE_CONTROL).cloned().unwrap();
        assert_eq!(cc, "public, max-age=300", "{version}");
        assert!(body_str(resp).await.is_empty(), "{version}");
    }
}

#[tokio::test]
async fn wms_capabilities_reflects_swap() {
    let metrics = Metrics::new().unwrap();
    let body = Arc::new(Mutex::new("<caps>v1</caps>".to_owned()));
    let caps = mutable_cache(body.clone());
    let app = router(
        empty_runtime(&metrics),
        CapabilitiesBundle {
            wms: WmsCapabilitiesCache {
                v111: fixed_cache("<caps111>v1</caps111>"),
                v130: caps.clone(),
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
    *body.lock() = "<caps>v2</caps>".to_owned();
    caps.invalidate(test_manifest());
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wms?service=WMS&version=1.3.0&request=GetCapabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(body_str(resp).await.contains("v2"));
}

#[tokio::test]
async fn wms_invalid_400() {
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wms?request=GetMap")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
    assert!(ct.to_str().unwrap().starts_with("text/xml"));
    let body = body_str(resp).await;
    assert!(body.contains("ServiceExceptionReport"));
    assert!(body.contains(r#"code="MissingParameterValue""#));
    // default version tag when the client did not pin one
    assert!(body.contains(r#"version="1.3.0""#));
}

#[tokio::test]
async fn wms_111_capabilities_served_separately() {
    // negotiate version=1.1.1 and confirm we get the v111-tagged stub
    // rather than the 1.3.0 document.
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wms?service=WMS&version=1.1.1&request=GetCapabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    assert!(body.contains("<wmscaps111/>"), "got: {body}");
}

#[tokio::test]
async fn wms_error_envelope_tags_negotiated_version() {
    // both pinned versions must round-trip into the ServiceExceptionReport
    // envelope. supersedes the 1.3.0-only wms_error_tags_requested_version.
    for version in WMS_VERSIONS {
        let app = empty_router();
        let resp = app
            .oneshot(
                Request::builder()
                    .uri(format!("/wms?service=WMS&version={version}&request=GetMap").as_str())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{version}");
        let body = body_str(resp).await;
        assert!(body.contains(&format!(r#"version="{version}""#)), "{version}: {body}");
        assert!(body.contains(r#"code="MissingParameterValue""#), "{version}: {body}");
    }
}

#[tokio::test]
async fn wms_get_map_503_without_manifest_per_version() {
    for version in WMS_VERSIONS {
        let app = empty_router();
        let uri = wms_uri(
            version,
            "GetMap",
            &[
                ("layers", "a"),
                ("styles", ""),
                ("crs", "EPSG:25832"),
                ("bbox", "0,0,10,10"),
                ("width", "16"),
                ("height", "16"),
                ("format", "image/png"),
            ],
        );
        let resp = app
            .oneshot(Request::builder().uri(uri.as_str()).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE, "{version}");
        let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
        assert!(ct.to_str().unwrap().starts_with("text/xml"), "{version}");
        let body = body_str(resp).await;
        assert!(body.contains("ServiceExceptionReport"), "{version}: {body}");
        assert!(body.contains(&format!(r#"version="{version}""#)), "{version}: {body}");
        // NotReady carries no code attribute by design.
        assert!(!body.contains("code="), "{version}: {body}");
    }
}

#[tokio::test]
async fn wms_get_legend_graphic_503_without_manifest_per_version() {
    // legend rendering needs config from the active state; without a
    // manifest the runtime returns NotReady and the handler maps it to a
    // 503 XML response. the envelope must carry the negotiated version.
    for version in WMS_VERSIONS {
        let app = empty_router();
        let uri = format!("/wms?service=WMS&version={version}&request=GetLegendGraphic&layer=a&format=image/png");
        let resp = app
            .oneshot(Request::builder().uri(uri.as_str()).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE, "{version}");
        let body = body_str(resp).await;
        assert!(body.contains("ServiceExceptionReport"), "{version}: {body}");
        assert!(body.contains(&format!(r#"version="{version}""#)), "{version}: {body}");
    }
}

#[tokio::test]
async fn wms_get_legend_graphic_missing_layer_400_per_version() {
    for version in WMS_VERSIONS {
        let app = empty_router();
        let uri = format!("/wms?service=WMS&version={version}&request=GetLegendGraphic&format=image/png");
        let resp = app
            .oneshot(Request::builder().uri(uri.as_str()).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{version}");
        let body = body_str(resp).await;
        assert!(body.contains(&format!(r#"version="{version}""#)), "{version}: {body}");
    }
}

#[tokio::test]
async fn wms_get_feature_info_503_without_manifest_per_version() {
    // syntactically valid GFI for both versions parses cleanly and
    // dispatches through the gfi path; with no manifest the runtime
    // returns NotReady which the handler translates to 503 XML.
    for version in WMS_VERSIONS {
        let app = empty_router();
        let uri = wms_uri(
            version,
            "GetFeatureInfo",
            &[
                ("layers", "a"),
                ("styles", ""),
                ("crs", "EPSG:25832"),
                ("bbox", "0,0,10,10"),
                ("width", "16"),
                ("height", "16"),
                ("format", "image/png"),
                ("query_layers", "a"),
                ("info_format", "text/plain"),
                ("i", "8"),
                ("j", "8"),
            ],
        );
        let resp = app
            .oneshot(Request::builder().uri(uri.as_str()).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE, "{version}");
        let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
        assert!(ct.to_str().unwrap().starts_with("text/xml"), "{version}");
        let body = body_str(resp).await;
        assert!(body.contains("ServiceExceptionReport"), "{version}: {body}");
        assert!(body.contains(&format!(r#"version="{version}""#)), "{version}: {body}");
    }
}

#[tokio::test]
async fn wms_get_feature_info_invalid_query_layers_400_per_version() {
    for version in WMS_VERSIONS {
        let app = empty_router();
        let uri = wms_uri(
            version,
            "GetFeatureInfo",
            &[
                ("layers", "a"),
                ("styles", ""),
                ("crs", "EPSG:25832"),
                ("bbox", "0,0,10,10"),
                ("width", "16"),
                ("height", "16"),
                ("format", "image/png"),
                ("query_layers", "z"),
                ("info_format", "text/plain"),
                ("i", "8"),
                ("j", "8"),
            ],
        );
        let resp = app
            .oneshot(Request::builder().uri(uri.as_str()).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{version}");
        let body = body_str(resp).await;
        assert!(body.contains(r#"code="InvalidParameterValue""#), "{version}: {body}");
        assert!(body.contains(&format!(r#"version="{version}""#)), "{version}: {body}");
    }
}

#[tokio::test]
async fn wms_exceptions_inimage_returns_200_image_per_version() {
    // exceptions=INIMAGE renders the error message onto a transparent
    // image of the requested dimensions instead of XML; behaviour must
    // be identical for 1.1.1 and 1.3.0.
    for version in WMS_VERSIONS {
        let app = empty_router();
        let uri = wms_uri(
            version,
            "GetMap",
            &[
                ("layers", "a"),
                ("styles", ""),
                ("crs", "EPSG:25832"),
                ("bbox", "0,0,10,10"),
                ("width", "64"),
                ("height", "64"),
                ("format", "image/png"),
                ("exceptions", "INIMAGE"),
            ],
        );
        let resp = app
            .oneshot(Request::builder().uri(uri.as_str()).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{version}");
        let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
        assert_eq!(ct, "image/png", "{version}");
        let body = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        assert!(body.starts_with(b"BLANK"), "{version}: expected encoder fallthrough");
        let mut w = [0u8; 4];
        w.copy_from_slice(&body[5..9]);
        assert_eq!(u32::from_le_bytes(w), 64, "{version}");
    }
}

#[tokio::test]
async fn wms_exceptions_blank_returns_200_image_per_version() {
    for version in WMS_VERSIONS {
        let app = empty_router();
        let uri = wms_uri(
            version,
            "GetMap",
            &[
                ("layers", "a"),
                ("styles", ""),
                ("crs", "EPSG:25832"),
                ("bbox", "0,0,10,10"),
                ("width", "16"),
                ("height", "16"),
                ("format", "image/png"),
                ("exceptions", "BLANK"),
            ],
        );
        let resp = app
            .oneshot(Request::builder().uri(uri.as_str()).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{version}");
        let ct = resp.headers().get(header::CONTENT_TYPE).cloned().unwrap();
        assert_eq!(ct, "image/png", "{version}");
        let body = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        assert!(body.starts_with(b"BLANK"), "{version}: expected encoder fallthrough");
        let mut w = [0u8; 4];
        w.copy_from_slice(&body[5..9]);
        assert_eq!(u32::from_le_bytes(w), 16, "{version}");
    }
}

#[tokio::test]
async fn wms_exceptions_xml_returns_service_exception_per_version() {
    // sanity inverse of the blank test: explicit exceptions=XML still
    // produces a 503 ServiceExceptionReport tagged with the right version.
    for version in WMS_VERSIONS {
        let app = empty_router();
        let uri = wms_uri(
            version,
            "GetMap",
            &[
                ("layers", "a"),
                ("styles", ""),
                ("crs", "EPSG:25832"),
                ("bbox", "0,0,10,10"),
                ("width", "16"),
                ("height", "16"),
                ("format", "image/png"),
                ("exceptions", "XML"),
            ],
        );
        let resp = app
            .oneshot(Request::builder().uri(uri.as_str()).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE, "{version}");
        let body = body_str(resp).await;
        assert!(body.contains("ServiceExceptionReport"), "{version}: {body}");
        assert!(body.contains(&format!(r#"version="{version}""#)), "{version}: {body}");
    }
}

#[tokio::test]
async fn wms_bad_request_records_semantic_400_in_metrics() {
    let app = empty_router();
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/wms?request=GetMap")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let resp = app
        .oneshot(Request::builder().uri("/metrics").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    assert!(body.contains(r#"interface="wms""#));
    assert!(body.contains(r#"status="4xx""#));
}

#[tokio::test]
async fn wms_capabilities_reflects_swap_for_v111() {
    // counterpart to wms_capabilities_reflects_swap: verify the v111
    // cache invalidates and re-renders when the manifest reload kicks
    // (matching the v130 path tested above).
    let metrics = Metrics::new().unwrap();
    let body = Arc::new(Mutex::new("<caps111>v1</caps111>".to_owned()));
    let v111 = mutable_cache(body.clone());
    let app = router(
        empty_runtime(&metrics),
        CapabilitiesBundle {
            wms: WmsCapabilitiesCache {
                v111: v111.clone(),
                v130: fixed_cache("<caps>v1</caps>"),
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
    *body.lock() = "<caps111>v2</caps111>".to_owned();
    v111.invalidate(test_manifest());
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/wms?service=WMS&version=1.1.1&request=GetCapabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_str(resp).await;
    assert!(body.contains("<caps111>v2</caps111>"), "got: {body}");
}

#[tokio::test]
async fn wms_capabilities_isolation_between_versions() {
    // empty_router seeds distinct stub bodies; each version must serve
    // only its own marker. locks dispatch against cross-pollination.
    let app = empty_router();
    let v111 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/wms?service=WMS&version=1.1.1&request=GetCapabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let v130 = app
        .oneshot(
            Request::builder()
                .uri("/wms?service=WMS&version=1.3.0&request=GetCapabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let b111 = body_str(v111).await;
    let b130 = body_str(v130).await;
    assert!(b111.contains("<wmscaps111/>"), "v111 body: {b111}");
    assert!(!b111.contains("<wmscaps/>"), "v111 leaked v130 body: {b111}");
    assert!(b130.contains("<wmscaps/>"), "v130 body: {b130}");
    assert!(!b130.contains("<wmscaps111/>"), "v130 leaked v111 body: {b130}");
}
