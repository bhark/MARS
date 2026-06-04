#![allow(clippy::unwrap_used, clippy::panic)]

use super::*;
use mars_types::LayerId;

fn hit(layer: &str, user_id: u64, attrs: Vec<(&str, AttrValue)>) -> LayerFeatureInfo {
    LayerFeatureInfo {
        layer: LayerId::new(layer),
        user_id: mars_types::FeatureId::I64(user_id as i64),
        attrs: attrs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
    }
}

fn templates(pairs: &[(&str, &str)]) -> GfiTemplates {
    let mut by_layer = BTreeMap::new();
    for (layer, raw) in pairs {
        by_layer.insert(LayerId::new(*layer), mars_expr::parse_template(raw).unwrap());
    }
    GfiTemplates { by_layer }
}

#[test]
fn mime_lookup() {
    assert_eq!(info_format_mime("text/plain"), Some(InfoFormat::TextPlain));
    assert_eq!(info_format_mime("Text/HTML"), Some(InfoFormat::TextHtml));
    assert_eq!(info_format_mime("application/json"), Some(InfoFormat::ApplicationJson));
    assert_eq!(
        info_format_mime("application/geo+json"),
        Some(InfoFormat::ApplicationJson)
    );
    assert_eq!(info_format_mime("application/vnd.ogc.gml/3.1.1"), Some(InfoFormat::Gml));
    assert_eq!(info_format_mime("application/vnd.ogc.gml"), Some(InfoFormat::Gml));
    assert_eq!(
        info_format_mime("application/vnd.ogc.fg+json"),
        Some(InfoFormat::JsonFg)
    );
    assert_eq!(
        info_format_mime("Application/VND.OGC.FG+JSON"),
        Some(InfoFormat::JsonFg)
    );
    assert_eq!(info_format_mime("application/x-unsupported"), None);
}

#[test]
fn plain_groups_by_layer_and_lists_attrs() {
    let hits = vec![
        hit(
            "roads",
            42,
            vec![("name", AttrValue::String("A1".into())), ("lanes", AttrValue::Int(4))],
        ),
        hit("parks", 7, vec![("area_m2", AttrValue::Float(1234.5))]),
    ];
    let s = format_feature_info(&hits, InfoFormat::TextPlain, &GfiTemplates::default());
    assert!(s.contains("Layer 'roads':"));
    assert!(s.contains("Feature 42:"));
    assert!(s.contains("name = A1"));
    assert!(s.contains("lanes = 4"));
    assert!(s.contains("Layer 'parks':"));
    assert!(s.contains("area_m2 = 1234.5"));
}

#[test]
fn html_escapes_payload() {
    let hits = vec![hit("roads", 1, vec![("notes", AttrValue::String("a & b <c>".into()))])];
    let s = format_feature_info(&hits, InfoFormat::TextHtml, &GfiTemplates::default());
    assert!(s.contains("a &amp; b &lt;c&gt;"));
    assert!(!s.contains("a & b <c>"));
}

#[test]
fn json_emits_flat_attrs_map() {
    let hits = vec![hit(
        "roads",
        42,
        vec![
            ("name", AttrValue::String("A1".into())),
            ("lanes", AttrValue::Int(4)),
            ("active", AttrValue::Bool(true)),
            ("missing", AttrValue::Null),
        ],
    )];
    let s = format_feature_info(&hits, InfoFormat::ApplicationJson, &GfiTemplates::default());
    let v: Value = serde_json::from_str(&s).unwrap();
    let features = v["features"].as_array().unwrap();
    assert_eq!(features.len(), 1);
    let f = &features[0];
    assert_eq!(f["layer"], "roads");
    assert_eq!(f["id"], 42);
    assert_eq!(f["attrs"]["name"], "A1");
    assert_eq!(f["attrs"]["lanes"], 4);
    assert_eq!(f["attrs"]["active"], true);
    assert_eq!(f["attrs"]["missing"], Value::Null);
    // no template configured for this layer -> no `rendered` field.
    assert!(f.get("rendered").is_none());
}

#[test]
fn empty_hits_produces_well_formed_payloads() {
    let t = GfiTemplates::default();
    assert_eq!(format_feature_info(&[], InfoFormat::TextPlain, &t), "");
    let html = format_feature_info(&[], InfoFormat::TextHtml, &t);
    assert!(html.starts_with("<!DOCTYPE html>"));
    let json = format_feature_info(&[], InfoFormat::ApplicationJson, &t);
    let v: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["features"].as_array().unwrap().len(), 0);
}

