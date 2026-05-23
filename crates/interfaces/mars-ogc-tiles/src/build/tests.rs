#![allow(clippy::unwrap_used)]

use serde_json::Value;

use crate::build::{build_conformance_json, build_landing_json};
use crate::dto::conformance::CONFORMANCE_URIS;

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
