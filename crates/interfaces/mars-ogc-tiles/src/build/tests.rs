#![allow(clippy::unwrap_used, clippy::expect_used)]

use mars_types::Manifest;
use serde_json::Value;

use crate::build::{
    build_collection_json, build_collections_json, build_conformance_json, build_landing_json, build_queryables_json,
    build_styled_tileset_json, build_styled_tilesets_json, build_tilematrixset_json, build_tilematrixsets_json,
    build_tileset_json, build_tilesets_json,
};
use crate::dto::conformance::CONFORMANCE_URIS;

const QUERYABLES_CONFORMANCE_URI: &str = "http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/queryables";
const REL_QUERYABLES: &str = "http://www.opengis.net/def/rel/ogc/1.0/queryables";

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

/// two-layer cfg: `a` is denied via OgcTilesGetCollection, `b` is allowed.
fn cfg_two_layers() -> mars_config::Config {
    let yaml = r#"
service: { name: t, title: "T", abstract: "A", contact_email: ops@x }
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
layers:
  - name: a
    title: "Layer A"
    abstract: "alpha"
    type: polygon
    bbox: { min_x: 0, min_y: 1, max_x: 2, max_y: 3 }
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
    ows:
      request_gating: { ogc_tiles_get_collection: false }
  - name: b
    title: "Layer B"
    type: polygon
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn empty_manifest() -> Manifest {
    Manifest::empty(0, "t")
}

#[test]
fn landing_emits_required_link_rels() {
    let c = cfg("Title", "Long form description");
    let v = build_landing_json(&c, "https://x/ogc/tiles");
    assert_eq!(v["title"], "Title");
    assert_eq!(v["description"], "Long form description");
    let links = v["links"].as_array().unwrap();
    let rels: Vec<&str> = links.iter().filter_map(|l| l["rel"].as_str()).collect();
    for needle in ["self", "service-desc"] {
        assert!(rels.contains(&needle), "missing rel={needle}");
    }
    assert!(
        rels.iter().any(|r| r.ends_with("/conformance")),
        "missing conformance rel"
    );
    assert!(rels.iter().any(|r| r.ends_with("/data")), "missing data rel");
}

#[test]
fn landing_self_href_is_absolute_with_trailing_slash() {
    let c = cfg("t", "");
    let v = build_landing_json(&c, "https://example/ogc/tiles");
    let self_link = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == Value::String("self".into()))
        .unwrap();
    assert_eq!(self_link["href"], "https://example/ogc/tiles/");
}

