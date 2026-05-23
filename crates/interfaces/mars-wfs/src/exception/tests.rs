#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::{WfsVersion, exception::exception_report};

#[test]
fn emits_basic_envelope() {
    let xml = exception_report(
        WfsVersion::V200,
        "MissingParameterValue",
        Some("typeNames"),
        "missing typeNames",
    );
    assert!(xml.contains("version=\"2.0.0\""));
    assert!(xml.contains("MissingParameterValue"));
    assert!(xml.contains("locator=\"typeNames\""));
    assert!(xml.contains("missing typeNames"));
}

#[test]
fn omits_locator_when_none() {
    let xml = exception_report(WfsVersion::V200, "NoApplicableCode", None, "boom");
    assert!(!xml.contains("locator="));
}
