#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;

use super::runtime_needs_live_db;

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
fn missing_enabled_field_is_treated_as_disabled() {
    let cfg = json!({
        "interfaces": {
            "wfs": {},
            "ogc_features": {},
        }
    });
    assert!(!runtime_needs_live_db(&cfg));
}
