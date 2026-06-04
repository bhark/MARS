#![allow(clippy::unwrap_used)]

use std::time::SystemTime;

use mars_config::OgcFeaturesConfig;
use mars_types::{
    AttrSchema, AttrTypeHint, Bbox, BindingId, BindingMetadata, CrsCode, MANIFEST_FORMAT_VERSION, Manifest,
};
use serde_json::Value;

use mars_ogc_common::build::queryables::json_schema_for;

use crate::build::{
    build_collection_json, build_collections_json, build_conformance_json, build_landing_json, build_queryables_json,
    build_schema_json,
};
use crate::dto::conformance::CONFORMANCE_URIS_CORE;

fn cfg_one_vector() -> mars_config::Config {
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
  - name: roads
    title: "Roads"
    abstract: "Public roads"
    type: line
    bbox: { min_x: 0, min_y: 0, max_x: 1, max_y: 1 }
    sources:
      - { kind: postgis_table, from: roads, geometry_column: g, attributes: [name, kind] }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn cfg_two_layers_with_denial() -> mars_config::Config {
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
    title: "Alpha"
    type: polygon
    sources:
      - { kind: postgis_table, from: a, geometry_column: g, attributes: [x] }
    ows:
      request_gating: { ogc_features_get_items: false }
  - name: b
    title: "Bravo"
    type: polygon
    sources:
      - { kind: postgis_table, from: b, geometry_column: g, attributes: [y] }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn cfg_one_writable_layer() -> mars_config::Config {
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
  - name: roads
    title: "Roads"
    type: line
    sources:
      - { kind: postgis_table, from: roads, geometry_column: g, attributes: [name] }
    ows:
      request_gating: { ogc_features_create_item: true, ogc_features_delete_item: true }
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

fn empty_manifest() -> Manifest {
    Manifest::empty(0, "t")
}

#[test]
fn landing_emits_required_link_rels() {
    let c = cfg_one_vector();
    let ogc = OgcFeaturesConfig::default();
    let v = build_landing_json(&c, &ogc, "https://x/ogc/features");
    assert_eq!(v["title"], "T");
    assert_eq!(v["description"], "A");
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(rels.contains(&"self"));
    assert!(rels.contains(&"service-desc"));
    assert!(rels.iter().any(|r| r.ends_with("/conformance")));
    assert!(rels.iter().any(|r| r.ends_with("/data")));
}

#[test]
fn landing_html_alternate_present_only_when_html_on() {
    let c = cfg_one_vector();
    let ogc_on = OgcFeaturesConfig {
        html: true,
        ..Default::default()
    };
    let v = build_landing_json(&c, &ogc_on, "https://x/ogc/features");
    let has_alt_html = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["rel"] == "alternate" && l["type"] == "text/html");
    assert!(has_alt_html);
    let ogc_off = OgcFeaturesConfig {
        html: false,
        ..Default::default()
    };
    let v = build_landing_json(&c, &ogc_off, "https://x/ogc/features");
    let has_alt_html = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["rel"] == "alternate" && l["type"] == "text/html");
    assert!(!has_alt_html);
}

#[test]
fn conformance_emits_core_uris() {
    let c = cfg_one_vector();
    let ogc = OgcFeaturesConfig::default();
    let v = build_conformance_json(&c, &ogc);
    let list = v["conformsTo"].as_array().unwrap();
    let strs: Vec<&str> = list.iter().filter_map(Value::as_str).collect();
    for needle in CONFORMANCE_URIS_CORE {
        assert!(strs.contains(needle), "missing {needle}");
    }
    assert!(strs.iter().any(|s| s.ends_with("/conf/html")));
}

#[test]
fn conformance_declares_sortby_class() {
    let c = cfg_one_vector();
    let v = build_conformance_json(&c, &OgcFeaturesConfig::default());
    let strs: Vec<&str> = v["conformsTo"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(strs.contains(&"http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/sortby"));
}

#[test]
fn conformance_suppresses_html_when_off() {
    let c = cfg_one_vector();
    let ogc = OgcFeaturesConfig {
        html: false,
        ..Default::default()
    };
    let v = build_conformance_json(&c, &ogc);
    let list = v["conformsTo"].as_array().unwrap();
    let strs: Vec<&str> = list.iter().filter_map(Value::as_str).collect();
    assert!(!strs.iter().any(|s| s.ends_with("/conf/html")));
}

#[test]
fn conformance_omits_transactions_when_read_only() {
    let c = cfg_one_vector();
    let v = build_conformance_json(&c, &OgcFeaturesConfig::default());
    let strs: Vec<&str> = v["conformsTo"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(!strs.iter().any(|s| s.contains("ogcapi-features-4")));
}

#[test]
fn conformance_declares_transactions_when_writable() {
    let c = cfg_one_writable_layer();
    let v = build_conformance_json(&c, &OgcFeaturesConfig::default());
    let strs: Vec<&str> = v["conformsTo"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for needle in crate::dto::conformance::CONFORMANCE_URIS_TRANSACTIONS {
        assert!(strs.contains(needle), "missing {needle}");
    }
}

#[test]
fn collections_filters_denied_layers() {
    let c = cfg_two_layers_with_denial();
    let ogc = OgcFeaturesConfig::default();
    let m = empty_manifest();
    let v = build_collections_json(&c, &ogc, &m, "https://x/ogc/features");
    let ids: Vec<&str> = v["collections"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["id"].as_str())
        .collect();
    assert!(!ids.contains(&"a"), "denied layer must not appear");
    assert!(ids.contains(&"b"));
}

#[test]
fn collection_includes_item_type_feature_and_crs_list() {
    let c = cfg_one_vector();
    let ogc = OgcFeaturesConfig::default();
    let m = empty_manifest();
    let v = build_collection_json(&c, &ogc, &m, "https://x/ogc/features", "roads").unwrap();
    assert_eq!(v["itemType"], "feature");
    assert_eq!(v["id"], "roads");
    let crs = v["crs"].as_array().unwrap();
    let strs: Vec<&str> = crs.iter().filter_map(Value::as_str).collect();
    assert!(strs.iter().any(|s| s.contains("CRS84")));
    assert!(strs.iter().any(|s| s.eq_ignore_ascii_case("EPSG:25832")));
    assert_eq!(v["storageCrs"], "EPSG:25832");
}

#[test]
fn collection_includes_items_and_queryables_links() {
    let c = cfg_one_vector();
    let ogc = OgcFeaturesConfig::default();
    let m = empty_manifest();
    let v = build_collection_json(&c, &ogc, &m, "https://x/ogc/features", "roads").unwrap();
    let rels: Vec<&str> = v["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["rel"].as_str())
        .collect();
    assert!(rels.contains(&"items"));
    assert!(rels.iter().any(|r| r.ends_with("/queryables")));
    assert!(rels.iter().any(|r| r.ends_with("/schema")));
}

#[test]
fn collection_returns_none_for_raster_only_layer() {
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
  - name: ortho
    type: raster
    raster:
      source:
        collection: ortho_tiles
        locator: "https://x/{z}/{x}/{y}.png"
        source_crs: EPSG:3857
        max_level: 20
        tile_size: 256
"#;
    let cfg: mars_config::Config = serde_yaml_ng::from_str(yaml).unwrap();
    let ogc = OgcFeaturesConfig::default();
    let m = empty_manifest();
    assert!(build_collection_json(&cfg, &ogc, &m, "https://x/ogc/features", "ortho").is_none());
}

#[test]
fn queryables_emits_known_attrs_and_geometry() {
    let c = cfg_one_vector();
    let m = empty_manifest();
    let v = build_queryables_json(&c, &m, "https://x/ogc/features", "roads").unwrap();
    let props = v["properties"].as_object().unwrap();
    assert!(props.contains_key("name"));
    assert!(props.contains_key("kind"));
    assert!(props.contains_key("geometry"));
    assert_eq!(v["type"], "object");
}

#[test]
fn schema_describes_feature_envelope() {
    let c = cfg_one_vector();
    let m = empty_manifest();
    let v = build_schema_json(&c, &m, "https://x/ogc/features", "roads").unwrap();
    let props = v["properties"].as_object().unwrap();
    assert!(props.contains_key("type"));
    assert!(props.contains_key("geometry"));
    assert!(props.contains_key("properties"));
    let required: Vec<&str> = v["required"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(required.contains(&"properties"));
}

#[test]
fn json_schema_for_emits_typed_fragments_non_nullable() {
    assert_eq!(
        json_schema_for(AttrTypeHint::Bool, false),
        serde_json::json!({"type": "boolean"})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::Int, false),
        serde_json::json!({"type": "integer"})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::Float, false),
        serde_json::json!({"type": "number"})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::String, false),
        serde_json::json!({"type": "string"})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::Bytes, false),
        serde_json::json!({"type": "string", "contentEncoding": "base64"})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::Timestamp, false),
        serde_json::json!({"type": "string", "format": "date-time"})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::Date, false),
        serde_json::json!({"type": "string", "format": "date"})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::Uuid, false),
        serde_json::json!({"type": "string", "format": "uuid"})
    );
    assert_eq!(json_schema_for(AttrTypeHint::Unknown, false), serde_json::json!({}));
}

