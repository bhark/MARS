#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use mars_config::{
    ArtifactCache, ArtifactStore, Artifacts, Band, BindingKind, Class, ClassStyle, Compiler, Config, Interfaces, Layer,
    LayerOws, LayerWms, Observability, OgcFeaturesConfig, OgcStylesConfig as RawOgcStylesConfig,
    OgcTilesConfig as RawOgcTilesConfig, PostgisBackend, Render, Scales, ServiceMeta, ServiceOp, Source, SourceBackend,
    SourceBinding, SourceId, WfsConfig,
};
use mars_types::{CrsCode, ImageFormat, LayerId};
use serde_json::Value;

use super::{build_collection_json, build_collections_json, build_conformance_json, build_landing_json};
use crate::OgcMapsConfig;
use crate::dto::conformance::CONFORMANCE_URIS;

fn cfg_with_interfaces(layers: Vec<Layer>, interfaces: Interfaces) -> Config {
    Config {
        service: ServiceMeta {
            name: "demo".into(),
            title: "Demo title".into(),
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
        interfaces,
        tile_matrix_sets: BTreeMap::new(),
        reprojection: Default::default(),
        styles: Default::default(),
        layers,
        observability: Observability::default(),
        render: Render::default(),
        compiler: Compiler::default(),
    }
}

fn cfg(layers: Vec<Layer>) -> Config {
    cfg_with_interfaces(layers, Interfaces::default())
}

fn layer(name: &str, gating: BTreeMap<ServiceOp, bool>) -> Layer {
    Layer {
        name: LayerId::new(name),
        title: name.to_owned(),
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

fn ogc() -> OgcMapsConfig {
    OgcMapsConfig {
        enabled: true,
        formats: vec![ImageFormat::Png],
        default_format: Some(ImageFormat::Png),
        prefer_webp_when_accepted: false,
        max_image_dimension: 8192,
        max_pixels: 16_000_000,
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        layer_styles: BTreeMap::new(),
        map_cache_max_age_seconds: 3600,
        metadata_cache_max_age_seconds: 300,
    }
}

#[test]
fn landing_lists_self_and_self_data_links() {
    let v = build_landing_json(&cfg(vec![]), "https://h/ogc/maps");
    let links = v.get("links").and_then(Value::as_array).unwrap();
    let rels: Vec<&str> = links
        .iter()
        .filter_map(|l| l.get("rel").and_then(Value::as_str))
        .collect();
    assert!(rels.contains(&"self"));
    assert!(rels.contains(&"http://www.opengis.net/def/rel/ogc/1.0/data"));
}

#[test]
fn conformance_contains_maps_core() {
    let v = build_conformance_json();
    let uris: Vec<&str> = v
        .get("conformsTo")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(uris.contains(&"http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/core"));
    assert_eq!(uris.len(), CONFORMANCE_URIS.len());
}

#[test]
fn collections_filters_denied_and_lists_permitted() {
    let layers = vec![
        layer("demo", BTreeMap::new()),
        layer("secret", BTreeMap::from([(ServiceOp::OgcMapsGetMap, false)])),
    ];
    let v = build_collections_json(&cfg(layers), &ogc(), "https://h/ogc/maps");
    let ids: Vec<&str> = v
        .get("collections")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(|c| c.get("id").and_then(Value::as_str))
        .collect();
    assert_eq!(ids, vec!["demo"]);
}

#[test]
fn collection_emits_map_link_and_per_style_links() {
    let layers = vec![layer("demo", BTreeMap::new())];
    let mut ogc_cfg = ogc();
    ogc_cfg
        .layer_styles
        .insert(LayerId::new("demo"), vec!["road_blue".into(), "highlight".into()]);
    let v = build_collection_json(&cfg(layers), &ogc_cfg, "demo", "https://h/ogc/maps").unwrap();
    let links = v.get("links").and_then(Value::as_array).unwrap();
    let rels: Vec<&str> = links
        .iter()
        .filter_map(|l| l.get("rel").and_then(Value::as_str))
        .collect();
    assert!(rels.contains(&"http://www.opengis.net/def/rel/ogc/1.0/map"));
    let styled_count = rels
        .iter()
        .filter(|r| **r == "http://www.opengis.net/def/rel/ogc/1.0/styled-map")
        .count();
    assert_eq!(styled_count, 2);
}

#[test]
fn collection_denied_returns_none() {
    let layers = vec![layer("secret", BTreeMap::from([(ServiceOp::OgcMapsGetMap, false)]))];
    let r = build_collection_json(&cfg(layers), &ogc(), "secret", "https://h/ogc/maps");
    assert!(r.is_none());
}

fn raw_ogc_tiles_enabled() -> RawOgcTilesConfig {
    RawOgcTilesConfig {
        enabled: true,
        tile_matrix_sets: vec![],
        formats: vec![],
        default_format: None,
        prefer_webp_when_accepted: false,
        tile_cache_max_age_seconds: 3600,
        metadata_cache_max_age_seconds: 300,
    }
}

fn raw_ogc_styles_enabled() -> RawOgcStylesConfig {
    RawOgcStylesConfig {
        enabled: true,
        exposed_styles: vec![],
        metadata_cache_max_age_seconds: 300,
    }
}

fn interfaces_with(tiles: bool, styles: bool) -> Interfaces {
    Interfaces {
        ogc_tiles: tiles.then(raw_ogc_tiles_enabled),
        ogc_styles: styles.then(raw_ogc_styles_enabled),
        ..Default::default()
    }
}

fn layer_with_styles(name: &str, style_names: &[&str]) -> Layer {
    let mut l = layer(name, BTreeMap::new());
    l.classes = style_names
        .iter()
        .map(|s| Class {
            name: format!("c_{s}"),
            title: String::new(),
            when: None,
            scale: None,
            style: ClassStyle::Ref { name: (*s).to_owned() },
            label: None,
        })
        .collect();
    l
}

#[test]
fn collection_no_cross_links_when_targets_disabled() {
    let layers = vec![layer_with_styles("demo", &["road_red", "road_blue"])];
    let v = build_collection_json(
        &cfg_with_interfaces(layers, Interfaces::default()),
        &ogc(),
        "demo",
        "https://h/ogc/maps",
    )
    .unwrap();
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(!rels.iter().any(|r| r.ends_with("tilesets-map")));
    assert!(!rels.contains(&"stylesheet"));
}

#[test]
fn collection_emits_tilesets_link_when_ogc_tiles_enabled() {
    let layers = vec![layer_with_styles("demo", &[])];
    let v = build_collection_json(
        &cfg_with_interfaces(layers, interfaces_with(true, false)),
        &ogc(),
        "demo",
        "https://h/ogc/maps",
    )
    .unwrap();
    let link = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "http://www.opengis.net/def/rel/ogc/1.0/tilesets-map")
        .unwrap();
    assert_eq!(link["href"], "https://h/ogc/tiles/collections/demo/map/tiles");
}

#[test]
fn collection_emits_stylesheet_link_per_referenced_style() {
    let layers = vec![layer_with_styles("demo", &["road_red", "road_blue"])];
    let v = build_collection_json(
        &cfg_with_interfaces(layers, interfaces_with(false, true)),
        &ogc(),
        "demo",
        "https://h/ogc/maps",
    )
    .unwrap();
    let hrefs: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["rel"] == "stylesheet")
        .filter_map(|l| l["href"].as_str())
        .collect();
    assert_eq!(
        hrefs,
        vec![
            "https://h/ogc/styles/styles/road_red",
            "https://h/ogc/styles/styles/road_blue",
        ]
    );
}

#[test]
fn collection_emits_both_cross_links_when_both_enabled() {
    let layers = vec![layer_with_styles("demo", &["road_red"])];
    let v = build_collection_json(
        &cfg_with_interfaces(layers, interfaces_with(true, true)),
        &ogc(),
        "demo",
        "https://h/ogc/maps",
    )
    .unwrap();
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(rels.contains(&"http://www.opengis.net/def/rel/ogc/1.0/tilesets-map"));
    assert!(rels.contains(&"stylesheet"));
}

fn interfaces_with_features(features_enabled: bool, wfs_enabled: bool) -> Interfaces {
    let mut i = Interfaces::default();
    if features_enabled {
        i.ogc_features = OgcFeaturesConfig {
            enabled: true,
            ..OgcFeaturesConfig::default()
        };
    }
    if wfs_enabled {
        i.wfs = WfsConfig {
            enabled: true,
            ..WfsConfig::default()
        };
    }
    i
}

#[test]
fn collection_no_feature_protocol_links_when_disabled() {
    let layers = vec![layer("demo", BTreeMap::new())];
    let v = build_collection_json(
        &cfg_with_interfaces(layers, interfaces_with_features(false, false)),
        &ogc(),
        "demo",
        "https://h/ogc/maps",
    )
    .unwrap();
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(!rels.contains(&"items"));
    let has_gml_alt = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["rel"] == "alternate" && l["type"] == "application/gml+xml;version=3.2");
    assert!(!has_gml_alt);
}

#[test]
fn collection_emits_items_link_when_ogc_features_enabled() {
    let layers = vec![layer("demo", BTreeMap::new())];
    let v = build_collection_json(
        &cfg_with_interfaces(layers, interfaces_with_features(true, false)),
        &ogc(),
        "demo",
        "https://h/ogc/maps",
    )
    .unwrap();
    let items_link = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "items")
        .unwrap();
    assert_eq!(items_link["href"], "https://h/ogc/features/collections/demo/items");
    assert_eq!(items_link["type"], "application/geo+json");
}

#[test]
fn collection_emits_wfs_alternate_link_when_wfs_enabled() {
    let layers = vec![layer("demo", BTreeMap::new())];
    let v = build_collection_json(
        &cfg_with_interfaces(layers, interfaces_with_features(false, true)),
        &ogc(),
        "demo",
        "https://h/ogc/maps",
    )
    .unwrap();
    let alt = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "alternate" && l["type"] == "application/gml+xml;version=3.2")
        .unwrap();
    let href = alt["href"].as_str().unwrap();
    assert!(href.starts_with("https://h/wfs?"));
    assert!(href.contains("typeNames=demo"));
    assert!(href.contains("outputFormat=application/gml+xml;version=3.2"));
}
