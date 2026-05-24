#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use mars_types::{FeatureId, FeatureIdKind};

fn i64_entries(n: u64) -> Vec<(FeatureId, HilbertKey)> {
    (0..n)
        .map(|i| {
            (
                FeatureId::I64((i * 31 + 7) as i64),
                HilbertKey::new(i.wrapping_mul(0x9E37_79B9_7F4A_7C15)),
            )
        })
        .collect()
}

#[test]
fn roundtrip_small_i64() {
    let mut e = vec![
        (FeatureId::I64(3), HilbertKey::new(30)),
        (FeatureId::I64(1), HilbertKey::new(10)),
        (FeatureId::I64(2), HilbertKey::new(20)),
    ];
    let bytes = encode_sidecar(&mut e, FeatureIdKind::I64).unwrap();
    let reader = SidecarReader::open(&bytes).unwrap();
    assert_eq!(reader.len(), 3);
    assert_eq!(reader.kind(), FeatureIdKind::I64);
    assert_eq!(
        reader.lookup_all(&FeatureId::I64(1)).collect::<Vec<_>>(),
        vec![HilbertKey::new(10)]
    );
    assert_eq!(
        reader.lookup_all(&FeatureId::I64(2)).collect::<Vec<_>>(),
        vec![HilbertKey::new(20)]
    );
    assert_eq!(
        reader.lookup_all(&FeatureId::I64(3)).collect::<Vec<_>>(),
        vec![HilbertKey::new(30)]
    );
    assert!(reader.lookup_all(&FeatureId::I64(0)).next().is_none());
    assert!(reader.lookup_all(&FeatureId::I64(99)).next().is_none());
}

#[test]
fn lookup_all_returns_every_key_for_repeated_id() {
    let mut e = vec![
        (FeatureId::I64(5), HilbertKey::new(50)),
        (FeatureId::I64(5), HilbertKey::new(20)),
        (FeatureId::I64(5), HilbertKey::new(30)),
        (FeatureId::I64(1), HilbertKey::new(1)),
    ];
    let bytes = encode_sidecar(&mut e, FeatureIdKind::I64).unwrap();
    let reader = SidecarReader::open(&bytes).unwrap();
    assert_eq!(
        reader.lookup_all(&FeatureId::I64(5)).collect::<Vec<_>>(),
        vec![HilbertKey::new(20), HilbertKey::new(30), HilbertKey::new(50)]
    );
    assert_eq!(
        reader.lookup_all(&FeatureId::I64(1)).collect::<Vec<_>>(),
        vec![HilbertKey::new(1)]
    );
}

#[test]
fn roundtrip_10k_random_lookups_i64() {
    let mut e = i64_entries(10_000);
    let oracle: std::collections::HashMap<i64, HilbertKey> = e.iter().map(|(id, k)| (matches_i64(id), *k)).collect();
    let bytes = encode_sidecar(&mut e, FeatureIdKind::I64).unwrap();
    let reader = SidecarReader::open(&bytes).unwrap();
    assert_eq!(reader.len(), 10_000);
    let mut state = 1u64;
    for _ in 0..100 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let i = (state >> 32) % 10_000;
        let id = FeatureId::I64((i * 31 + 7) as i64);
        let got: Vec<_> = reader.lookup_all(&id).collect();
        assert_eq!(got, vec![*oracle.get(&matches_i64(&id)).unwrap()], "mismatch at {id:?}");
    }
    assert!(reader.lookup_all(&FeatureId::I64(8)).next().is_none());
}

fn matches_i64(id: &FeatureId) -> i64 {
    match id {
        FeatureId::I64(v) => *v,
        _ => panic!("expected i64"),
    }
}

#[test]
fn empty_sidecar_roundtrips_each_kind() {
    for kind in [FeatureIdKind::I64, FeatureIdKind::Uuid, FeatureIdKind::String] {
        let mut e: Vec<(FeatureId, HilbertKey)> = vec![];
        let bytes = encode_sidecar(&mut e, kind).unwrap();
        let reader = SidecarReader::open(&bytes).unwrap();
        assert!(reader.is_empty());
        assert_eq!(reader.kind(), kind);
    }
}

#[test]
fn duplicate_ids_are_legal() {
    let mut e = vec![
        (FeatureId::I64(5), HilbertKey::new(1)),
        (FeatureId::I64(5), HilbertKey::new(2)),
    ];
    let bytes = encode_sidecar(&mut e, FeatureIdKind::I64).unwrap();
    let reader = SidecarReader::open(&bytes).unwrap();
    assert_eq!(
        reader.lookup_all(&FeatureId::I64(5)).collect::<Vec<_>>(),
        vec![HilbertKey::new(1), HilbertKey::new(2)]
    );
}

#[test]
fn rejects_bad_magic() {
    let mut e = vec![(FeatureId::I64(1), HilbertKey::new(2))];
    let bytes = encode_sidecar(&mut e, FeatureIdKind::I64).unwrap();
    let mut munged = bytes.to_vec();
    munged[0] ^= 0xff;
    assert!(matches!(SidecarReader::open(&munged), Err(SidecarError::BadHeader)));
}

#[test]
fn rejects_truncated_buffer() {
    let mut e = vec![
        (FeatureId::I64(1), HilbertKey::new(2)),
        (FeatureId::I64(3), HilbertKey::new(4)),
        (FeatureId::I64(5), HilbertKey::new(6)),
    ];
    let bytes = encode_sidecar(&mut e, FeatureIdKind::I64).unwrap();
    for cut in 0..bytes.len() {
        let truncated = &bytes[..cut];
        assert!(SidecarReader::open(truncated).is_err(), "should reject cut={cut}");
    }
}

