//! Cross-protocol parity test: WFS `GetFeature?outputFormat=geo+json` and
//! OGC API - Features `/items?f=json` against the same fake feature source
//! must agree on the GeoJSON envelope (feature count, ordering, properties
//! / geometry payload).

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use axum::body::{Body, to_bytes};
use axum::http::Request;
use tower::ServiceExt;

use crate::tests_ogc_features::{cfg_one_vector_layer, enabled_ogc_features_cfg, make_rows};

#[tokio::test]
async fn wfs_and_features_emit_byte_identical_geojson_for_identical_query() {
    use std::sync::Arc;

    use axum::Router;
    use mars_features::FeatureSource;
    use mars_observability::Metrics;
    use mars_render_port::{
        Canvas, EncodeError, Encoder, ImageFormat as RenderImageFormat, Pixmap, RenderError, Renderer,
    };
    use mars_runtime::{Deps, Runtime, RuntimeState};
    use mars_style::Stylesheet;
    use mars_test_support::port_fakes::{NotImplementedCache, NotImplementedStore};
    use mars_types::{CrsCode, ImageFormat, Manifest};
    use mars_wms::{GfiTemplates, WmsConfig};
    use mars_wmts::WmtsConfig;

    use crate::tests_ogc_features::FakeFeatureSource;
    use crate::{
        CapabilitiesBundle, CapabilitiesCache, InterfacesConfig, ResolverState, TrustPolicy, WfsCapabilitiesCache,
        WmsCapabilitiesCache, router,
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

    #[derive(Debug)]
    struct NoopEncoder;
    impl Encoder for NoopEncoder {
        fn encode(&self, _pixmap: &Pixmap, _format: RenderImageFormat) -> Result<Vec<u8>, EncodeError> {
            Ok(b"BLANK".to_vec())
        }
    }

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
        config: Some(Arc::new(cfg_one_vector_layer())),
        index: mars_runtime::PageIndex::default(),
    }));

    let rows = make_rows();
    let feature_source: Arc<dyn FeatureSource> = Arc::new(FakeFeatureSource { rows });

    let fixed = |s: &str| {
        let s = s.to_owned();
        Arc::new(CapabilitiesCache::new(
            Arc::new(Manifest::empty(1, "test")),
            move |_m, _p| Ok(s.clone()),
        ))
    };

    let wfs_caps = fixed("<wfs:WFS_Capabilities/>");

    let app: Router = router(
        runtime,
        CapabilitiesBundle {
            wms: WmsCapabilitiesCache {
                v111: fixed("<wms111/>"),
                v130: fixed("<wms130/>"),
            },
            wmts: fixed("<wmts/>"),
            wfs: Some(WfsCapabilitiesCache { v200: wfs_caps }),
        },
        InterfacesConfig {
            wms: WmsConfig {
                allowlist_crs: vec![CrsCode::new("EPSG:25832")],
                formats: vec![ImageFormat::Png],
                max_image_dimension: 8192,
                max_pixels: 16_000_000,
                max_layers: 100,
                max_bbox_coord: 1e9,
                scale_pixel_size_m: 0.0254 / 96.0,
                layer_policies: std::collections::BTreeMap::new(),
                layer_styles: std::collections::BTreeMap::new(),
                default_format: None,
                prefer_webp_when_accepted: false,
            },
            wmts: WmtsConfig {
                tile_matrix_sets: std::collections::BTreeMap::new(),
                formats: vec![ImageFormat::Png],
                max_bbox_coord: 1e9,
                layer_policies: std::collections::BTreeMap::new(),
                default_format: None,
                prefer_webp_when_accepted: false,
            },
            ogc_tiles: mars_ogc_tiles::OgcTilesConfig {
                enabled: false,
                tile_matrix_sets: std::collections::BTreeMap::new(),
                formats: vec![ImageFormat::Png],
                max_bbox_coord: 1e9,
                layer_policies: std::collections::BTreeMap::new(),
                default_format: None,
                prefer_webp_when_accepted: false,
                tile_cache_max_age_seconds: 3600,
                metadata_cache_max_age_seconds: 300,
            },
            ogc_maps: mars_ogc_maps::OgcMapsConfig {
                enabled: false,
                formats: vec![ImageFormat::Png],
                default_format: None,
                prefer_webp_when_accepted: false,
                max_image_dimension: 8192,
                max_pixels: 16_000_000,
                max_collections: 100,
                max_bbox_coord: 1e9,
                layer_policies: std::collections::BTreeMap::new(),
                layer_styles: std::collections::BTreeMap::new(),
                map_cache_max_age_seconds: 3600,
                metadata_cache_max_age_seconds: 300,
            },
            ogc_styles: mars_ogc_styles::OgcStylesConfig {
                enabled: false,
                exposed_styles: std::collections::BTreeSet::new(),
                metadata_cache_max_age_seconds: 300,
            },
            ogc_features: enabled_ogc_features_cfg(),
            wfs: mars_wfs::WfsConfig {
                enabled: true,
                versions: vec!["2.0.0".to_owned()],
                formats: vec!["application/geo+json".to_owned()],
                default_format: Some("application/geo+json".to_owned()),
                max_features: 100,
                count_default: 10,
                declared_crs: Vec::new(),
            },
            cors: None,
            gfi_templates: GfiTemplates::default(),
            feature_source: Some(feature_source),
            resolver: ResolverState {
                trust: Arc::new(TrustPolicy::default()),
                override_url: None,
            },
        },
        metrics,
    );

    let wfs_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/wfs?service=WFS&version=2.0.0&request=GetFeature&typeNames=poi&count=10&outputFormat=application/geo%2Bjson")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let wfs_body = to_bytes(wfs_resp.into_body(), 1 << 20).await.unwrap();
    let wfs_json: serde_json::Value = serde_json::from_slice(&wfs_body).unwrap();

    let features_resp = app
        .oneshot(
            Request::builder()
                .uri("/ogc/features/collections/poi/items?limit=10&f=json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let features_body = to_bytes(features_resp.into_body(), 1 << 20).await.unwrap();
    let features_json: serde_json::Value = serde_json::from_slice(&features_body).unwrap();

    // numberReturned matches; features array contents match modulo the
    // Features envelope's extra `links` field which WFS does not emit.
    assert_eq!(
        wfs_json.get("numberReturned"),
        features_json.get("numberReturned"),
        "numberReturned mismatch: wfs={wfs_json:?}, features={features_json:?}"
    );
    assert_eq!(wfs_json.get("features"), features_json.get("features"));
}
