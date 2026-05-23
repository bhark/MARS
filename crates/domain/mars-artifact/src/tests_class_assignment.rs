use crate::{ArtifactError, decode_class_assignment};

#[test]
fn class_assignment_roundtrip() {
    let items = vec![(1u32, 0u16), (5, 2), (42, 7)];
    let bytes = crate::encode_class_assignment(&items).unwrap();
    let back = decode_class_assignment(&bytes).unwrap();
    assert_eq!(items, back);
}

#[test]
fn class_assignment_rejects_unsorted() {
    // hand-build: count=2, slots 5,1 (decreasing)
    let mut buf = Vec::new();
    buf.extend_from_slice(&2u32.to_le_bytes());
    buf.extend_from_slice(&5u32.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    assert!(matches!(
        decode_class_assignment(&buf),
        Err(ArtifactError::Malformed(_))
    ));
}

#[test]
fn class_assignment_rejects_duplicate() {
    let mut buf = Vec::new();
    buf.extend_from_slice(&2u32.to_le_bytes());
    buf.extend_from_slice(&5u32.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&5u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    assert!(matches!(
        decode_class_assignment(&buf),
        Err(ArtifactError::Malformed(_))
    ));
}

#[test]
fn class_assignment_rejects_trailing_bytes() {
    let mut buf = crate::encode_class_assignment(&[(1u32, 0u16)]).unwrap().to_vec();
    buf.push(0);
    let err = decode_class_assignment(&buf).unwrap_err();
    assert!(matches!(err, ArtifactError::Malformed(_)));
}
