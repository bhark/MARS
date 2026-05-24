use proptest::prelude::*;

use crate::{
    ArtifactError, Coord, FeatureGeom, GeomKind, GeomVisitor, decode_geometry_payload,
    decode_geometry_payload_filtered, decode_one_geom, encode_geometry_payload, iter_feature_index, visit_one_geom,
};

const MM_TOL: f64 = 1.0 / 1000.0;

fn coord_close(a: Coord, b: Coord) -> bool {
    (a[0] - b[0]).abs() <= MM_TOL && (a[1] - b[1]).abs() <= MM_TOL
}

fn ring_close(a: &[Coord], b: &[Coord]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| coord_close(*x, *y))
}

fn geom_close(a: &GeomKind, b: &GeomKind) -> bool {
    match (a, b) {
        (GeomKind::Point(p), GeomKind::Point(q)) => coord_close(*p, *q),
        (GeomKind::LineString(p), GeomKind::LineString(q)) => ring_close(p, q),
        (GeomKind::Polygon(p), GeomKind::Polygon(q)) => {
            p.len() == q.len() && p.iter().zip(q).all(|(r, s)| ring_close(r, s))
        }
        (GeomKind::MultiPoint(p), GeomKind::MultiPoint(q)) => ring_close(p, q),
        (GeomKind::MultiLineString(p), GeomKind::MultiLineString(q)) => {
            p.len() == q.len() && p.iter().zip(q).all(|(r, s)| ring_close(r, s))
        }
        (GeomKind::MultiPolygon(p), GeomKind::MultiPolygon(q)) => {
            p.len() == q.len()
                && p.iter()
                    .zip(q)
                    .all(|(r, s)| r.len() == s.len() && r.iter().zip(s).all(|(rr, ss)| ring_close(rr, ss)))
        }
        _ => false,
    }
}

fn coord_strategy() -> impl Strategy<Value = Coord> {
    (-1_000_000.0_f64..1_000_000.0, -1_000_000.0_f64..1_000_000.0).prop_map(|(x, y)| [x, y])
}

fn ring_strategy() -> impl Strategy<Value = Vec<Coord>> {
    prop::collection::vec(coord_strategy(), 0..8)
}

fn geom_strategy() -> impl Strategy<Value = GeomKind> {
    prop_oneof![
        coord_strategy().prop_map(GeomKind::Point),
        ring_strategy().prop_map(GeomKind::LineString),
        prop::collection::vec(ring_strategy(), 0..4).prop_map(GeomKind::Polygon),
        prop::collection::vec(coord_strategy(), 0..8).prop_map(GeomKind::MultiPoint),
        prop::collection::vec(ring_strategy(), 0..4).prop_map(GeomKind::MultiLineString),
        prop::collection::vec(prop::collection::vec(ring_strategy(), 0..3), 0..3).prop_map(GeomKind::MultiPolygon),
    ]
}

prop_compose! {
    fn feature_strategy()(g in geom_strategy()) -> GeomKind { g }
}

