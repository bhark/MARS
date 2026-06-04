//! Build `/ogc/features/conformance` JSON.

use mars_config::{Config, OgcFeaturesConfig};
use serde_json::Value;

use crate::dto::conformance::{
    CONFORMANCE_URI_HTML, CONFORMANCE_URIS_CORE, CONFORMANCE_URIS_TRANSACTIONS, ConformanceDeclaration,
};
use crate::prepare::any_collection_writable;

/// Build the conformance declaration. The HTML class is emitted only when
/// `ogc_cfg.html` is on; the Part 4 transaction classes only when at least one
/// collection permits a write op, so a read-only deployment never advertises
/// transactions it cannot serve.
#[must_use]
pub fn build_conformance_json(cfg: &Config, ogc_cfg: &OgcFeaturesConfig) -> Value {
    let mut conforms_to: Vec<String> = CONFORMANCE_URIS_CORE.iter().map(|s| (*s).to_owned()).collect();
    if ogc_cfg.html {
        conforms_to.push(CONFORMANCE_URI_HTML.to_owned());
    }
    if any_collection_writable(cfg) {
        conforms_to.extend(CONFORMANCE_URIS_TRANSACTIONS.iter().map(|s| (*s).to_owned()));
    }
    let c = ConformanceDeclaration { conforms_to };
    serde_json::to_value(c).unwrap_or(Value::Null)
}
