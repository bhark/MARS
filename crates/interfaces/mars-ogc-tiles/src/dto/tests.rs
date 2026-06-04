#![allow(clippy::unwrap_used)]

use serde_json::Value;

use super::conformance::CONFORMANCE_URIS;
use super::links::{Link, MEDIA_TMS_JSON, REL_STYLES, REL_TILESET, REL_TILESETS_MAP, REL_TILING_SCHEME};
use super::tilematrixsets::{TileMatrixDoc, TileMatrixSetDoc};
use super::tilesets::{TileMatrixLimits, Tileset, TilesetSummary, TilesetsList};

fn to_value<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap()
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
fn tileset_uses_uri_uppercase_and_data_type() {
    let t = Tileset {
        title: "WebMerc".into(),
        tile_matrix_set_uri: "http://example/WebMercatorQuad".into(),
        crs: "EPSG:3857".into(),
        data_type: "map".into(),
        tile_matrix_set_limits: vec![],
        dimensions: vec![],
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
fn tiles_specific_rel_constants_match_ogc_strings() {
    assert!(REL_TILESETS_MAP.ends_with("tilesets-map"));
    assert!(REL_TILESET.ends_with("tileset"));
    assert!(REL_TILING_SCHEME.ends_with("tiling-scheme"));
    assert_eq!(REL_STYLES, "http://www.opengis.net/def/rel/ogc/1.0/styles");
    assert_eq!(MEDIA_TMS_JSON, "application/json");
}