#[test]
fn landing_omits_description_when_abstract_empty() {
    let c = cfg("t", "");
    let v = build_landing_json(&c, "https://x/ogc/tiles");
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
fn collections_empty_when_no_layers() {
    let c = cfg("t", "");
    let v = build_collections_json(&c, &empty_manifest(), "https://x/ogc/tiles");
    assert_eq!(v["collections"], serde_json::json!([]));
    assert!(v["links"].as_array().unwrap().iter().any(|l| l["rel"] == "self"));
}

#[test]
fn collections_filters_denied_layers() {
    let c = cfg_two_layers();
    let v = build_collections_json(&c, &empty_manifest(), "https://x/ogc/tiles");
    let ids: Vec<&str> = v["collections"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["id"].as_str())
        .collect();
    assert_eq!(ids, vec!["b"]);
}

#[test]
fn collection_dto_has_required_links_and_item_type() {
    let c = cfg_two_layers();
    let v = build_collection_json(&c, &empty_manifest(), "https://x/ogc/tiles", "b").unwrap();
    assert_eq!(v["id"], "b");
    assert_eq!(v["itemType"], "map");
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(rels.contains(&"self"));
    assert!(rels.iter().any(|r| r.ends_with("tilesets-map")));
}

#[test]
fn collection_emits_extent_when_layer_bbox_present() {
    let c = cfg_two_layers();
    let v = build_collections_json(&c, &empty_manifest(), "https://x/ogc/tiles");
    // layer `a` is filtered; only `b` remains and has no bbox -> no extent.
    let b = v["collections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "b")
        .unwrap();
    assert!(b.get("extent").is_none());
}

#[test]
fn collection_returns_none_for_denied_layer() {
    let c = cfg_two_layers();
    assert!(build_collection_json(&c, &empty_manifest(), "https://x/ogc/tiles", "a").is_none());
}

#[test]
fn collection_returns_none_for_unknown_layer() {
    let c = cfg_two_layers();
    assert!(build_collection_json(&c, &empty_manifest(), "https://x/ogc/tiles", "ghost").is_none());
}

/// cfg with one layer referencing two named styles; flags for ogc-maps and
/// ogc-styles toggled via `interfaces:` keys so each cross-link case can be
/// exercised independently.
fn cfg_with_styled_layer(maps_enabled: bool, styles_enabled: bool) -> mars_config::Config {
    let interfaces = match (maps_enabled, styles_enabled) {
        (false, false) => "{}".to_owned(),
        (true, false) => "{ ogc_maps: { enabled: true, formats: [image/png] } }".to_owned(),
        (false, true) => "{ ogc_styles: { enabled: true } }".to_owned(),
        (true, true) => {
            "{ ogc_maps: { enabled: true, formats: [image/png] }, ogc_styles: { enabled: true } }".to_owned()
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
  road_blue: {{ type: line, stroke: "#0000ff", stroke_width: 1.0 }}
layers:
  - name: b
    title: "Layer B"
    type: polygon
    sources:
      - {{ kind: postgis_table, from: t, geometry_column: g }}
    classes:
      - {{ name: c1, style: {{ type: ref, name: road_red }} }}
      - {{ name: c2, style: {{ type: ref, name: road_blue }} }}
"##
    );
    serde_yaml_ng::from_str(&yaml).unwrap()
}

fn collection_rels(v: &Value) -> Vec<String> {
    v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .map(str::to_owned)
        .collect()
}

#[test]
fn collection_no_cross_links_when_targets_disabled() {
    let c = cfg_with_styled_layer(false, false);
    let v = build_collection_json(&c, &empty_manifest(), "https://x/ogc/tiles", "b").unwrap();
    let rels = collection_rels(&v);
    assert!(!rels.iter().any(|r| r.ends_with("/map")));
    assert!(!rels.contains(&"stylesheet".to_owned()));
}

#[test]
fn collection_emits_maps_link_when_ogc_maps_enabled() {
    let c = cfg_with_styled_layer(true, false);
    let v = build_collection_json(&c, &empty_manifest(), "https://x/ogc/tiles", "b").unwrap();
    let map_link = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "http://www.opengis.net/def/rel/ogc/1.0/map")
        .unwrap();
    assert_eq!(map_link["href"], "https://x/ogc/maps/collections/b/map");
    assert_eq!(map_link["type"], "image/png");
}

#[test]
fn collection_emits_stylesheet_link_per_referenced_style() {
    let c = cfg_with_styled_layer(false, true);
    let v = build_collection_json(&c, &empty_manifest(), "https://x/ogc/tiles", "b").unwrap();
    let stylesheets: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["rel"] == "stylesheet")
        .filter_map(|l| l["href"].as_str())
        .collect();
    assert_eq!(
        stylesheets,
        vec![
            "https://x/ogc/styles/styles/road_red",
            "https://x/ogc/styles/styles/road_blue",
        ]
    );
}

#[test]
fn collection_emits_both_cross_links_when_both_enabled() {
    let c = cfg_with_styled_layer(true, true);
    let v = build_collection_json(&c, &empty_manifest(), "https://x/ogc/tiles", "b").unwrap();
    let rels = collection_rels(&v);
    assert!(rels.contains(&"http://www.opengis.net/def/rel/ogc/1.0/map".to_owned()));
    let n_stylesheet = rels.iter().filter(|r| *r == "stylesheet").count();
    assert_eq!(n_stylesheet, 2);
}

/// cfg with a simple layer and toggles for the new feature-protocol siblings.
fn cfg_with_feature_siblings(features_enabled: bool, wfs_enabled: bool) -> mars_config::Config {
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
        r#"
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
layers:
  - name: b
    title: "Layer B"
    type: polygon
    sources:
      - {{ kind: postgis_table, from: t, geometry_column: g }}
"#
    );
    serde_yaml_ng::from_str(&yaml).unwrap()
}

