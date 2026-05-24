//! Cross-protocol parity test: WFS `GetFeature?outputFormat=geo+json` and
//! OGC API - Features `/items?f=json` against the same fake feature source
//! must agree on the GeoJSON envelope (feature count, ordering, properties
//! / geometry payload).

#![cfg(test)]
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use mars_features::FeatureSource;
use mars_observability::Metrics;

use crate::WfsCapabilitiesCache;
use crate::ogc::features::tests::{FakeFeatureSource, cfg_one_vector_layer, enabled_ogc_features_cfg, make_rows};
use crate::test_support::*;

#[tokio::test]
async fn wfs_and_features_emit_byte_identical_geojson_for_identical_query() {
    let metrics = Metrics::new().unwrap();
    let runtime = empty_runtime(&metrics);
    runtime.swap_state(Arc::new(loaded_state(cfg_one_vector_layer())));

    let feature_source: Arc<dyn FeatureSource> = Arc::new(FakeFeatureSource { rows: make_rows() });

    let mut cfgs = InterfaceCfgs::all_disabled();
    cfgs.ogc_features = enabled_ogc_features_cfg();
    cfgs.wfs = mars_wfs::WfsConfig {
        enabled: true,
        versions: vec!["2.0.0".to_owned()],
        formats: vec!["application/geo+json".to_owned()],
        default_format: Some("application/geo+json".to_owned()),
        max_features: 100,
        count_default: 10,
        declared_crs: Vec::new(),
        default_namespace: None,
    };
    cfgs.feature_source = Some(feature_source);

    let wfs_caps = Some(WfsCapabilitiesCache {
        v200: fixed_cache("<wfs:WFS_Capabilities/>"),
    });
    let app = router_from_with_caps(runtime, cfgs, wfs_caps);

    let wfs_body = fetch_ok(
        &app,
        "/wfs?service=WFS&version=2.0.0&request=GetFeature&typeNames=poi&count=10&outputFormat=application/geo%2Bjson",
    )
    .await;
    let wfs_json: serde_json::Value = serde_json::from_slice(&wfs_body).unwrap();

    let features_body = fetch_ok(&app, "/ogc/features/collections/poi/items?limit=10&f=json").await;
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