prop_compose! {
    fn features_strategy()(geoms in prop::collection::vec(geom_strategy(), 0..16)) -> Vec<FeatureGeom> {
        // user_id is decode-side data only and is not written to the geometry
        // index; it survives as a struct field for compiler/runtime use.
        let mut out = Vec::with_capacity(geoms.len());
        for (i, g) in geoms.into_iter().enumerate() {
            out.push(FeatureGeom { user_id: i as u64, bbox: [0.0; 4], geom: g });
        }
        out
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn geometry_payload_roundtrip(features in features_strategy()) {
        let bytes = encode_geometry_payload(&features).unwrap();
        let back = decode_geometry_payload(&bytes).unwrap();
        prop_assert_eq!(features.len(), back.len());
        for (a, b) in features.iter().zip(&back) {
            // user_id is not persisted on the geometry index; decoded entries
            // surface as 0. ids live in the FeatureIds section.
            prop_assert_eq!(b.user_id, 0);
            prop_assert_eq!(a.bbox, b.bbox);
            prop_assert!(geom_close(&a.geom, &b.geom));
        }
    }

    #[test]
    fn geometry_payload_deterministic(features in features_strategy()) {
        let a = encode_geometry_payload(&features).unwrap();
        let b = encode_geometry_payload(&features).unwrap();
        prop_assert_eq!(a, b);
    }

    /// filtered decode must match decode-then-filter on equivalent predicates.
    #[test]
    fn geometry_payload_filter_parity(features in features_strategy()) {
        let bytes = encode_geometry_payload(&features).unwrap();

        // pred selects features whose bbox min_x is in an integer range we
        // can deterministically vary: cheap and mixes pass/skip.
        let pred = |bbox: [f32; 4]| ((bbox[0] as i64) % 2) == 0;

        let filtered = decode_geometry_payload_filtered(&bytes, pred).unwrap();
        let full: Vec<FeatureGeom> = decode_geometry_payload(&bytes)
            .unwrap()
            .into_iter()
            .filter(|f| pred(f.bbox))
            .collect();

        prop_assert_eq!(filtered.len(), full.len());
        for (a, b) in filtered.iter().zip(&full) {
            prop_assert_eq!(a.bbox, b.bbox);
            prop_assert!(geom_close(&a.geom, &b.geom));
        }
    }

    /// `visit_one_geom` must emit coords in the same document order as a
    /// flatten of `decode_one_geom` for every geometry kind.
    #[test]
    fn visitor_coords_match_decode_one_geom(features in features_strategy()) {
        let bytes = encode_geometry_payload(&features).unwrap();
        let iter = iter_feature_index(&bytes).unwrap();
        let coord_area = iter.coord_area();
        for entry in iter {
            let entry = entry.unwrap();
            let decoded = decode_one_geom(coord_area, &entry).unwrap();
            let mut visitor = PointCollector::default();
            visit_one_geom(coord_area, &entry, &mut visitor).unwrap();
            let want = flatten_geom(&decoded);
            prop_assert_eq!(want.len(), visitor.coords.len());
            for (a, b) in want.iter().zip(&visitor.coords) {
                prop_assert!(coord_close(*a, *b));
            }
        }
    }
}

#[derive(Default)]
struct PointCollector {
    coords: Vec<Coord>,
}

impl GeomVisitor for PointCollector {
    fn point(&mut self, x: f64, y: f64) {
        self.coords.push([x, y]);
    }
    fn begin_ring(&mut self) {}
    fn end_ring(&mut self) {}
    fn begin_part(&mut self) {}
    fn end_part(&mut self) {}
}

fn flatten_geom(g: &GeomKind) -> Vec<Coord> {
    match g {
        GeomKind::Point(p) => vec![*p],
        GeomKind::LineString(verts) => verts.clone(),
        GeomKind::Polygon(rings) => rings.iter().flatten().copied().collect(),
        GeomKind::MultiPoint(pts) => pts.clone(),
        GeomKind::MultiLineString(parts) => parts.iter().flatten().copied().collect(),
        GeomKind::MultiPolygon(parts) => parts.iter().flatten().flatten().copied().collect(),
    }
}

#[derive(Debug, Default, PartialEq)]
struct EventTrace {
    events: Vec<Event>,
}

#[derive(Debug, PartialEq)]
enum Event {
    Point,
    BeginRing,
    EndRing,
    BeginPart,
    EndPart,
}

impl GeomVisitor for EventTrace {
    fn point(&mut self, _x: f64, _y: f64) {
        self.events.push(Event::Point);
    }
    fn begin_ring(&mut self) {
        self.events.push(Event::BeginRing);
    }
    fn end_ring(&mut self) {
        self.events.push(Event::EndRing);
    }
    fn begin_part(&mut self) {
        self.events.push(Event::BeginPart);
    }
    fn end_part(&mut self) {
        self.events.push(Event::EndPart);
    }
}

#[test]
fn visitor_event_shape_per_geom_kind() {
    use Event::*;
    let cases: &[(GeomKind, &[Event])] = &[
        (GeomKind::Point([1.0, 2.0]), &[BeginPart, Point, EndPart]),
        (
            GeomKind::LineString(vec![[0.0, 0.0], [1.0, 1.0]]),
            &[BeginPart, BeginRing, Point, Point, EndRing, EndPart],
        ),
        (
            GeomKind::Polygon(vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 0.0]]]),
            &[BeginPart, BeginRing, Point, Point, Point, Point, EndRing, EndPart],
        ),
        (
            GeomKind::MultiPoint(vec![[0.0, 0.0], [1.0, 1.0]]),
            &[BeginPart, Point, EndPart, BeginPart, Point, EndPart],
        ),
    ];

    for (g, want) in cases {
        let features = vec![FeatureGeom {
            user_id: 1,
            bbox: [0.0; 4],
            geom: g.clone(),
        }];
        let bytes = encode_geometry_payload(&features).unwrap();
        let iter = iter_feature_index(&bytes).unwrap();
        let coord_area = iter.coord_area();
        let entry = iter.into_iter().next().unwrap().unwrap();
        let mut trace = EventTrace::default();
        visit_one_geom(coord_area, &entry, &mut trace).unwrap();
        assert_eq!(&trace.events, want, "event mismatch for {g:?}");
    }
}

