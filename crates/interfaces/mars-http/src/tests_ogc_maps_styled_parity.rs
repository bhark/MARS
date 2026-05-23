//! byte-identity parity within the OGC API - Maps surface: the default-style
//! URL (`/ogc/maps/collections/{id}/map`) and the explicit-default-style URL
//! (`/ogc/maps/collections/{id}/styles/{default}/map`) must funnel into the
//! same `Runtime::render` plan once parsed, and therefore return identical
//! status, content-type, and body bytes. the deterministic `NoopEncoder`
//! (BLANK + LE(width, height)) makes the body assertion exact.
//!
//! note: test 2 (default-vs-non-default-style byte differentiation) is not
//! implementable in this fixture - the `NoopEncoder` encodes only canvas
//! dimensions, so two different advertised styles produce identical bytes
//! regardless of the style id chosen. exercising real style differentiation
//! requires a renderer that paints style-dependent pixels, which lives in the
//! parity / e2e suites, not in mars-http unit tests. the reproducibility
//! sub-check (same request twice = same bytes) is included below as that
//! property holds independently of the encoder choice.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::Router;
use axum::http::{StatusCode, header};
use mars_observability::Metrics;
use mars_ogc_maps::OgcMapsConfig;
use mars_types::{ImageFormat, LayerId};

use crate::test_support::*;

// the layer advertises a single style; that style id is the "default style"
// surfaced via the explicit-style url.
const DEFAULT_STYLE: &str = "road_blue";
const TMS_ID: &str = "parity_25832";

fn maps_cfg() -> OgcMapsConfig {
    let mut cfg = test_ogc_maps_cfg_disabled();
    cfg.enabled = true;
    cfg.formats = vec![ImageFormat::Png, ImageFormat::Jpeg];
    cfg.default_format = Some(ImageFormat::Png);
    cfg.layer_styles
        .insert(LayerId::new("demo"), vec![DEFAULT_STYLE.into()]);
    cfg
}

fn styled_parity_router() -> Router {
    let metrics = Metrics::new().unwrap();
    let runtime = empty_runtime(&metrics);
    runtime.swap_state(Arc::new(loaded_state(test_config_with(
        vec![vector_layer("demo", Default::default())],
        TMS_ID,
    ))));
    let mut cfgs = InterfaceCfgs::all_disabled();
    cfgs.wmts = test_wmts_cfg_with(TMS_ID);
    cfgs.ogc_maps = maps_cfg();
    router_from(runtime, cfgs)
}

const MAP_QS: &str = "bbox=0,0,1000,1000&crs=EPSG:25832&width=64&height=64";

#[tokio::test]
async fn default_url_and_explicit_default_style_url_are_byte_identical() {
    let app = styled_parity_router();
    let default_uri = format!("/ogc/maps/collections/demo/map?{MAP_QS}");
    let explicit_uri = format!("/ogc/maps/collections/demo/styles/{DEFAULT_STYLE}/map?{MAP_QS}");

    let default_resp = fetch(&app, &default_uri).await;
    let explicit_resp = fetch(&app, &explicit_uri).await;

    assert_eq!(default_resp.status(), StatusCode::OK, "default url non-200");
    assert_eq!(explicit_resp.status(), StatusCode::OK, "explicit-style url non-200");
    assert_eq!(default_resp.status(), explicit_resp.status(), "status mismatch",);

    let default_ct = default_resp.headers().get(header::CONTENT_TYPE).cloned();
    let explicit_ct = explicit_resp.headers().get(header::CONTENT_TYPE).cloned();
    assert_eq!(default_ct, explicit_ct, "content-type mismatch");
    assert!(
        default_ct
            .as_ref()
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.starts_with("image/")),
        "expected image/* content-type, got {default_ct:?}",
    );

    let default_body = body_bytes(default_resp).await;
    let explicit_body = body_bytes(explicit_resp).await;
    assert!(!default_body.is_empty(), "default url returned empty body");
    assert_eq!(
        default_body, explicit_body,
        "default-style url and explicit-default-style url must produce identical bytes",
    );
}

// reproducibility: the same styled request issued twice must return
// byte-identical responses. this property holds independently of the encoder
// choice and complements the byte-difference assertion that the noop encoder
// cannot express (see file-level note on the skipped test 2 differentiation).
#[tokio::test]
async fn explicit_style_url_is_reproducible() {
    let app = styled_parity_router();
    let uri = format!("/ogc/maps/collections/demo/styles/{DEFAULT_STYLE}/map?{MAP_QS}");

    let first = fetch(&app, &uri).await;
    let second = fetch(&app, &uri).await;

    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(second.status(), StatusCode::OK);
    assert_eq!(
        first.headers().get(header::CONTENT_TYPE),
        second.headers().get(header::CONTENT_TYPE),
    );
    assert_eq!(first.headers().get(header::ETAG), second.headers().get(header::ETAG));

    let a = body_bytes(first).await;
    let b = body_bytes(second).await;
    assert!(!a.is_empty(), "first response empty");
    assert_eq!(a, b, "repeated styled request must yield identical bytes");
}
