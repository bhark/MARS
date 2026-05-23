//! Build `/ogc/features/conformance` JSON.

use mars_config::OgcFeaturesConfig;
use serde_json::Value;

use crate::dto::conformance::{CONFORMANCE_URI_HTML, CONFORMANCE_URIS_CORE, ConformanceDeclaration};

/// Build the conformance declaration. The HTML conformance class is emitted
/// only when `ogc_cfg.html` is on.
#[must_use]
pub fn build_conformance_json(ogc_cfg: &OgcFeaturesConfig) -> Value {
    let mut conforms_to: Vec<String> = CONFORMANCE_URIS_CORE.iter().map(|s| (*s).to_owned()).collect();
    if ogc_cfg.html {
        conforms_to.push(CONFORMANCE_URI_HTML.to_owned());
    }
    let c = ConformanceDeclaration { conforms_to };
    serde_json::to_value(c).unwrap_or(Value::Null)
}