#[test]
fn plain_template_overrides_kv_block_per_layer() {
    let hits = vec![
        hit(
            "roads",
            1,
            vec![("name", AttrValue::String("A1".into())), ("lanes", AttrValue::Int(4))],
        ),
        hit("parks", 7, vec![("area_m2", AttrValue::Float(1234.5))]),
    ];
    let t = templates(&[("roads", "name={name}, lanes={lanes}")]);
    let s = format_feature_info(&hits, InfoFormat::TextPlain, &t);
    // roads renders via template
    assert!(s.contains("    name=A1, lanes=4"));
    assert!(!s.contains("name = A1"));
    // parks (untemplated) falls back to the default k = v block
    assert!(s.contains("    area_m2 = 1234.5"));
}

#[test]
fn html_template_emits_markup_verbatim_and_escapes_idents() {
    let hits = vec![hit("roads", 1, vec![("name", AttrValue::String("A & B <C>".into()))])];
    let t = templates(&[("roads", "<p class=\"feat\">{name}</p>")]);
    let s = format_feature_info(&hits, InfoFormat::TextHtml, &t);
    // operator markup survives unchanged
    assert!(s.contains("<p class=\"feat\">"));
    assert!(s.contains("</p>"));
    // identifier value is escaped to prevent injection
    assert!(s.contains("A &amp; B &lt;C&gt;"));
    assert!(!s.contains("A & B <C>"));
    // default per-feature table is not emitted
    assert!(!s.contains("<th>Attribute</th>"));
}

#[test]
fn json_adds_rendered_field_when_template_set() {
    let hits = vec![hit(
        "roads",
        42,
        vec![("name", AttrValue::String("A1".into())), ("lanes", AttrValue::Int(4))],
    )];
    let t = templates(&[("roads", "{name}/{lanes}")]);
    let s = format_feature_info(&hits, InfoFormat::ApplicationJson, &t);
    let v: Value = serde_json::from_str(&s).unwrap();
    let f = &v["features"][0];
    assert_eq!(f["rendered"], "A1/4");
    // attrs is preserved
    assert_eq!(f["attrs"]["name"], "A1");
    assert_eq!(f["attrs"]["lanes"], 4);
}

#[test]
fn template_renders_missing_attr_as_empty_string() {
    let hits = vec![hit("roads", 1, vec![("name", AttrValue::String("A1".into()))])];
    let t = templates(&[("roads", "{name}-{missing}")]);
    let s = format_feature_info(&hits, InfoFormat::TextPlain, &t);
    assert!(s.contains("    A1-\n"));
}

#[test]
fn from_config_skips_layers_without_template_and_parses_others() {
    // round-trip via the canonical minimal yaml shape; two layers, one
    // with `template:` set, exercises the from_config walk end-to-end.
    let yaml = r#"
service:
  name: demo
  title: demo
sources:
  - id: default
    type: postgis
    dsn: "postgres://localhost/x"
    native_crs: EPSG:25832
artifacts:
  store: { type: fs, path: /tmp }
  cache: { path: /tmp, max_size: 1GiB }
scales:
  bands: []
interfaces:
  wms: { enabled: true, versions: ["1.3.0"], formats: ["image/png"] }
layers:
  - { name: a, type: polygon, sources: [] }
  - { name: b, type: polygon, sources: [], template: "hello {x}" }
"#;
    let cfg: Config = serde_yaml_ng::from_str(yaml).unwrap();
    let t = GfiTemplates::from_config(&cfg);
    assert!(t.get(&LayerId::new("a")).is_none());
    assert!(t.get(&LayerId::new("b")).is_some());
}

#[test]
fn gml_emits_feature_member_per_hit_with_attribute_elements() {
    let hits = vec![
        hit(
            "roads",
            42,
            vec![("name", AttrValue::String("A1".into())), ("lanes", AttrValue::Int(4))],
        ),
        hit("parks", 7, vec![("area_m2", AttrValue::Float(1234.5))]),
    ];
    let s = format_feature_info(&hits, InfoFormat::Gml, &GfiTemplates::default());
    let expected = concat!(
        r#"<?xml version="1.0" encoding="UTF-8"?>"#,
        "<wfs:FeatureCollection ",
        "xmlns:wfs=\"http://www.opengis.net/wfs\" ",
        "xmlns:gml=\"http://www.opengis.net/gml\" ",
        "xmlns:ms=\"http://mapserver.gis.umn.edu/mapserver\">",
        "<gml:featureMember><ms:roads gml:id=\"42\">",
        "<ms:name>A1</ms:name><ms:lanes>4</ms:lanes>",
        "</ms:roads></gml:featureMember>",
        "<gml:featureMember><ms:parks gml:id=\"7\">",
        "<ms:area_m2>1234.5</ms:area_m2>",
        "</ms:parks></gml:featureMember>",
        "</wfs:FeatureCollection>",
    );
    assert_eq!(s, expected);
}

