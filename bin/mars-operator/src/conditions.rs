//! Shared `Condition` primitives: timestamp formatting + condition builders.
//! Used by `status.rs` (MarsService) and `cluster_status.rs`
//! (MarsServiceCluster). Pure: no kube I/O, no chrono.

use crate::crd::spec::Condition;

pub(crate) fn now_rfc3339() -> String {
    use std::time::SystemTime;
    let secs = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    format_rfc3339_utc(secs)
}

fn format_rfc3339_utc(secs: i64) -> String {
    // tiny self-contained formatter so we do not pull chrono just for status
    // timestamps. accurate to second; UTC; gregorian.
    let mut days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);
    let h = (secs_of_day / 3600) as u32;
    let m = ((secs_of_day % 3600) / 60) as u32;
    let s = (secs_of_day % 60) as u32;

    let mut year: i64 = 1970;
    loop {
        let dy = if is_leap(year) { 366 } else { 365 };
        if days < dy {
            break;
        }
        days -= dy;
        year += 1;
    }
    let mut month = 1u32;
    while month <= 12 {
        let dm = days_in_month(year, month) as i64;
        if days < dm {
            break;
        }
        days -= dm;
        month += 1;
    }
    let day = (days + 1) as u32;
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}Z")
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

pub(crate) fn condition(type_: &str, status: bool, reason: &str, message: &str) -> Condition {
    raw_condition(type_, if status { "True" } else { "False" }, reason, message)
}

/// kube convention is True / False / Unknown; emit Unknown when an upstream
/// prerequisite skipped the check (so consumers see explicit "not evaluated"
/// rather than a missing condition).
pub(crate) fn raw_condition(type_: &str, status: &str, reason: &str, message: &str) -> Condition {
    Condition {
        type_: type_.into(),
        status: status.into(),
        reason: reason.into(),
        message: message.into(),
        last_transition_time: now_rfc3339(),
        observed_generation: None,
    }
}

/// Stamp the current CR generation onto every condition. observed_generation
/// is independent of last_transition_time: the timestamp tracks the last
/// status flip; the generation tracks which spec revision the condition was
/// evaluated against. Always set to the current generation post-merge.
pub(crate) fn stamp_observed_generation(conditions: &mut [Condition], generation: i64) {
    for c in conditions {
        c.observed_generation = Some(generation);
    }
}

/// For each entry in `next`, if `prev` carries a condition of the same `type_`
/// with an identical `status` value, keep the prior `last_transition_time`.
/// K8s convention: the transition timestamp marks the last *flip*, not the
/// last reconcile that re-asserted the same state. Without this every
/// reconcile rewrites the field and breaks consumers watching the timestamp.
pub(crate) fn merge_conditions(prev: &[Condition], mut next: Vec<Condition>) -> Vec<Condition> {
    for cond in &mut next {
        if let Some(p) = prev.iter().find(|p| p.type_ == cond.type_)
            && p.status == cond.status
        {
            cond.last_transition_time = p.last_transition_time.clone();
        }
    }
    next
}

#[cfg(test)]
mod tests;
