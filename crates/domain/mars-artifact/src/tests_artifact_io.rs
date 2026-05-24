use bytes::Bytes;
use mars_types::{Bbox, ContentHash};

use crate::{
    ArtifactError, ArtifactKind, ArtifactReader, ArtifactWriter, FORMAT_VERSION, FeatureGeom, GeomKind, MAGIC,
    SectionKind, SourceRef, compute_content_hash, decode_class_assignment, decode_geometry_payload, decode_style_refs,
    encode_geometry_payload,
};

fn build_simple_artifact() -> Bytes {
    let features = vec![FeatureGeom {
        user_id: 1,
        bbox: [0.0, 0.0, 10.0, 10.0],
        geom: GeomKind::LineString(vec![[0.0, 0.0], [10.0, 10.0]]),
    }];
    let mut w = ArtifactWriter::new(ArtifactKind::Source);
    w.add_geometry_payload(features)
        .set_bbox(Bbox::new(0.0, 0.0, 10.0, 10.0))
        .set_feature_count(1);
    w.finish().unwrap()
}

#[test]
fn writer_reader_roundtrip() {
    let bytes = build_simple_artifact();
    let r = ArtifactReader::open(bytes).unwrap();
    assert_eq!(r.kind(), ArtifactKind::Source);
    assert_eq!(r.feature_count(), 1);
    assert_eq!(r.bbox(), Bbox::new(0.0, 0.0, 10.0, 10.0));
    let geom = r.section(SectionKind::GeometryPayload).unwrap();
    let back = decode_geometry_payload(&geom).unwrap();
    assert_eq!(back.len(), 1);
}

#[test]
fn artifact_deterministic() {
    let a = build_simple_artifact();
    let b = build_simple_artifact();
    assert_eq!(a, b);
    assert_eq!(compute_content_hash(&a).0, compute_content_hash(&b).0);
}

#[test]
fn layer_artifact_with_source_ref() {
    let mut w = ArtifactWriter::new(ArtifactKind::Layer);
    w.add_class_assignment(&[(1u32, 0u16), (2, 1)])
        .add_style_refs(&["a".to_owned(), "b".to_owned()])
        .set_bbox(Bbox::new(0.0, 0.0, 1.0, 1.0))
        .set_feature_count(2)
        .set_source_ref(SourceRef {
            collection: "bygning".into(),
            band: "hi".into(),
            cell_x: 3,
            cell_y: 4,
            content_hash: ContentHash([7u8; 32]),
        });
    let bytes = w.finish().unwrap();
    let r = ArtifactReader::open(bytes).unwrap();
    assert_eq!(r.kind(), ArtifactKind::Layer);
    let s = r.source_ref().unwrap();
    assert_eq!(s.collection, "bygning");
    assert_eq!(s.band, "hi");
    assert_eq!(s.cell_x, 3);
    assert_eq!(s.cell_y, 4);
    assert_eq!(s.content_hash.0, [7u8; 32]);
    let ca = r.section(SectionKind::ClassAssignment).unwrap();
    assert_eq!(decode_class_assignment(&ca).unwrap(), vec![(1u32, 0u16), (2, 1)]);
    let sr = r.section(SectionKind::StyleRefs).unwrap();
    assert_eq!(decode_style_refs(&sr).unwrap(), vec!["a".to_owned(), "b".to_owned()]);
}

#[test]
fn rejects_truncated_at_every_boundary() {
    let bytes = build_simple_artifact();
    // header truncations
    for cut in 0..=15 {
        let r = ArtifactReader::open(bytes.slice(..cut.min(bytes.len())));
        assert!(r.is_err(), "expected error at cut {cut}");
    }
    // footer / trailer truncations: drop tail bytes one at a time up to 16
    for cut in 1..=16 {
        let n = bytes.len() - cut;
        let r = ArtifactReader::open(bytes.slice(..n));
        assert!(r.is_err(), "expected error at tail-cut {cut}");
    }
    // section payload truncation: cut somewhere in the middle
    let mid = bytes.len() / 2;
    let r = ArtifactReader::open(bytes.slice(..mid));
    assert!(r.is_err());
}

#[test]
fn rejects_bad_magic() {
    let mut buf = vec![0u8; 32];
    buf[..8].copy_from_slice(b"NOTMARS!");
    let r = ArtifactReader::open(Bytes::from(buf));
    assert!(matches!(r, Err(ArtifactError::BadMagic)));
}

#[test]
fn rejects_unsupported_version() {
    let mut buf = build_simple_artifact().to_vec();
    let bogus: u32 = FORMAT_VERSION + 1;
    buf[8..12].copy_from_slice(&bogus.to_le_bytes());
    // need a fresh trailing magic (it is already there); just open
    let r = ArtifactReader::open(Bytes::from(buf));
    assert!(matches!(r, Err(ArtifactError::UnsupportedVersion(_))));
}

