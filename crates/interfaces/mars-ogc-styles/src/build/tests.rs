#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;

use serde_json::Value;

use crate::OgcStylesConfig;
use crate::build::{
    CONFORMANCE_URIS, build_conformance_json, build_landing_json, build_style_doc_json, build_style_metadata_json,
    build_styles_list_json,
};

fn cfg(title: &str, abstract_: &str) -> mars_config::Config {
    let yaml = format!(
        r#"
service: {{ name: t, title: "{title}", abstract: "{abstract_}", contact_email: ops@x }}
sources:
  - {{ id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:25832 }}
artifacts:
  store: {{ type: fs, path: /tmp }}
  cache: {{ path: /tmp/c, max_size: 1GiB }}
scales:
  bands: [{{ name: hi, max_denom_exclusive: 25000 }}]
interfaces: {{}}
reprojection:
  allowlist: [EPSG:25832]
layers: []
"#
    );
    serde_yaml_ng::from_str(&yaml).unwrap()
}

fn cfg_three_styles_two_layers() -> mars_config::Config {
    let yaml = r##"
service: { name: t, title: "T", abstract: "", contact_email: ops@x }
sources:
  - { id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:25832 }
artifacts:
  store: { type: fs, path: /tmp }
  cache: { path: /tmp/c, max_size: 1GiB }
scales:
  bands: [{ name: hi, max_denom_exclusive: 25000 }]
interfaces: {}
reprojection:
  allowlist: [EPSG:25832]
styles:
  road_red:
    type: polygon
    fill: "#ff0000"
  road_blue:
    type: line
    stroke: "#0000ff"
    stroke_width: 1.0
  multi:
    type: passes
    passes:
      - { fill: "#aaaaaa" }
      - { stroke: "#000000", stroke_width: 2.0 }
layers:
  - name: alpha
    title: "Alpha"
    type: polygon
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
    classes:
      - { name: c, style: { type: ref, name: road_red } }
  - name: bravo
    title: "Bravo"
    type: polygon
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
    classes:
      - { name: c, style: { type: ref, name: road_red } }
"##;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn open_ogc_cfg() -> OgcStylesConfig {
    OgcStylesConfig {
        enabled: true,
        exposed_styles: BTreeSet::new(),
        metadata_cache_max_age_seconds: 300,
    }
}

#[test]
fn landing_emits_required_link_rels() {
    let c = cfg("Title", "Long form description");
    let v = build_landing_json(&c, "https://x/ogc/styles");
    assert_eq!(v["title"], "Title");
    assert_eq!(v["description"], "Long form description");
    let links = v["links"].as_array().unwrap();
    let rels: Vec<&str> = links.iter().filter_map(|l| l["rel"].as_str()).collect();
    assert!(rels.contains(&"self"));
    assert!(rels.contains(&"service-desc"));
    assert!(rels.iter().any(|r| r.ends_with("/conformance")));
    assert!(rels.iter().any(|r| r.ends_with("/data")));
}

#[test]
fn landing_omits_description_when_abstract_empty() {
    let c = cfg("t", "");
    let v = build_landing_json(&c, "https://x/ogc/styles");
    assert!(v.get("description").is_none());
}

#[test]
fn conformance_lists_every_const_uri() {
    let v = build_conformance_json();
    let arr = v["conformsTo"].as_array().unwrap();
    assert_eq!(arr.len(), CONFORMANCE_URIS.len());
    for uri in CONFORMANCE_URIS {
        assert!(arr.iter().any(|s| s == uri), "missing {uri}");
    }
}

#[test]
fn styles_list_lists_each_exposed_style() {
    let c = cfg_three_styles_two_layers();
    let v = build_styles_list_json(&c, &open_ogc_cfg(), "https://x/ogc/styles");
    let ids: Vec<&str> = v["styles"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["id"].as_str())
        .collect();
    assert_eq!(ids, vec!["multi", "road_blue", "road_red"]);
    let self_link_href = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "self")
        .and_then(|l| l["href"].as_str())
        .unwrap();
    assert_eq!(self_link_href, "https://x/ogc/styles/styles");
}

#[test]
fn styles_list_respects_allowlist() {
    let c = cfg_three_styles_two_layers();
    let mut ogc = open_ogc_cfg();
    ogc.exposed_styles.insert("road_red".into());
    let v = build_styles_list_json(&c, &ogc, "https://x/ogc/styles");
    let ids: Vec<&str> = v["styles"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["id"].as_str())
        .collect();
    assert_eq!(ids, vec!["road_red"]);
}

#[test]
fn style_doc_returns_serialized_entry() {
    let c = cfg_three_styles_two_layers();
    let v = build_style_doc_json(&c, "road_red").unwrap();
    assert_eq!(v["type"], "polygon");
}

#[test]
fn style_doc_none_for_unknown() {
    let c = cfg_three_styles_two_layers();
    assert!(build_style_doc_json(&c, "ghost").is_none());
}

#[test]
fn style_metadata_describes_polygon_and_reverse_indexes_layers() {
    let c = cfg_three_styles_two_layers();
    let v = build_style_metadata_json(&c, "road_red", "https://x/ogc/styles").unwrap();
    assert_eq!(v["id"], "road_red");
    assert_eq!(v["description"], "polygon style");
    let layer_ids: Vec<&str> = v["layers"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["id"].as_str())
        .collect();
    assert_eq!(layer_ids, vec!["alpha", "bravo"]);
}

#[test]
fn style_metadata_describes_passes_with_count() {
    let c = cfg_three_styles_two_layers();
    let v = build_style_metadata_json(&c, "multi", "https://x/ogc/styles").unwrap();
    assert_eq!(v["description"], "multi-pass style (2 passes)");
}

#[test]
fn style_metadata_emits_self_and_stylesheet_links() {
    let c = cfg_three_styles_two_layers();
    let v = build_style_metadata_json(&c, "road_red", "https://x/ogc/styles").unwrap();
    let links = v["links"].as_array().unwrap();
    let rels: Vec<&str> = links.iter().filter_map(|l| l["rel"].as_str()).collect();
    assert!(rels.contains(&"self"));
    assert!(rels.contains(&"stylesheet"));
    let stylesheet = links.iter().find(|l| l["rel"] == "stylesheet").unwrap();
    assert_eq!(stylesheet["type"], "application/vnd.mars.style+json");
    assert_eq!(stylesheet["href"], "https://x/ogc/styles/styles/road_red");
}

#[test]
fn style_metadata_none_for_unknown() {
    let c = cfg_three_styles_two_layers();
    assert!(build_style_metadata_json(&c, "ghost", "https://x/ogc/styles").is_none());
}

#[test]
fn style_metadata_keywords_empty_array() {
    let c = cfg_three_styles_two_layers();
    let v = build_style_metadata_json(&c, "road_red", "https://x/ogc/styles").unwrap();
    assert_eq!(v["keywords"], Value::Array(vec![]));
}