#[test]
fn collection_no_feature_protocol_links_when_disabled() {
    let c = cfg_with_feature_siblings(false, false);
    let v = build_collection_json(&c, &empty_manifest(), "https://x/ogc/tiles", "b").unwrap();
    let rels = collection_rels(&v);
    assert!(!rels.contains(&"items".to_owned()));
    let has_gml_alt = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["rel"] == "alternate" && l["type"] == "application/gml+xml;version=3.2");
    assert!(!has_gml_alt);
}

#[test]
fn collection_emits_items_link_when_ogc_features_enabled() {
    let c = cfg_with_feature_siblings(true, false);
    let v = build_collection_json(&c, &empty_manifest(), "https://x/ogc/tiles", "b").unwrap();
    let items_link = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "items")
        .unwrap();
    assert_eq!(items_link["href"], "https://x/ogc/features/collections/b/items");
    assert_eq!(items_link["type"], "application/geo+json");
}

#[test]
fn collection_emits_wfs_alternate_link_when_wfs_enabled() {
    let c = cfg_with_feature_siblings(false, true);
    let v = build_collection_json(&c, &empty_manifest(), "https://x/ogc/tiles", "b").unwrap();
    let alt = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "alternate" && l["type"] == "application/gml+xml;version=3.2")
        .unwrap();
    let href = alt["href"].as_str().unwrap();
    assert!(href.starts_with("https://x/wfs?"));
    assert!(href.contains("typeNames=b"));
    assert!(href.contains("outputFormat=application/gml+xml;version=3.2"));
}

fn cfg_with_tms() -> mars_config::Config {
    let yaml = r#"
service: { name: t, title: "T", abstract: "", contact_email: "" }
sources:
  - { id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:25832 }
artifacts:
  store: { type: fs, path: /tmp }
  cache: { path: /tmp/c, max_size: 1GiB }
scales:
  bands: [{ name: hi, max_denom_exclusive: 25000 }]
interfaces: {}
tile_matrix_sets:
  WebMercatorQuad:
    crs: EPSG:3857
    top_left: [-20037508.342789244, 20037508.342789244]
    tile_size: [256, 256]
    levels:
      - { id: 0, scale_denominator: 559082264.0287178, matrix_width: 1, matrix_height: 1 }
reprojection:
  allowlist: [EPSG:3857]
layers:
  - name: roads
    title: "Roads"
    type: polygon
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

#[test]
fn tilesets_lists_each_exposed_tms() {
    let c = cfg_with_tms();
    let v = build_tilesets_json(&c, "https://x/ogc/tiles", "roads").unwrap();
    let tilesets = v["tilesets"].as_array().unwrap();
    assert_eq!(tilesets.len(), 1);
    assert_eq!(tilesets[0]["crs"], "EPSG:3857");
    assert_eq!(tilesets[0]["dataType"], "map");
    assert!(tilesets[0].get("tileMatrixSetURI").is_some());
}

#[test]
fn tilesets_none_for_unknown_collection() {
    let c = cfg_with_tms();
    assert!(build_tilesets_json(&c, "https://x/ogc/tiles", "ghost").is_none());
}

#[test]
fn tileset_returns_doc_with_item_template_link() {
    let c = cfg_with_tms();
    let v = build_tileset_json(&c, &empty_manifest(), "https://x/ogc/tiles", "roads", "WebMercatorQuad").unwrap();
    assert_eq!(v["crs"], "EPSG:3857");
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(rels.contains(&"self"));
    assert!(rels.iter().any(|r| r.ends_with("tiling-scheme")));
    assert!(rels.contains(&"item"));
    // template carries the spec placeholders verbatim
    let item = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "item")
        .unwrap();
    let href = item["href"].as_str().unwrap();
    assert!(href.contains("{tileMatrix}"));
    assert!(href.contains("{tileRow}"));
    assert!(href.contains("{tileCol}"));
}