#[test]
fn rejects_v1_blob() {
    // v1 had version=1; the new reader must reject it cleanly. accepts either
    // BadHeader (version mismatch) or Truncated (v1 layout is smaller than v2 header).
    let mut buf = Vec::new();
    buf.extend_from_slice(&MAGIC.to_le_bytes());
    buf.extend_from_slice(&1u32.to_le_bytes()); // v1
    buf.extend_from_slice(&0u64.to_le_bytes());
    assert!(SidecarReader::open(&buf).is_err());
}

#[test]
fn iter_yields_all_pairs_in_sort_order() {
    let mut e = vec![
        (FeatureId::I64(5), HilbertKey::new(50)),
        (FeatureId::I64(1), HilbertKey::new(10)),
        (FeatureId::I64(3), HilbertKey::new(30)),
    ];
    let bytes = encode_sidecar(&mut e, FeatureIdKind::I64).unwrap();
    let reader = SidecarReader::open(&bytes).unwrap();
    let pairs: Vec<(FeatureId, HilbertKey)> = reader.iter().collect();
    assert_eq!(
        pairs,
        vec![
            (FeatureId::I64(1), HilbertKey::new(10)),
            (FeatureId::I64(3), HilbertKey::new(30)),
            (FeatureId::I64(5), HilbertKey::new(50)),
        ]
    );
}

#[test]
fn feature_ids_in_ranges_filters_by_key() {
    let mut e = vec![
        (FeatureId::I64(10), HilbertKey::new(100)),
        (FeatureId::I64(20), HilbertKey::new(200)),
        (FeatureId::I64(30), HilbertKey::new(300)),
        (FeatureId::I64(40), HilbertKey::new(400)),
        (FeatureId::I64(50), HilbertKey::new(500)),
    ];
    let bytes = encode_sidecar(&mut e, FeatureIdKind::I64).unwrap();
    let reader = SidecarReader::open(&bytes).unwrap();
    let ranges = vec![
        (HilbertKey::new(150), HilbertKey::new(250)),
        (HilbertKey::new(350), HilbertKey::new(500)),
    ];
    let ids = reader.feature_ids_in_ranges(&ranges);
    assert_eq!(ids, vec![FeatureId::I64(20), FeatureId::I64(40), FeatureId::I64(50)]);
    let empty = reader.feature_ids_in_ranges(&[]);
    assert!(empty.is_empty());
}

#[test]
fn roundtrip_uuid_kind() {
    let u1 = uuid::Uuid::parse_str("00000000-0000-0000-0000-000000000001").unwrap();
    let u2 = uuid::Uuid::parse_str("00000000-0000-0000-0000-000000000002").unwrap();
    let u3 = uuid::Uuid::parse_str("00000000-0000-0000-0000-000000000003").unwrap();
    let mut e = vec![
        (FeatureId::Uuid(u3), HilbertKey::new(30)),
        (FeatureId::Uuid(u1), HilbertKey::new(10)),
        (FeatureId::Uuid(u2), HilbertKey::new(20)),
    ];
    let bytes = encode_sidecar(&mut e, FeatureIdKind::Uuid).unwrap();
    let reader = SidecarReader::open(&bytes).unwrap();
    assert_eq!(reader.kind(), FeatureIdKind::Uuid);
    assert_eq!(reader.len(), 3);
    let pairs: Vec<_> = reader.iter().collect();
    assert_eq!(
        pairs,
        vec![
            (FeatureId::Uuid(u1), HilbertKey::new(10)),
            (FeatureId::Uuid(u2), HilbertKey::new(20)),
            (FeatureId::Uuid(u3), HilbertKey::new(30)),
        ]
    );
    assert_eq!(
        reader.lookup_all(&FeatureId::Uuid(u2)).collect::<Vec<_>>(),
        vec![HilbertKey::new(20)]
    );
}

#[test]
fn roundtrip_string_kind() {
    let mut e = vec![
        (FeatureId::String("zeta".into()), HilbertKey::new(30)),
        (FeatureId::String("alpha".into()), HilbertKey::new(10)),
        (FeatureId::String("alpha".into()), HilbertKey::new(11)),
        (FeatureId::String("delta".into()), HilbertKey::new(20)),
    ];
    let bytes = encode_sidecar(&mut e, FeatureIdKind::String).unwrap();
    let reader = SidecarReader::open(&bytes).unwrap();
    assert_eq!(reader.kind(), FeatureIdKind::String);
    assert_eq!(reader.len(), 4);
    let pairs: Vec<_> = reader.iter().collect();
    assert_eq!(
        pairs,
        vec![
            (FeatureId::String("alpha".into()), HilbertKey::new(10)),
            (FeatureId::String("alpha".into()), HilbertKey::new(11)),
            (FeatureId::String("delta".into()), HilbertKey::new(20)),
            (FeatureId::String("zeta".into()), HilbertKey::new(30)),
        ]
    );
    assert_eq!(
        reader
            .lookup_all(&FeatureId::String("alpha".into()))
            .collect::<Vec<_>>(),
        vec![HilbertKey::new(10), HilbertKey::new(11)]
    );
    assert!(reader.lookup_all(&FeatureId::String("zzz".into())).next().is_none());
}

#[test]
fn encode_rejects_kind_mismatch() {
    let mut e = vec![(FeatureId::I64(1), HilbertKey::new(1))];
    let err = encode_sidecar(&mut e, FeatureIdKind::Uuid).unwrap_err();
    assert!(matches!(err, SidecarError::KindMismatch { .. }));
}
