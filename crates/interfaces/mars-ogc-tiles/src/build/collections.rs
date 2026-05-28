//! Build `/ogc/tiles/collections` and `/ogc/tiles/collections/{id}` JSON.
//!
//! Collection filtering uses `Layer::permits_op(OgcTilesGetCollection)`:
//! denied layers disappear from the list AND a direct lookup must 404 at the
//! HTTP edge (handlers translate "no such collection" into 404 regardless of
//! the underlying cause to avoid an existence leak).

use mars_config::{Config, Layer, ServiceOp};
use mars_ogc_common::build::{
    clamp_limit, collections_self_href, derive_custom_extents, derive_temporal_extent, opt_nonempty, styles_for_layer,
};
use mars_ogc_common::media::{MEDIA_GEOJSON, MEDIA_GML32};
use mars_ogc_common::rels::REL_ITEMS;
use mars_types::{Bbox, LayerId, Manifest};
use serde_json::Value;

use crate::dto::collections::{Collection, Collections, Extent, SpatialExtent};
use crate::dto::links::{
    Link, MEDIA_JSON, REL_ALTERNATE, REL_MAP, REL_QUERYABLES, REL_SELF, REL_STYLESHEET, REL_TILESETS_MAP,
};

const MIME_PNG: &str = "image/png";
const NATIVE_STYLE_MIME: &str = "application/vnd.mars.style+json";
// wfs gml output format requested by the cross-protocol link
const WFS_GML32_OUTPUT_FORMAT: &str = "application/gml+xml;version=3.2";

/// Build the `/collections` listing. Filters out layers denied by
/// `OgcTilesGetCollection` gating. Unpaginated convenience wrapper around
/// [`build_collections_json_paged`] so existing callers keep working.
#[must_use]
pub fn build_collections_json(cfg: &Config, manifest: &Manifest, base_url: &str) -> Value {
    build_collections_json_paged(cfg, manifest, base_url, None, None)
}

/// Build the `/collections` listing with OGC Common 2.0 pagination. `limit`
/// caps the per-page count, `offset` skips ahead. Emits `rel="next"` /
/// `rel="prev"` when more pages exist.
#[must_use]
pub fn build_collections_json_paged(
    cfg: &Config,
    manifest: &Manifest,
    base_url: &str,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Value {
    let bboxes = derive_layer_bboxes(cfg, manifest);
    let visible: Vec<&Layer> = cfg
        .layers
        .iter()
        .filter(|l| l.permits_op(ServiceOp::OgcTilesGetCollection))
        .collect();
    let total = visible.len();
    let lim = clamp_limit(limit);
    let off = offset.unwrap_or(0) as usize;
    let start = off.min(total);
    let end = start.saturating_add(lim).min(total);
    let page = &visible[start..end];
    let collections: Vec<Collection> = page
        .iter()
        .map(|l| build_collection_dto(cfg, l, bboxes.get(&l.name).copied(), manifest, base_url))
        .collect();

    let mut links = vec![
        Link::new(collections_self_href(base_url, lim, off), REL_SELF)
            .with_type(MEDIA_JSON)
            .with_title("Collections"),
    ];
    if end < total {
        links.push(
            Link::new(collections_self_href(base_url, lim, end), "next")
                .with_type(MEDIA_JSON)
                .with_title("Next page"),
        );
    }
    if start > 0 {
        let prev_off = start.saturating_sub(lim);
        links.push(
            Link::new(collections_self_href(base_url, lim, prev_off), "prev")
                .with_type(MEDIA_JSON)
                .with_title("Previous page"),
        );
    }

    let body = Collections { links, collections };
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
    let dto = build_collection_dto(cfg, layer, bboxes.get(&layer.name).copied(), manifest, base_url);
    Some(serde_json::to_value(dto).unwrap_or(Value::Null))
}

fn build_collection_dto(
    cfg: &Config,
    layer: &Layer,
    bbox: Option<Bbox>,
    manifest: &Manifest,
    base_url: &str,
) -> Collection {
    let id = layer.name.as_str();
    let spatial_bb = bbox.or(layer.bbox);
    let dim_meta = manifest.dimension_metadata.get(&layer.name);
    let temporal = dim_meta.and_then(derive_temporal_extent);
    let custom = dim_meta.map(derive_custom_extents).unwrap_or_default();
    let extent = if spatial_bb.is_some() || temporal.is_some() || !custom.is_empty() {
        Some(Extent {
            spatial: spatial_bb.map(|bb| SpatialExtent {
                bbox: vec![[bb.min_x, bb.min_y, bb.max_x, bb.max_y]],
                crs: Some(layer_native_crs(cfg, layer).to_owned()),
            }),
            temporal,
            custom,
        })
    } else {
        None
    };
    let mut links = vec![
        Link::new(format!("{base_url}/collections/{id}"), REL_SELF)
            .with_type(MEDIA_JSON)
            .with_title("Collection"),
        Link::new(format!("{base_url}/collections/{id}/map/tiles"), REL_TILESETS_MAP)
            .with_type(MEDIA_JSON)
            .with_title("Map tilesets"),
    ];
    // queryables only exist for vector collections; raster has no filterable
    // attribute surface (mirrors the builder returning None for raster).
    if is_vector_layer(layer) {
        links.push(
            Link::new(format!("{base_url}/collections/{id}/queryables"), REL_QUERYABLES)
                .with_type(MEDIA_JSON)
                .with_title("Queryable attributes"),
        );
    }
    // cross-protocol links, gated on the target endpoint being enabled
    let root = sibling_root(base_url);
    if cfg.interfaces.ogc_maps.as_ref().is_some_and(|c| c.enabled) {
        links.push(
            Link::new(format!("{root}/ogc/maps/collections/{id}/map"), REL_MAP)
                .with_type(MIME_PNG)
                .with_title("Default-style rendered map"),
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

/// strip the known `/ogc/tiles` suffix so cross-protocol links can target
/// sibling endpoints under the same public root.
fn sibling_root(base_url: &str) -> &str {
    base_url.strip_suffix("/ogc/tiles").unwrap_or(base_url)
}

fn is_vector_layer(layer: &Layer) -> bool {
    !layer.sources.is_empty() && layer.raster.is_none()
}
