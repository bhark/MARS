#![allow(clippy::unwrap_used)]

use mars_config::OgcFeaturesConfig;
use mars_features::{AttrValue, RowBytes};
use mars_source::SourceRowKey;
use mars_types::DimensionTuple;
use serde_json::json;

use crate::html::{render_collections_html, render_conformance_html, render_items_html, render_landing_html};

fn cfg() -> mars_config::Config {
    let yaml = r#"
service: { name: t, title: "Demo", abstract: "Demo service", contact_email: ops@x }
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
layers: []
"#;
    serde_yaml_ng::from_str(yaml).unwrap()
}

#[test]
fn landing_html_contains_navigation_and_title() {
    let c = cfg();
    let s = render_landing_html(&c, "https://x/ogc/features");
    assert!(s.contains("<title>Demo</title>"));
    assert!(s.contains("href=\"https://x/ogc/features/collections\""));
    assert!(s.contains("href=\"https://x/ogc/features/conformance\""));
}

#[test]
fn conformance_html_lists_uris() {
    let ogc = OgcFeaturesConfig::default();
    let uris = vec![
        "http://example/conf/core".to_string(),
        "http://example/conf/html".to_string(),
    ];
    let s = render_conformance_html(&ogc, "https://x/ogc/features", &uris);
    assert!(s.contains("http://example/conf/core"));
    assert!(s.contains("http://example/conf/html"));
}

#[test]
fn collections_html_renders_table_rows() {
    let c = cfg();
    let body = json!({
        "collections": [
            { "id": "roads", "title": "Roads", "description": "all roads" }
        ]
    });
    let s = render_collections_html(&c, "https://x/ogc/features", &body);
    assert!(s.contains("<a href=\"https://x/ogc/features/collections/roads\">Roads</a>"));
    assert!(s.contains("all roads"));
    assert!(s.contains("<a href=\"https://x/ogc/features/collections/roads/items\">items</a>"));
}

#[test]
fn items_html_lists_features_and_attribute_columns() {
    // wkb for POINT(1 2): byte order=1, type=1, x=1.0, y=2.0
    let mut wkb = vec![1u8];
    wkb.extend_from_slice(&1u32.to_le_bytes());
    wkb.extend_from_slice(&1.0_f64.to_le_bytes());
    wkb.extend_from_slice(&2.0_f64.to_le_bytes());
    let row = RowBytes {
        feature_id: mars_types::FeatureId::I64(7),
        geometry: bytes::Bytes::from(wkb),
        attributes: vec![("name".to_string(), AttrValue::String("Main".into()))],
        row_key: SourceRowKey::ZERO,
        dim_tuple: DimensionTuple::empty(),
    };
    let s = render_items_html("https://x/ogc/features", "roads", &[row]);
    assert!(s.contains("<th>name</th>"));
    assert!(s.contains("Point"));
    assert!(s.contains("Main"));
    assert!(s.contains("Features in roads"));
}

#[test]
fn html_escape_blocks_script_injection_via_title() {
    let c = cfg();
    let s = render_collections_html(
        &c,
        "https://x/ogc/features",
        &json!({"collections":[{"id":"<x>","title":"<script>","description":"&"}]}),
    );
    assert!(!s.contains("<script>"));
    assert!(s.contains("&lt;script&gt;"));
    assert!(s.contains("&amp;"));
}
