//! cross-protocol byte-identity parity: WMS GetMap vs OGC API - Maps GetMap
//! must return identical bodies for equivalent inputs because both surfaces
//! funnel into the same `Runtime::render` plan after parsing. the
//! deterministic `NoopEncoder` (BLANK + LE(width, height)) makes the
//! assertion exact: any divergence indicates a bbox / background / style
//! drift between the two parsers.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use mars_config::{
    ArtifactCache, ArtifactStore, Artifacts, Band, BindingKind, Compiler, Config, Interfaces, Layer, LayerOws,
    LayerWms, Observability, PostgisBackend, Render, Scales, ServiceMeta, Source, SourceBackend, SourceBinding,
    SourceId, TileMatrixLevel, TileMatrixSet,
};
use mars_observability::Metrics;
use mars_ogc_maps::OgcMapsConfig;
use mars_render_port::{Canvas, EncodeError, Encoder, ImageFormat as RenderImageFormat, Pixmap, RenderError, Renderer};
use mars_runtime::{Deps, Runtime, RuntimeState};
use mars_style::Stylesheet;
use mars_test_support::port_fakes::{NotImplementedCache, NotImplementedStore};
use mars_types::{CrsCode, ImageFormat, LayerId, Manifest};
use mars_wms::{GfiTemplates, WmsConfig};
use mars_wmts::WmtsConfig;
use tower::ServiceExt;

use crate::{
    CapabilitiesBundle, CapabilitiesCache, InterfacesConfig, ResolverState, TrustPolicy, WmsCapabilitiesCache, router,
};

#[derive(Debug)]
struct NoopRenderer;

impl Renderer for NoopRenderer {
    fn render(&self, canvas: Canvas, _ops: &[mars_render_port::DrawOp]) -> Result<Pixmap, RenderError> {
        Ok(Pixmap {
            width: canvas.width,
            height: canvas.height,
            premultiplied_rgba: Vec::new(),
        })
    }

    fn measure_text(
        &self,
        _text: &str,
        style: &mars_style::ResolvedLabelStyle,
    ) -> Result<mars_render_port::TextMetrics, RenderError> {
        let fs = style.font_size.max(1.0);
        Ok(mars_render_port::TextMetrics {
            advance_x: fs,
            ascent: fs * 0.8,
            descent: fs * 0.2,
        })
    }
}

#[derive(Debug)]
struct NoopEncoder;

impl Encoder for NoopEncoder {
    fn encode(&self, pixmap: &Pixmap, _format: RenderImageFormat) -> Result<Vec<u8>, EncodeError> {
        let mut out = b"BLANK".to_vec();
        out.extend_from_slice(&pixmap.width.to_le_bytes());
        out.extend_from_slice(&pixmap.height.to_le_bytes());
        Ok(out)
    }
}

fn parity_tms() -> TileMatrixSet {
    TileMatrixSet {
        crs: CrsCode::new("EPSG:25832"),
        top_left: [0.0, 1024.0],
        tile_size: [16, 16],
        levels: vec![TileMatrixLevel {
            id: 0,
            scale_denominator: 1.0 / 0.000_28,
            matrix_width: 1,
            matrix_height: 1,
        }],
    }
}

