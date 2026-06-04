#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn includes_code_and_message() {
    let xml = service_exception_report(WmsVersion::V130, Some("InvalidParameterValue"), "bad bbox");
    assert!(xml.contains(r#"<ServiceException code="InvalidParameterValue">"#));
    assert!(xml.contains("bad bbox"));
    assert!(xml.contains("</ServiceExceptionReport>"));
}

#[test]
fn omits_code_when_none() {
    let xml = service_exception_report(WmsVersion::V130, None, "generic error");
    assert!(!xml.contains("code="));
    assert!(xml.contains("<ServiceException>"));
    assert!(xml.contains("generic error"));
}

#[test]
fn escapes_special_chars_per_version() {
    // escaping must not depend on the negotiated version; assert both.
    for version in [WmsVersion::V111, WmsVersion::V130] {
        let xml = service_exception_report(version, Some("X"), "a & b <c>");
        assert!(!xml.contains("a & b <c>"), "{}", version.as_str());
        assert!(xml.contains("a &amp; b &lt;c&gt;"), "{}", version.as_str());
    }
}

#[test]
fn update_sequence_equal_is_current() {
    assert_eq!(compare_update_sequence(Some("7"), "7"), UpdateSequenceOutcome::Current);
    let xml = update_sequence_exception(WmsVersion::V130, Some("7"), "7").unwrap();
    assert!(xml.contains(r#"code="CurrentUpdateSequence""#));
}

#[test]
fn update_sequence_higher_is_invalid() {
    assert_eq!(compare_update_sequence(Some("9"), "7"), UpdateSequenceOutcome::Invalid);
    let xml = update_sequence_exception(WmsVersion::V111, Some("9"), "7").unwrap();
    assert!(xml.contains(r#"code="InvalidUpdateSequence""#));
}

#[test]
fn update_sequence_lower_or_absent_serves_doc() {
    assert_eq!(compare_update_sequence(Some("3"), "7"), UpdateSequenceOutcome::Serve);
    assert_eq!(compare_update_sequence(None, "7"), UpdateSequenceOutcome::Serve);
    assert_eq!(compare_update_sequence(Some("  "), "7"), UpdateSequenceOutcome::Serve);
    assert!(update_sequence_exception(WmsVersion::V130, Some("3"), "7").is_none());
    assert!(update_sequence_exception(WmsVersion::V130, None, "7").is_none());
}

#[test]
fn update_sequence_compares_numerically_not_lexically() {
    // "10" < "9" lexically but 10 > 9 numerically; monotonic version wins.
    assert_eq!(compare_update_sequence(Some("10"), "9"), UpdateSequenceOutcome::Invalid);
    assert_eq!(compare_update_sequence(Some("9"), "10"), UpdateSequenceOutcome::Serve);
}

#[test]
fn update_sequence_non_numeric_falls_back_to_string_compare() {
    assert_eq!(
        compare_update_sequence(Some("abc"), "abc"),
        UpdateSequenceOutcome::Current
    );
    assert_eq!(compare_update_sequence(Some("b"), "a"), UpdateSequenceOutcome::Invalid);
    assert_eq!(compare_update_sequence(Some("a"), "b"), UpdateSequenceOutcome::Serve);
}

#[test]
fn version_attribute_and_namespace_per_version() {
    // root carries the negotiated version and the ogc namespace
    // unconditionally; the latter is required by the spec on both 1.1.1
    // and 1.3.0 ServiceExceptionReport envelopes.
    for version in [WmsVersion::V111, WmsVersion::V130] {
        let xml = service_exception_report(version, None, "x");
        let expected = format!(r#"version="{}""#, version.as_str());
        assert!(xml.contains(&expected), "{}: {xml}", version.as_str());
        assert!(
            xml.contains(r#"xmlns="http://www.opengis.net/ogc""#),
            "{}: {xml}",
            version.as_str()
        );
    }
}
