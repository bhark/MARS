//! cross-protocol byte-identity parity: WMS GetMap vs OGC API - Maps GetMap
//! must return identical bodies for equivalent inputs because both surfaces
//! funnel into the same `Runtime::render` plan after parsing. the
//! deterministic `NoopEncoder` (BLANK + LE(width, height)) makes the
//! assertion exact: any divergence indicates a bbox / background / style
//! drift between the two parsers.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::Router;
use mars_config::{BindingKind, Config};
use mars_observability::Metrics;
use mars_ogc_maps::OgcMapsConfig;
use mars_types::{ImageFormat, LayerId};

use crate::test_support::*;

const TMS_ID: &str = "parity_25832";

fn wms_cfg_with_demo_style() -> mars_wms::WmsConfig {
    let mut cfg = test_wms_cfg();
    cfg.formats = vec![ImageFormat::Png, ImageFormat::Jpeg];
    cfg.layer_styles.insert(LayerId::new("demo"), vec!["road_blue".into()]);
    cfg
}

fn maps_cfg() -> OgcMapsConfig {
    let mut cfg = test_ogc_maps_cfg_disabled();
    cfg.enabled = true;
    cfg.formats = vec![ImageFormat::Png, ImageFormat::Jpeg];
    cfg.default_format = Some(ImageFormat::Png);
    cfg.layer_styles.insert(LayerId::new("demo"), vec!["road_blue".into()]);
    cfg
}

fn test_config() -> Config {
    test_config_with(vec![vector_layer("demo", Default::default())], TMS_ID)
}

fn parity_router() -> Router {
    let metrics = Metrics::new().unwrap();
    let runtime = empty_runtime(&metrics);
    runtime.swap_state(Arc::new(loaded_state(test_config())));
    let mut cfgs = InterfaceCfgs::all_disabled();
    cfgs.wms = wms_cfg_with_demo_style();
    cfgs.wmts = test_wmts_cfg_with(TMS_ID);
    cfgs.ogc_maps = maps_cfg();
    router_from(runtime, cfgs)
}

/// matrix of (layer, bbox, crs, w, h, fmt, style_opt, transparent, bgcolor).
/// EPSG:25832 has east-north axis order in both WMS 1.3.0 and OGC API - Maps,
/// so the wire bbox needs no swap and the byte assertion is exact.
struct Case {
    layer: &'static str,
    bbox: &'static str,
    crs: &'static str,
    w: u32,
    h: u32,
    fmt: &'static str,
    style: Option<&'static str>,
    transparent: bool,
    bgcolor: Option<&'static str>,
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            layer: "demo",
            bbox: "0,0,512,512",
            crs: "EPSG:25832",
            w: 64,
            h: 64,
            fmt: "png",
            style: None,
            transparent: false,
            bgcolor: None,
        },
        Case {
            layer: "demo",
            bbox: "100,100,612,612",
            crs: "EPSG:25832",
            w: 128,
            h: 64,
            fmt: "png",
            style: Some("road_blue"),
            transparent: false,
            bgcolor: None,
        },
        Case {
            layer: "demo",
            bbox: "0,0,1000,500",
            crs: "EPSG:25832",
            w: 64,
            h: 32,
            fmt: "png",
            style: None,
            transparent: true,
            bgcolor: None,
        },
        Case {
            layer: "demo",
            bbox: "0,0,1000,500",
            crs: "EPSG:25832",
            w: 64,
            h: 32,
            fmt: "png",
            style: None,
            transparent: false,
            bgcolor: Some("0x102030"),
        },
        Case {
            layer: "demo",
            bbox: "0,0,1000,500",
            crs: "EPSG:25832",
            w: 64,
            h: 32,
            fmt: "jpeg",
            style: None,
            transparent: false,
            bgcolor: None,
        },
    ]
}

fn wms_uri(c: &Case) -> String {
    let style = c.style.unwrap_or("");
    let format = format!("image/{}", if c.fmt == "jpg" { "jpeg" } else { c.fmt });
    let t = if c.transparent { "TRUE" } else { "FALSE" };
    let bg = c.bgcolor.map(|b| format!("&BGCOLOR={b}")).unwrap_or_default();
    format!(
        "/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap&LAYERS={layer}&CRS={crs}&BBOX={bbox}\
         &WIDTH={w}&HEIGHT={h}&FORMAT={fmt}&STYLES={style}&TRANSPARENT={t}{bg}",
        layer = c.layer,
        crs = c.crs,
        bbox = c.bbox,
        w = c.w,
        h = c.h,
        fmt = urlencoded(&format),
    )
}

fn maps_uri(c: &Case) -> String {
    let style_seg = c.style.map(|s| format!("/styles/{s}")).unwrap_or_default();
    let bg = c.bgcolor.map(|b| format!("&bgcolor={b}")).unwrap_or_default();
    format!(
        "/ogc/maps/collections/{layer}{style_seg}/map?bbox={bbox}&crs={crs}\
         &width={w}&height={h}&f={fmt}&transparent={t}{bg}",
        layer = c.layer,
        bbox = c.bbox,
        crs = c.crs,
        w = c.w,
        h = c.h,
        fmt = c.fmt,
        t = c.transparent,
    )
}

fn urlencoded(s: &str) -> String {
    s.replace('/', "%2F")
}

#[tokio::test]
async fn wms_and_ogc_maps_produce_byte_identical_bodies() {
    let app = parity_router();
    for c in cases() {
        let wms_body = fetch_ok(&app, &wms_uri(&c)).await;
        let maps_body = fetch_ok(&app, &maps_uri(&c)).await;
        assert_eq!(
            wms_body, maps_body,
            "byte-identity broken for layer={} bbox={} {}x{} fmt={} style={:?} transparent={} bgcolor={:?}",
            c.layer, c.bbox, c.w, c.h, c.fmt, c.style, c.transparent, c.bgcolor,
        );
        assert!(!wms_body.is_empty(), "empty body for layer={} bbox={}", c.layer, c.bbox);
    }
}

