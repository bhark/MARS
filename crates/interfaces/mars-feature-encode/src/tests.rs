#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use bytes::Bytes;
use mars_features::{AttrValue, RowBytes};
use mars_source::SourceRowKey;
use mars_types::{CrsCode, DimensionTuple};

use super::{write_feature_collection_geojson, write_feature_collection_gml32};

fn point_2d_le(x: f64, y: f64) -> Vec<u8> {
    // little-endian, type=1 (Point), then 8+8 byte coords
    let mut v = Vec::with_capacity(21);
    v.push(0x01);
    v.extend_from_slice(&1u32.to_le_bytes());
    v.extend_from_slice(&x.to_le_bytes());
    v.extend_from_slice(&y.to_le_bytes());
    v
}

fn linestring_2d_le(points: &[(f64, f64)]) -> Vec<u8> {
    let mut v = Vec::new();
    v.push(0x01);
    v.extend_from_slice(&2u32.to_le_bytes());
    v.extend_from_slice(&u32::try_from(points.len()).unwrap().to_le_bytes());
    for (x, y) in points {
        v.extend_from_slice(&x.to_le_bytes());
        v.extend_from_slice(&y.to_le_bytes());
    }
    v
}

fn row(id: u64, geom: Vec<u8>, attrs: Vec<(&str, AttrValue)>) -> RowBytes {
    RowBytes {
        feature_id: mars_types::FeatureId::I64(id as i64),
        geometry: Bytes::from(geom),
        attributes: attrs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        row_key: SourceRowKey::ZERO,
        dim_tuple: DimensionTuple::empty(),
    }
}

#[test]
fn geojson_emits_feature_collection() {
    let rows = vec![row(
        1,
        point_2d_le(10.0, 55.0),
        vec![("name", AttrValue::String("a".into()))],
    )];
    let crs = CrsCode::new("OGC:CRS84");
    let mut buf = Vec::new();
    write_feature_collection_geojson(&mut buf, rows, Some(42), &crs, &[]).unwrap();
    let s = String::from_utf8(buf).unwrap();
    assert!(s.contains("\"type\":\"FeatureCollection\""));
    assert!(s.contains("\"numberMatched\":42"));
    assert!(s.contains("\"numberReturned\":1"));
    assert!(s.contains("\"name\":\"a\""));
    // default crs => crs member omitted
    assert!(!s.contains("\"crs\""));
}

#[test]
fn geojson_includes_crs_for_non_default() {
    let rows: Vec<RowBytes> = Vec::new();
    let crs = CrsCode::new("EPSG:25832");
    let mut buf = Vec::new();
    write_feature_collection_geojson(&mut buf, rows, None, &crs, &[]).unwrap();
    let s = String::from_utf8(buf).unwrap();
    assert!(s.contains("\"crs\""));
    assert!(s.contains("EPSG:25832"));
}

#[test]
fn geojson_linestring_emits_array_of_coords() {
    let rows = vec![row(7, linestring_2d_le(&[(0.0, 0.0), (1.0, 1.0), (2.0, 2.0)]), vec![])];
    let crs = CrsCode::new("OGC:CRS84");
    let mut buf = Vec::new();
    write_feature_collection_geojson(&mut buf, rows, None, &crs, &[]).unwrap();
    let s = String::from_utf8(buf).unwrap();
    assert!(s.contains("LineString"));
    assert!(s.contains("[0.0,0.0]") || s.contains("[0,0]"));
}

#[test]
fn gml32_emits_feature_collection_with_member_wrappers() {
    let rows = vec![row(
        1,
        point_2d_le(10.0, 55.0),
        vec![("name", AttrValue::String("a".into()))],
    )];
    let crs = CrsCode::new("EPSG:4326");
    let mut buf = Vec::new();
    write_feature_collection_gml32(&mut buf, "poi", None, rows, Some(1), &crs).unwrap();
    let s = String::from_utf8(buf).unwrap();
    assert!(s.contains("wfs:FeatureCollection"));
    assert!(s.contains("wfs:member"));
    assert!(s.contains("<poi"));
    assert!(s.contains("gml:Point"));
    assert!(s.contains("srsName=\"http://www.opengis.net/def/crs/EPSG/0/4326\""));
    assert!(s.contains("numberMatched=\"1\""));
    assert!(s.contains("numberReturned=\"1\""));
    // bare default: only the fixed two xmlns declarations on the root.
    assert!(!s.contains("xmlns:ex"));
}

#[test]
fn gml32_default_namespace_qualifies_root_and_feature() {
    let rows = vec![row(
        1,
        point_2d_le(10.0, 55.0),
        vec![("name", AttrValue::String("a".into()))],
    )];
    let crs = CrsCode::new("EPSG:4326");
    let mut buf = Vec::new();
    write_feature_collection_gml32(
        &mut buf,
        "ex:poi",
        Some(("ex", "http://example.com/ex")),
        rows,
        Some(1),
        &crs,
    )
    .unwrap();
    let s = String::from_utf8(buf).unwrap();
    assert!(s.contains(r#"xmlns:ex="http://example.com/ex""#));
    assert!(s.contains("<ex:poi"));
    assert!(s.contains(r#"gml:id="ex:poi.1""#));
}