#[test]
fn empty_geometries_roundtrip() {
    let features = vec![
        FeatureGeom {
            user_id: 0,
            bbox: [0.0; 4],
            geom: GeomKind::LineString(vec![]),
        },
        FeatureGeom {
            user_id: 1,
            bbox: [0.0; 4],
            geom: GeomKind::Polygon(vec![]),
        },
        FeatureGeom {
            user_id: 2,
            bbox: [0.0; 4],
            geom: GeomKind::MultiPolygon(vec![]),
        },
    ];
    let bytes = encode_geometry_payload(&features).unwrap();
    let back = decode_geometry_payload(&bytes).unwrap();
    assert_eq!(features.len(), back.len());
    for (a, b) in features.iter().zip(&back) {
        assert!(geom_close(&a.geom, &b.geom));
    }
}

#[test]
fn geometry_payload_accepts_any_user_id_input_order() {
    // user_id is no longer persisted; the encoder accepts any input order
    // and the decoder surfaces user_id = 0 on every entry.
    let features = vec![
        FeatureGeom {
            user_id: 5,
            bbox: [0.0; 4],
            geom: GeomKind::Point([0.0, 0.0]),
        },
        FeatureGeom {
            user_id: 5,
            bbox: [0.0; 4],
            geom: GeomKind::Point([1.0, 1.0]),
        },
        FeatureGeom {
            user_id: 1,
            bbox: [0.0; 4],
            geom: GeomKind::Point([2.0, 2.0]),
        },
    ];
    let bytes = encode_geometry_payload(&features).unwrap();
    let back = decode_geometry_payload(&bytes).unwrap();
    assert_eq!(back.len(), 3);
    for f in &back {
        assert_eq!(f.user_id, 0);
    }
}

#[test]
fn geometry_rejects_non_finite_coord() {
    let features = vec![FeatureGeom {
        user_id: 0,
        bbox: [0.0; 4],
        geom: GeomKind::Point([f64::NAN, 0.0]),
    }];
    assert!(matches!(
        encode_geometry_payload(&features),
        Err(ArtifactError::CoordOutOfRange(_))
    ));
}

#[test]
fn geometry_rejects_oversize_coord() {
    let features = vec![FeatureGeom {
        user_id: 0,
        bbox: [0.0; 4],
        geom: GeomKind::Point([1e20, 0.0]),
    }];
    assert!(matches!(
        encode_geometry_payload(&features),
        Err(ArtifactError::CoordOutOfRange(_))
    ));
}

