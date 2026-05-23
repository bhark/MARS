use crate::{FeatureGeom, GeomKind, decode_geometry_at_slots, encode_geometry_payload};

#[test]
fn decode_geometry_at_slots_returns_only_requested() {
    // identifying features by bbox here: user_id is no longer persisted on
    // the geometry index, so slots are identified by their stored bbox.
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
    let bboxes: Vec<[f32; 4]> = got.iter().map(|f| f.bbox).collect();
    assert!(bboxes.contains(&features[0].bbox));
    assert!(bboxes.contains(&features[2].bbox));
    assert!(!bboxes.contains(&features[1].bbox));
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
    assert_eq!(got[0].bbox, features[0].bbox);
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
