//! Build `/ogc/tiles/conformance` JSON. The URI list is a compile-time const
//! in `dto::conformance::CONFORMANCE_URIS`.

use serde_json::Value;

use crate::dto::conformance::{CONFORMANCE_URIS, ConformanceDeclaration};

#[must_use]
pub fn build_conformance_json() -> Value {
    let c = ConformanceDeclaration {
        conforms_to: CONFORMANCE_URIS.iter().map(|s| (*s).to_owned()).collect(),
    };
    serde_json::to_value(c).unwrap_or(Value::Null)
}
