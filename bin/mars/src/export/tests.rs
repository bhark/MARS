use mars_config::{TileExport, TileExportFormat, TileExportSink, TileMatrixLevel, TileMatrixSet};
use mars_types::{Bbox, CrsCode, ImageFormat, LayerId};

use super::{default_concurrency, export_metadata, wgs84_bounds, z_u8};

fn tms(crs: &str) -> TileMatrixSet {
    TileMatrixSet {
        crs: CrsCode::new(crs),
        top_left: [-180.0, 90.0],
        tile_size: [256, 256],
        levels: vec![TileMatrixLevel {
            id: 0,
            scale_denominator: 1.0,
            matrix_width: 1,
            matrix_height: 1,
        }],
    }
}

fn export() -> TileExport {
    TileExport {
        name: "demo".into(),
        layer: LayerId::new("roads"),
        tile_matrix_set: "web".into(),
        bbox: [-10.0, -20.0, 30.0, 40.0],
        zoom: [2, 5],
        format: TileExportFormat::Png,
        sink: TileExportSink::Pmtiles,
        output: "/tmp/out.pmtiles".into(),
    }
}

#[test]
fn z_u8_in_range() {
    assert_eq!(z_u8(0).unwrap(), 0);
    assert_eq!(z_u8(22).unwrap(), 22);
    assert!(z_u8(256).is_err());
}

#[test]
fn wgs84_bounds_only_for_lonlat() {
    let bbox = Bbox::new(-10.0, -20.0, 30.0, 40.0);
    assert_eq!(wgs84_bounds(&tms("EPSG:4326"), bbox), Some((-10.0, -20.0, 30.0, 40.0)));
    assert_eq!(wgs84_bounds(&tms("CRS:84"), bbox), Some((-10.0, -20.0, 30.0, 40.0)));
    assert_eq!(wgs84_bounds(&tms("EPSG:3857"), bbox), None);
}

#[test]
fn metadata_carries_export_facts() {
    let ex = export();
    let meta = export_metadata(&ex, &tms("EPSG:4326"), 2, 5);
    assert_eq!(meta.name, "demo");
    assert_eq!(meta.format, ImageFormat::Png);
    assert_eq!(meta.min_zoom, 2);
    assert_eq!(meta.max_zoom, 5);
    assert_eq!(meta.bounds, Some((-10.0, -20.0, 30.0, 40.0)));
}

#[test]
fn default_concurrency_at_least_one() {
    assert!(default_concurrency() >= 1);
}
