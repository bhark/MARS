//! Build the synthesized `/ogc/styles/styles/{id}/metadata` document.
//!
//! No persistent metadata is stored on `StyleEntry` today; we derive a short
//! description from the variant tag and reverse-index the layers that use
//! the style. Operators can layer real metadata on later by extending
//! `StyleEntry` itself.

use mars_config::{Config, StyleEntry};
use mars_ogc_common::dto::links::Link;
use mars_ogc_common::media::{MEDIA_GEOJSON, MEDIA_GML32, MEDIA_JSON};
use mars_ogc_common::rels::{REL_ALTERNATE, REL_DATA, REL_ITEMS, REL_MAP, REL_SELF, REL_STYLESHEET};
use mars_ogc_common::{ProtocolBase, PublicRoot};
use serde_json::Value;

use crate::dto::style_metadata::{StyleLayerRef, StyleMetadata};
use crate::parse::get_style::NATIVE_STYLE_MIME;
use crate::prepare::get_style::layers_using_style;

const MIME_PNG: &str = "image/png";
// wfs gml output format requested by the cross-protocol link
const WFS_GML32_OUTPUT_FORMAT: &str = "application/gml+xml;version=3.2";

/// Build the synthesized metadata document. Returns `None` when `style_id`
/// is absent from `cfg.styles`.
#[must_use]
pub fn build_style_metadata_json(cfg: &Config, style_id: &str, base_url: &str) -> Option<Value> {
    let entry = cfg.styles.get(style_id)?;
    let description = describe_variant(entry);
    let used_by = layers_using_style(cfg, style_id);

    let base = ProtocolBase::new(base_url);
    let metadata_href = base.join(&format!("/styles/{style_id}/metadata"));
    let style_href = base.join(&format!("/styles/{style_id}"));
    let mut links = vec![
        Link::new(metadata_href, REL_SELF)
            .with_type(MEDIA_JSON)
            .with_title("This document"),
        Link::new(style_href, REL_STYLESHEET)
            .with_type(NATIVE_STYLE_MIME)
            .with_title("Style document"),
    ];
    // cross-protocol back-links per layer, only when the target is enabled.
    let root = PublicRoot::from_protocol_base(base_url, "/ogc/styles");
    let tiles_enabled = cfg.interfaces.ogc_tiles.as_ref().is_some_and(|c| c.enabled);
    let maps_enabled = cfg.interfaces.ogc_maps.as_ref().is_some_and(|c| c.enabled);
    let features_enabled = cfg.interfaces.ogc_features.enabled;
    let wfs_enabled = cfg.interfaces.wfs.enabled;
    for layer in &used_by {
        if tiles_enabled {
            links.push(
                Link::new(format!("{}/collections/{layer}", root.tiles()), REL_DATA)
                    .with_type(MEDIA_JSON)
                    .with_title(format!("Tiled layer using this style: {layer}")),
            );
        }
        if maps_enabled {
            links.push(
                Link::new(format!("{}/collections/{layer}/map", root.maps()), REL_MAP)
                    .with_type(MIME_PNG)
                    .with_title(format!("Rendered map for layer: {layer}")),
            );
        }
        if features_enabled {
            links.push(
                Link::new(
                    format!("{}/ogc/features/collections/{layer}/items", root.as_str()),
                    REL_ITEMS,
                )
                .with_type(MEDIA_GEOJSON)
                .with_title(format!("Features for layer: {layer}")),
            );
        }
        if wfs_enabled {
            links.push(
                Link::new(
                    format!(
                        "{}/wfs?service=WFS&version=2.0.0&request=GetFeature&typeNames={layer}&outputFormat={WFS_GML32_OUTPUT_FORMAT}",
                        root.as_str()
                    ),
                    REL_ALTERNATE,
                )
                .with_type(MEDIA_GML32)
                .with_title(format!("GML 3.2 features via WFS for layer: {layer}")),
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
