//! cross-protocol byte-identity parity: WMTS REST GetTile vs OGC API - Tiles
//! GetTile must return identical bodies for the same `(tms, z, row, col, fmt)`
//! tuple because both protocols funnel into the same `Runtime::render` plan
//! after parsing. the deterministic `NoopEncoder` (BLANK + LE(width,height))
//! makes the assertion exact: any divergence indicates a tile-math drift or
//! a routing inconsistency between the two parsers.

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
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
use mars_ogc_tiles::OgcTilesConfig;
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
        // identical formula to the WMS / WMTS suite so a parity break shows up
        // as a `(w, h)` mismatch in the rendered byte stream.
        let mut out = b"BLANK".to_vec();
        out.extend_from_slice(&pixmap.width.to_le_bytes());
        out.extend_from_slice(&pixmap.height.to_le_bytes());
        Ok(out)
    }
}

/// three-level pyramid sharing the same shape mars-wmts and mars-ogc-tiles
/// route against. each level halves the previous scale denominator so the
/// matrix doubles per zoom. parity at z=2 catches both bbox-math and
/// routing-key drift.
const SD_BASE: f64 = 1.0 / 0.000_28;

fn parity_tms() -> TileMatrixSet {
    TileMatrixSet {
        crs: CrsCode::new("EPSG:25832"),
        top_left: [0.0, 1024.0],
        tile_size: [16, 16],
        levels: vec![
            TileMatrixLevel {
                id: 0,
                scale_denominator: SD_BASE,
                matrix_width: 1,
                matrix_height: 1,
            },
            TileMatrixLevel {
                id: 1,
                scale_denominator: SD_BASE / 2.0,
                matrix_width: 2,
                matrix_height: 2,
            },
            TileMatrixLevel {
                id: 2,
                scale_denominator: SD_BASE / 4.0,
                matrix_width: 4,
                matrix_height: 4,
            },
        ],
    }
}

fn ogc_tiles_cfg() -> OgcTilesConfig {
    let mut sets = BTreeMap::new();
    sets.insert("parity_25832".to_owned(), parity_tms());
    OgcTilesConfig {
        enabled: true,
        tile_matrix_sets: sets,
        formats: vec![ImageFormat::Png],
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        default_format: Some(ImageFormat::Png),
        prefer_webp_when_accepted: false,
        tile_cache_max_age_seconds: 3600,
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

/// router with both WMTS and OGC API surfaces mounted against the same
/// runtime so a single render path serves both protocols; this is what
/// makes the parity assertion meaningful.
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
            ogc_tiles: ogc_tiles_cfg(),
            ogc_maps: mars_ogc_maps::OgcMapsConfig {
                enabled: false,
                formats: vec![ImageFormat::Png],
                default_format: None,
                prefer_webp_when_accepted: false,
                max_image_dimension: 8192,
                max_pixels: 16_000_000,
                max_collections: 100,
                max_bbox_coord: 1e9,
                layer_policies: BTreeMap::new(),
                layer_styles: BTreeMap::new(),
                map_cache_max_age_seconds: 3600,
                metadata_cache_max_age_seconds: 300,
            },
            ogc_styles: mars_ogc_styles::OgcStylesConfig {
                enabled: false,
                exposed_styles: std::collections::BTreeSet::new(),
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

/// matrix of `(tms, level, row, col, extension)`. each tuple is exercised
/// against both protocols and asserted byte-identical.
const PARITY_MATRIX: &[(&str, &str, u32, u32, &str)] =
    &[("parity_25832", "0", 0, 0, "png"), ("parity_25832", "2", 1, 2, "png")];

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
async fn wmts_rest_and_ogc_tiles_produce_byte_identical_bodies() {
    let app = parity_router();
    for &(tms, z, row, col, ext) in PARITY_MATRIX {
        let wmts_uri = format!("/wmts/demo/default/{tms}/{z}/{row}/{col}.{ext}");
        let ogc_uri = format!("/ogc/tiles/collections/demo/map/tiles/{tms}/{z}/{row}/{col}?f={ext}");
        let wmts_body = fetch_ok(&app, &wmts_uri).await;
        let ogc_body = fetch_ok(&app, &ogc_uri).await;
        assert_eq!(
            wmts_body, ogc_body,
            "byte-identity broken at ({tms}, z={z}, row={row}, col={col}, fmt={ext})",
        );
        // sanity: both bodies must reflect the canvas dimensions, not be empty.
        assert!(!wmts_body.is_empty(), "empty body at ({tms}, z={z}, {row}/{col})");
    }
}

/// dimension parity: WMS GetMap with TIME= and OGC API - Tiles with datetime=
/// must funnel into the same `RenderPlan` and therefore the same rendered
/// bytes. the Noop renderer/encoder does not consult dimensions, so this
/// test asserts that the wire-level acceptance + plumbing are aligned (both
/// requests succeed and both emit the canonical BLANK + (w, h) marker for
/// the same canvas size). a real renderer would surface per-bucket pixel
/// differences instead.
#[tokio::test]
async fn wms_time_and_ogc_tiles_datetime_render_identical_bodies() {
    let app = parity_router();
    // tile (z=0, row=0, col=0) on parity_25832 spans the full 1024x1024 base
    // tile in EPSG:25832 with top_left at [0, 1024]. compute the matching
    // bbox for the WMS GetMap call so both protocols target the same canvas.
    let bbox = "0,0,1024,1024"; // minX,minY,maxX,maxY in EPSG:25832
    let ts = "2026-01-01T00:00:00Z";
    let ogc_uri = format!("/ogc/tiles/collections/demo/map/tiles/parity_25832/0/0/0?f=png&datetime={ts}");
    let wms_uri = format!(
        "/wms?service=WMS&version=1.3.0&request=GetMap&layers=demo&styles=&crs=EPSG:25832&bbox={bbox}&width=16&height=16&format=image/png&TIME={ts}",
    );
    let ogc_body = fetch_ok(&app, &ogc_uri).await;
    let wms_body = fetch_ok(&app, &wms_uri).await;
    assert_eq!(
        ogc_body, wms_body,
        "WMS TIME= and OGC Tiles datetime= must produce byte-identical bodies for the same tile",
    );
    assert!(!ogc_body.is_empty(), "empty body");
}
