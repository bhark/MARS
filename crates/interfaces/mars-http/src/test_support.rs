//! shared fixtures for the per-protocol test modules. all helpers live here
//! so the individual per-protocol `tests.rs` files only carry the assertions
//! and the occasional bespoke fixture they need to customise.

#![cfg(test)]
#![allow(clippy::unwrap_used)]
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use axum::response::Response;
use mars_config::{
    ArtifactCache, ArtifactStore, Artifacts, Band, BindingKind, Compiler, Config, CorsConfig, Interfaces, Layer,
    LayerOws, LayerWms, Observability, PostgisBackend, Render, Scales, ServiceMeta, ServiceOp, Source, SourceBackend,
    SourceBinding, SourceId, TileMatrixLevel, TileMatrixSet,
};
use mars_features::{FeatureSource, FeatureWriteSource};
use mars_observability::Metrics;
use mars_ogc_features::OgcFeaturesConfig;
use mars_ogc_maps::OgcMapsConfig;
use mars_ogc_styles::OgcStylesConfig;
use mars_ogc_tiles::OgcTilesConfig;
use mars_render_port::{Canvas, EncodeError, Encoder, ImageFormat as RenderImageFormat, Pixmap, RenderError, Renderer};
use mars_runtime::{Deps, Runtime, RuntimeState};
use mars_style::Stylesheet;
use mars_test_support::port_fakes::{NotImplementedCache, NotImplementedStore};
use mars_types::{CrsCode, ImageFormat, LayerId, Manifest};
use mars_wfs::WfsConfig;
use mars_wms::{GfiTemplates, WmsConfig};
use mars_wmts::WmtsConfig;
use parking_lot::Mutex;
use serde_json::Value;
use tower::ServiceExt;

use crate::{
    CapabilitiesBundle, CapabilitiesCache, InterfacesConfig, ResolverState, TrustPolicy, WfsCapabilitiesCache,
    WmsCapabilitiesCache, router,
};

// --- ports: noop renderer + deterministic encoder -----------------------

/// blank canvas; `measure_text` returns a coarse glyph estimate so the
/// collision pass has a non-zero advance to work with. callers that don't
/// exercise the labeller never observe the value.
#[derive(Debug)]
pub(crate) struct NoopRenderer;

impl Renderer for NoopRenderer {
    fn render(&self, canvas: Canvas, _ops: &[mars_render_port::DrawOp]) -> Result<Pixmap, RenderError> {
        Ok(Pixmap::new_owned(canvas.width, canvas.height, Vec::new()))
    }

    fn composite(&self, canvas: Canvas, _layers: &[&Pixmap]) -> Result<Pixmap, RenderError> {
        Ok(Pixmap::new_owned(canvas.width, canvas.height, Vec::new()))
    }

    fn measure_text(
        &self,
        text: &str,
        style: &mars_style::ResolvedLabelStyle,
    ) -> Result<mars_render_port::TextMetrics, RenderError> {
        let chars = text.chars().count().max(1) as f32;
        let fs = style.font_size.max(1.0);
        Ok(mars_render_port::TextMetrics {
            advance_x: chars * 0.55 * fs,
            ascent: fs * 0.8,
            descent: fs * 0.2,
        })
    }
}

/// deterministic encoder used by every render-touching suite. emits
/// `b"BLANK" || LE(width) || LE(height)` so cross-protocol parity tests can
/// assert byte equality and `decode_blank_dims` can recover canvas size.
#[derive(Debug)]
pub(crate) struct NoopEncoder;

impl Encoder for NoopEncoder {
    fn encode(&self, pixmap: &Pixmap, _format: RenderImageFormat) -> Result<Vec<u8>, EncodeError> {
        let mut out = b"BLANK".to_vec();
        out.extend_from_slice(&pixmap.width.to_le_bytes());
        out.extend_from_slice(&pixmap.height.to_le_bytes());
        Ok(out)
    }
}

pub(crate) fn decode_blank_dims(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..5], b"BLANK");
    let w = u32::from_le_bytes([bytes[5], bytes[6], bytes[7], bytes[8]]);
    let h = u32::from_le_bytes([bytes[9], bytes[10], bytes[11], bytes[12]]);
    (w, h)
}

// --- capability / runtime scaffolding -----------------------------------

