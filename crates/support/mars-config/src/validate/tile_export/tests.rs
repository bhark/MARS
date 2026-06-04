use std::collections::BTreeMap;

use mars_types::{CrsCode, LayerId};

use super::validate_tile_export;
use crate::model::{TileExport, TileExportFormat, TileExportSink, TileMatrixLevel, TileMatrixSet};
use crate::validate::fixtures::layer;

fn tms() -> TileMatrixSet {
    TileMatrixSet {
        crs: CrsCode::new("EPSG:3857"),
        top_left: [-20_037_508.34, 20_037_508.34],
        tile_size: [256, 256],
        levels: vec![
            TileMatrixLevel {
                id: 0,
                scale_denominator: 559_082_264.0,
                matrix_width: 1,
                matrix_height: 1,
            },
            TileMatrixLevel {
                id: 1,
                scale_denominator: 279_541_132.0,
                matrix_width: 2,
                matrix_height: 2,
            },
        ],
    }
}

fn tms_sets() -> BTreeMap<String, TileMatrixSet> {
    let mut m = BTreeMap::new();
    m.insert("web".to_owned(), tms());
    m
}

fn export(name: &str) -> TileExport {
    TileExport {
        name: name.to_owned(),
        layer: LayerId::new("roads"),
        tile_matrix_set: "web".to_owned(),
        bbox: [-1_000_000.0, -1_000_000.0, 1_000_000.0, 1_000_000.0],
        zoom: [0, 1],
        format: TileExportFormat::Png,
        sink: TileExportSink::Mbtiles,
        output: "/tmp/out.mbtiles".to_owned(),
    }
}

#[test]
fn empty_is_ok() {
    assert!(validate_tile_export(&[], &[], &BTreeMap::new()).is_ok());
}

#[test]
fn valid_export_passes() {
    let layers = vec![layer("roads")];
    assert!(validate_tile_export(&[export("roads-web")], &layers, &tms_sets()).is_ok());
}

#[test]
fn unknown_layer_rejected() {
    let mut e = export("x");
    e.layer = LayerId::new("missing");
    let err = validate_tile_export(&[e], &[layer("roads")], &tms_sets()).unwrap_err();
    assert!(err.to_string().contains("unknown layer"), "{err}");
}

#[test]
fn unknown_tms_rejected() {
    let mut e = export("x");
    e.tile_matrix_set = "missing".to_owned();
    let err = validate_tile_export(&[e], &[layer("roads")], &tms_sets()).unwrap_err();
    assert!(err.to_string().contains("unknown tile_matrix_set"), "{err}");
}

#[test]
fn zoom_level_outside_tms_rejected() {
    let mut e = export("x");
    e.zoom = [0, 5];
    let err = validate_tile_export(&[e], &[layer("roads")], &tms_sets()).unwrap_err();
    assert!(err.to_string().contains("zoom level 2"), "{err}");
}

#[test]
fn inverted_bbox_rejected() {
    let mut e = export("x");
    e.bbox = [1.0, 1.0, -1.0, -1.0];
    let err = validate_tile_export(&[e], &[layer("roads")], &tms_sets()).unwrap_err();
    assert!(err.to_string().contains("min_x < max_x"), "{err}");
}

#[test]
fn empty_output_rejected() {
    let mut e = export("x");
    e.output = "  ".to_owned();
    let err = validate_tile_export(&[e], &[layer("roads")], &tms_sets()).unwrap_err();
    assert!(err.to_string().contains("output path must not be empty"), "{err}");
}