#[test]
fn gml_escapes_attribute_values() {
    let hits = vec![hit("roads", 1, vec![("notes", AttrValue::String("a & b <c>".into()))])];
    let s = format_feature_info(&hits, InfoFormat::Gml, &GfiTemplates::default());
    assert!(s.contains("<ms:notes>a &amp; b &lt;c&gt;</ms:notes>"));
    assert!(!s.contains("a & b <c>"));
}

#[test]
fn gml_sanitizes_illegal_element_names() {
    let hits = vec![hit("layer:weird", 1, vec![("3d height", AttrValue::Int(5))])];
    let s = format_feature_info(&hits, InfoFormat::Gml, &GfiTemplates::default());
    // ':' and ' ' become '_', a digit-leading name gets an '_' prefix.
    assert!(s.contains("<ms:layer_weird"));
    assert!(s.contains("<ms:_3d_height>5</ms:_3d_height>"));
}

#[test]
fn gml_empty_hits_is_well_formed_empty_collection() {
    let s = format_feature_info(&[], InfoFormat::Gml, &GfiTemplates::default());
    assert!(s.starts_with(r#"<?xml version="1.0" encoding="UTF-8"?>"#));
    assert!(s.ends_with("</wfs:FeatureCollection>"));
    assert!(!s.contains("featureMember"));
}

#[test]
fn gml_ignores_templates() {
    let hits = vec![hit("roads", 1, vec![("name", AttrValue::String("A1".into()))])];
    let t = templates(&[("roads", "rendered {name}")]);
    let s = format_feature_info(&hits, InfoFormat::Gml, &t);
    assert!(s.contains("<ms:name>A1</ms:name>"));
    assert!(!s.contains("rendered"));
}

#[test]
fn json_fg_emits_feature_collection_with_profile_members() {
    let hits = vec![hit(
        "roads",
        42,
        vec![
            ("name", AttrValue::String("A1".into())),
            ("lanes", AttrValue::Int(4)),
            ("active", AttrValue::Bool(true)),
            ("missing", AttrValue::Null),
        ],
    )];
    let s = format_feature_info(&hits, InfoFormat::JsonFg, &GfiTemplates::default());
    let v: Value = serde_json::from_str(&s).unwrap();
    assert_eq!(v["type"], "FeatureCollection");
    assert_eq!(
        v["conformsTo"][0],
        "http://www.opengis.net/spec/json-fg-1/1.0/conf/core"
    );
    let f = &v["features"][0];
    assert_eq!(f["type"], "Feature");
    assert_eq!(f["featureType"], "roads");
    assert_eq!(f["place"], Value::Null);
    assert_eq!(f["geometry"], Value::Null);
    // attrs renamed to the geojson `properties` member, no `attrs` key left.
    assert!(f.get("attrs").is_none());
    assert_eq!(f["properties"]["name"], "A1");
    assert_eq!(f["properties"]["lanes"], 4);
    assert_eq!(f["properties"]["active"], true);
    assert_eq!(f["properties"]["missing"], Value::Null);
}

#[test]
fn json_fg_carries_rendered_template_in_feature() {
    let hits = vec![hit(
        "roads",
        42,
        vec![("name", AttrValue::String("A1".into())), ("lanes", AttrValue::Int(4))],
    )];
    let t = templates(&[("roads", "{name}/{lanes}")]);
    let s = format_feature_info(&hits, InfoFormat::JsonFg, &t);
    let v: Value = serde_json::from_str(&s).unwrap();
    let f = &v["features"][0];
    assert_eq!(f["rendered"], "A1/4");
    assert_eq!(f["properties"]["name"], "A1");
}

#[test]
fn json_fg_empty_hits_is_well_formed_empty_collection() {
    let s = format_feature_info(&[], InfoFormat::JsonFg, &GfiTemplates::default());
    let v: Value = serde_json::from_str(&s).unwrap();
    assert_eq!(v["type"], "FeatureCollection");
    assert_eq!(
        v["conformsTo"][0],
        "http://www.opengis.net/spec/json-fg-1/1.0/conf/core"
    );
    assert_eq!(v["features"].as_array().unwrap().len(), 0);
}