pub(crate) fn test_resolver() -> ResolverState {
    ResolverState {
        trust: Arc::new(TrustPolicy::default()),
        override_url: None,
    }
}

pub(crate) fn fixed_cache(body: &str) -> Arc<CapabilitiesCache> {
    let body = body.to_owned();
    Arc::new(CapabilitiesCache::new(
        Arc::new(Manifest::empty(1, "test")),
        move |_m, _p| Ok(body.clone()),
    ))
}

pub(crate) fn empty_runtime(metrics: &Metrics) -> Arc<Runtime> {
    Arc::new(Runtime::empty(Deps {
        store: Arc::new(NotImplementedStore),
        cache: Arc::new(NotImplementedCache),
        renderer: Arc::new(NoopRenderer),
        encoder: Arc::new(NoopEncoder),
        metrics: metrics.clone(),
        fonts: Arc::new(mars_runtime::Fonts::with_default()),
        images: Arc::new(mars_runtime::images::MutableImageRegistry::new()),
        raster_sources: mars_runtime::RasterSourceRegistry::new(),
        render_pool: mars_runtime::new_render_pool(1).unwrap(),
        encode_pool: mars_runtime::new_encode_pool(1).unwrap(),
    }))
}

pub(crate) fn loaded_state(cfg: Config) -> RuntimeState {
    RuntimeState {
        manifest: Manifest::empty(1, "test"),
        stylesheet: Stylesheet::default(),
        config: Some(Arc::new(cfg)),
        index: mars_runtime::PageIndex::default(),
    }
}

// --- tile-matrix-set ----------------------------------------------------

