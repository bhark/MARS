#![allow(clippy::unwrap_used)]

use super::conformance::CONFORMANCE_URIS;
use super::links::{REL_MAP, REL_STYLED_MAP};

#[test]
fn conformance_uris_are_unique() {
    let mut seen: Vec<&&str> = CONFORMANCE_URIS.iter().collect();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), CONFORMANCE_URIS.len());
}

#[test]
fn rel_constants_stable() {
    assert_eq!(REL_MAP, "http://www.opengis.net/def/rel/ogc/1.0/map");
    assert_eq!(REL_STYLED_MAP, "http://www.opengis.net/def/rel/ogc/1.0/styled-map");
}
