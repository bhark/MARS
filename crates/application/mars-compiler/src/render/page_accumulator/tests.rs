#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use mars_artifact::{FeatureGeom, GeomKind};
use mars_source::AttrValue;
use mars_types::{DimensionName, DimensionTuple, DimensionValue, FeatureId, HilbertKey, PageId};

use super::PageAccumulator;
use crate::memory_governor::MemoryGovernor;
use crate::render::KeyedRow;

fn ungoverned() -> MemoryGovernor {
    MemoryGovernor::new(u64::MAX)
}

fn row(seed: u64) -> KeyedRow {
    KeyedRow {
        feature: FeatureGeom {
            user_id: seed,
            bbox: [0.0, 0.0, 1.0, 1.0],
            geom: GeomKind::Point((0.0, 0.0)),
        },
        feature_id: FeatureId::I64(seed as i64),
        attrs: Arc::new(vec![("name".into(), AttrValue::String(format!("r-{seed}")))]),
        geom_bytes_estimate: 32,
        key: HilbertKey::new(seed),
        row_fingerprint: seed,
    }
}

fn dt_hour(ms: i64) -> DimensionTuple {
    DimensionTuple::from_pairs([(DimensionName::Time, DimensionValue::Instant(ms))]).unwrap()
}

#[test]
fn two_buckets_keep_separate_slots_under_one_route() {
    // a single (lvl, page_id) route with two rows pushed under two
    // different dim_tuples must surface both slots at flush time.
    let mut acc = PageAccumulator::new();
    let gov = ungoverned();
    let pid = PageId::new(0);
    acc.set_expected(0, pid, 2);
    let a = dt_hour(1_700_000_000_000);
    let b = dt_hour(1_700_003_600_000);
    acc.push(0, &a, pid, Some(row(1)), None, 64, &gov);
    assert!(!acc.record_arrival(0, pid));
    acc.push(0, &b, pid, Some(row(2)), None, 64, &gov);
    assert!(acc.record_arrival(0, pid));

    let mut dims = acc.take_seen_dims(0, pid);
    dims.sort();
    let (ka, _) = acc.take(0, &a, pid);
    let (kb, _) = acc.take(0, &b, pid);
    assert_eq!(dims.len(), 2);
    assert_eq!(ka.len(), 1);
    assert_eq!(kb.len(), 1);
    assert_eq!(ka[0].feature.user_id, 1);
    assert_eq!(kb[0].feature.user_id, 2);
}

#[test]
fn dimension_free_collapses_to_one_slot_per_route() {
    // empty dim_tuple is the byte-identity case: a route with N rows
    // pushed under DimensionTuple::empty() yields one slot carrying all
    // N rows. mirrors the pre-A2 single-slot-per-route layout.
    let mut acc = PageAccumulator::new();
    let gov = ungoverned();
    let pid = PageId::new(7);
    let empty = DimensionTuple::empty();
    acc.set_expected(0, pid, 3);
    acc.push(0, &empty, pid, Some(row(10)), None, 64, &gov);
    assert!(!acc.record_arrival(0, pid));
    acc.push(0, &empty, pid, Some(row(11)), None, 64, &gov);
    assert!(!acc.record_arrival(0, pid));
    acc.push(0, &empty, pid, Some(row(12)), None, 64, &gov);
    assert!(acc.record_arrival(0, pid));

    let dims = acc.take_seen_dims(0, pid);
    assert_eq!(dims.len(), 1);
    assert!(dims[0].is_empty());
    let (kept, _) = acc.take(0, &empty, pid);
    assert_eq!(kept.len(), 3);
}