/// single-level EPSG:25832 TMS used by the maps/tiles suites; one tile spans
/// 16 native units. callers needing multi-level pyramids declare their own.
pub(crate) fn parity_tms() -> TileMatrixSet {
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

// --- interface configs (disabled-by-default flavours) -------------------

pub(crate) fn test_wms_cfg() -> WmsConfig {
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
        layer_kinds: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

pub(crate) fn test_wmts_cfg_empty() -> WmtsConfig {
    WmtsConfig {
        tile_matrix_sets: BTreeMap::new(),
        formats: vec![ImageFormat::Png],
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

/// WMTS config seeded with a single TMS under the given id (typically
/// `"dk_25832"` for unit suites or `"parity_25832"` for cross-protocol).
pub(crate) fn test_wmts_cfg_with(tms_id: &str) -> WmtsConfig {
    let mut sets = BTreeMap::new();
    sets.insert(tms_id.to_owned(), parity_tms());
    WmtsConfig {
        tile_matrix_sets: sets,
        formats: vec![ImageFormat::Png],
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

pub(crate) fn test_ogc_tiles_cfg_disabled() -> OgcTilesConfig {
    OgcTilesConfig {
        enabled: false,
        tile_matrix_sets: BTreeMap::new(),
        formats: vec![ImageFormat::Png],
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
        tile_cache_max_age_seconds: 3600,
        metadata_cache_max_age_seconds: 300,
    }
}

pub(crate) fn test_ogc_maps_cfg_disabled() -> OgcMapsConfig {
    OgcMapsConfig {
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
    }
}

pub(crate) fn test_ogc_styles_cfg_disabled() -> OgcStylesConfig {
    OgcStylesConfig {
        enabled: false,
        exposed_styles: BTreeSet::new(),
        metadata_cache_max_age_seconds: 300,
    }
}

pub(crate) fn test_ogc_features_cfg_disabled() -> OgcFeaturesConfig {
    OgcFeaturesConfig {
        enabled: false,
        formats: Vec::new(),
        default_format: None,
        max_features: 10_000,
        count_default: 1_000,
        declared_crs: Vec::new(),
        metadata_cache_max_age_seconds: 300,
        items_cache_max_age_seconds: 60,
        html: true,
        count_matched: false,
    }
}

pub(crate) fn test_wfs_cfg_disabled() -> WfsConfig {
    WfsConfig {
        enabled: false,
        versions: vec!["2.0.0".to_owned()],
        formats: vec!["application/geo+json".to_owned()],
        default_format: None,
        max_features: 10_000,
        count_default: 1_000,
        declared_crs: Vec::new(),
        default_namespace: None,
    }
}

// --- minimal layer / config fixtures ------------------------------------

/// vector layer with a single PostgisTable binding pointing at a binding id
/// the manifest never carries; the renderer's level picker returns None so
/// the layer contributes no draw ops and the encoder emits the deterministic
/// BLANK marker. used by both the maps and tiles suites.
pub(crate) fn vector_layer(name: &str, gating: BTreeMap<ServiceOp, bool>) -> Layer {
    Layer {
        name: LayerId::new(name),
        title: format!("Layer {name}"),
        abstract_: String::new(),
        kind: "polygon".into(),
        scale: None,
        group: None,
        bbox: None,
        sources: vec![SourceBinding {
            source: SourceId::new("default"),
            kind: BindingKind::PostgisTable {
                from: format!("public.{name}"),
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
        ows: LayerOws {
            request_gating: gating,
            ..Default::default()
        },
        template: None,
        dimensions: Vec::new(),
    }
}

/// minimal `Config` carrying one postgis source plus the caller's layers.
/// `tile_matrix_sets` is seeded with the shared `parity_tms()` under the
/// given id so collections targeting it resolve cleanly.
pub(crate) fn test_config_with(layers: Vec<Layer>, tms_id: &str) -> Config {
    Config {
        service: ServiceMeta {
            name: "test-service".into(),
            title: "MARS Test".into(),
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
            m.insert(tms_id.to_owned(), parity_tms());
            m
        },
        reprojection: Default::default(),
        styles: Default::default(),
        layers,
        observability: Observability::default(),
        render: Render::default(),
        compiler: Compiler::default(),
        tile_export: Vec::new(),
    }
}

// --- request / response helpers -----------------------------------------

pub(crate) async fn body_bytes(resp: Response) -> Vec<u8> {
    axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap().to_vec()
}

pub(crate) async fn body_json(resp: Response) -> Value {
    serde_json::from_slice(&body_bytes(resp).await).unwrap()
}

pub(crate) async fn body_str(resp: Response) -> String {
    String::from_utf8_lossy(&body_bytes(resp).await).into_owned()
}

pub(crate) fn get(uri: &str) -> Request<Body> {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

pub(crate) fn get_with_inm(uri: &str, etag: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .header(header::IF_NONE_MATCH, etag)
        .body(Body::empty())
        .unwrap()
}

pub(crate) async fn fetch(app: &Router, uri: &str) -> Response {
    app.clone().oneshot(get(uri)).await.unwrap()
}

pub(crate) async fn fetch_ok(app: &Router, uri: &str) -> Vec<u8> {
    let resp = fetch(app, uri).await;
    assert_eq!(resp.status(), axum::http::StatusCode::OK, "non-200 at {uri}");
    body_bytes(resp).await
}

// --- router assembly ----------------------------------------------------

/// full `InterfacesConfig` slot pack. callers fill the per-suite slots and
/// pass the rest as no-op defaults via the `*_disabled` helpers.
pub(crate) struct InterfaceCfgs {
    pub wms: WmsConfig,
    pub wmts: WmtsConfig,
    pub ogc_tiles: OgcTilesConfig,
    pub ogc_maps: OgcMapsConfig,
    pub ogc_styles: OgcStylesConfig,
    pub ogc_features: OgcFeaturesConfig,
    pub wfs: WfsConfig,
    pub feature_source: Option<Arc<dyn FeatureSource>>,
    pub feature_write_source: Option<Arc<dyn FeatureWriteSource>>,
}

impl InterfaceCfgs {
    /// all-disabled defaults; callers override the surface they care about.
    pub(crate) fn all_disabled() -> Self {
        Self {
            wms: test_wms_cfg(),
            wmts: test_wmts_cfg_empty(),
            ogc_tiles: test_ogc_tiles_cfg_disabled(),
            ogc_maps: test_ogc_maps_cfg_disabled(),
            ogc_styles: test_ogc_styles_cfg_disabled(),
            ogc_features: test_ogc_features_cfg_disabled(),
            wfs: test_wfs_cfg_disabled(),
            feature_source: None,
            feature_write_source: None,
        }
    }
}

/// build a router with the given interfaces against `runtime` and the
/// default WMS/WMTS capability caches. used by every loaded-runtime test.
pub(crate) fn router_from(runtime: Arc<Runtime>, cfgs: InterfaceCfgs) -> Router {
    router_from_with_caps(runtime, cfgs, None)
}

/// same as `router_from` but lets the caller install a WFS capabilities
/// cache; only the WFS suite needs this.
pub(crate) fn router_from_with_caps(
    runtime: Arc<Runtime>,
    cfgs: InterfaceCfgs,
    wfs_caps: Option<WfsCapabilitiesCache>,
) -> Router {
    let metrics = runtime.deps().metrics.clone();
    router(
        runtime,
        CapabilitiesBundle {
            wms: WmsCapabilitiesCache {
                v111: fixed_cache("<wmscaps111/>"),
                v130: fixed_cache("<wmscaps/>"),
            },
            wmts: fixed_cache("<wmtscaps/>"),
            wfs: wfs_caps,
        },
        InterfacesConfig {
            wms: cfgs.wms,
            wmts: cfgs.wmts,
            ogc_tiles: cfgs.ogc_tiles,
            ogc_maps: cfgs.ogc_maps,
            ogc_styles: cfgs.ogc_styles,
            ogc_features: cfgs.ogc_features,
            wfs: cfgs.wfs,
            feature_source: cfgs.feature_source,
            feature_write_source: cfgs.feature_write_source,
            cors: None,
            rate_limit: None,
            gfi_templates: GfiTemplates::default(),
            resolver: test_resolver(),
        },
        metrics,
    )
}

// --- unit-suite helpers (manifest-less runtime, WMTS dk_25832 default) ---

pub(crate) const WMS_VERSIONS: &[&str] = &["1.3.0", "1.1.1"];

pub(crate) fn test_manifest() -> Arc<Manifest> {
    Arc::new(Manifest::empty(1, "test"))
}

/// cache whose render closure reads `body` on every render. lets tests model
/// manifest reload: mutate `body` then call `cache.invalidate`.
pub(crate) fn mutable_cache(body: Arc<Mutex<String>>) -> Arc<CapabilitiesCache> {
    let b = body;
    Arc::new(CapabilitiesCache::new(test_manifest(), move |_m, _p| {
        Ok(b.lock().clone())
    }))
}

pub(crate) fn ready_state() -> RuntimeState {
    RuntimeState::empty(1, "test")
}

/// build a `/wms?...` URI for a parametric test body. `extra` carries
/// neutral logical keys (`"crs"`, `"i"`, `"j"`); rewritten to the
/// version-appropriate wire keys (`"srs"`, `"x"`, `"y"`) under 1.1.1 so
/// call sites read identically across versions.
pub(crate) fn wms_uri(version: &str, request: &str, extra: &[(&str, &str)]) -> String {
    let mut out = format!("/wms?service=WMS&version={version}&request={request}");
    for (k, v) in extra {
        let key = match (*k, version) {
            ("crs", "1.1.1") => "srs",
            ("i", "1.1.1") => "x",
            ("j", "1.1.1") => "y",
            _ => k,
        };
        out.push('&');
        out.push_str(key);
        out.push('=');
        out.push_str(v);
    }
    out
}

/// router over a manifest-less runtime with the dk_25832 WMTS and all OGC
/// surfaces disabled. the default scaffold for the unit suites.
pub(crate) fn empty_router() -> Router {
    router_with_cors(None)
}

pub(crate) fn router_with_cors(cors: Option<CorsConfig>) -> Router {
    let metrics = Metrics::new().unwrap();
    router(
        empty_runtime(&metrics),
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
            cors,
            rate_limit: None,
            gfi_templates: GfiTemplates::default(),
            resolver: test_resolver(),
        },
        metrics,
    )
}

pub(crate) fn router_with_wms_cfg(wms_cfg: WmsConfig) -> Router {
    let metrics = Metrics::new().unwrap();
    router(
        empty_runtime(&metrics),
        CapabilitiesBundle {
            wms: WmsCapabilitiesCache {
                v111: fixed_cache("<wmscaps111/>"),
                v130: fixed_cache("<wmscaps/>"),
            },
            wmts: fixed_cache("<wmtscaps/>"),
            wfs: None,
        },
        InterfacesConfig {
            wms: wms_cfg,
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
    )
}

pub(crate) fn router_with_wmts_cfg(wmts_cfg: WmtsConfig) -> Router {
    let metrics = Metrics::new().unwrap();
    router(
        empty_runtime(&metrics),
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
            wmts: wmts_cfg,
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
    )
}
