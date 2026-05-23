use proptest::prelude::*;

use crate::{decode_computed_fill, encode_computed_fill};

#[test]
fn computed_fill_roundtrip() {
    let items: Vec<(u32, [u8; 4])> = vec![
        (0, [0x00, 0x00, 0xff, 0xff]),
        (5, [0xff, 0x00, 0x00, 0xff]),
        (42, [0x12, 0x34, 0x56, 0x78]),
    ];
    let bytes = encode_computed_fill(&items).unwrap();
    // 4-byte count prefix + 8 bytes per entry
    assert_eq!(bytes.len(), 4 + items.len() * 8);
    let back = decode_computed_fill(&bytes).unwrap();
    assert_eq!(items, back);
}

#[test]
fn computed_fill_rejects_duplicate_and_descending() {
    let dup = vec![(1u32, [0; 4]), (1, [0; 4])];
    assert!(encode_computed_fill(&dup).is_err());
    let desc = vec![(5u32, [0; 4]), (3, [0; 4])];
    assert!(encode_computed_fill(&desc).is_err());
}

proptest! {
    #[test]
    fn computed_fill_roundtrip_proptest(items in proptest::collection::vec((any::<u32>(), any::<[u8; 4]>()), 0..32)) {
        // de-dup and sort to honor codec invariants
        let mut by_slot: std::collections::BTreeMap<u32, [u8; 4]> = std::collections::BTreeMap::new();
        for (s, rgba) in items {
            by_slot.insert(s, rgba);
        }
        let items: Vec<(u32, [u8; 4])> = by_slot.into_iter().collect();
        let bytes = encode_computed_fill(&items).unwrap();
        let back = decode_computed_fill(&bytes).unwrap();
        prop_assert_eq!(items, back);
    }
}
