//! Build the synthesized `/ogc/styles/styles/{id}/metadata` document.
//!
//! No persistent metadata is stored on `StyleEntry` today; we derive a short
//! description from the variant tag and reverse-index the layers that use
//! the style. Operators can layer real metadata on later by extending
//! `StyleEntry` itself.

use mars_config::{Config, StyleEntry};
use mars_ogc_common::dto::links::Link;
use mars_ogc_common::media::MEDIA_JSON;
use mars_ogc_common::rels::{REL_DATA, REL_MAP, REL_SELF, REL_STYLESHEET};
use serde_json::Value;

use crate::dto::style_metadata::{StyleLayerRef, StyleMetadata};
use crate::parse::get_style::NATIVE_STYLE_MIME;
use crate::prepare::get_style::layers_using_style;

const MIME_PNG: &str = "image/png";

/// Build the synthesized metadata document. Returns `None` when `style_id`
/// is absent from `cfg.styles`.
#[must_use]
pub fn build_style_metadata_json(cfg: &Config, style_id: &str, base_url: &str) -> Option<Value> {
    let entry = cfg.styles.get(style_id)?;
    let description = describe_variant(entry);
    let used_by = layers_using_style(cfg, style_id);

    let metadata_href = format!("{base_url}/styles/{style_id}/metadata");
    let style_href = format!("{base_url}/styles/{style_id}");
    let mut links = vec![
        Link::new(metadata_href, REL_SELF)
            .with_type(MEDIA_JSON)
            .with_title("This document"),
        Link::new(style_href, REL_STYLESHEET)
            .with_type(NATIVE_STYLE_MIME)
            .with_title("Style document"),
    ];
    // cross-protocol back-links per layer, only when the target is enabled.
    let root = sibling_root(base_url);
    let tiles_enabled = cfg.interfaces.ogc_tiles.as_ref().is_some_and(|c| c.enabled);
    let maps_enabled = cfg.interfaces.ogc_maps.as_ref().is_some_and(|c| c.enabled);
    for layer in &used_by {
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

    let dto = StyleMetadata {
        id: style_id.to_owned(),
        title: style_id.to_owned(),
        description,
        keywords: Vec::new(),
        layers: used_by
            .iter()
            .map(|l| StyleLayerRef {
                id: l.as_str().to_owned(),
            })
            .collect(),
        links,
    };
    Some(serde_json::to_value(dto).unwrap_or(Value::Null))
}

/// strip the known `/ogc/styles` suffix so cross-protocol links can target
/// sibling endpoints under the same public root.
fn sibling_root(base_url: &str) -> &str {
    base_url.strip_suffix("/ogc/styles").unwrap_or(base_url)
}

/// Short, terse one-liner derived from the variant tag. Operators can
/// surface a richer description later via `StyleEntry` metadata fields.
fn describe_variant(e: &StyleEntry) -> String {
    match e {
        StyleEntry::Line(_) => "line style".to_owned(),
        StyleEntry::Polygon(_) => "polygon style".to_owned(),
        StyleEntry::Point(_) => "point style".to_owned(),
        StyleEntry::Label(_) => "label style".to_owned(),
        StyleEntry::Passes { passes } => format!("multi-pass style ({} passes)", passes.len()),
    }
}