fn malicious_payload(geom_type: u8, coord_bytes: &[u8]) -> Vec<u8> {
    use crate::geometry::FEATURE_INDEX_ENTRY_LEN;
    let mut out = Vec::new();
    out.extend_from_slice(&1u32.to_le_bytes()); // count = 1
    for _ in 0..4 {
        out.extend_from_slice(&0f32.to_le_bytes());
    }
    out.push(geom_type);
    out.extend_from_slice(&0u32.to_le_bytes()); // coord offset
    out.extend_from_slice(&(coord_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(coord_bytes);
    // pad to expected header_len so decode_geometry_payload doesn't truncate early
    let header_len = 4 + FEATURE_INDEX_ENTRY_LEN;
    while out.len() < header_len {
        out.push(0);
    }
    out
}

#[test]
fn geometry_rejects_huge_ring_count() {
    use crate::geometry::{GT_LINESTRING, MAX_GEOM_COORDS};
    use crate::varint::{write_ivarint, write_uvarint};
    let mut coords = Vec::new();
    write_uvarint(&mut coords, (MAX_GEOM_COORDS + 1) as u64);
    write_ivarint(&mut coords, 0);
    write_ivarint(&mut coords, 0);
    let payload = malicious_payload(GT_LINESTRING, &coords);
    assert!(matches!(
        decode_geometry_payload(&payload),
        Err(ArtifactError::Malformed(_))
    ));
}

#[test]
fn geometry_rejects_huge_polygon_ring_count() {
    use crate::geometry::{GT_POLYGON, MAX_GEOM_PARTS};
    use crate::varint::write_uvarint;
    let mut coords = Vec::new();
    write_uvarint(&mut coords, (MAX_GEOM_PARTS + 1) as u64);
    let payload = malicious_payload(GT_POLYGON, &coords);
    assert!(matches!(
        decode_geometry_payload(&payload),
        Err(ArtifactError::Malformed(_))
    ));
}

#[test]
fn geometry_rejects_huge_multipoint_count() {
    use crate::geometry::{GT_MULTIPOINT, MAX_GEOM_COORDS};
    use crate::varint::write_uvarint;
    let mut coords = Vec::new();
    write_uvarint(&mut coords, (MAX_GEOM_COORDS + 1) as u64);
    let payload = malicious_payload(GT_MULTIPOINT, &coords);
    assert!(matches!(
        decode_geometry_payload(&payload),
        Err(ArtifactError::Malformed(_))
    ));
}

#[test]
fn geometry_rejects_huge_multilinestring_part_count() {
    use crate::geometry::{GT_MULTILINESTRING, MAX_GEOM_PARTS};
    use crate::varint::write_uvarint;
    let mut coords = Vec::new();
    write_uvarint(&mut coords, (MAX_GEOM_PARTS + 1) as u64);
    let payload = malicious_payload(GT_MULTILINESTRING, &coords);
    assert!(matches!(
        decode_geometry_payload(&payload),
        Err(ArtifactError::Malformed(_))
    ));
}

#[test]
fn geometry_rejects_huge_multipolygon_count() {
    use crate::geometry::{GT_MULTIPOLYGON, MAX_GEOM_PARTS};
    use crate::varint::write_uvarint;
    let mut coords = Vec::new();
    write_uvarint(&mut coords, (MAX_GEOM_PARTS + 1) as u64);
    let payload = malicious_payload(GT_MULTIPOLYGON, &coords);
    assert!(matches!(
        decode_geometry_payload(&payload),
        Err(ArtifactError::Malformed(_))
    ));
}

#[test]
fn geometry_rejects_delta_overflow() {
    use crate::geometry::GT_LINESTRING;
    use crate::varint::{write_ivarint, write_uvarint};
    let mut coords = Vec::new();
    write_uvarint(&mut coords, 2u64); // 2 points
    write_ivarint(&mut coords, 1); // first x = 1
    write_ivarint(&mut coords, 0); // first y
    write_ivarint(&mut coords, i64::MAX); // 1 + i64::MAX overflows
    write_ivarint(&mut coords, 0);
    let payload = malicious_payload(GT_LINESTRING, &coords);
    assert!(matches!(
        decode_geometry_payload(&payload),
        Err(ArtifactError::Malformed(_))
    ));
}
