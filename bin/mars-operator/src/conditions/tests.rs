#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

fn cond_with_ts(type_: &str, status: &str, ts: &str) -> Condition {
    Condition {
        type_: type_.into(),
        status: status.into(),
        reason: "r".into(),
        message: "m".into(),
        last_transition_time: ts.into(),
        observed_generation: None,
    }
}

#[test]
fn now_rfc3339_is_well_formed_utc() {
    let s = now_rfc3339();
    // YYYY-MM-DDTHH:MM:SSZ
    assert_eq!(s.len(), 20);
    assert!(s.ends_with('Z'));
    assert_eq!(s.chars().nth(10), Some('T'));
}

#[test]
fn condition_true_emits_status_true() {
    let c = condition("Foo", true, "Reason", "msg");
    assert_eq!(c.status, "True");
    assert_eq!(c.reason, "Reason");
    assert_eq!(c.type_, "Foo");
}

#[test]
fn condition_false_emits_status_false() {
    let c = condition("Foo", false, "Reason", "msg");
    assert_eq!(c.status, "False");
}

#[test]
fn raw_condition_preserves_unknown() {
    let c = raw_condition("Foo", "Unknown", "Skipped", "msg");
    assert_eq!(c.status, "Unknown");
}

#[test]
fn merge_keeps_timestamp_when_status_unchanged() {
    let prev = vec![cond_with_ts("Foo", "True", "2024-01-01T00:00:00Z")];
    let next = vec![cond_with_ts("Foo", "True", "2030-12-31T23:59:59Z")];
    let merged = merge_conditions(&prev, next);
    assert_eq!(merged[0].last_transition_time, "2024-01-01T00:00:00Z");
}

#[test]
fn merge_bumps_timestamp_on_status_flip() {
    let prev = vec![cond_with_ts("Foo", "True", "2024-01-01T00:00:00Z")];
    let next = vec![cond_with_ts("Foo", "False", "2030-12-31T23:59:59Z")];
    let merged = merge_conditions(&prev, next);
    assert_eq!(merged[0].last_transition_time, "2030-12-31T23:59:59Z");
}

#[test]
fn merge_uses_next_timestamp_when_prev_has_no_match() {
    let prev: Vec<Condition> = vec![];
    let next = vec![cond_with_ts("Foo", "True", "2030-12-31T23:59:59Z")];
    let merged = merge_conditions(&prev, next);
    assert_eq!(merged[0].last_transition_time, "2030-12-31T23:59:59Z");
}

#[test]
fn stamp_observed_generation_sets_all_conditions() {
    let mut conds = vec![
        cond_with_ts("A", "True", "2020-01-01T00:00:00Z"),
        cond_with_ts("B", "False", "2021-01-01T00:00:00Z"),
    ];
    stamp_observed_generation(&mut conds, 42);
    assert_eq!(conds[0].observed_generation, Some(42));
    assert_eq!(conds[1].observed_generation, Some(42));
}

#[test]
fn merge_handles_multiple_conditions_independently() {
    let prev = vec![
        cond_with_ts("A", "True", "2020-01-01T00:00:00Z"),
        cond_with_ts("B", "False", "2021-01-01T00:00:00Z"),
    ];
    let next = vec![
        cond_with_ts("A", "True", "2030-01-01T00:00:00Z"), // unchanged - keep prev
        cond_with_ts("B", "True", "2030-01-01T00:00:00Z"), // flipped - use next
        cond_with_ts("C", "True", "2030-01-01T00:00:00Z"), // new - use next
    ];
    let merged = merge_conditions(&prev, next);
    assert_eq!(merged[0].last_transition_time, "2020-01-01T00:00:00Z");
    assert_eq!(merged[1].last_transition_time, "2030-01-01T00:00:00Z");
    assert_eq!(merged[2].last_transition_time, "2030-01-01T00:00:00Z");
}
