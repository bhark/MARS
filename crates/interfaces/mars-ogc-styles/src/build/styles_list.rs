//! Build `/ogc/styles/styles` JSON. Filters `Config.styles` against the
//! `OgcStylesConfig` allowlist; emits one [`StyleSummary`] per exposed entry
//! plus a list-level `self` link.

use mars_config::Config;
use mars_ogc_common::dto::links::Link;
use mars_ogc_common::media::MEDIA_JSON;
use mars_ogc_common::rels::REL_SELF;
use serde_json::Value;

use crate::OgcStylesConfig;
use crate::dto::styles_list::{StyleSummary, StylesList};
use crate::parse::get_style::NATIVE_STYLE_MIME;

/// OGC: link to the actual stylesheet (the style document itself).
const REL_STYLESHEET: &str = "stylesheet";

#[must_use]
pub fn build_styles_list_json(cfg: &Config, ogc_cfg: &OgcStylesConfig, base_url: &str) -> Value {
    let mut styles: Vec<StyleSummary> = Vec::new();
    for id in cfg.styles.keys() {
        if !ogc_cfg.is_exposed(id) {
            continue;
        }
        let style_href = format!("{base_url}/styles/{id}");
        let metadata_href = format!("{base_url}/styles/{id}/metadata");
        styles.push(StyleSummary {
            id: id.clone(),
            title: id.clone(),
            links: vec![
                Link::new(metadata_href, REL_SELF)
                    .with_type(MEDIA_JSON)
                    .with_title("Style metadata"),
                Link::new(style_href, REL_STYLESHEET)
                    .with_type(NATIVE_STYLE_MIME)
                    .with_title("Style document"),
            ],
        });
    }
    let list = StylesList {
        styles,
        links: vec![
            Link::new(format!("{base_url}/styles"), REL_SELF)
                .with_type(MEDIA_JSON)
                .with_title("This document"),
        ],
    };
    serde_json::to_value(list).unwrap_or(Value::Null)
}
