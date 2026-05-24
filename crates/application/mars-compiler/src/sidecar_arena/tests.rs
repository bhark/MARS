#![allow(clippy::unwrap_used)]

use super::*;
use mars_types::{FeatureId, FeatureIdKind};

#[test]
fn round_trip_preserves_order_and_count_i64() {
    let mut w = SidecarArenaWriter::new(std::env::temp_dir().as_path(), FeatureIdKind::I64).unwrap();
    for i in 0..1000i64 {
        w.push(&FeatureId::I64(i), HilbertKey::new((i as u64) * 3 + 7)).unwrap();
    }
    let a = w.finish().unwrap();
    assert_eq!(a.len(), 1000);
    let v = a.drain_into_vec().unwrap();
    assert_eq!(v.len(), 1000);
    for (i, (id, k)) in v.iter().enumerate() {
        assert_eq!(*id, FeatureId::I64(i as i64));
        assert_eq!(k.get(), (i as u64) * 3 + 7);
    }
}

#[test]
fn empty_arena_round_trips() {
    let w = SidecarArenaWriter::new(std::env::temp_dir().as_path(), FeatureIdKind::I64).unwrap();
    let a = w.finish().unwrap();
    assert!(a.is_empty());
    let v = a.drain_into_vec().unwrap();
    assert!(v.is_empty());
}

#[test]
fn round_trip_uuid_kind() {
    let mut w = SidecarArenaWriter::new(std::env::temp_dir().as_path(), FeatureIdKind::Uuid).unwrap();
    let u1 = uuid::Uuid::parse_str("11111111-1111-1111-1111-111111111111").unwrap();
    let u2 = uuid::Uuid::parse_str("22222222-2222-2222-2222-222222222222").unwrap();
    w.push(&FeatureId::Uuid(u1), HilbertKey::new(10)).unwrap();
    w.push(&FeatureId::Uuid(u2), HilbertKey::new(20)).unwrap();
    let a = w.finish().unwrap();
    let v = a.drain_into_vec().unwrap();
    assert_eq!(v.len(), 2);
    assert_eq!(v[0], (FeatureId::Uuid(u1), HilbertKey::new(10)));
    assert_eq!(v[1], (FeatureId::Uuid(u2), HilbertKey::new(20)));
}

#[test]
fn round_trip_string_kind() {
    let mut w = SidecarArenaWriter::new(std::env::temp_dir().as_path(), FeatureIdKind::String).unwrap();
    w.push(&FeatureId::String("hello".into()), HilbertKey::new(1)).unwrap();
    w.push(&FeatureId::String("world".into()), HilbertKey::new(2)).unwrap();
    w.push(&FeatureId::String("".into()), HilbertKey::new(3)).unwrap();
    let a = w.finish().unwrap();
    let v = a.drain_into_vec().unwrap();
    assert_eq!(v.len(), 3);
    assert_eq!(v[0], (FeatureId::String("hello".into()), HilbertKey::new(1)));
    assert_eq!(v[1], (FeatureId::String("world".into()), HilbertKey::new(2)));
    assert_eq!(v[2], (FeatureId::String("".into()), HilbertKey::new(3)));
}

#[test]
fn drop_cleans_scratch() {
    let path;
    {
        let w = SidecarArenaWriter::new(std::env::temp_dir().as_path(), FeatureIdKind::I64).unwrap();
        path = w.path.clone();
        assert!(path.exists());
        let _a = w.finish().unwrap();
        assert!(path.exists());
        // arena drop releases the last Arc<TempDir>.
    }
    assert!(!path.exists());
}
