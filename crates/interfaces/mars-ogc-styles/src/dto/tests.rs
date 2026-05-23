#![allow(clippy::unwrap_used)]

use mars_ogc_common::dto::links::Link;

use crate::dto::style_metadata::{StyleLayerRef, StyleMetadata};
use crate::dto::styles_list::{StyleSummary, StylesList};

#[test]
fn styles_list_serializes_camel_case() {
    let v = StylesList {
        styles: vec![StyleSummary {
            id: "x".into(),
            title: "X".into(),
            links: vec![Link::new("https://h/x", "self")],
        }],
        links: vec![Link::new("https://h/styles", "self")],
    };
    let json = serde_json::to_value(&v).unwrap();
    assert_eq!(json["styles"][0]["id"], "x");
    assert_eq!(json["styles"][0]["title"], "X");
    assert_eq!(json["links"][0]["rel"], "self");
}

#[test]
fn style_metadata_serializes_layers_array() {
    let m = StyleMetadata {
        id: "x".into(),
        title: "X".into(),
        description: "polygon style".into(),
        keywords: vec![],
        layers: vec![StyleLayerRef { id: "alpha".into() }],
        links: vec![Link::new("https://h/x", "self")],
    };
    let json = serde_json::to_value(&m).unwrap();
    assert_eq!(json["id"], "x");
    assert_eq!(json["layers"][0]["id"], "alpha");
    assert_eq!(json["description"], "polygon style");
}
