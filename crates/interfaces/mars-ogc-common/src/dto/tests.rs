#![allow(clippy::unwrap_used)]

use serde_json::{Value, json};

use super::collections::{Collection, Collections, Extent, SpatialExtent};
use super::conformance::ConformanceDeclaration;
use super::landing::LandingPage;
use super::links::Link;
use crate::media::{
    MEDIA_CQL2_JSON, MEDIA_CQL2_TEXT, MEDIA_GEOJSON, MEDIA_GML32, MEDIA_HTML, MEDIA_JSON, MEDIA_OPENAPI_JSON,
    MEDIA_PROBLEM_JSON,
};
use crate::rels::{
    REL_CONFORMANCE, REL_DATA, REL_FEATURES, REL_ITEMS, REL_QUERYABLES, REL_SCHEMA, REL_SELF, REL_SERVICE_DESC,
};

fn to_value<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap()
}

#[test]
fn link_serialises_camel_case_with_type_renamed() {
    let l = Link::new("/foo", REL_SELF).with_type(MEDIA_JSON).with_title("Self");
    let v = to_value(&l);
    assert_eq!(v["href"], "/foo");
    assert_eq!(v["rel"], "self");
    assert_eq!(v["type"], MEDIA_JSON);
    assert_eq!(v["title"], "Self");
}

#[test]
fn link_skips_none_fields() {
    let l = Link::new("/foo", REL_SELF);
    let v = to_value(&l);
    assert!(v.get("type").is_none());
    assert!(v.get("title").is_none());
}

#[test]
fn landing_page_round_trip_keys() {
    let lp = LandingPage {
        title: "T".into(),
        description: Some("D".into()),
        links: vec![Link::new("/", REL_SELF)],
    };
    let v = to_value(&lp);
    assert_eq!(v["title"], "T");
    assert_eq!(v["description"], "D");
    assert!(v["links"].is_array());
}

#[test]
fn conformance_declaration_uses_conforms_to() {
    let c = ConformanceDeclaration {
        conforms_to: vec!["http://x".into()],
    };
    let v = to_value(&c);
    assert!(v.get("conformsTo").is_some());
    assert!(v.get("conforms_to").is_none());
}

#[test]
fn collection_uses_item_type_and_skips_empty() {
    let c = Collection {
        id: "roads".into(),
        title: Some("Roads".into()),
        description: None,
        item_type: Some("map".into()),
        extent: Some(Extent {
            spatial: Some(SpatialExtent {
                bbox: vec![[0.0, 1.0, 2.0, 3.0]],
                crs: Some("CRS84".into()),
            }),
        }),
        crs: vec!["EPSG:3857".into()],
        links: vec![],
    };
    let v = to_value(&c);
    assert_eq!(v["id"], "roads");
    assert_eq!(v["itemType"], "map");
    assert!(v.get("description").is_none());
    assert_eq!(v["extent"]["spatial"]["bbox"][0], json!([0.0, 1.0, 2.0, 3.0]));
}

#[test]
fn collections_empty_list_round_trips() {
    let cs = Collections {
        links: vec![],
        collections: vec![],
    };
    let v = to_value(&cs);
    assert_eq!(v["collections"], json!([]));
}

#[test]
fn rel_and_media_constants_match_spec_strings() {
    assert!(REL_CONFORMANCE.ends_with("conformance"));
    assert!(REL_DATA.ends_with("data"));
    assert_eq!(REL_SELF, "self");
    assert_eq!(REL_SERVICE_DESC, "service-desc");
    assert_eq!(MEDIA_JSON, "application/json");
    assert_eq!(MEDIA_PROBLEM_JSON, "application/problem+json");
    assert!(MEDIA_OPENAPI_JSON.contains("openapi+json"));

    // features-family rels
    assert_eq!(REL_ITEMS, "items");
    assert_eq!(REL_FEATURES, "http://www.opengis.net/def/rel/ogc/1.0/features");
    assert_eq!(REL_QUERYABLES, "http://www.opengis.net/def/rel/ogc/1.0/queryables");
    assert_eq!(REL_SCHEMA, "http://www.opengis.net/def/rel/ogc/1.0/schema");

    // features-family media types
    assert_eq!(MEDIA_GEOJSON, "application/geo+json");
    assert_eq!(MEDIA_GML32, "application/gml+xml;version=3.2");
    assert_eq!(MEDIA_HTML, "text/html");
    assert_eq!(MEDIA_CQL2_TEXT, "application/query-cql-text");
    assert_eq!(MEDIA_CQL2_JSON, "application/query-cql-json");
}
