use mars_types::{FeatureId, FeatureIdKind};

use super::{FeatureIdsReader, encode_feature_ids};

#[test]
fn i64_roundtrip() {
    let ids = vec![
        FeatureId::I64(0),
        FeatureId::I64(1),
        FeatureId::I64(-7),
        FeatureId::I64(i64::MAX),
        FeatureId::I64(i64::MIN),
    ];
    let bytes = encode_feature_ids(FeatureIdKind::I64, &ids).unwrap();
    let r = FeatureIdsReader::open(&bytes).unwrap();
    assert_eq!(r.kind(), FeatureIdKind::I64);
    assert_eq!(r.len(), ids.len() as u32);
    for (i, want) in ids.iter().enumerate() {
        assert_eq!(&r.feature_id_at(i as u32).unwrap(), want);
    }
}

#[test]
fn uuid_roundtrip() {
    let ids = vec![
        FeatureId::Uuid(uuid::Uuid::nil()),
        FeatureId::Uuid(uuid::Uuid::from_u128(0x0123_4567_89ab_cdef_fedc_ba98_7654_3210)),
        FeatureId::Uuid(uuid::Uuid::max()),
    ];
    let bytes = encode_feature_ids(FeatureIdKind::Uuid, &ids).unwrap();
    let r = FeatureIdsReader::open(&bytes).unwrap();
    assert_eq!(r.kind(), FeatureIdKind::Uuid);
    assert_eq!(r.len(), ids.len() as u32);
    for (i, want) in ids.iter().enumerate() {
        assert_eq!(&r.feature_id_at(i as u32).unwrap(), want);
    }
}

#[test]
fn string_roundtrip() {
    let ids = vec![
        FeatureId::String("alpha".to_owned()),
        // empty string is a valid id: encodes as zero-length slot in the blob.
        FeatureId::String(String::new()),
        FeatureId::String("hej-æøå".to_owned()),
        FeatureId::String("z".to_owned()),
    ];
    let bytes = encode_feature_ids(FeatureIdKind::String, &ids).unwrap();
    let r = FeatureIdsReader::open(&bytes).unwrap();
    assert_eq!(r.kind(), FeatureIdKind::String);
    assert_eq!(r.len(), ids.len() as u32);
    for (i, want) in ids.iter().enumerate() {
        assert_eq!(&r.feature_id_at(i as u32).unwrap(), want);
    }
}

#[test]
fn empty_section_roundtrip_per_kind() {
    for kind in [FeatureIdKind::I64, FeatureIdKind::Uuid, FeatureIdKind::String] {
        let bytes = encode_feature_ids(kind, &[]).unwrap();
        let r = FeatureIdsReader::open(&bytes).unwrap();
        assert_eq!(r.kind(), kind);
        assert!(r.is_empty());
        assert_eq!(r.len(), 0);
        assert!(r.feature_id_at(0).is_err());
    }
}

#[test]
fn encode_rejects_id_kind_mismatch() {
    let ids = vec![FeatureId::I64(1)];
    let err = encode_feature_ids(FeatureIdKind::Uuid, &ids).unwrap_err();
    assert!(matches!(err, crate::ArtifactError::Malformed(_)));
}

#[test]
fn open_rejects_bad_magic() {
    let mut bytes = encode_feature_ids(FeatureIdKind::I64, &[FeatureId::I64(0)])
        .unwrap()
        .to_vec();
    bytes[0] = b'X';
    let err = FeatureIdsReader::open(&bytes).unwrap_err();
    assert!(matches!(err, crate::ArtifactError::Malformed(_)));
}

#[test]
fn open_rejects_wrong_version() {
    let mut bytes = encode_feature_ids(FeatureIdKind::I64, &[FeatureId::I64(0)])
        .unwrap()
        .to_vec();
    bytes[4] = 99;
    let err = FeatureIdsReader::open(&bytes).unwrap_err();
    assert!(matches!(err, crate::ArtifactError::Malformed(_)));
}

#[test]
fn open_rejects_truncated() {
    let bytes = encode_feature_ids(FeatureIdKind::I64, &[FeatureId::I64(1)]).unwrap();
    let err = FeatureIdsReader::open(&bytes[..super::HEADER_LEN - 1]).unwrap_err();
    assert!(matches!(err, crate::ArtifactError::Truncated));
}

#[test]
fn open_rejects_body_length_mismatch() {
    let bytes = encode_feature_ids(FeatureIdKind::I64, &[FeatureId::I64(1), FeatureId::I64(2)]).unwrap();
    // chop a trailing byte to break the i64 stride.
    let err = FeatureIdsReader::open(&bytes[..bytes.len() - 1]).unwrap_err();
    assert!(matches!(err, crate::ArtifactError::Malformed(_)));
}
