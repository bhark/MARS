#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_types::CrsCode;

use crate::{ProjError, transform_wkb};

// helpers to hand-build wkb fixtures. all little-endian unless explicitly
// noted; matches PostGIS ST_AsBinary default and our writer output.

const ORDER_LE: u8 = 1;
const ORDER_BE: u8 = 0;
const EWKB_SRID: u32 = 0x2000_0000;
const EWKB_Z: u32 = 0x8000_0000;

fn push_u32_le(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn push_u32_be(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_be_bytes());
}
fn push_f64_le(buf: &mut Vec<u8>, v: f64) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn push_f64_be(buf: &mut Vec<u8>, v: f64) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn read_u32_le(buf: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]])
}
fn read_f64_le(buf: &[u8], pos: usize) -> f64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&buf[pos..pos + 8]);
    f64::from_le_bytes(a)
}

// iso wkb point (xy) at (x, y)
fn iso_point_xy(x: f64, y: f64) -> Vec<u8> {
    let mut b = vec![ORDER_LE];
    push_u32_le(&mut b, 1);
    push_f64_le(&mut b, x);
    push_f64_le(&mut b, y);
    b
}

fn iso_linestring_xy(pts: &[(f64, f64)]) -> Vec<u8> {
    let mut b = vec![ORDER_LE];
    push_u32_le(&mut b, 2);
    push_u32_le(&mut b, pts.len() as u32);
    for (x, y) in pts {
        push_f64_le(&mut b, *x);
        push_f64_le(&mut b, *y);
    }
    b
}

// iso polygon (xy) with given rings
fn iso_polygon_xy(rings: &[Vec<(f64, f64)>]) -> Vec<u8> {
    let mut b = vec![ORDER_LE];
    push_u32_le(&mut b, 3);
    push_u32_le(&mut b, rings.len() as u32);
    for ring in rings {
        push_u32_le(&mut b, ring.len() as u32);
        for (x, y) in ring {
            push_f64_le(&mut b, *x);
            push_f64_le(&mut b, *y);
        }
    }
    b
}

