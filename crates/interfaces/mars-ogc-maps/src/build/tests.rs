#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use mars_config::{
    ArtifactCache, ArtifactStore, Artifacts, Band, BindingKind, Compiler, Config, Interfaces, Layer, LayerOws,
    LayerWms, Observability, PostgisBackend, Render, Scales, ServiceMeta, ServiceOp, Source, SourceBackend,
    SourceBinding, SourceId,
};
use mars_types::{CrsCode, ImageFormat, LayerId};
use serde_json::Value;

use super::{build_collection_json, build_collections_json, build_conformance_json, build_landing_json};
use crate::OgcMapsConfig;
use crate::dto::conformance::CONFORMANCE_URIS;

fn cfg(layers: Vec<Layer>) -> Config {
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
        interfaces: Interfaces::default(),
        tile_matrix_sets: BTreeMap::new(),
        reprojection: Default::default(),
        styles: Default::default(),
        layers,
        observability: Observability::default(),
        render: Render::default(),
        compiler: Compiler::default(),
    }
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
