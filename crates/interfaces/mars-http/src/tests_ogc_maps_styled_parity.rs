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

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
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

// the layer advertises a single style; that style id is the "default style"
// surfaced via the explicit-style url.
const DEFAULT_STYLE: &str = "road_blue";

fn wms_cfg() -> WmsConfig {
    WmsConfig {
        allowlist_crs: vec![CrsCode::new("EPSG:25832")],
        formats: vec![ImageFormat::Png],
        max_image_dimension: 8192,
        max_pixels: 16_000_000,
        max_layers: 100,
        max_bbox_coord: 1e9,
        scale_pixel_size_m: 0.0254 / 96.0,
        layer_policies: BTreeMap::new(),
        layer_styles: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

fn maps_cfg() -> OgcMapsConfig {
    let mut layer_styles = BTreeMap::new();
    layer_styles.insert(LayerId::new("demo"), vec![DEFAULT_STYLE.into()]);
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
            name: "styled-parity-test".into(),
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

fn styled_parity_router() -> Router {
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

const MAP_QS: &str = "bbox=0,0,1000,1000&crs=EPSG:25832&width=64&height=64";

async fn fetch(app: &Router, uri: &str) -> Response {
    app.clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap()
}

// test 1: default-style url and explicit-default-style url return identical
// status, content-type, and body bytes.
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
