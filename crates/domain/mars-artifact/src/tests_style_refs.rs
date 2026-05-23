use crate::{ArtifactError, decode_style_refs};

#[test]
fn style_refs_roundtrip() {
    let refs = vec!["bygning_normal".to_owned(), "vejmidte_motorvej".to_owned()];
    let bytes = crate::encode_style_refs(&refs);
    let back = decode_style_refs(&bytes).unwrap();
    assert_eq!(refs, back);
}

#[test]
fn style_refs_rejects_huge_count() {
    // declare u32::MAX entries in a 4-byte buffer; must not OOM
    let mut buf = Vec::new();
    buf.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(decode_style_refs(&buf), Err(ArtifactError::Truncated)));
}
