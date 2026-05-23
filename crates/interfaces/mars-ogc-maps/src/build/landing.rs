//! Build `/ogc/maps/` landing page JSON.

use mars_config::Config;
use serde_json::Value;

use crate::dto::landing::LandingPage;
use crate::dto::links::{
    Link, MEDIA_JSON, MEDIA_OPENAPI_JSON, REL_CONFORMANCE, REL_DATA, REL_MAP, REL_SELF, REL_SERVICE_DESC,
};

/// Build the landing page document. `base_url` is the resolved public base
/// (e.g. `https://host/ogc/maps`) used to construct absolute hrefs.
#[must_use]
pub fn build_landing_json(cfg: &Config, base_url: &str) -> Value {
    let lp = LandingPage {
        title: cfg.service.title.clone(),
        description: opt_nonempty(&cfg.service.abstract_),
        links: vec![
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
                .with_title("Collections"),
            // dataset-level map endpoint. clients pass `?collections=a,b,c`
            // to compose a single render across multiple collections in
            // wire / z-order.
            Link::new(format!("{base_url}/map"), REL_MAP).with_title("Dataset map (multi-collection)"),
        ],
    };
    serde_json::to_value(lp).unwrap_or(Value::Null)
}

fn opt_nonempty(s: &str) -> Option<String> {
    if s.is_empty() { None } else { Some(s.to_owned()) }
}
