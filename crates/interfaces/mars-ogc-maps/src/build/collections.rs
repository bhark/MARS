//! Build `/ogc/maps/collections` and `/ogc/maps/collections/{id}` JSON.
//!
//! Collection filtering uses [`mars_config::Layer::permits_op`] for
//! `OgcMapsGetMap`: denied layers are absent from the listing AND a direct
//! lookup must 404 at the HTTP edge (existence-leak protection - handlers
//! collapse "absent" and "denied" into the same 404 regardless of cause).

use mars_config::{ClassStyle, Config, Layer, ServiceOp};
use mars_types::{Bbox, LayerId};
use serde_json::Value;

use mars_ogc_common::media::{MEDIA_GEOJSON, MEDIA_GML32};
use mars_ogc_common::rels::REL_ITEMS;

use crate::OgcMapsConfig;
use crate::dto::collections::{Collection, Collections, Extent, SpatialExtent};
use crate::dto::links::{
    Link, MEDIA_JSON, REL_ALTERNATE, REL_MAP, REL_SELF, REL_STYLED_MAP, REL_STYLESHEET, REL_TILESETS_MAP,
};

const MIME_PNG: &str = "image/png";
const NATIVE_STYLE_MIME: &str = "application/vnd.mars.style+json";
// wfs gml output format requested by the cross-protocol link
const WFS_GML32_OUTPUT_FORMAT: &str = "application/gml+xml;version=3.2";

/// Build the `/collections` listing. Filters out layers denied by
/// `OgcMapsGetMap` gating.
#[must_use]
pub fn build_collections_json(cfg: &Config, ogc_cfg: &OgcMapsConfig, base_url: &str) -> Value {
    let collections: Vec<Collection> = cfg
        .layers
        .iter()
        .filter(|l| l.permits_op(ServiceOp::OgcMapsGetMap))
        .map(|l| build_collection_dto(cfg, ogc_cfg, l, base_url))
        .collect();
    let body = Collections {
        links: vec![
            Link::new(format!("{base_url}/collections"), REL_SELF)
                .with_type(MEDIA_JSON)
                .with_title("Collections"),
        ],
        collections,
    };
    serde_json::to_value(body).unwrap_or(Value::Null)
}

/// Build `/collections/{id}` for a single layer. Returns `None` when the
/// layer is absent or denied; handlers translate that to 404.
#[must_use]
pub fn build_collection_json(cfg: &Config, ogc_cfg: &OgcMapsConfig, layer_id: &str, base_url: &str) -> Option<Value> {
    let layer = cfg.layers.iter().find(|l| l.name.as_str() == layer_id)?;
    if !layer.permits_op(ServiceOp::OgcMapsGetMap) {
        return None;
    }
    let dto = build_collection_dto(cfg, ogc_cfg, layer, base_url);
    Some(serde_json::to_value(dto).unwrap_or(Value::Null))
}

fn build_collection_dto(cfg: &Config, ogc_cfg: &OgcMapsConfig, layer: &Layer, base_url: &str) -> Collection {
    let id = layer.name.as_str();
    let extent = layer.bbox.map(|bb: Bbox| Extent {
        spatial: Some(SpatialExtent {
            bbox: vec![[bb.min_x, bb.min_y, bb.max_x, bb.max_y]],
            crs: Some(layer_native_crs(cfg, layer).to_owned()),
        }),
        ..Default::default()
    });
    let mut links = vec![
        Link::new(format!("{base_url}/collections/{id}"), REL_SELF)
            .with_type(MEDIA_JSON)
            .with_title("Collection"),
        Link::new(format!("{base_url}/collections/{id}/map"), REL_MAP)
            .with_type(MIME_PNG)
            .with_title("Default-style rendered map"),
    ];
    if let Some(styles) = ogc_cfg.layer_styles.get(&LayerId::new(id)) {
        for s in styles {
            links.push(
                Link::new(format!("{base_url}/collections/{id}/styles/{s}/map"), REL_STYLED_MAP)
                    .with_type(MIME_PNG)
                    .with_title(format!("Styled map: {s}")),
            );
        }
    }
    // cross-protocol links, gated on the target endpoint being enabled
    let root = sibling_root(base_url);
    if cfg.interfaces.ogc_tiles.as_ref().is_some_and(|c| c.enabled) {
        links.push(
            Link::new(format!("{root}/ogc/tiles/collections/{id}/map/tiles"), REL_TILESETS_MAP)
                .with_type(MEDIA_JSON)
                .with_title("Map tilesets"),
        );
    }
    if cfg.interfaces.ogc_styles.as_ref().is_some_and(|c| c.enabled) {
        for style in styles_for_layer(layer) {
            links.push(
                Link::new(format!("{root}/ogc/styles/styles/{style}"), REL_STYLESHEET)
                    .with_type(NATIVE_STYLE_MIME)
                    .with_title(format!("Stylesheet: {style}")),
            );
        }
    }
    if cfg.interfaces.ogc_features.enabled {
        links.push(
            Link::new(format!("{root}/ogc/features/collections/{id}/items"), REL_ITEMS)
                .with_type(MEDIA_GEOJSON)
                .with_title("Features as GeoJSON"),
        );
    }
    if cfg.interfaces.wfs.enabled {
        links.push(
            Link::new(
                format!(
                    "{root}/wfs?service=WFS&version=2.0.0&request=GetFeature&typeNames={id}&outputFormat={WFS_GML32_OUTPUT_FORMAT}"
                ),
                REL_ALTERNATE,
            )
            .with_type(MEDIA_GML32)
            .with_title("Features as GML 3.2 via WFS"),
        );
    }
    Collection {
        id: id.to_owned(),
        title: opt_nonempty(&layer.title),
        description: opt_nonempty(&layer.abstract_),
        item_type: Some("map".into()),
        extent,
        crs: vec![layer_native_crs(cfg, layer).to_owned()],
        links,
    }
}

/// Resolve a layer's native CRS for extent labelling. Mirrors the WMTS and
/// OGC API - Tiles helpers so the three protocols stay consistent.
fn layer_native_crs<'a>(cfg: &'a Config, layer: &'a Layer) -> &'a str {
    if let Some(raster) = layer.raster.as_ref() {
        return raster.source.source_crs.as_str();
    }
    if let Some(first) = layer.sources.first()
        && let Some(src) = cfg.sources.iter().find(|s| s.id == first.source)
    {
        return src.native_crs.as_str();
    }
    cfg.sources.first().map(|s| s.native_crs.as_str()).unwrap_or("")
}

fn opt_nonempty(s: &str) -> Option<String> {
    if s.is_empty() { None } else { Some(s.to_owned()) }
}

/// strip the known `/ogc/maps` suffix so cross-protocol links can target
/// sibling endpoints under the same public root.
fn sibling_root(base_url: &str) -> &str {
    base_url.strip_suffix("/ogc/maps").unwrap_or(base_url)
}

/// stable, de-duplicated list of style names referenced by the layer via
/// `ClassStyle::Ref`. inlined per crate to avoid a cross-protocol dep.
fn styles_for_layer(layer: &Layer) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for class in &layer.classes {
        if let ClassStyle::Ref { name } = &class.style
            && !out.contains(&name.as_str())
        {
            out.push(name.as_str());
        }
    }
    out
}