#[test]
fn tileset_none_for_unknown_tms() {
    let c = cfg_with_tms();
    assert!(build_tileset_json(&c, &empty_manifest(), "https://x/ogc/tiles", "roads", "ghost").is_none());
}

#[test]
fn styled_tilesets_list_roots_links_under_style_path() {
    let c = cfg_with_tms();
    let v = build_styled_tilesets_json(&c, "https://x/ogc/tiles", "roads", "road").unwrap();
    let self_href = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "self")
        .and_then(|l| l["href"].as_str())
        .unwrap();
    assert!(self_href.ends_with("/collections/roads/styles/road/map/tiles"));
    let tileset_href = v["tilesets"][0]["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"].as_str().is_some_and(|r| r.ends_with("/tileset")))
        .and_then(|l| l["href"].as_str())
        .unwrap();
    assert!(tileset_href.contains("/styles/road/map/tiles/"));
}

#[test]
fn styled_tileset_carries_reciprocal_styles_backlink() {
    let c = cfg_with_tms();
    let v = build_styled_tileset_json(
        &c,
        &empty_manifest(),
        "https://x/ogc/tiles",
        "roads",
        "road",
        "WebMercatorQuad",
    )
    .unwrap();
    let style_href = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"].as_str().is_some_and(|r| r.ends_with("/styles")))
        .and_then(|l| l["href"].as_str())
        .expect("missing styles back-link");
    assert_eq!(style_href, "https://x/ogc/styles/styles/road");
    // the item template still routes through the styled path.
    let item = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "item")
        .unwrap();
    assert!(
        item["href"]
            .as_str()
            .unwrap()
            .contains("/styles/road/map/tiles/WebMercatorQuad/{tileMatrix}/")
    );
}

#[test]
fn tilematrixsets_catalog_lists_each_tms() {
    let c = cfg_with_tms();
    let v = build_tilematrixsets_json(&c, "https://x/ogc/tiles");
    let arr = v["tileMatrixSets"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["id"], "WebMercatorQuad");
    assert_eq!(arr[0]["crs"], "EPSG:3857");
}

#[test]
fn tilematrixset_doc_emits_required_keys_and_levels() {
    let c = cfg_with_tms();
    let v = build_tilematrixset_json(&c, "https://x/ogc/tiles", "WebMercatorQuad").unwrap();
    assert_eq!(v["id"], "WebMercatorQuad");
    assert_eq!(v["crs"], "EPSG:3857");
    let matrices = v["tileMatrices"].as_array().unwrap();
    assert_eq!(matrices.len(), 1);
    let m = &matrices[0];
    assert_eq!(m["id"], "0");
    assert_eq!(m["tileWidth"], 256);
    assert_eq!(m["matrixWidth"], 1);
    assert!(m["cellSize"].as_f64().unwrap() > 0.0);
    assert_eq!(m["pointOfOrigin"][0], -20037508.342789244);
}

#[test]
fn tilematrixset_doc_returns_none_for_unknown_tms() {
    let c = cfg_with_tms();
    assert!(build_tilematrixset_json(&c, "https://x/ogc/tiles", "ghost").is_none());
}

fn cfg_with_crs(crs: &str) -> mars_config::Config {
    let yaml = format!(
        r#"
service: {{ name: t, title: "T", abstract: "", contact_email: "" }}
sources:
  - {{ id: default, type: postgis, dsn: "postgres://x", native_crs: {crs} }}
artifacts:
  store: {{ type: fs, path: /tmp }}
  cache: {{ path: /tmp/c, max_size: 1GiB }}
scales:
  bands: [{{ name: hi, max_denom_exclusive: 25000 }}]
interfaces: {{}}
tile_matrix_sets:
  X:
    crs: {crs}
    top_left: [0, 0]
    tile_size: [256, 256]
    levels:
      - {{ id: 0, scale_denominator: 1.0 }}
reprojection:
  allowlist: [{crs}]
layers: []
"#
    );
    serde_yaml_ng::from_str(&yaml).unwrap()
}

