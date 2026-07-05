#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use mars_types::{Bbox, CrsCode};

fn binding_id(s: &str) -> BindingId {
    BindingId::try_new(s).unwrap()
}

fn meta(id: &str, cycles: u32, last: Option<SystemTime>) -> BindingMetadata {
    BindingMetadata {
        binding_id: binding_id(id),
        source_table: id.into(),
        native_crs: CrsCode::new("EPSG:25832"),
        feature_count_total: 0,
        combined_bbox: Bbox::new(0.0, 0.0, 1.0, 1.0),
        levels: vec![],
        page_membership_sidecar: None,
        cycles_since_reconcile: cycles,
        last_reconcile_at: last,
        attribute_schemas: Vec::new(),
        feature_id_kind: mars_types::FeatureIdKind::I64,
    }
}

fn plan(id: &str, snapshot_only: bool) -> BindingPlan {
    BindingPlan {
        binding_id: binding_id(id),
        source_id: mars_config::SourceId::new("default"),
        source_table: id.into(),
        geometry_field: "geom".into(),
        id_field: Some("id".into()),
        attributes: vec![],
        filter: None,
        native_crs: CrsCode::new("EPSG:25832"),
        levels: vec![crate::plan::LevelPlan {
            level: mars_types::DecimationLevel::new(0),
            vertex_tolerance_m: 0.0,
            geometry_min_size_m: 0.0,
            label_min_priority: 0,
        }],
        page_size_target_bytes: 1,
        sidecar_size_warn_bytes: 1,
        reconcile_every_cycles: 1,
        simplifier: mars_config::SimplifierKind::Naive,
        missing_page_policy: mars_config::MissingPagePolicy::Truncate,
        dsn: None,
        dimensions: vec![],
        feature_id_kind: mars_types::FeatureIdKind::I64,
        snapshot_only,
    }
}

#[test]
fn collect_due_skips_snapshot_only_bindings() {
    // both bindings have cadence 1 (due immediately), but the snapshot-only
    // one (postgis sql:) must never enter the due set: it has no change feed
    // to reconcile and no publication membership to probe.
    let mut counters: HashMap<BindingId, u32> = HashMap::new();
    let bindings = vec![plan("roads", false), plan("sql_derived", true)];
    let due = collect_due(&mut counters, &bindings, &[], None, SystemTime::UNIX_EPOCH);
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].binding_id.as_str(), "roads");
    // the snapshot-only binding never even acquired a cadence counter.
    assert!(!counters.contains_key(&binding_id("sql_derived")));
}

#[test]
fn hydrates_counter_from_prior_on_first_observation() {
    // simulates a leader handover: in-memory map empty, prior carries 23.
    let mut counters: HashMap<BindingId, u32> = HashMap::new();
    let prior = meta("roads", 23, None);
    // cadence 24, counter seeds to 23, +1 -> 24, due fires.
    assert!(step_counter(
        &mut counters,
        &binding_id("roads"),
        24,
        Some(&prior),
        None,
        SystemTime::UNIX_EPOCH,
    ));
    // counter reset to 0 after hit.
    assert_eq!(counters[&binding_id("roads")], 0);
}

#[test]
fn fresh_counter_with_no_prior_starts_at_one() {
    let mut counters: HashMap<BindingId, u32> = HashMap::new();
    // never reconciled, no prior. cadence 24, counter +1 -> 1, not due.
    assert!(!step_counter(
        &mut counters,
        &binding_id("roads"),
        24,
        None,
        None,
        SystemTime::UNIX_EPOCH,
    ));
    assert_eq!(counters[&binding_id("roads")], 1);
}

#[test]
fn wall_clock_floor_forces_due_when_last_reconcile_is_stale() {
    let mut counters: HashMap<BindingId, u32> = HashMap::new();
    let stale = SystemTime::UNIX_EPOCH;
    let now = stale + Duration::from_secs(7200); // 2h elapsed
    let prior = meta("roads", 0, Some(stale));
    // counter would say "not due" (1 < 24), wall-clock floor of 1h fires.
    assert!(step_counter(
        &mut counters,
        &binding_id("roads"),
        24,
        Some(&prior),
        Some(Duration::from_secs(3600)),
        now,
    ));
    assert_eq!(counters[&binding_id("roads")], 0);
}

#[test]
fn wall_clock_floor_quiet_when_within_max_age() {
    let mut counters: HashMap<BindingId, u32> = HashMap::new();
    let stale = SystemTime::UNIX_EPOCH;
    let now = stale + Duration::from_secs(60);
    let prior = meta("roads", 0, Some(stale));
    assert!(!step_counter(
        &mut counters,
        &binding_id("roads"),
        24,
        Some(&prior),
        Some(Duration::from_secs(3600)),
        now,
    ));
    assert_eq!(counters[&binding_id("roads")], 1);
}

#[test]
fn never_reconciled_binding_does_not_trigger_wall_clock_floor() {
    // last_reconcile_at = None: defer to counter, never force by age.
    let mut counters: HashMap<BindingId, u32> = HashMap::new();
    let prior = meta("roads", 5, None);
    assert!(!step_counter(
        &mut counters,
        &binding_id("roads"),
        24,
        Some(&prior),
        Some(Duration::from_secs(1)),
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000),
    ));
    assert_eq!(counters[&binding_id("roads")], 6);
}