#[test]
fn writer_rejects_duplicate_section_kinds() {
    let payload = encode_geometry_payload(&[]).unwrap();
    let mut w = ArtifactWriter::new(ArtifactKind::Source);
    w.add_section(SectionKind::GeometryPayload, payload.clone())
        .add_section(SectionKind::GeometryPayload, payload)
        .set_bbox(Bbox::new(0.0, 0.0, 1.0, 1.0))
        .set_feature_count(0);
    let err = w.finish().unwrap_err();
    assert!(matches!(err, ArtifactError::DuplicateSection(_)), "got {err:?}");
}

// new section kinds are additive: a reader built today must open an artifact
// that carries a section kind it has never heard of and surface the known
// sections unchanged. additive section kinds therefore do not require a
// FORMAT_VERSION bump.
#[test]
fn reader_tolerates_unknown_section_kind() {
    let features = vec![FeatureGeom {
        user_id: 1,
        bbox: [0.0, 0.0, 1.0, 1.0],
        geom: GeomKind::Point([0.0, 0.0]),
    }];
    const UNKNOWN_KIND: u16 = 0xFF;
    let mut w = ArtifactWriter::new(ArtifactKind::Source);
    w.add_geometry_payload(features)
        .add_raw_section(UNKNOWN_KIND, Bytes::from_static(b"future-payload"))
        .set_bbox(Bbox::new(0.0, 0.0, 1.0, 1.0))
        .set_feature_count(1);
    let bytes = w.finish().unwrap();

    let r = ArtifactReader::open(bytes).unwrap();
    assert_eq!(r.feature_count(), 1);
    let geom = r.section(SectionKind::GeometryPayload).unwrap();
    let back = decode_geometry_payload(&geom).unwrap();
    assert_eq!(back.len(), 1);
}

#[test]
fn rejects_compressed_section_flag() {
    // synthesize an artifact whose lone section header has FLAG_COMPRESSED set,
    // by patching the writer's output.
    let mut buf = build_simple_artifact().to_vec();
    // first section header lives just after the 16-byte file header
    let hdr_off = 16;
    // flags is bytes [hdr_off+2 .. hdr_off+4]
    buf[hdr_off + 2] = 0x01;
    let r = ArtifactReader::open(Bytes::from(buf)).unwrap();
    let err = r.section(SectionKind::GeometryPayload).unwrap_err();
    assert!(matches!(err, ArtifactError::CompressedNotSupported));
}

#[test]
fn magic_constant_matches_spec() {
    assert_eq!(MAGIC, b"MARS\0\0\0\0");
}

#[test]
fn writer_requires_bbox() {
    let mut w = ArtifactWriter::new(ArtifactKind::Source);
    w.set_feature_count(0);
    assert!(matches!(w.finish(), Err(ArtifactError::InvalidWriterState(_))));
}

#[test]
fn writer_rejects_source_ref_on_source_kind() {
    let mut w = ArtifactWriter::new(ArtifactKind::Source);
    w.set_bbox(Bbox::new(0.0, 0.0, 1.0, 1.0)).set_source_ref(SourceRef {
        collection: "c".into(),
        band: "b".into(),
        cell_x: 0,
        cell_y: 0,
        content_hash: ContentHash([0u8; 32]),
    });
    assert!(matches!(w.finish(), Err(ArtifactError::InvalidWriterState(_))));
}

#[test]
fn writer_validates_feature_count_against_payload() {
    let features = vec![FeatureGeom {
        user_id: 1,
        bbox: [0.0; 4],
        geom: GeomKind::Point([0.0, 0.0]),
    }];
    let mut w = ArtifactWriter::new(ArtifactKind::Source);
    w.add_geometry_payload(features)
        .set_bbox(Bbox::new(0.0, 0.0, 1.0, 1.0))
        .set_feature_count(99);
    assert!(matches!(w.finish(), Err(ArtifactError::InvalidWriterState(_))));
}

#[test]
fn writer_derives_feature_count_from_staged_payload() {
    let features = vec![
        FeatureGeom {
            user_id: 1,
            bbox: [0.0; 4],
            geom: GeomKind::Point([0.0, 0.0]),
        },
        FeatureGeom {
            user_id: 2,
            bbox: [0.0; 4],
            geom: GeomKind::Point([1.0, 1.0]),
        },
    ];
    let mut w = ArtifactWriter::new(ArtifactKind::Source);
    w.add_geometry_payload(features).set_bbox(Bbox::new(0.0, 0.0, 1.0, 1.0));
    let bytes = w.finish().unwrap();
    let reader = ArtifactReader::open(bytes).unwrap();
    assert_eq!(reader.feature_count(), 2);
}

#[test]
fn writer_rejects_geometry_without_feature_count() {
    // raw geometry section bypasses the staging path; feature_count must
    // then be set explicitly or the footer would silently say zero.
    let mut w = ArtifactWriter::new(ArtifactKind::Source);
    w.add_section(SectionKind::GeometryPayload, Bytes::from_static(&[0u8; 4]))
        .set_bbox(Bbox::new(0.0, 0.0, 1.0, 1.0));
    assert!(matches!(w.finish(), Err(ArtifactError::InvalidWriterState(_))));
}
