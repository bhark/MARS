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

fn cfg_two_layers_with_interfaces(tiles_enabled: bool, maps_enabled: bool) -> mars_config::Config {
    let interfaces = match (tiles_enabled, maps_enabled) {
        (false, false) => "{}".to_owned(),
        (true, false) => "{ ogc_tiles: { enabled: true } }".to_owned(),
        (false, true) => "{ ogc_maps: { enabled: true, formats: [image/png] } }".to_owned(),
        (true, true) => {
            "{ ogc_tiles: { enabled: true }, ogc_maps: { enabled: true, formats: [image/png] } }".to_owned()
        }
    };
    let yaml = format!(
        r##"
service: {{ name: t, title: "T", abstract: "", contact_email: ops@x }}
sources:
  - {{ id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:25832 }}
artifacts:
  store: {{ type: fs, path: /tmp }}
  cache: {{ path: /tmp/c, max_size: 1GiB }}
scales:
  bands: [{{ name: hi, max_denom_exclusive: 25000 }}]
interfaces: {interfaces}
reprojection:
  allowlist: [EPSG:25832]
styles:
  road_red: {{ type: polygon, fill: "#ff0000" }}
layers:
  - name: alpha
    title: "Alpha"
    type: polygon
    sources:
      - {{ kind: postgis_table, from: t, geometry_column: g }}
    classes:
      - {{ name: c, style: {{ type: ref, name: road_red }} }}
  - name: bravo
    title: "Bravo"
    type: polygon
    sources:
      - {{ kind: postgis_table, from: t, geometry_column: g }}
    classes:
      - {{ name: c, style: {{ type: ref, name: road_red }} }}
"##
    );
    serde_yaml_ng::from_str(&yaml).unwrap()
}

#[test]
fn style_metadata_no_cross_links_when_targets_disabled() {
    let c = cfg_two_layers_with_interfaces(false, false);
    let v = build_style_metadata_json(&c, "road_red", "https://x/ogc/styles").unwrap();
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(!rels.contains(&"http://www.opengis.net/def/rel/ogc/1.0/data"));
    assert!(!rels.contains(&"http://www.opengis.net/def/rel/ogc/1.0/map"));
}

#[test]
fn style_metadata_emits_data_link_per_layer_when_tiles_enabled() {
    let c = cfg_two_layers_with_interfaces(true, false);
    let v = build_style_metadata_json(&c, "road_red", "https://x/ogc/styles").unwrap();
    let hrefs: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["rel"] == "http://www.opengis.net/def/rel/ogc/1.0/data")
        .filter_map(|l| l["href"].as_str())
        .collect();
    assert_eq!(
        hrefs,
        vec![
            "https://x/ogc/tiles/collections/alpha",
            "https://x/ogc/tiles/collections/bravo",
        ]
    );
}

#[test]
fn style_metadata_emits_map_link_per_layer_when_maps_enabled() {
    let c = cfg_two_layers_with_interfaces(false, true);
    let v = build_style_metadata_json(&c, "road_red", "https://x/ogc/styles").unwrap();
    let hrefs: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["rel"] == "http://www.opengis.net/def/rel/ogc/1.0/map")
        .filter_map(|l| l["href"].as_str())
        .collect();
    assert_eq!(
        hrefs,
        vec![
            "https://x/ogc/maps/collections/alpha/map",
            "https://x/ogc/maps/collections/bravo/map",
        ]
    );
}

#[test]
fn style_metadata_emits_both_link_kinds_when_both_enabled() {
    let c = cfg_two_layers_with_interfaces(true, true);
    let v = build_style_metadata_json(&c, "road_red", "https://x/ogc/styles").unwrap();
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    let n_data = rels
        .iter()
        .filter(|r| **r == "http://www.opengis.net/def/rel/ogc/1.0/data")
        .count();
    let n_map = rels
        .iter()
        .filter(|r| **r == "http://www.opengis.net/def/rel/ogc/1.0/map")
        .count();
    assert_eq!(n_data, 2);
    assert_eq!(n_map, 2);
}

