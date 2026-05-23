use crate::{FeatureGeom, GeomKind, decode_geometry_at_slots, encode_geometry_payload};

#[test]
fn decode_geometry_at_slots_returns_only_requested() {
    let features = vec![
        FeatureGeom {
            user_id: 10,
            bbox: [0.0, 0.0, 1.0, 1.0],
            geom: GeomKind::Point((0.5, 0.5)),
        },
        FeatureGeom {
            user_id: 20,
            bbox: [1.0, 1.0, 2.0, 2.0],
            geom: GeomKind::Point((1.5, 1.5)),
        },
        FeatureGeom {
            user_id: 30,
            bbox: [2.0, 2.0, 3.0, 3.0],
            geom: GeomKind::Point((2.5, 2.5)),
        },
    ];
    let bytes = encode_geometry_payload(&features).unwrap();
    let got = decode_geometry_at_slots(&bytes, &[2, 0]).unwrap();
    assert_eq!(got.len(), 2);
    let ids: Vec<u64> = got.iter().map(|f| f.user_id).collect();
    assert!(ids.contains(&10));
    assert!(ids.contains(&30));
    assert!(!ids.contains(&20));
}

#[test]
fn decode_geometry_at_slots_dedupes_input() {
    let features = vec![FeatureGeom {
        user_id: 7,
        bbox: [0.0, 0.0, 1.0, 1.0],
        geom: GeomKind::Point((0.0, 0.0)),
    }];
    let bytes = encode_geometry_payload(&features).unwrap();
    let got = decode_geometry_at_slots(&bytes, &[0, 0, 0]).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].user_id, 7);
}

#[test]
fn decode_geometry_at_slots_silently_drops_oob() {
    let features = vec![FeatureGeom {
        user_id: 1,
        bbox: [0.0, 0.0, 1.0, 1.0],
        geom: GeomKind::Point((0.0, 0.0)),
    }];
    let bytes = encode_geometry_payload(&features).unwrap();
    let got = decode_geometry_at_slots(&bytes, &[42]).unwrap();
    assert!(got.is_empty());
}
