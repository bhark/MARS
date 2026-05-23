#![allow(clippy::unwrap_used)]

use serde_json::{Value, json};

use super::collections::{Collection, Collections, Extent, SpatialExtent};
use super::conformance::{CONFORMANCE_URIS, ConformanceDeclaration};
use super::landing::LandingPage;
use super::links::{
    Link, MEDIA_JSON, MEDIA_OPENAPI_JSON, MEDIA_PROBLEM_JSON, REL_CONFORMANCE, REL_DATA, REL_SELF, REL_SERVICE_DESC,
    REL_TILESET, REL_TILESETS_MAP, REL_TILING_SCHEME,
};
use super::tilematrixsets::{TileMatrixDoc, TileMatrixSetDoc};
use super::tilesets::{TileMatrixLimits, Tileset, TilesetSummary, TilesetsList};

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
fn conformance_uris_cover_required_classes() {
    let all: Vec<&str> = CONFORMANCE_URIS.to_vec();
    for needle in [
        "ogcapi-common-1/1.0/conf/core",
        "ogcapi-common-1/1.0/conf/landing-page",
        "ogcapi-common-1/1.0/conf/json",
        "ogcapi-common-1/1.0/conf/oas30",
        "ogcapi-common-2/1.0/conf/collections",
        "ogcapi-tiles-1/1.0/conf/core",
        "ogcapi-tiles-1/1.0/conf/tileset",
        "ogcapi-tiles-1/1.0/conf/tilesets-list",
        "ogcapi-tiles-1/1.0/conf/geodata-tilesets",
        "tms/2.0/conf/tilematrixset",
        "tms/2.0/conf/json-tilematrixset",
    ] {
        assert!(all.iter().any(|u| u.contains(needle)), "missing {needle}");
    }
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
fn tileset_uses_uri_uppercase_and_data_type() {
    let t = Tileset {
        title: "WebMerc".into(),
        tile_matrix_set_uri: "http://example/WebMercatorQuad".into(),
        crs: "EPSG:3857".into(),
        data_type: "map".into(),
        tile_matrix_set_limits: vec![],
        links: vec![],
    };
    let v = to_value(&t);
    assert!(v.get("tileMatrixSetURI").is_some());
    assert_eq!(v["dataType"], "map");
}

#[test]
fn tilesetsummary_links_array_present() {
    let s = TilesetSummary {
        title: "x".into(),
        tile_matrix_set_uri: "u".into(),
        crs: "c".into(),
        data_type: "map".into(),
        links: vec![Link::new("/u", REL_TILESET)],
    };
    let v = to_value(&s);
    assert_eq!(v["links"][0]["rel"], REL_TILESET);
}

#[test]
fn tilesetslist_skips_empty_links() {
    let tl = TilesetsList {
        tilesets: vec![],
        links: vec![],
    };
    let v = to_value(&tl);
    assert!(v.get("links").is_none());
}

#[test]
fn tilematrixlimits_uses_camel_case_keys() {
    let l = TileMatrixLimits {
        tile_matrix: "0".into(),
        min_tile_row: 0,
        max_tile_row: 0,
        min_tile_col: 0,
        max_tile_col: 0,
    };
    let v = to_value(&l);
    for key in ["tileMatrix", "minTileRow", "maxTileRow", "minTileCol", "maxTileCol"] {
        assert!(v.get(key).is_some(), "missing {key}");
    }
}

#[test]
fn tilematrixsetdoc_keys_match_spec() {
    let d = TileMatrixSetDoc {
        id: "WebMercatorQuad".into(),
        title: Some("t".into()),
        crs: "EPSG:3857".into(),
        ordered_axes: vec!["X".into(), "Y".into()],
        tile_matrices: vec![TileMatrixDoc {
            id: "0".into(),
            scale_denominator: 1.0,
            cell_size: 2.0,
            point_of_origin: [-1.0, 1.0],
            tile_width: 256,
            tile_height: 256,
            matrix_width: 1,
            matrix_height: 1,
        }],
        links: vec![],
    };
    let v = to_value(&d);
    for key in ["id", "crs", "orderedAxes", "tileMatrices"] {
        assert!(v.get(key).is_some(), "missing top key {key}");
    }
    let m = &v["tileMatrices"][0];
    for key in [
        "scaleDenominator",
        "cellSize",
        "pointOfOrigin",
        "tileWidth",
        "tileHeight",
        "matrixWidth",
        "matrixHeight",
    ] {
        assert!(m.get(key).is_some(), "missing matrix key {key}");
    }
}

#[test]
fn rel_constants_match_ogc_strings() {
    // sanity check on a handful of rel strings the spec pins verbatim.
    assert!(REL_CONFORMANCE.ends_with("conformance"));
    assert!(REL_DATA.ends_with("data"));
    assert!(REL_TILESETS_MAP.ends_with("tilesets-map"));
    assert!(REL_TILESET.ends_with("tileset"));
    assert!(REL_TILING_SCHEME.ends_with("tiling-scheme"));
    assert_eq!(REL_SELF, "self");
    assert_eq!(REL_SERVICE_DESC, "service-desc");
    assert_eq!(MEDIA_PROBLEM_JSON, "application/problem+json");
    assert!(MEDIA_OPENAPI_JSON.contains("openapi+json"));
}