#[test]
fn point_roundtrip_4326_to_3857_to_4326() {
    let original = iso_point_xy(12.586, 55.676);
    let to3857 = transform_wkb(&original, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();
    let back = transform_wkb(&to3857, &CrsCode::new("EPSG:3857"), &CrsCode::new("EPSG:4326")).unwrap();

    assert_eq!(back[0], ORDER_LE);
    assert_eq!(read_u32_le(&back, 1), 1);
    let x = read_f64_le(&back, 5);
    let y = read_f64_le(&back, 13);
    assert!((x - 12.586).abs() < 1e-6, "x = {x}");
    assert!((y - 55.676).abs() < 1e-6, "y = {y}");
}

#[test]
fn linestring_roundtrip_three_points() {
    let pts = [(12.0, 55.0), (12.5, 55.5), (13.0, 56.0)];
    let original = iso_linestring_xy(&pts);
    let to3857 = transform_wkb(&original, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();
    let back = transform_wkb(&to3857, &CrsCode::new("EPSG:3857"), &CrsCode::new("EPSG:4326")).unwrap();

    assert_eq!(back[0], ORDER_LE);
    assert_eq!(read_u32_le(&back, 1), 2);
    assert_eq!(read_u32_le(&back, 5), 3);
    for (i, (ex, ey)) in pts.iter().enumerate() {
        let base = 9 + i * 16;
        let x = read_f64_le(&back, base);
        let y = read_f64_le(&back, base + 8);
        assert!((x - ex).abs() < 1e-6, "x[{i}] = {x}");
        assert!((y - ey).abs() < 1e-6, "y[{i}] = {y}");
    }
}

#[test]
fn polygon_roundtrip_outer_and_inner_ring() {
    let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0)];
    let inner = vec![(2.0, 2.0), (4.0, 2.0), (4.0, 4.0), (2.0, 4.0), (2.0, 2.0)];
    let original = iso_polygon_xy(&[outer.clone(), inner.clone()]);
    let to3857 = transform_wkb(&original, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();
    let back = transform_wkb(&to3857, &CrsCode::new("EPSG:3857"), &CrsCode::new("EPSG:4326")).unwrap();

    assert_eq!(back[0], ORDER_LE);
    assert_eq!(read_u32_le(&back, 1), 3);
    assert_eq!(read_u32_le(&back, 5), 2);

    // outer
    let mut p = 9;
    assert_eq!(read_u32_le(&back, p), outer.len() as u32);
    p += 4;
    for (i, (ex, ey)) in outer.iter().enumerate() {
        let x = read_f64_le(&back, p + i * 16);
        let y = read_f64_le(&back, p + i * 16 + 8);
        assert!((x - ex).abs() < 1e-6, "outer x[{i}] = {x}");
        assert!((y - ey).abs() < 1e-6, "outer y[{i}] = {y}");
    }
    p += outer.len() * 16;
    assert_eq!(read_u32_le(&back, p), inner.len() as u32);
    p += 4;
    for (i, (ex, ey)) in inner.iter().enumerate() {
        let x = read_f64_le(&back, p + i * 16);
        let y = read_f64_le(&back, p + i * 16 + 8);
        assert!((x - ex).abs() < 1e-6, "inner x[{i}] = {x}");
        assert!((y - ey).abs() < 1e-6, "inner y[{i}] = {y}");
    }
}

#[test]
fn multipolygon_roundtrip() {
    // two simple squares
    let poly_a = iso_polygon_xy(&[vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)]]);
    let poly_b = iso_polygon_xy(&[vec![(5.0, 5.0), (6.0, 5.0), (6.0, 6.0), (5.0, 6.0), (5.0, 5.0)]]);
    let mut mp = vec![ORDER_LE];
    push_u32_le(&mut mp, 6); // MultiPolygon
    push_u32_le(&mut mp, 2);
    mp.extend_from_slice(&poly_a);
    mp.extend_from_slice(&poly_b);

    let to3857 = transform_wkb(&mp, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();
    let back = transform_wkb(&to3857, &CrsCode::new("EPSG:3857"), &CrsCode::new("EPSG:4326")).unwrap();

    assert_eq!(back[0], ORDER_LE);
    assert_eq!(read_u32_le(&back, 1), 6);
    assert_eq!(read_u32_le(&back, 5), 2);
    // first sub-polygon starts at byte 9
    assert_eq!(back[9], ORDER_LE);
    assert_eq!(read_u32_le(&back, 10), 3);
    // sub-poly numRings at 14, first-ring numPoints at 18, first point at 22.
    assert_eq!(read_u32_le(&back, 14), 1);
    assert_eq!(read_u32_le(&back, 18), 5);
    let first_x = read_f64_le(&back, 22);
    assert!(first_x.abs() < 1e-6, "first_x = {first_x}");
}

