//! Build `/ogc/features/` landing page JSON.

use mars_config::{Config, OgcFeaturesConfig};
use serde_json::Value;

use crate::dto::landing::LandingPage;
use crate::dto::links::{
    Link, MEDIA_HTML, MEDIA_JSON, MEDIA_OPENAPI_JSON, REL_CONFORMANCE, REL_DATA, REL_SELF, REL_SERVICE_DESC,
};

/// Build the landing page document.
#[must_use]
pub fn build_landing_json(cfg: &Config, ogc_cfg: &OgcFeaturesConfig, base_url: &str) -> Value {
    let mut links = vec![
        Link::new(format!("{base_url}/"), REL_SELF)
            .with_type(MEDIA_JSON)
            .with_title("This document"),
        Link::new(format!("{base_url}/conformance"), REL_CONFORMANCE)
            .with_type(MEDIA_JSON)
            .with_title("Conformance declaration"),
        Link::new(format!("{base_url}/api"), REL_SERVICE_DESC)
            .with_type(MEDIA_OPENAPI_JSON)
            .with_title("OpenAPI 3.0 service description"),
        Link::new(format!("{base_url}/collections"), REL_DATA)
            .with_type(MEDIA_JSON)
            .with_title("Feature collections"),
    ];
    if ogc_cfg.html {
        links.push(
            Link::new(format!("{base_url}/"), "alternate")
                .with_type(MEDIA_HTML)
                .with_title("HTML representation"),
        );
    }
    let lp = LandingPage {
        title: cfg.service.title.clone(),
        description: opt_nonempty(&cfg.service.abstract_),
        links,
    };
    serde_json::to_value(lp).unwrap_or(Value::Null)
}

fn opt_nonempty(s: &str) -> Option<String> {
    if s.is_empty() { None } else { Some(s.to_owned()) }
}
