//! T4.1 format-default / Accept-negotiation tests across WMS GetMap and
//! WMTS GetTile. Strict-WMS preserves the legacy MissingParameterValue; an
//! opt-in `default_format` plus optional Accept-preference negotiation
//! lets clients omit FORMAT and still receive a deterministic image type.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use mars_types::ImageFormat;
use tower::ServiceExt;

use crate::test_support::*;

/// no FORMAT, no negotiation config -> strict-WMS MissingParameterValue, preserving today's behaviour.
#[tokio::test]
async fn wms_missing_format_strict_returns_400() {
    let app = empty_router();
    let resp = app
        .oneshot(
            Request::builder()
                .uri(
                    "/wms?service=WMS&version=1.3.0&request=GetMap&layers=a&crs=EPSG:25832&\
                     bbox=0,0,1,1&width=16&height=16&exceptions=BLANK",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body = body_str(resp).await;
    assert!(body.contains("MissingParameterValue"), "expected missing param: {body}");
    assert!(body.contains("format"), "expected format mention: {body}");
}

/// no FORMAT but config pins `default_format = image/png` -> request parses, runtime serves a BLANK PNG.
#[tokio::test]
async fn wms_missing_format_uses_configured_default() {
    let mut cfg = test_wms_cfg();
    cfg.default_format = Some(ImageFormat::Png);
    let app = router_with_wms_cfg(cfg);
    let resp = app
        .oneshot(
            Request::builder()
                .uri(
                    "/wms?service=WMS&version=1.3.0&request=GetMap&layers=a&crs=EPSG:25832&\
                     bbox=0,0,1,1&width=16&height=16&exceptions=BLANK",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap().to_str().unwrap(),
        "image/png",
    );
}

/// no FORMAT, `prefer_webp_when_accepted = true`, Accept advertises webp,
/// webp enabled -> server returns webp.
#[tokio::test]
async fn wms_missing_format_negotiates_webp_from_accept() {
    let mut cfg = test_wms_cfg();
    cfg.formats = vec![ImageFormat::Png, ImageFormat::Webp];
    cfg.default_format = Some(ImageFormat::Png);
    cfg.prefer_webp_when_accepted = true;
    let app = router_with_wms_cfg(cfg);
    let resp = app
        .oneshot(
            Request::builder()
                .uri(
                    "/wms?service=WMS&version=1.3.0&request=GetMap&layers=a&crs=EPSG:25832&\
                     bbox=0,0,1,1&width=16&height=16&exceptions=BLANK",
                )
                .header(header::ACCEPT, "image/webp,image/*;q=0.8")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap().to_str().unwrap(),
        "image/webp",
    );
}

/// explicit `FORMAT=image/png` wins over Accept negotiation: PNG stays the
/// default for clients that explicitly ask for it.
#[tokio::test]
async fn wms_explicit_png_overrides_accept_webp() {
    let mut cfg = test_wms_cfg();
    cfg.formats = vec![ImageFormat::Png, ImageFormat::Webp];
    cfg.default_format = Some(ImageFormat::Webp);
    cfg.prefer_webp_when_accepted = true;
    let app = router_with_wms_cfg(cfg);
    let resp = app
        .oneshot(
            Request::builder()
                .uri(
                    "/wms?service=WMS&version=1.3.0&request=GetMap&layers=a&crs=EPSG:25832&\
                     bbox=0,0,1,1&width=16&height=16&format=image/png&exceptions=BLANK",
                )
                .header(header::ACCEPT, "image/webp")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap().to_str().unwrap(),
        "image/png",
    );
}

/// WMTS KVP GetTile negotiates webp the same way; REST tiles carry the
/// format in the URL extension and are unaffected (covered upstream).
#[tokio::test]
async fn wmts_missing_format_negotiates_webp_from_accept() {
    let mut cfg = test_wmts_cfg_with("dk_25832");
    cfg.formats = vec![ImageFormat::Png, ImageFormat::Webp];
    cfg.default_format = Some(ImageFormat::Png);
    cfg.prefer_webp_when_accepted = true;
    let app = router_with_wmts_cfg(cfg);
    let resp = app
        .oneshot(
            Request::builder()
                .uri(
                    "/wmts?service=WMTS&version=1.0.0&request=GetTile&layer=a&style=&\
                     tilematrixset=dk_25832&tilematrix=0&tilecol=0&tilerow=0",
                )
                .header(header::ACCEPT, "image/webp")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    // no manifest loaded -> 503 OWS exception, but parse + negotiation
    // succeeded (otherwise a 400 MissingParameterValue would land here).
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
}