#[test]
fn json_schema_for_widens_type_when_nullable() {
    assert_eq!(
        json_schema_for(AttrTypeHint::Bool, true),
        serde_json::json!({"type": ["boolean", "null"]})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::Int, true),
        serde_json::json!({"type": ["integer", "null"]})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::Float, true),
        serde_json::json!({"type": ["number", "null"]})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::String, true),
        serde_json::json!({"type": ["string", "null"]})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::Bytes, true),
        serde_json::json!({"type": ["string", "null"], "contentEncoding": "base64"})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::Timestamp, true),
        serde_json::json!({"type": ["string", "null"], "format": "date-time"})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::Date, true),
        serde_json::json!({"type": ["string", "null"], "format": "date"})
    );
    assert_eq!(
        json_schema_for(AttrTypeHint::Uuid, true),
        serde_json::json!({"type": ["string", "null"], "format": "uuid"})
    );
    // nullable irrelevant for Unknown; still emits no constraint.
    assert_eq!(json_schema_for(AttrTypeHint::Unknown, true), serde_json::json!({}));
}

/// build a manifest whose `roads` binding (matching `cfg_one_vector`) carries
/// typed attribute schemas. used by the end-to-end emitter tests below.
fn manifest_with_roads_typing(schemas: Vec<AttrSchema>) -> Manifest {
    let bm = BindingMetadata {
        binding_id: BindingId::try_new("roads").unwrap(),
        source_table: "roads".to_owned(),
        native_crs: CrsCode::new("EPSG:25832"),
        feature_count_total: 0,
        combined_bbox: Bbox::new(0.0, 0.0, 1.0, 1.0),
        levels: vec![],
        page_membership_sidecar: None,
        cycles_since_reconcile: 0,
        last_reconcile_at: None,
        attribute_schemas: schemas,
        feature_id_kind: mars_types::FeatureIdKind::I64,
    };
    Manifest {
        format_version: MANIFEST_FORMAT_VERSION,
        version: 0,
        service: "t".to_owned(),
        created_at: SystemTime::UNIX_EPOCH,
        bindings: vec![bm],
        pages: vec![],
        class_sidecars: vec![],
        label_sidecars: vec![],
        computed_sidecars: vec![],
        style_artifact: None,
        image_artifact: None,
        raster_layers: vec![],
        source_version: None,
        epoch: 0,
        dimension_metadata: Default::default(),
    }
}