#[test]
fn geometrycollection_roundtrip() {
    let pt = iso_point_xy(12.0, 55.0);
    let ls = iso_linestring_xy(&[(12.0, 55.0), (13.0, 56.0)]);
    let mut gc = vec![ORDER_LE];
    push_u32_le(&mut gc, 7);
    push_u32_le(&mut gc, 2);
    gc.extend_from_slice(&pt);
    gc.extend_from_slice(&ls);

    let to3857 = transform_wkb(&gc, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();
    let back = transform_wkb(&to3857, &CrsCode::new("EPSG:3857"), &CrsCode::new("EPSG:4326")).unwrap();

    assert_eq!(back[0], ORDER_LE);
    assert_eq!(read_u32_le(&back, 1), 7);
    assert_eq!(read_u32_le(&back, 5), 2);
    // first member: Point
    assert_eq!(read_u32_le(&back, 10), 1);
    let x = read_f64_le(&back, 14);
    let y = read_f64_le(&back, 22);
    assert!((x - 12.0).abs() < 1e-6, "x = {x}");
    assert!((y - 55.0).abs() < 1e-6, "y = {y}");
}

#[test]
fn point_z_xy_reprojected_z_unchanged() {
    // iso PointZ = type 1001
    let mut b = vec![ORDER_LE];
    push_u32_le(&mut b, 1001);
    push_f64_le(&mut b, 12.586);
    push_f64_le(&mut b, 55.676);
    push_f64_le(&mut b, 42.5);

    let to3857 = transform_wkb(&b, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();
    // z is the 3rd ordinate; should have passed through unchanged
    assert_eq!(to3857[0], ORDER_LE);
    assert_eq!(read_u32_le(&to3857, 1), 1001);
    let z = read_f64_le(&to3857, 1 + 4 + 16);
    assert!((z - 42.5).abs() < 1e-12, "z drifted: {z}");

    let back = transform_wkb(&to3857, &CrsCode::new("EPSG:3857"), &CrsCode::new("EPSG:4326")).unwrap();
    let x = read_f64_le(&back, 5);
    let y = read_f64_le(&back, 13);
    let z = read_f64_le(&back, 21);
    assert!((x - 12.586).abs() < 1e-6, "x = {x}");
    assert!((y - 55.676).abs() < 1e-6, "y = {y}");
    assert!((z - 42.5).abs() < 1e-12, "z drifted: {z}");
}

#[test]
fn big_endian_input_parses_correctly() {
    // big-endian point (12.586, 55.676), iso type 1.
    let mut b = vec![ORDER_BE];
    push_u32_be(&mut b, 1);
    push_f64_be(&mut b, 12.586);
    push_f64_be(&mut b, 55.676);
    let to3857 = transform_wkb(&b, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();
    // output is canonical little-endian
    assert_eq!(to3857[0], ORDER_LE);
    assert_eq!(read_u32_le(&to3857, 1), 1);
    let x = read_f64_le(&to3857, 5);
    let y = read_f64_le(&to3857, 13);
    // 4326->3857 of (lon=12.586, lat=55.676) is roughly (1_401_300, 7_499_500)
    assert!((1_300_000.0..1_500_000.0).contains(&x), "x out of range: {x}");
    assert!((7_400_000.0..7_600_000.0).contains(&y), "y out of range: {y}");
}

#[test]
fn ewkb_with_srid_updates_srid() {
    // ewkb point with srid 4326 -> reproject to 3857; output srid = 3857.
    let mut b = vec![ORDER_LE];
    push_u32_le(&mut b, 1 | EWKB_SRID);
    push_u32_le(&mut b, 4326);
    push_f64_le(&mut b, 12.586);
    push_f64_le(&mut b, 55.676);
    let out = transform_wkb(&b, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();

    assert_eq!(out[0], ORDER_LE);
    let t = read_u32_le(&out, 1);
    assert!(t & EWKB_SRID != 0, "ewkb srid flag lost");
    assert_eq!(t & !EWKB_SRID, 1, "base type changed");
    let srid = read_u32_le(&out, 5);
    assert_eq!(srid, 3857, "srid not updated");
}

#[test]
fn ewkb_with_z_and_srid_roundtrips() {
    // ewkb PointZ with srid 4326
    let mut b = vec![ORDER_LE];
    push_u32_le(&mut b, 1 | EWKB_Z | EWKB_SRID);
    push_u32_le(&mut b, 4326);
    push_f64_le(&mut b, 12.586);
    push_f64_le(&mut b, 55.676);
    push_f64_le(&mut b, 42.5);

    let out = transform_wkb(&b, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();
    let t = read_u32_le(&out, 1);
    assert!(t & EWKB_Z != 0, "z flag lost");
    assert!(t & EWKB_SRID != 0, "srid flag lost");
    assert_eq!(read_u32_le(&out, 5), 3857);
    let z = read_f64_le(&out, 25);
    assert!((z - 42.5).abs() < 1e-12);
}

#[test]
fn empty_linestring_handled() {
    let mut b = vec![ORDER_LE];
    push_u32_le(&mut b, 2);
    push_u32_le(&mut b, 0);
    let out = transform_wkb(&b, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();
    assert_eq!(out[0], ORDER_LE);
    assert_eq!(read_u32_le(&out, 1), 2);
    assert_eq!(read_u32_le(&out, 5), 0);
    assert_eq!(out.len(), 9);
}

#[test]
fn empty_polygon_ring_handled() {
    // polygon with one zero-length ring (degenerate but legal byte sequence)
    let mut b = vec![ORDER_LE];
    push_u32_le(&mut b, 3);
    push_u32_le(&mut b, 1);
    push_u32_le(&mut b, 0);
    let out = transform_wkb(&b, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();
    assert_eq!(out.len(), 13);
}

#[test]
fn malformed_truncated_wkb_returns_error() {
    // header byte order + first three bytes of type code; truncated.
    let b = vec![ORDER_LE, 0x01, 0x00, 0x00];
    let err = transform_wkb(&b, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap_err();
    assert!(matches!(err, ProjError::Transform(_)), "got {err:?}");
}

#[test]
fn malformed_unknown_type_returns_error() {
    // type code 99 is not a known geometry type.
    let mut b = vec![ORDER_LE];
    push_u32_le(&mut b, 99);
    let err = transform_wkb(&b, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap_err();
    assert!(matches!(err, ProjError::Transform(_)), "got {err:?}");
}

#[test]
fn malformed_bad_byte_order_returns_error() {
    let b = vec![0x7f, 0x01, 0x00, 0x00, 0x00];
    let err = transform_wkb(&b, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap_err();
    assert!(matches!(err, ProjError::Transform(_)), "got {err:?}");
}

#[test]
fn trailing_bytes_after_geometry_return_error() {
    let mut b = iso_point_xy(12.0, 55.0);
    b.push(0xaa); // trailing junk
    let err = transform_wkb(&b, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap_err();
    assert!(matches!(err, ProjError::Transform(_)), "got {err:?}");
}

#[test]
fn iso_pointm_passes_m_through() {
    // iso PointM = 2001 (XY + M)
    let mut b = vec![ORDER_LE];
    push_u32_le(&mut b, 2001);
    push_f64_le(&mut b, 12.586);
    push_f64_le(&mut b, 55.676);
    push_f64_le(&mut b, 99.0);
    let out = transform_wkb(&b, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();
    assert_eq!(read_u32_le(&out, 1), 2001);
    let m = read_f64_le(&out, 21);
    assert!((m - 99.0).abs() < 1e-12, "m drifted: {m}");
}

#[test]
fn iso_pointzm_passes_z_and_m_through() {
    // iso PointZM = 3001
    let mut b = vec![ORDER_LE];
    push_u32_le(&mut b, 3001);
    push_f64_le(&mut b, 12.586);
    push_f64_le(&mut b, 55.676);
    push_f64_le(&mut b, 42.5);
    push_f64_le(&mut b, 99.0);
    let out = transform_wkb(&b, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();
    assert_eq!(read_u32_le(&out, 1), 3001);
    let z = read_f64_le(&out, 21);
    let m = read_f64_le(&out, 29);
    assert!((z - 42.5).abs() < 1e-12);
    assert!((m - 99.0).abs() < 1e-12);
}

#[test]
fn srid_derived_from_urn_form_crs() {
    // ewkb input with srid prefix; target crs is urn form.
    let mut b = vec![ORDER_LE];
    push_u32_le(&mut b, 1 | EWKB_SRID);
    push_u32_le(&mut b, 4326);
    push_f64_le(&mut b, 12.586);
    push_f64_le(&mut b, 55.676);
    let out = transform_wkb(
        &b,
        &CrsCode::new("EPSG:4326"),
        &CrsCode::new("urn:ogc:def:crs:EPSG::3857"),
    )
    .unwrap();
    assert_eq!(read_u32_le(&out, 5), 3857);
}

#[test]
fn no_srid_input_yields_no_srid_output() {
    // iso wkb point has no srid prefix; output must also lack it.
    let b = iso_point_xy(12.586, 55.676);
    let out = transform_wkb(&b, &CrsCode::new("EPSG:4326"), &CrsCode::new("EPSG:3857")).unwrap();
    let t = read_u32_le(&out, 1);
    // iso type 1, no high bits.
    assert_eq!(t, 1);
    // header is byte_order(1) + type(4) = 5; then 2x f64 = 16; total 21.
    assert_eq!(out.len(), 21);
}
