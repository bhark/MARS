//! Build `/ogc/styles/conformance` JSON. The URI list is a compile-time
//! const co-located with the builder so the wire surface is greppable from
//! this one file.

use mars_ogc_common::dto::conformance::ConformanceDeclaration;
use serde_json::Value;

/// Conformance URIs MARS satisfies for OGC API - Styles. Order matches OGC
/// publishing order so the emitted document reads cleanly from
/// generic-to-specific.
pub const CONFORMANCE_URIS: &[&str] = &[
    // OGC API - Common 1.0
    "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/core",
    "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/landing-page",
    "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/json",
    "http://www.opengis.net/spec/ogcapi-common-1/1.0/conf/oas30",
    // OGC API - Styles 1.0
    "http://www.opengis.net/spec/ogcapi-styles-1/1.0/conf/core",
    "http://www.opengis.net/spec/ogcapi-styles-1/1.0/conf/style",
    "http://www.opengis.net/spec/ogcapi-styles-1/1.0/conf/style-info",
];

#[must_use]
pub fn build_conformance_json() -> Value {
    let c = ConformanceDeclaration {
        conforms_to: CONFORMANCE_URIS.iter().map(|s| (*s).to_owned()).collect(),
    };
    serde_json::to_value(c).unwrap_or(Value::Null)
}