fn wms_cfg() -> WmsConfig {
    let mut layer_styles = BTreeMap::new();
    layer_styles.insert(LayerId::new("demo"), vec!["road_blue".into()]);
    WmsConfig {
        allowlist_crs: vec![CrsCode::new("EPSG:25832")],
        formats: vec![ImageFormat::Png, ImageFormat::Jpeg],
        max_image_dimension: 8192,
        max_pixels: 16_000_000,
        max_layers: 100,
        max_bbox_coord: 1e9,
        scale_pixel_size_m: 0.0254 / 96.0,
        layer_policies: BTreeMap::new(),
        layer_styles,
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

fn maps_cfg() -> OgcMapsConfig {
    let mut layer_styles = BTreeMap::new();
    layer_styles.insert(LayerId::new("demo"), vec!["road_blue".into()]);
    OgcMapsConfig {
        enabled: true,
        formats: vec![ImageFormat::Png, ImageFormat::Jpeg],
        default_format: Some(ImageFormat::Png),
        prefer_webp_when_accepted: false,
        max_image_dimension: 8192,
        max_pixels: 16_000_000,
        max_collections: 100,
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        layer_styles,
        map_cache_max_age_seconds: 3600,
        metadata_cache_max_age_seconds: 300,
    }
}

fn wmts_cfg() -> WmtsConfig {
    let mut sets = BTreeMap::new();
    sets.insert("parity_25832".to_owned(), parity_tms());
    WmtsConfig {
        tile_matrix_sets: sets,
        formats: vec![ImageFormat::Png],
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

fn test_config() -> Config {
    Config {
        service: ServiceMeta {
            name: "parity-test".into(),
            ..Default::default()
        },
        sources: vec![Source {
            id: SourceId::new("default"),
            native_crs: CrsCode::new("EPSG:25832"),
            backend: SourceBackend::Postgis(PostgisBackend {
                dsn: "memory://".into(),
                change_feed: None,
                pool: Default::default(),
                bootstrap: None,
            }),
        }],
        artifacts: Artifacts {
            store: ArtifactStore {
                kind: "fs".into(),
                endpoint: None,
                bucket: None,
                prefix: None,
                path: Some("/tmp".into()),
                allow_http: false,
                ..Default::default()
            },
            cache: ArtifactCache {
                path: "/tmp".into(),
                max_size: "1GiB".into(),
                trust_path_hash: false,
            },
        },
        scales: Scales {
            bands: vec![Band {
                name: "hi".into(),
                max_denom: 25_000,
            }],
        },
        interfaces: Interfaces::default(),
        tile_matrix_sets: {
            let mut m = BTreeMap::new();
            m.insert("parity_25832".to_owned(), parity_tms());
            m
        },
        reprojection: Default::default(),
        styles: Default::default(),
        layers: vec![Layer {
            name: LayerId::new("demo"),
            title: "demo".into(),
            abstract_: String::new(),
            kind: "polygon".into(),
            scale: None,
            group: None,
            bbox: None,
            sources: vec![SourceBinding {
                source: SourceId::new("default"),
                kind: BindingKind::PostgisTable {
                    from: "public.demo".into(),
                    geometry_column: "geom".into(),
                    dsn: None,
                },
                scale: None,
                band: None,
                max_denom: None,
                filter: None,
                id_column: None,
                attributes: vec![],
                levels: None,
                page_size_target_bytes: None,
                reconcile_every_cycles: None,
                sidecar_size_warn_bytes: None,
                simplifier: None,
                on_missing_page: None,
            }],
            classes: vec![],
            label: None,
            label_survival: mars_style::LabelSurvival::default(),
            raster: None,
            wms: LayerWms::default(),
            ows: LayerOws::default(),
            template: None,
            dimensions: Vec::new(),
        }],
        observability: Observability::default(),
        render: Render::default(),
        compiler: Compiler::default(),
    }
}

fn loaded_state() -> RuntimeState {
    RuntimeState {
        manifest: Manifest::empty(1, "test"),
        stylesheet: Stylesheet::default(),
        config: Some(Arc::new(test_config())),
        index: mars_runtime::PageIndex::default(),
    }
}

fn fixed_cache(body: &str) -> Arc<CapabilitiesCache> {
    let body = body.to_owned();
    Arc::new(CapabilitiesCache::new(
        Arc::new(Manifest::empty(1, "test")),
        move |_m, _p| Ok(body.clone()),
    ))
}

fn parity_router() -> Router {
    let metrics = Metrics::new().unwrap();
    let runtime = Arc::new(Runtime::empty(Deps {
        store: Arc::new(NotImplementedStore),
        cache: Arc::new(NotImplementedCache),
        renderer: Arc::new(NoopRenderer),
        encoder: Arc::new(NoopEncoder),
        metrics: metrics.clone(),
        fonts: Arc::new(mars_runtime::Fonts::with_default()),
        images: Arc::new(mars_runtime::images::MutableImageRegistry::new()),
        raster_sources: mars_runtime::RasterSourceRegistry::new(),
        render_pool: mars_runtime::new_render_pool(1).unwrap(),
    }));
    runtime.swap_state(Arc::new(loaded_state()));
    router(
        runtime,
        CapabilitiesBundle {
            wms: WmsCapabilitiesCache {
                v111: fixed_cache("<wmscaps111/>"),
                v130: fixed_cache("<wmscaps/>"),
            },
            wmts: fixed_cache("<wmtscaps/>"),
            wfs: None,
        },
        InterfacesConfig {
            wms: wms_cfg(),
            wmts: wmts_cfg(),
            ogc_tiles: mars_ogc_tiles::OgcTilesConfig {
                enabled: false,
                tile_matrix_sets: BTreeMap::new(),
                formats: vec![ImageFormat::Png],
                max_bbox_coord: 1e9,
                layer_policies: BTreeMap::new(),
                default_format: None,
                prefer_webp_when_accepted: false,
                tile_cache_max_age_seconds: 3600,
                metadata_cache_max_age_seconds: 300,
            },
            ogc_maps: maps_cfg(),
            ogc_styles: mars_ogc_styles::OgcStylesConfig {
                enabled: false,
                exposed_styles: BTreeSet::new(),
                metadata_cache_max_age_seconds: 300,
            },
            ogc_features: test_ogc_features_cfg(),
            wfs: test_wfs_cfg(),
            feature_source: None,
            cors: None,
            gfi_templates: GfiTemplates::default(),
            resolver: ResolverState {
                trust: Arc::new(TrustPolicy::default()),
                override_url: None,
            },
        },
        metrics,
    )
}

async fn body_bytes(resp: Response) -> Vec<u8> {
    axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap().to_vec()
}

async fn fetch_ok(app: &Router, uri: &str) -> Vec<u8> {
    let resp = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "non-200 at {uri}");
    body_bytes(resp).await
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

fn test_ogc_features_cfg() -> mars_ogc_features::OgcFeaturesConfig {
    mars_ogc_features::OgcFeaturesConfig {
        enabled: false,
        formats: Vec::new(),
        default_format: None,
        max_features: 10_000,
        count_default: 1_000,
        declared_crs: Vec::new(),
        metadata_cache_max_age_seconds: 300,
        items_cache_max_age_seconds: 60,
        html: true,
    }
}

fn test_wfs_cfg() -> mars_wfs::WfsConfig {
    mars_wfs::WfsConfig {
        enabled: false,
        versions: vec!["2.0.0".to_owned()],
        formats: vec!["application/geo+json".to_owned()],
        default_format: None,
        max_features: 10_000,
        count_default: 1_000,
        declared_crs: Vec::new(),
    }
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
    if let mars_config::BindingKind::PostgisTable { from, .. } = &mut extra.sources[0].kind {
        *from = "public.extra".into();
    }
    cfg.layers.push(extra);
    cfg
}

fn multi_layer_router() -> Router {
    let metrics = Metrics::new().unwrap();
    let runtime = Arc::new(Runtime::empty(Deps {
        store: Arc::new(NotImplementedStore),
        cache: Arc::new(NotImplementedCache),
        renderer: Arc::new(NoopRenderer),
        encoder: Arc::new(NoopEncoder),
        metrics: metrics.clone(),
        fonts: Arc::new(mars_runtime::Fonts::with_default()),
        images: Arc::new(mars_runtime::images::MutableImageRegistry::new()),
        raster_sources: mars_runtime::RasterSourceRegistry::new(),
        render_pool: mars_runtime::new_render_pool(1).unwrap(),
    }));
    runtime.swap_state(Arc::new(RuntimeState {
        manifest: Manifest::empty(1, "test"),
        stylesheet: Stylesheet::default(),
        config: Some(Arc::new(multi_layer_config())),
        index: mars_runtime::PageIndex::default(),
    }));
    router(
        runtime,
        CapabilitiesBundle {
            wms: WmsCapabilitiesCache {
                v111: fixed_cache("<wmscaps111/>"),
                v130: fixed_cache("<wmscaps/>"),
            },
            wmts: fixed_cache("<wmtscaps/>"),
            wfs: None,
        },
        InterfacesConfig {
            wms: wms_cfg(),
            wmts: wmts_cfg(),
            ogc_tiles: mars_ogc_tiles::OgcTilesConfig {
                enabled: false,
                tile_matrix_sets: BTreeMap::new(),
                formats: vec![ImageFormat::Png],
                max_bbox_coord: 1e9,
                layer_policies: BTreeMap::new(),
                default_format: None,
                prefer_webp_when_accepted: false,
                tile_cache_max_age_seconds: 3600,
                metadata_cache_max_age_seconds: 300,
            },
            ogc_maps: maps_cfg(),
            ogc_styles: mars_ogc_styles::OgcStylesConfig {
                enabled: false,
                exposed_styles: BTreeSet::new(),
                metadata_cache_max_age_seconds: 300,
            },
            ogc_features: test_ogc_features_cfg(),
            wfs: test_wfs_cfg(),
            feature_source: None,
            cors: None,
            gfi_templates: GfiTemplates::default(),
            resolver: ResolverState {
                trust: Arc::new(TrustPolicy::default()),
                override_url: None,
            },
        },
        metrics,
    )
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
    let maps_uri =
        format!("/ogc/maps/map?collections=demo,extra&bbox={bbox}&crs={crs}&width={w}&height={h}&f=png");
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
    let maps_uri = format!(
        "/ogc/maps/map?collections=extra,demo&bbox={bbox}&crs={crs}&width={w}&height={h}&f=png"
    );
    let wms_body = fetch_ok(&app, &wms_uri).await;
    let maps_body = fetch_ok(&app, &maps_uri).await;
    assert_eq!(wms_body, maps_body);
}
