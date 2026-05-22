#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn source_labels_match_documented_strings() {
    assert_eq!(source_label(PublicUrlSource::Override), "override");
    assert_eq!(source_label(PublicUrlSource::Forwarded), "forwarded");
    assert_eq!(source_label(PublicUrlSource::HostHeader), "host_header");
}
