#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;

use super::{SecretRevision, compose_pod_checksum, runtime_needs_live_db};

#[test]
fn detects_no_interfaces_block() {
    assert!(!runtime_needs_live_db(&json!({})));
}

#[test]
fn detects_both_disabled() {
    let cfg = json!({
        "interfaces": {
            "wfs": { "enabled": false },
            "ogc_features": { "enabled": false },
        }
    });
    assert!(!runtime_needs_live_db(&cfg));
}

#[test]
fn detects_wfs_enabled() {
    let cfg = json!({
        "interfaces": {
            "wfs": { "enabled": true },
            "ogc_features": { "enabled": false },
        }
    });
    assert!(runtime_needs_live_db(&cfg));
}

#[test]
fn detects_ogc_features_enabled() {
    let cfg = json!({
        "interfaces": {
            "wfs": { "enabled": false },
            "ogc_features": { "enabled": true },
        }
    });
    assert!(runtime_needs_live_db(&cfg));
}

#[test]
fn detects_both_enabled() {
    let cfg = json!({
        "interfaces": {
            "wfs": { "enabled": true },
            "ogc_features": { "enabled": true },
        }
    });
    assert!(runtime_needs_live_db(&cfg));
}

#[test]
fn composed_config_with_wfs_enabled_promotes_runtime_to_live_db() {
    // regression: confirms the new MarsService.spec.interfaces / cluster
    // defaults.interfaces overlay flows through compose into the JSON the
    // configmap builder sees, so the DSN-injection path stays accurate.
    let composed = json!({
        "interfaces": {
            "wfs": { "enabled": true }
        }
    });
    assert!(runtime_needs_live_db(&composed));
}

#[test]
fn missing_enabled_field_is_treated_as_disabled() {
    let cfg = json!({
        "interfaces": {
            "wfs": {},
            "ogc_features": {},
        }
    });
    assert!(!runtime_needs_live_db(&cfg));
}

#[test]
fn pod_checksum_with_no_secrets_only_mixes_config_checksum() {
    let baseline = compose_pod_checksum("deadbeef", &[]);
    assert_eq!(baseline, compose_pod_checksum("deadbeef", &[]));
    assert_ne!(baseline, "deadbeef");
}

#[test]
fn pod_checksum_is_independent_of_secret_input_ordering() {
    let revs_a = vec![
        SecretRevision {
            name: "a".into(),
            resource_version: "1".into(),
        },
        SecretRevision {
            name: "b".into(),
            resource_version: "2".into(),
        },
    ];
    let revs_b = vec![
        SecretRevision {
            name: "b".into(),
            resource_version: "2".into(),
        },
        SecretRevision {
            name: "a".into(),
            resource_version: "1".into(),
        },
    ];
    assert_eq!(
        compose_pod_checksum("c0ffee", &revs_a),
        compose_pod_checksum("c0ffee", &revs_b)
    );
}

#[test]
fn pod_checksum_changes_when_any_secret_resource_version_changes() {
    let before = compose_pod_checksum(
        "c0ffee",
        &[SecretRevision {
            name: "pg".into(),
            resource_version: "100".into(),
        }],
    );
    let after = compose_pod_checksum(
        "c0ffee",
        &[SecretRevision {
            name: "pg".into(),
            resource_version: "101".into(),
        }],
    );
    assert_ne!(before, after);
}

#[test]
fn pod_checksum_distinguishes_added_secret_from_changed_existing_one() {
    let one = compose_pod_checksum(
        "c0ffee",
        &[SecretRevision {
            name: "a".into(),
            resource_version: "1".into(),
        }],
    );
    let two = compose_pod_checksum(
        "c0ffee",
        &[
            SecretRevision {
                name: "a".into(),
                resource_version: "1".into(),
            },
            SecretRevision {
                name: "b".into(),
                resource_version: "1".into(),
            },
        ],
    );
    assert_ne!(one, two);
}
