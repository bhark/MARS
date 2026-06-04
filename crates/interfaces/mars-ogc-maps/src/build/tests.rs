#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use mars_config::{
    ArtifactCache, ArtifactStore, Artifacts, Band, BindingKind, Class, ClassStyle, Compiler, Config, Interfaces, Layer,
    LayerOws, LayerWms, Observability, OgcFeaturesConfig, OgcStylesConfig as RawOgcStylesConfig,
    OgcTilesConfig as RawOgcTilesConfig, PostgisBackend, Render, Scales, ServiceMeta, ServiceOp, Source, SourceBackend,
    SourceBinding, SourceId, WfsConfig,
};
use mars_types::{CrsCode, DimensionName, DimensionValue, ImageFormat, LayerDimensionMetadata, LayerId, Manifest};
use serde_json::Value;

use super::{build_collection_json, build_collections_json, build_conformance_json, build_landing_json};
use crate::OgcMapsConfig;
use crate::dto::conformance::CONFORMANCE_URIS;

fn empty_manifest() -> Manifest {
    Manifest::empty(1, "test")
}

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
        tile_export: Vec::new(),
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
        max_collections: 100,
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
fn landing_advertises_dataset_map_link() {
    let v = build_landing_json(&cfg(vec![]), "https://h/ogc/maps");
    let link = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "http://www.opengis.net/def/rel/ogc/1.0/map")
        .unwrap();
    assert_eq!(link["href"], "https://h/ogc/maps/map");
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
fn conformance_declares_crs_class() {
    let v = build_conformance_json();
    let uris: Vec<&str> = v
        .get("conformsTo")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(uris.contains(&"http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/crs"));
}

#[test]
fn conformance_declares_both_subsetting_classes() {
    let v = build_conformance_json();
    let uris: Vec<&str> = v
        .get("conformsTo")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(uris.contains(&"http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/spatial-subsetting"));
    assert!(uris.contains(&"http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/general-subsetting"));
}

#[test]
fn conformance_declares_all_supported_image_formats() {
    let v = build_conformance_json();
    let uris: Vec<&str> = v
        .get("conformsTo")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(uris.contains(&"http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/png"));
    assert!(uris.contains(&"http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/jpeg"));
    assert!(uris.contains(&"http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/png-8bit"));
    assert!(uris.contains(&"http://www.opengis.net/spec/ogcapi-maps-1/1.0/conf/webp"));
}

