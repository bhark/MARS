//! Build `/ogc/styles/` landing page JSON.
//!
//! Returns `serde_json::Value` (not the typed DTO) so HTTP handlers wrap it
//! in `axum::Json` without coupling the protocol crate to any web framework.

use mars_config::Config;
use mars_ogc_common::ProtocolBase;
use mars_ogc_common::dto::landing::LandingPage;
use mars_ogc_common::dto::links::Link;
use mars_ogc_common::media::{MEDIA_JSON, MEDIA_OPENAPI_JSON};
use mars_ogc_common::rels::{REL_CONFORMANCE, REL_DATA, REL_SELF, REL_SERVICE_DESC};
use serde_json::Value;

/// Build the landing page document. `base_url` is the resolved public base
/// (e.g. `https://host/ogc/styles`) used to construct absolute hrefs.
#[must_use]
pub fn build_landing_json(cfg: &Config, base_url: &str) -> Value {
    let base = ProtocolBase::new(base_url, "/ogc/styles");
    let lp = LandingPage {
        title: cfg.service.title.clone(),
        description: opt_nonempty(&cfg.service.abstract_),
        links: vec![
            Link::new(base.join("/"), REL_SELF)
                .with_type(MEDIA_JSON)
                .with_title("This document"),
            Link::new(base.join("/conformance"), REL_CONFORMANCE)
                .with_type(MEDIA_JSON)
                .with_title("Conformance declaration"),
            Link::new(base.join("/api"), REL_SERVICE_DESC)
                .with_type(MEDIA_OPENAPI_JSON)
                .with_title("OpenAPI 3.0 service description"),
            Link::new(base.join("/styles"), REL_DATA)
                .with_type(MEDIA_JSON)
                .with_title("Styles"),
        ],
    };
    serde_json::to_value(lp).unwrap_or(Value::Null)
}

fn opt_nonempty(s: &str) -> Option<String> {
    if s.is_empty() { None } else { Some(s.to_owned()) }
}
