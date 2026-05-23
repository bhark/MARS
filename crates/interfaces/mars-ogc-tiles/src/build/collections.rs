//! Build `/ogc/tiles/collections` and `/ogc/tiles/collections/{id}` JSON.
//!
//! Collection filtering uses `Layer::permits_op(OgcTilesGetCollection)`:
//! denied layers disappear from the list AND a direct lookup must 404 at the
//! HTTP edge (handlers translate "no such collection" into 404 regardless of
//! the underlying cause to avoid an existence leak).

use mars_config::{Config, Layer, ServiceOp};
use mars_types::{Bbox, LayerId, Manifest};
use serde_json::Value;

use crate::dto::collections::{Collection, Collections, Extent, SpatialExtent};
use crate::dto::links::{Link, MEDIA_JSON, REL_SELF, REL_TILESETS_MAP};

/// Build the `/collections` listing. Filters out layers denied by
/// `OgcTilesGetCollection` gating.
#[must_use]
pub fn build_collections_json(cfg: &Config, manifest: &Manifest, base_url: &str) -> Value {
    let bboxes = derive_layer_bboxes(cfg, manifest);
    let collections: Vec<Collection> = cfg
        .layers
        .iter()
        .filter(|l| l.permits_op(ServiceOp::OgcTilesGetCollection))
        .map(|l| build_collection_dto(cfg, l, bboxes.get(&l.name).copied(), base_url))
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
pub fn build_collection_json(cfg: &Config, manifest: &Manifest, base_url: &str, collection_id: &str) -> Option<Value> {
    let layer = cfg.layers.iter().find(|l| l.name.as_str() == collection_id)?;
    if !layer.permits_op(ServiceOp::OgcTilesGetCollection) {
        return None;
    }
    let bboxes = derive_layer_bboxes(cfg, manifest);
    let dto = build_collection_dto(cfg, layer, bboxes.get(&layer.name).copied(), base_url);
    Some(serde_json::to_value(dto).unwrap_or(Value::Null))
}

fn build_collection_dto(cfg: &Config, layer: &Layer, bbox: Option<Bbox>, base_url: &str) -> Collection {
    let id = layer.name.as_str();
    let extent = bbox.or(layer.bbox).map(|bb| Extent {
        spatial: Some(SpatialExtent {
            bbox: vec![[bb.min_x, bb.min_y, bb.max_x, bb.max_y]],
            crs: Some(layer_native_crs(cfg, layer).to_owned()),
        }),
    });
    let links = vec![
        Link::new(format!("{base_url}/collections/{id}"), REL_SELF)
            .with_type(MEDIA_JSON)
            .with_title("Collection"),
        Link::new(format!("{base_url}/collections/{id}/map/tiles"), REL_TILESETS_MAP)
            .with_type(MEDIA_JSON)
            .with_title("Map tilesets"),
    ];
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

/// Resolve a layer's native CRS for extent labelling. Mirrors
/// `mars-wmts/capabilities.rs::layer_native_crs`.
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

/// Per-layer bbox derivation. Same gap as WMTS's `derive_layer_bboxes`:
/// today this only echoes `Layer::bbox`; richer manifest-derived extents
/// land alongside the v3 page-entry work.
fn derive_layer_bboxes(cfg: &Config, _manifest: &Manifest) -> std::collections::HashMap<LayerId, Bbox> {
    let mut out = std::collections::HashMap::new();
    for layer in &cfg.layers {
        if let Some(bb) = layer.bbox {
            out.entry(layer.name.clone()).or_insert(bb);
        }
    }
    out
}

fn opt_nonempty(s: &str) -> Option<String> {
    if s.is_empty() { None } else { Some(s.to_owned()) }
}