#[test]
fn styles_list_no_cross_links_when_targets_disabled() {
    let c = cfg_two_layers_with_interfaces(false, false);
    let v = build_styles_list_json(&c, &open_ogc_cfg(), "https://x/ogc/styles");
    let style = v["styles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "road_red")
        .unwrap();
    let rels: Vec<&str> = style["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(!rels.contains(&"http://www.opengis.net/def/rel/ogc/1.0/data"));
    assert!(!rels.contains(&"http://www.opengis.net/def/rel/ogc/1.0/map"));
}

fn cfg_two_layers_with_feature_siblings(features_enabled: bool, wfs_enabled: bool) -> mars_config::Config {
    let parts = [
        features_enabled.then_some("ogc_features: { enabled: true }"),
        wfs_enabled.then_some("wfs: { enabled: true }"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ");
    let interfaces = if parts.is_empty() {
        "{}".to_owned()
    } else {
        format!("{{ {parts} }}")
    };
    let yaml = format!(
        r##"
service: {{ name: t, title: "T", abstract: "", contact_email: ops@x }}
sources:
  - {{ id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:25832 }}
artifacts:
  store: {{ type: fs, path: /tmp }}
  cache: {{ path: /tmp/c, max_size: 1GiB }}
scales:
  bands: [{{ name: hi, max_denom_exclusive: 25000 }}]
interfaces: {interfaces}
reprojection:
  allowlist: [EPSG:25832]
styles:
  road_red: {{ type: polygon, fill: "#ff0000" }}
layers:
  - name: alpha
    title: "Alpha"
    type: polygon
    sources:
      - {{ kind: postgis_table, from: t, geometry_column: g }}
    classes:
      - {{ name: c, style: {{ type: ref, name: road_red }} }}
  - name: bravo
    title: "Bravo"
    type: polygon
    sources:
      - {{ kind: postgis_table, from: t, geometry_column: g }}
    classes:
      - {{ name: c, style: {{ type: ref, name: road_red }} }}
"##
    );
    serde_yaml_ng::from_str(&yaml).unwrap()
}

#[test]
fn style_metadata_no_feature_protocol_links_when_disabled() {
    let c = cfg_two_layers_with_feature_siblings(false, false);
    let v = build_style_metadata_json(&c, "road_red", "https://x/ogc/styles").unwrap();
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
fn style_metadata_emits_items_link_per_layer_when_features_enabled() {
    let c = cfg_two_layers_with_feature_siblings(true, false);
    let v = build_style_metadata_json(&c, "road_red", "https://x/ogc/styles").unwrap();
    let hrefs: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["rel"] == "items")
        .filter_map(|l| l["href"].as_str())
        .collect();
    assert_eq!(
        hrefs,
        vec![
            "https://x/ogc/features/collections/alpha/items",
            "https://x/ogc/features/collections/bravo/items",
        ]
    );
}

#[test]
fn style_metadata_emits_wfs_alternate_link_per_layer_when_wfs_enabled() {
    let c = cfg_two_layers_with_feature_siblings(false, true);
    let v = build_style_metadata_json(&c, "road_red", "https://x/ogc/styles").unwrap();
    let hrefs: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["rel"] == "alternate" && l["type"] == "application/gml+xml;version=3.2")
        .filter_map(|l| l["href"].as_str())
        .collect();
    assert_eq!(hrefs.len(), 2);
    assert!(hrefs.iter().any(|h| h.contains("typeNames=alpha")));
    assert!(hrefs.iter().any(|h| h.contains("typeNames=bravo")));
    for h in &hrefs {
        assert!(h.starts_with("https://x/wfs?"));
        assert!(h.contains("outputFormat=application/gml+xml;version=3.2"));
    }
}

#[test]
fn styles_list_no_feature_protocol_links_when_disabled() {
    let c = cfg_two_layers_with_feature_siblings(false, false);
    let v = build_styles_list_json(&c, &open_ogc_cfg(), "https://x/ogc/styles");
    let style = v["styles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "road_red")
        .unwrap();
    let rels: Vec<&str> = style["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(!rels.contains(&"items"));
}

#[test]
fn styles_list_emits_features_and_wfs_cross_links_when_both_enabled() {
    let c = cfg_two_layers_with_feature_siblings(true, true);
    let v = build_styles_list_json(&c, &open_ogc_cfg(), "https://x/ogc/styles");
    let style = v["styles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "road_red")
        .unwrap();
    let rels: Vec<&str> = style["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    let n_items = rels.iter().filter(|r| **r == "items").count();
    let n_alt_gml = style["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["rel"] == "alternate" && l["type"] == "application/gml+xml;version=3.2")
        .count();
    assert_eq!(n_items, 2);
    assert_eq!(n_alt_gml, 2);
}

#[test]
fn styles_list_emits_per_layer_cross_links_when_targets_enabled() {
    let c = cfg_two_layers_with_interfaces(true, true);
    let v = build_styles_list_json(&c, &open_ogc_cfg(), "https://x/ogc/styles");
    let style = v["styles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "road_red")
        .unwrap();
    let rels: Vec<&str> = style["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    let n_data = rels
        .iter()
        .filter(|r| **r == "http://www.opengis.net/def/rel/ogc/1.0/data")
        .count();
    let n_map = rels
        .iter()
        .filter(|r| **r == "http://www.opengis.net/def/rel/ogc/1.0/map")
        .count();
    let n_styled_tilesets = rels
        .iter()
        .filter(|r| **r == "http://www.opengis.net/def/rel/ogc/1.0/tilesets-map")
        .count();
    assert_eq!(n_data, 2);
    assert_eq!(n_map, 2);
    assert_eq!(n_styled_tilesets, 2);
}

#[test]
fn styles_list_styled_tileset_link_targets_per_style_tileset_path() {
    let c = cfg_two_layers_with_interfaces(true, false);
    let v = build_styles_list_json(&c, &open_ogc_cfg(), "https://x/ogc/styles");
    let style = v["styles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "road_red")
        .unwrap();
    let hrefs: Vec<&str> = style["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["rel"] == "http://www.opengis.net/def/rel/ogc/1.0/tilesets-map")
        .filter_map(|l| l["href"].as_str())
        .collect();
    assert!(hrefs.contains(&"https://x/ogc/tiles/collections/alpha/styles/road_red/map/tiles"));
    assert!(hrefs.contains(&"https://x/ogc/tiles/collections/bravo/styles/road_red/map/tiles"));
}

#[test]
fn cross_protocol_links_well_formed_for_both_base_shapes() {
    // public_root normalises trailing slashes; cross-protocol hrefs must
    // stay identical across base URL shapes and never grow double-slashes.
    let c = cfg_two_layers_with_interfaces(true, true);
    let expected_data = [
        "https://x/ogc/tiles/collections/alpha",
        "https://x/ogc/tiles/collections/bravo",
    ];
    let expected_map = [
        "https://x/ogc/maps/collections/alpha/map",
        "https://x/ogc/maps/collections/bravo/map",
    ];
    let cross_rels = [
        "http://www.opengis.net/def/rel/ogc/1.0/data",
        "http://www.opengis.net/def/rel/ogc/1.0/map",
    ];
    for base in ["https://x/ogc/styles", "https://x/ogc/styles/"] {
        let v = build_style_metadata_json(&c, "road_red", base).unwrap();
        let links = v["links"].as_array().unwrap();
        for link in links {
            let rel = link["rel"].as_str().unwrap_or("");
            if !cross_rels.contains(&rel) {
                continue;
            }
            let href = link["href"].as_str().unwrap();
            let scheme_split = href.split_once("://").map_or(href, |(_, rest)| rest);
            assert!(!scheme_split.contains("//"), "double-slash in {href} for base {base}");
        }
        let data_hrefs: Vec<&str> = links
            .iter()
            .filter(|l| l["rel"] == cross_rels[0])
            .filter_map(|l| l["href"].as_str())
            .collect();
        let map_hrefs: Vec<&str> = links
            .iter()
            .filter(|l| l["rel"] == cross_rels[1])
            .filter_map(|l| l["href"].as_str())
            .collect();
        assert_eq!(data_hrefs, expected_data, "data hrefs differ for base {base}");
        assert_eq!(map_hrefs, expected_map, "map hrefs differ for base {base}");
    }
}

#[test]
fn within_protocol_links_well_formed_for_both_base_shapes() {
    // ProtocolBase normalises trailing slashes; within-protocol hrefs
    // (self / stylesheet / data / conformance / service-desc) must stay
    // identical across base URL shapes and never grow double-slashes.
    let c = cfg_two_layers_with_interfaces(true, true);
    let ogc = open_ogc_cfg();
    let within_rels = [
        "self",
        "stylesheet",
        "http://www.opengis.net/def/rel/ogc/1.0/conformance",
        "service-desc",
        "http://www.opengis.net/def/rel/ogc/1.0/data",
    ];
    for base in ["https://x/ogc/styles", "https://x/ogc/styles/"] {
        let docs = [
            build_landing_json(&c, base),
            build_styles_list_json(&c, &ogc, base),
            build_style_metadata_json(&c, "road_red", base).unwrap(),
        ];
        for v in &docs {
            for link in v["links"].as_array().unwrap() {
                let rel = link["rel"].as_str().unwrap_or("");
                let href = link["href"].as_str().unwrap();
                let after_scheme = href.split_once("://").map_or(href, |(_, r)| r);
                assert!(
                    !after_scheme.contains("//"),
                    "double-slash in href {href} (rel={rel}) for base {base}",
                );
            }
        }
        let list = &docs[1];
        for style in list["styles"].as_array().unwrap() {
            for link in style["links"].as_array().unwrap() {
                let rel = link["rel"].as_str().unwrap_or("");
                let href = link["href"].as_str().unwrap();
                let after_scheme = href.split_once("://").map_or(href, |(_, r)| r);
                assert!(
                    !after_scheme.contains("//"),
                    "double-slash in style entry href {href} (rel={rel}) for base {base}",
                );
            }
        }
    }

    // hrefs must be byte-identical across both base shapes for each
    // within-protocol rel surfaced on the landing page.
    let landing_a = build_landing_json(&c, "https://x/ogc/styles");
    let landing_b = build_landing_json(&c, "https://x/ogc/styles/");
    for rel in within_rels {
        let pick = |v: &Value| -> Option<String> {
            v["links"]
                .as_array()?
                .iter()
                .find(|l| l["rel"] == rel)
                .and_then(|l| l["href"].as_str().map(str::to_owned))
        };
        assert_eq!(
            pick(&landing_a),
            pick(&landing_b),
            "landing href differs across base shapes for rel {rel}",
        );
    }
}