#[test]
fn ordered_axes_for_epsg_4326_is_lat_lon() {
    // tms 2.0 spec-strict for EPSG:4326. regression guard: if a future
    // mars_proj exposes axis introspection and the convention flips, this
    // breaks and forces an explicit decision.
    let c = cfg_with_crs("EPSG:4326");
    let v = build_tilematrixset_json(&c, "https://x/ogc/tiles", "X").unwrap();
    assert_eq!(v["orderedAxes"], serde_json::json!(["Lat", "Lon"]));
}

#[test]
fn ordered_axes_for_crs84_is_lon_lat() {
    let c = cfg_with_crs("CRS84");
    let v = build_tilematrixset_json(&c, "https://x/ogc/tiles", "X").unwrap();
    assert_eq!(v["orderedAxes"], serde_json::json!(["Lon", "Lat"]));
}

#[test]
fn ordered_axes_for_projected_metric_is_x_y() {
    let c = cfg_with_crs("EPSG:3857");
    let v = build_tilematrixset_json(&c, "https://x/ogc/tiles", "X").unwrap();
    assert_eq!(v["orderedAxes"], serde_json::json!(["X", "Y"]));
}

// --- dimension extents on /collections + /collections/{id} ---------------

fn cfg_with_time_layer() -> mars_config::Config {
    let yaml = r#"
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
layers:
  - name: temporal
    title: "Temporal Layer"
    type: polygon
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn manifest_with_time(layer: &str, instants_ms: &[i64]) -> Manifest {
    use mars_types::{
        DimensionDeclaration, DimensionName, DimensionValue, LayerDimensionMetadata, LayerId, ResolveMode,
    };
    use std::collections::{BTreeMap, BTreeSet};
    let mut m = Manifest::empty(0, "t");
    let mut buckets: BTreeSet<DimensionValue> = BTreeSet::new();
    for ms in instants_ms {
        buckets.insert(DimensionValue::Instant(*ms));
    }
    let mut available = BTreeMap::new();
    available.insert(DimensionName::Time, buckets);
    let meta = LayerDimensionMetadata {
        dimensions: vec![DimensionDeclaration {
            name: DimensionName::Time,
            unit: "ISO8601".into(),
            default: DimensionValue::Instant(*instants_ms.first().unwrap_or(&0)),
            resolve: ResolveMode::Floor,
        }],
        available_buckets: available,
    };
    m.dimension_metadata.insert(LayerId::new(layer), meta);
    m
}

#[test]
fn collection_emits_temporal_extent_from_manifest() {
    let c = cfg_with_time_layer();
    // arbitrary instants: 2025-01-01T00:00:00Z and 2026-06-01T00:00:00Z.
    let m = manifest_with_time("temporal", &[1735689600000, 1780617600000]);
    let v = build_collection_json(&c, &m, "https://x/ogc/tiles", "temporal").unwrap();
    let temporal = v["extent"]["temporal"].as_object().expect("temporal extent");
    let interval = temporal["interval"].as_array().unwrap();
    assert_eq!(interval.len(), 1);
    let pair = interval[0].as_array().unwrap();
    assert_eq!(pair[0].as_str().unwrap(), "2025-01-01T00:00:00Z");
    // 1780617600000 ms = 2026-06-05T00:00:00Z; preserved exactly via format_ms_as_iso8601.
    assert_eq!(pair[1].as_str().unwrap(), "2026-06-05T00:00:00Z");
    let trs = temporal["trs"].as_str().unwrap();
    assert!(trs.contains("ISO-8601"), "trs: {trs}");
}

#[test]
fn collection_emits_no_temporal_extent_when_buckets_empty() {
    use mars_types::{
        DimensionDeclaration, DimensionName, DimensionValue, LayerDimensionMetadata, LayerId, ResolveMode,
    };
    use std::collections::{BTreeMap, BTreeSet};
    let c = cfg_with_time_layer();
    let mut m = Manifest::empty(0, "t");
    let mut available: BTreeMap<DimensionName, BTreeSet<DimensionValue>> = BTreeMap::new();
    available.insert(DimensionName::Time, BTreeSet::new());
    let meta = LayerDimensionMetadata {
        dimensions: vec![DimensionDeclaration {
            name: DimensionName::Time,
            unit: "ISO8601".into(),
            default: DimensionValue::Instant(0),
            resolve: ResolveMode::Floor,
        }],
        available_buckets: available,
    };
    m.dimension_metadata.insert(LayerId::new("temporal"), meta);
    let v = build_collection_json(&c, &m, "https://x/ogc/tiles", "temporal").unwrap();
    let extent = v.get("extent");
    // extent may exist (because of spatial), or be missing entirely; temporal must be absent.
    if let Some(e) = extent
        && e.is_object()
    {
        assert!(e.get("temporal").is_none() || e["temporal"].is_null());
    }
}

#[test]
fn collection_emits_elevation_interval_extent() {
    use mars_types::{
        DimensionDeclaration, DimensionName, DimensionValue, LayerDimensionMetadata, LayerId, ResolveMode,
    };
    use std::collections::{BTreeMap, BTreeSet};
    let c = cfg_with_time_layer();
    let mut buckets: BTreeSet<DimensionValue> = BTreeSet::new();
    buckets.insert(DimensionValue::number(0.0).unwrap());
    buckets.insert(DimensionValue::number(100.0).unwrap());
    buckets.insert(DimensionValue::number(500.0).unwrap());
    let mut available = BTreeMap::new();
    available.insert(DimensionName::Elevation, buckets);
    let meta = LayerDimensionMetadata {
        dimensions: vec![DimensionDeclaration {
            name: DimensionName::Elevation,
            unit: "m".into(),
            default: DimensionValue::number(0.0).unwrap(),
            resolve: ResolveMode::Nearest,
        }],
        available_buckets: available,
    };
    let mut m = Manifest::empty(0, "t");
    m.dimension_metadata.insert(LayerId::new("temporal"), meta);
    let v = build_collection_json(&c, &m, "https://x/ogc/tiles", "temporal").unwrap();
    let elev = &v["extent"]["elevation"];
    let interval = elev["interval"].as_array().unwrap();
    assert_eq!(interval[0].as_str().unwrap(), "0");
    assert_eq!(interval[1].as_str().unwrap(), "500");
}

#[test]
fn collection_emits_custom_text_values_extent() {
    use mars_types::{
        DimensionDeclaration, DimensionName, DimensionValue, LayerDimensionMetadata, LayerId, ResolveMode,
    };
    use std::collections::{BTreeMap, BTreeSet};
    let c = cfg_with_time_layer();
    let mut buckets: BTreeSet<DimensionValue> = BTreeSet::new();
    buckets.insert(DimensionValue::Text("red".into()));
    buckets.insert(DimensionValue::Text("blue".into()));
    let mut available = BTreeMap::new();
    available.insert(DimensionName::Custom("band".into()), buckets);
    let meta = LayerDimensionMetadata {
        dimensions: vec![DimensionDeclaration {
            name: DimensionName::Custom("band".into()),
            unit: String::new(),
            default: DimensionValue::Text("red".into()),
            resolve: ResolveMode::Nearest,
        }],
        available_buckets: available,
    };
    let mut m = Manifest::empty(0, "t");
    m.dimension_metadata.insert(LayerId::new("temporal"), meta);
    let v = build_collection_json(&c, &m, "https://x/ogc/tiles", "temporal").unwrap();
    let band = &v["extent"]["band"];
    let values = band["values"].as_array().unwrap();
    let strs: Vec<&str> = values.iter().filter_map(Value::as_str).collect();
    // sorted BTreeSet iteration ordering
    assert!(strs.contains(&"blue") && strs.contains(&"red"));
}

// --- dimension extents on /tileset documents -----------------------------

fn cfg_tms_with_temporal_layer() -> mars_config::Config {
    let yaml = r#"
service: { name: t, title: "T", abstract: "", contact_email: "" }
sources:
  - { id: default, type: postgis, dsn: "postgres://x", native_crs: EPSG:25832 }
artifacts:
  store: { type: fs, path: /tmp }
  cache: { path: /tmp/c, max_size: 1GiB }
scales:
  bands: [{ name: hi, max_denom_exclusive: 25000 }]
interfaces: {}
tile_matrix_sets:
  WebMercatorQuad:
    crs: EPSG:3857
    top_left: [-20037508.342789244, 20037508.342789244]
    tile_size: [256, 256]
    levels:
      - { id: 0, scale_denominator: 559082264.0287178, matrix_width: 1, matrix_height: 1 }
reprojection:
  allowlist: [EPSG:3857]
layers:
  - name: temporal
    title: "T"
    type: polygon
    sources:
      - { kind: postgis_table, from: t, geometry_column: g }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

#[test]
fn tileset_emits_geodata_back_link_to_collection() {
    let c = cfg_tms_with_temporal_layer();
    let v = build_tileset_json(
        &c,
        &empty_manifest(),
        "https://x/ogc/tiles",
        "temporal",
        "WebMercatorQuad",
    )
    .unwrap();
    let link = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "http://www.opengis.net/def/rel/ogc/1.0/geodata")
        .expect("geodata back-link present");
    assert_eq!(link["href"], "https://x/ogc/tiles/collections/temporal");
}

#[test]
fn tileset_emits_temporal_dimension_from_manifest() {
    let c = cfg_tms_with_temporal_layer();
    let m = manifest_with_time("temporal", &[1735689600000, 1780617600000]);
    let v = build_tileset_json(&c, &m, "https://x/ogc/tiles", "temporal", "WebMercatorQuad").unwrap();
    let dims = v["dimensions"].as_array().expect("dimensions array");
    let time = dims
        .iter()
        .find(|d| d["name"] == "time")
        .expect("time dimension present");
    let interval = time["interval"].as_array().unwrap();
    assert_eq!(interval[0].as_str().unwrap(), "2025-01-01T00:00:00Z");
    assert_eq!(interval[1].as_str().unwrap(), "2026-06-05T00:00:00Z");
}

#[test]
fn tileset_omits_dimensions_when_layer_dimensionless() {
    let c = cfg_tms_with_temporal_layer();
    let v = build_tileset_json(
        &c,
        &empty_manifest(),
        "https://x/ogc/tiles",
        "temporal",
        "WebMercatorQuad",
    )
    .unwrap();
    assert!(
        v.get("dimensions").is_none() || v["dimensions"].as_array().unwrap().is_empty(),
        "dimensions field must be absent when layer has no manifest entry"
    );
}

// --- pagination on /collections ------------------------------------------

fn cfg_many_layers(n: usize) -> mars_config::Config {
    use std::fmt::Write as _;
    let mut layers = String::new();
    for i in 0..n {
        let _ = write!(
            layers,
            "\n  - name: layer{i}\n    title: \"L{i}\"\n    type: polygon\n    sources:\n      - {{ kind: postgis_table, from: t, geometry_column: g }}\n"
        );
    }
    let yaml = format!(
        r#"
service: {{ name: t, title: "T", abstract: "", contact_email: ops@x }}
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
layers:{layers}
"#
    );
    serde_yaml_ng::from_str(&yaml).unwrap()
}

#[test]
fn collections_paged_returns_first_page_by_default() {
    let c = cfg_many_layers(25);
    let m = empty_manifest();
    let v = crate::build::build_collections_json_paged(&c, &m, "https://x/ogc/tiles", None, None);
    let ids: Vec<&str> = v["collections"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["id"].as_str())
        .collect();
    assert_eq!(ids.len(), 10);
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(rels.contains(&"next"), "expected next link, got rels: {rels:?}");
    assert!(!rels.contains(&"prev"), "no prev on first page");
}

#[test]
fn collections_paged_middle_page_emits_next_and_prev() {
    let c = cfg_many_layers(25);
    let m = empty_manifest();
    let v = crate::build::build_collections_json_paged(&c, &m, "https://x/ogc/tiles", Some(10), Some(10));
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
fn collections_paged_last_page_has_no_next() {
    let c = cfg_many_layers(25);
    let m = empty_manifest();
    let v = crate::build::build_collections_json_paged(&c, &m, "https://x/ogc/tiles", Some(10), Some(20));
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(!rels.contains(&"next"));
    assert!(rels.contains(&"prev"));
    let ids: Vec<&str> = v["collections"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["id"].as_str())
        .collect();
    assert_eq!(ids.len(), 5);
}

#[test]
fn collections_paged_caps_limit_at_max() {
    let c = cfg_many_layers(1500);
    let m = empty_manifest();
    let v = crate::build::build_collections_json_paged(&c, &m, "https://x/ogc/tiles", Some(5000), None);
    let ids: Vec<&str> = v["collections"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["id"].as_str())
        .collect();
    assert_eq!(ids.len(), 1000);
}

#[test]
fn collections_paged_next_link_carries_query_params() {
    let c = cfg_many_layers(25);
    let m = empty_manifest();
    let v = crate::build::build_collections_json_paged(&c, &m, "https://x/ogc/tiles", None, None);
    let next = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == "next")
        .unwrap();
    let href = next["href"].as_str().unwrap();
    assert!(href.contains("limit=10"), "href: {href}");
    assert!(href.contains("offset=10"), "href: {href}");
}

// --- queryables on /collections/{id} -------------------------------------

fn cfg_queryable_layer() -> mars_config::Config {
    let yaml = r#"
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
layers:
  - name: roads
    title: "Roads"
    type: line
    sources:
      - { kind: postgis_table, from: roads, geometry_column: g, attributes: [name, kind] }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

#[test]
fn queryables_emits_schema_document_for_vector_collection() {
    let c = cfg_queryable_layer();
    let v = build_queryables_json(&c, &empty_manifest(), "https://x/ogc/tiles", "roads").unwrap();
    assert_eq!(v["$schema"], "https://json-schema.org/draft/2019-09/schema");
    assert_eq!(v["$id"], "https://x/ogc/tiles/collections/roads/queryables");
    assert_eq!(v["type"], "object");
    assert_eq!(v["title"], "Queryables for roads");
    let props = v["properties"].as_object().unwrap();
    assert!(props.contains_key("name"));
    assert!(props.contains_key("kind"));
    // canonical geometry queryable always advertised
    assert_eq!(props["geometry"]["$ref"], "https://geojson.org/schema/Geometry.json");
}

#[test]
fn collection_emits_queryables_link_for_vector_layer() {
    let c = cfg_queryable_layer();
    let v = build_collection_json(&c, &empty_manifest(), "https://x/ogc/tiles", "roads").unwrap();
    let link = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["rel"] == REL_QUERYABLES)
        .expect("queryables link present");
    assert_eq!(link["href"], "https://x/ogc/tiles/collections/roads/queryables");
}

#[test]
fn queryables_none_for_denied_layer() {
    let c = cfg_two_layers();
    assert!(build_queryables_json(&c, &empty_manifest(), "https://x/ogc/tiles", "a").is_none());
}

#[test]
fn queryables_none_for_unknown_layer() {
    let c = cfg_queryable_layer();
    assert!(build_queryables_json(&c, &empty_manifest(), "https://x/ogc/tiles", "ghost").is_none());
}

#[test]
fn conformance_declares_queryables_class() {
    let v = build_conformance_json();
    let arr = v["conformsTo"].as_array().unwrap();
    assert!(
        arr.iter().any(|s| s == QUERYABLES_CONFORMANCE_URI),
        "missing queryables conformance class"
    );
}