#[test]
fn queryables_picks_up_typed_hints_from_manifest() {
    let c = cfg_one_vector();
    let m = manifest_with_roads_typing(vec![
        AttrSchema {
            name: "name".to_owned(),
            type_hint: AttrTypeHint::String,
            nullable: true,
        },
        AttrSchema {
            name: "kind".to_owned(),
            type_hint: AttrTypeHint::Int,
            nullable: false,
        },
    ]);
    let v = build_queryables_json(&c, &m, "https://x/ogc/features", "roads").unwrap();
    let props = v["properties"].as_object().unwrap();
    assert_eq!(props["name"]["type"], serde_json::json!(["string", "null"]));
    assert_eq!(props["kind"]["type"], serde_json::json!("integer"));
    // titles preserved alongside the type fragment.
    assert_eq!(props["name"]["title"], "name");
    assert_eq!(props["kind"]["title"], "kind");
}

#[test]
fn queryables_falls_back_to_unknown_when_manifest_lacks_binding() {
    let c = cfg_one_vector();
    let m = empty_manifest();
    let v = build_queryables_json(&c, &m, "https://x/ogc/features", "roads").unwrap();
    let props = v["properties"].as_object().unwrap();
    // Unknown emits no `type` constraint; title still present.
    assert!(props["name"].get("type").is_none());
    assert_eq!(props["name"]["title"], "name");
}

#[test]
fn schema_picks_up_typed_hints_from_manifest() {
    let c = cfg_one_vector();
    let m = manifest_with_roads_typing(vec![
        AttrSchema {
            name: "name".to_owned(),
            type_hint: AttrTypeHint::Uuid,
            nullable: false,
        },
        AttrSchema {
            name: "kind".to_owned(),
            type_hint: AttrTypeHint::Timestamp,
            nullable: true,
        },
    ]);
    let v = build_schema_json(&c, &m, "https://x/ogc/features", "roads").unwrap();
    let inner = v["properties"]["properties"]["properties"].as_object().unwrap();
    assert_eq!(inner["name"], serde_json::json!({"type": "string", "format": "uuid"}));
    assert_eq!(
        inner["kind"],
        serde_json::json!({"type": ["string", "null"], "format": "date-time"})
    );
}