#[test]
fn collections_filters_denied_and_lists_permitted() {
    let layers = vec![
        layer("demo", BTreeMap::new()),
        layer("secret", BTreeMap::from([(ServiceOp::OgcMapsGetMap, false)])),
    ];
    let v = build_collections_json(&cfg(layers), &ogc(), &empty_manifest(), "https://h/ogc/maps");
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
    let v = build_collection_json(&cfg(layers), &ogc_cfg, &empty_manifest(), "demo", "https://h/ogc/maps").unwrap();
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
    let r = build_collection_json(&cfg(layers), &ogc(), &empty_manifest(), "secret", "https://h/ogc/maps");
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
            is_else: false,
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
        &empty_manifest(),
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
        &empty_manifest(),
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
        &empty_manifest(),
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
        &empty_manifest(),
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
        &empty_manifest(),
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
        &empty_manifest(),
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
        &empty_manifest(),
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

// --- extents derived from manifest dimension metadata ---------------

fn manifest_with_dimensions(layer: &str, axes: Vec<(DimensionName, Vec<DimensionValue>)>) -> Manifest {
    let mut m = Manifest::empty(1, "test");
    let mut available_buckets = std::collections::BTreeMap::new();
    for (name, vals) in axes {
        let set: std::collections::BTreeSet<DimensionValue> = vals.into_iter().collect();
        available_buckets.insert(name, set);
    }
    m.dimension_metadata.insert(
        LayerId::new(layer),
        LayerDimensionMetadata {
            dimensions: Vec::new(),
            available_buckets,
        },
    );
    m
}

#[test]
fn collection_extent_emits_temporal_interval_from_buckets() {
    let layers = vec![layer("temporal", BTreeMap::new())];
    let m = manifest_with_dimensions(
        "temporal",
        vec![(
            DimensionName::Time,
            vec![
                DimensionValue::Instant(1_700_000_000_000),
                DimensionValue::Instant(1_800_000_000_000),
            ],
        )],
    );
    let v = build_collection_json(&cfg(layers), &ogc(), &m, "temporal", "https://h/ogc/maps").unwrap();
    let interval = v["extent"]["temporal"]["interval"][0].as_array().unwrap();
    assert!(interval[0].as_str().unwrap().starts_with("20"));
    assert!(interval[1].as_str().unwrap().starts_with("20"));
    assert_eq!(
        v["extent"]["temporal"]["trs"].as_str().unwrap(),
        "http://www.opengis.net/def/uom/ISO-8601/0/Gregorian"
    );
}

#[test]
fn collection_extent_emits_elevation_interval() {
    let layers = vec![layer("elev", BTreeMap::new())];
    let m = manifest_with_dimensions(
        "elev",
        vec![(
            DimensionName::Elevation,
            vec![
                DimensionValue::number(10.0).unwrap(),
                DimensionValue::number(120.5).unwrap(),
            ],
        )],
    );
    let v = build_collection_json(&cfg(layers), &ogc(), &m, "elev", "https://h/ogc/maps").unwrap();
    let interval = v["extent"]["elevation"]["interval"].as_array().unwrap();
    assert_eq!(interval[0].as_str().unwrap(), "10");
    assert_eq!(interval[1].as_str().unwrap(), "120.5");
}

#[test]
fn collection_extent_emits_custom_text_axis_as_values() {
    let layers = vec![layer("band", BTreeMap::new())];
    let m = manifest_with_dimensions(
        "band",
        vec![(
            DimensionName::Custom("band".into()),
            vec![DimensionValue::Text("ir".into()), DimensionValue::Text("rgb".into())],
        )],
    );
    let v = build_collection_json(&cfg(layers), &ogc(), &m, "band", "https://h/ogc/maps").unwrap();
    let values = v["extent"]["band"]["values"].as_array().unwrap();
    let strs: Vec<&str> = values.iter().filter_map(Value::as_str).collect();
    assert_eq!(strs, vec!["ir", "rgb"]);
}

#[test]
fn collection_extent_absent_when_no_axes_observed() {
    let layers = vec![layer("plain", BTreeMap::new())];
    let v = build_collection_json(&cfg(layers), &ogc(), &empty_manifest(), "plain", "https://h/ogc/maps").unwrap();
    assert!(v.get("extent").is_none_or(Value::is_null));
}

// --- pagination ------------------------------------------------------

fn many_layers(n: usize) -> Vec<Layer> {
    (0..n).map(|i| layer(&format!("l{i:02}"), BTreeMap::new())).collect()
}

#[test]
fn collections_default_limit_caps_at_ten() {
    let layers = many_layers(25);
    let v = build_collections_json(&cfg(layers), &ogc(), &empty_manifest(), "https://h/ogc/maps");
    let cs = v["collections"].as_array().unwrap();
    assert_eq!(cs.len(), 10);
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(rels.contains(&"next"));
    assert!(!rels.contains(&"prev"));
}

#[test]
fn collections_pagination_offset_advances_window() {
    let layers = many_layers(25);
    let v = crate::build::build_collections_json_paged(
        &cfg(layers),
        &ogc(),
        &empty_manifest(),
        "https://h/ogc/maps",
        Some(5),
        Some(10),
    );
    let ids: Vec<&str> = v["collections"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["id"].as_str())
        .collect();
    assert_eq!(ids, vec!["l10", "l11", "l12", "l13", "l14"]);
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(rels.contains(&"next"));
    assert!(rels.contains(&"prev"));
}

#[test]
fn collections_pagination_last_page_drops_next() {
    let layers = many_layers(12);
    let v = crate::build::build_collections_json_paged(
        &cfg(layers),
        &ogc(),
        &empty_manifest(),
        "https://h/ogc/maps",
        Some(10),
        Some(10),
    );
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(!rels.contains(&"next"));
    assert!(rels.contains(&"prev"));
    assert_eq!(v["collections"].as_array().unwrap().len(), 2);
}

#[test]
fn collections_pagination_limit_clamped_to_max() {
    let layers = many_layers(2000);
    let v = crate::build::build_collections_json_paged(
        &cfg(layers),
        &ogc(),
        &empty_manifest(),
        "https://h/ogc/maps",
        Some(5000),
        None,
    );
    // MAX_LIMIT is 1000 - cap is honoured silently rather than erroring.
    assert_eq!(v["collections"].as_array().unwrap().len(), 1000);
}
