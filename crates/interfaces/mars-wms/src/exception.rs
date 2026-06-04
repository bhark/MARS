//! WMS ServiceExceptionReport XML builder. Same envelope for both 1.1.1 and
//! 1.3.0 protocol versions; only the root `version=` attribute differs.

use std::io::Cursor;

use quick_xml::Writer;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};

use crate::WmsVersion;

/// Build a `ServiceExceptionReport` XML document tagged with the negotiated
/// WMS protocol version.
#[must_use]
#[allow(clippy::expect_used)] // writing to Vec<u8> is infallible
pub fn service_exception_report(version: WmsVersion, code: Option<&str>, message: &str) -> String {
    let mut buf = Cursor::new(Vec::new());
    let mut w = Writer::new(&mut buf);

    w.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
        .expect("infallible write to Vec<u8>");

    let mut root = BytesStart::new("ServiceExceptionReport");
    root.push_attribute(("version", version.as_str()));
    root.push_attribute(("xmlns", "http://www.opengis.net/ogc"));
    w.write_event(Event::Start(root)).expect("infallible write to Vec<u8>");

    let mut exc = BytesStart::new("ServiceException");
    if let Some(c) = code {
        exc.push_attribute(("code", c));
    }
    w.write_event(Event::Start(exc)).expect("infallible write to Vec<u8>");
    w.write_event(Event::Text(BytesText::new(message)))
        .expect("infallible write to Vec<u8>");
    w.write_event(Event::End(BytesEnd::new("ServiceException")))
        .expect("infallible write to Vec<u8>");

    w.write_event(Event::End(BytesEnd::new("ServiceExceptionReport")))
        .expect("infallible write to Vec<u8>");

    String::from_utf8(buf.into_inner()).expect("xml is valid utf-8")
}

/// Verdict of comparing a client-supplied `UPDATESEQUENCE=` value against the
/// server's current value (WMS 1.3.0 §7.2.3.5 / 1.1.1 §7.1.3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateSequenceOutcome {
    /// Client value is lower, or absent: serve the full capabilities document.
    Serve,
    /// Client value equals the current value: `CurrentUpdateSequence`.
    Current,
    /// Client value is higher than the current value: `InvalidUpdateSequence`.
    Invalid,
}

/// Compare a client `UPDATESEQUENCE=` value against the current server value.
/// Both are opaque strings per spec; since MARS derives the value from the
/// monotonic manifest version, integer parsing wins when both sides parse,
/// with a deterministic string fallback otherwise.
#[must_use]
pub fn compare_update_sequence(client: Option<&str>, current: &str) -> UpdateSequenceOutcome {
    let Some(client) = client.map(str::trim).filter(|s| !s.is_empty()) else {
        return UpdateSequenceOutcome::Serve;
    };
    let ordering = match (client.parse::<u64>(), current.parse::<u64>()) {
        (Ok(c), Ok(cur)) => c.cmp(&cur),
        _ => client.cmp(current),
    };
    match ordering {
        std::cmp::Ordering::Equal => UpdateSequenceOutcome::Current,
        std::cmp::Ordering::Greater => UpdateSequenceOutcome::Invalid,
        std::cmp::Ordering::Less => UpdateSequenceOutcome::Serve,
    }
}

/// Resolve a client `UPDATESEQUENCE=` value into the service-exception XML it
/// warrants, or `None` when the full capabilities document should be served.
/// `current` is the manifest-derived value; a `Some` short-circuits serving.
#[must_use]
pub fn update_sequence_exception(version: WmsVersion, client: Option<&str>, current: &str) -> Option<String> {
    match compare_update_sequence(client, current) {
        UpdateSequenceOutcome::Serve => None,
        UpdateSequenceOutcome::Current => Some(service_exception_report(
            version,
            Some("CurrentUpdateSequence"),
            "requested UPDATESEQUENCE matches the current value",
        )),
        UpdateSequenceOutcome::Invalid => Some(service_exception_report(
            version,
            Some("InvalidUpdateSequence"),
            "requested UPDATESEQUENCE is higher than the current value",
        )),
    }
}

#[cfg(test)]
mod tests;
