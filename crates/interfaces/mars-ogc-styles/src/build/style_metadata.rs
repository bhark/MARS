//! Build the synthesized `/ogc/styles/styles/{id}/metadata` document.
//!
//! No persistent metadata is stored on `StyleEntry` today; we derive a short
//! description from the variant tag and reverse-index the layers that use
//! the style. Operators can layer real metadata on later by extending
//! `StyleEntry` itself.

use mars_config::{Config, StyleEntry};
use mars_ogc_common::dto::links::Link;
use mars_ogc_common::media::MEDIA_JSON;
use mars_ogc_common::rels::REL_SELF;
use serde_json::Value;

use crate::dto::style_metadata::{StyleLayerRef, StyleMetadata};
use crate::parse::get_style::NATIVE_STYLE_MIME;
use crate::prepare::get_style::layers_using_style;

/// OGC: link to the actual stylesheet (the style document itself).
const REL_STYLESHEET: &str = "stylesheet";
/// OGC: link from a style document to a layer that references it. Reusing
/// `describedby` here keeps the wire shape spec-conformant until a more
/// specific OGC rel is registered for styles->layer back-references.
const REL_LAYER: &str = "describedby";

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
    for layer in &used_by {
        links.push(
            Link::new(format!("{base_url}/../tiles/collections/{layer}"), REL_LAYER)
                .with_type(MEDIA_JSON)
                .with_title(format!("Layer using this style: {layer}")),
        );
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