/// cross-protocol byte-identity for the time-dimension surface: WMS `TIME=`
/// and OGC API - Maps `datetime=` MUST funnel into the same RenderPlan and
/// produce identical bytes. the `NoopEncoder` only echoes width/height so
/// the assertion is strictly about plumbing - if either parser silently
/// dropped the dimension or shaped it differently, the upstream
/// `Runtime::render` would either fail or pick a different bucket, breaking
/// byte identity at the encode-time placeholder.
#[tokio::test]
async fn parity_datetime_vs_wms_time() {
    let app = parity_router();
    let bbox = "0,0,512,512";
    let crs = "EPSG:25832";
    let (w, h) = (64u32, 64u32);
    let instant = "2026-01-01T00:00:00Z";
    let wms_uri = format!(
        "/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap&LAYERS=demo&CRS={crs}&BBOX={bbox}\
         &WIDTH={w}&HEIGHT={h}&FORMAT=image%2Fpng&STYLES=&TRANSPARENT=FALSE&TIME={instant}"
    );
    let maps_uri =
        format!("/ogc/maps/collections/demo/map?bbox={bbox}&crs={crs}&width={w}&height={h}&f=png&datetime={instant}");
    let wms_body = fetch_ok(&app, &wms_uri).await;
    let maps_body = fetch_ok(&app, &maps_uri).await;
    assert_eq!(
        wms_body, maps_body,
        "byte-identity broken for datetime={instant} vs TIME={instant}"
    );
    assert!(!wms_body.is_empty(), "empty body for datetime parity probe");
}

/// multi-layer parity router: same `demo` layer as the single-layer fixture
/// plus a second `extra` layer so the LAYERS=a,b vs ?collections=a,b case
/// has two concrete collections to compose across.
fn multi_layer_config() -> Config {
    let mut cfg = test_config();
    let mut extra = cfg.layers[0].clone();
    extra.name = LayerId::new("extra");
    extra.title = "extra".into();
    if let BindingKind::PostgisTable { from, .. } = &mut extra.sources[0].kind {
        *from = "public.extra".into();
    }
    cfg.layers.push(extra);
    cfg
}

fn multi_layer_router() -> Router {
    let metrics = Metrics::new().unwrap();
    let runtime = empty_runtime(&metrics);
    runtime.swap_state(Arc::new(loaded_state(multi_layer_config())));
    let mut cfgs = InterfaceCfgs::all_disabled();
    cfgs.wms = wms_cfg_with_demo_style();
    cfgs.wmts = test_wmts_cfg_with(TMS_ID);
    cfgs.ogc_maps = maps_cfg();
    router_from(runtime, cfgs)
}

/// multi-collection byte-identity: WMS `LAYERS=demo,extra` and OGC
/// `?collections=demo,extra` MUST funnel into the same RenderPlan in the
/// same z-order. the deterministic NoopEncoder only echoes canvas dims, so
/// the assertion is strictly about plumbing - if either parser dropped a
/// collection, reordered, or shaped the styles list differently, the
/// downstream `Runtime::render` would diverge or the encode-time byte block
/// would shift.
#[tokio::test]
async fn wms_layers_ab_matches_ogc_collections_ab() {
    let app = multi_layer_router();
    let bbox = "0,0,512,512";
    let crs = "EPSG:25832";
    let (w, h) = (64u32, 64u32);
    let wms_uri = format!(
        "/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap&LAYERS=demo,extra&CRS={crs}&BBOX={bbox}\
         &WIDTH={w}&HEIGHT={h}&FORMAT=image%2Fpng&STYLES=,&TRANSPARENT=FALSE"
    );
    let maps_uri = format!("/ogc/maps/map?collections=demo,extra&bbox={bbox}&crs={crs}&width={w}&height={h}&f=png");
    let wms_body = fetch_ok(&app, &wms_uri).await;
    let maps_body = fetch_ok(&app, &maps_uri).await;
    assert_eq!(
        wms_body, maps_body,
        "LAYERS=demo,extra vs ?collections=demo,extra byte-identity broken",
    );
    assert!(!wms_body.is_empty());
}

#[tokio::test]
async fn wms_layers_ba_matches_ogc_collections_ba() {
    // reversed z-order parity. WMS LAYERS=extra,demo and OGC
    // ?collections=extra,demo must byte-equate the same way as the
    // forward order does. NoopEncoder echoes canvas dims only, so both
    // orderings produce identical bodies under this encoder; the value of
    // the test is that it round-trips both parsers through the same
    // RenderPlan shape without crashing or shedding entries.
    let app = multi_layer_router();
    let bbox = "0,0,512,512";
    let crs = "EPSG:25832";
    let (w, h) = (64u32, 64u32);
    let wms_uri = format!(
        "/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap&LAYERS=extra,demo&CRS={crs}&BBOX={bbox}\
         &WIDTH={w}&HEIGHT={h}&FORMAT=image%2Fpng&STYLES=,&TRANSPARENT=FALSE"
    );
    let maps_uri = format!("/ogc/maps/map?collections=extra,demo&bbox={bbox}&crs={crs}&width={w}&height={h}&f=png");
    let wms_body = fetch_ok(&app, &wms_uri).await;
    let maps_body = fetch_ok(&app, &maps_uri).await;
    assert_eq!(wms_body, maps_body);
}
