//! Build `/ogc/styles/styles` JSON. Filters `Config.styles` against the
//! `OgcStylesConfig` allowlist; emits one [`StyleSummary`] per exposed entry
//! plus a list-level `self` link.

use mars_config::Config;
use mars_ogc_common::dto::links::Link;
use mars_ogc_common::media::MEDIA_JSON;
use mars_ogc_common::rels::{REL_DATA, REL_MAP, REL_SELF, REL_STYLESHEET};
use serde_json::Value;

use crate::OgcStylesConfig;
use crate::dto::styles_list::{StyleSummary, StylesList};
use crate::parse::get_style::NATIVE_STYLE_MIME;
use crate::prepare::get_style::layers_using_style;

const MIME_PNG: &str = "image/png";

#[must_use]
pub fn build_styles_list_json(cfg: &Config, ogc_cfg: &OgcStylesConfig, base_url: &str) -> Value {
    let root = sibling_root(base_url);
    let tiles_enabled = cfg.interfaces.ogc_tiles.as_ref().is_some_and(|c| c.enabled);
    let maps_enabled = cfg.interfaces.ogc_maps.as_ref().is_some_and(|c| c.enabled);
    let mut styles: Vec<StyleSummary> = Vec::new();
    for id in cfg.styles.keys() {
        if !ogc_cfg.is_exposed(id) {
            continue;
        }
        let style_href = format!("{base_url}/styles/{id}");
        let metadata_href = format!("{base_url}/styles/{id}/metadata");
        let mut links = vec![
            Link::new(metadata_href, REL_SELF)
                .with_type(MEDIA_JSON)
                .with_title("Style metadata"),
            Link::new(style_href, REL_STYLESHEET)
                .with_type(NATIVE_STYLE_MIME)
                .with_title("Style document"),
        ];
        if tiles_enabled || maps_enabled {
            for layer in layers_using_style(cfg, id) {
                if tiles_enabled {
                    links.push(
                        Link::new(format!("{root}/ogc/tiles/collections/{layer}"), REL_DATA)
                            .with_type(MEDIA_JSON)
                            .with_title(format!("Tiled layer using this style: {layer}")),
                    );
                }
                if maps_enabled {
                    links.push(
                        Link::new(format!("{root}/ogc/maps/collections/{layer}/map"), REL_MAP)
                            .with_type(MIME_PNG)
                            .with_title(format!("Rendered map for layer: {layer}")),
                    );
                }
            }
        }
        styles.push(StyleSummary {
            id: id.clone(),
            title: id.clone(),
            links,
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

/// strip the known `/ogc/styles` suffix so cross-protocol links can target
/// sibling endpoints under the same public root.
fn sibling_root(base_url: &str) -> &str {
    base_url.strip_suffix("/ogc/styles").unwrap_or(base_url)
}
