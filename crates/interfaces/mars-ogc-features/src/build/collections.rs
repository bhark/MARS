//! Build `/ogc/features/collections` and `/ogc/features/collections/{id}`
//! JSON. Mirrors `mars_ogc_tiles::build::collections` but emits feature
//! collections with `itemType=feature`, `storageCrs`, and cross-protocol
//! links to Tiles / Maps / Styles / WFS when those interfaces are on.
//!
//! Collection filtering uses `Layer::permits_op(OgcFeaturesGetItems)`:
//! denied layers disappear from the list AND a direct lookup returns
//! `None` so the HTTP edge can map to 404.

use mars_config::{Config, Layer, OgcFeaturesConfig, ServiceOp};
use mars_proj::transform_wkb;
use mars_types::{Bbox, CrsCode, Manifest};
use serde_json::Value;

use crate::dto::collections::{Extent, FeatureCollection, FeatureCollections, SpatialExtent};
use crate::dto::links::{
    Link, MEDIA_GEOJSON, MEDIA_HTML, MEDIA_JSON, REL_ITEMS, REL_MAP, REL_QUERYABLES, REL_SCHEMA, REL_SELF,
    REL_STYLESHEET,
};

const NATIVE_STYLE_MIME: &str = "application/vnd.mars.style+json";
const MIME_PNG: &str = "image/png";
const CRS84_URI: &str = "http://www.opengis.net/def/crs/OGC/1.3/CRS84";

/// Build the `/collections` listing. Filters out raster-only layers and
/// layers denied by `OgcFeaturesGetItems` gating.
#[must_use]
pub fn build_collections_json(cfg: &Config, ogc_cfg: &OgcFeaturesConfig, manifest: &Manifest, base_url: &str) -> Value {
    let collections: Vec<FeatureCollection> = cfg
        .layers
        .iter()
        .filter(|l| is_vector_layer(l) && l.permits_op(ServiceOp::OgcFeaturesGetItems))
        .map(|l| build_feature_collection_dto(cfg, ogc_cfg, manifest, l, base_url))
        .collect();
    let body = FeatureCollections {
        links: vec![
            Link::new(format!("{base_url}/collections"), REL_SELF)
                .with_type(MEDIA_JSON)
                .with_title("Feature collections"),
        ],
        collections,
    };
    serde_json::to_value(body).unwrap_or(Value::Null)
}

/// Build `/collections/{id}` for a single layer. Returns `None` when the
/// layer is absent, raster-only, or gated out.
#[must_use]
pub fn build_collection_json(
    cfg: &Config,
    ogc_cfg: &OgcFeaturesConfig,
    manifest: &Manifest,
    base_url: &str,
    collection_id: &str,
) -> Option<Value> {
    let layer = cfg.layers.iter().find(|l| l.name.as_str() == collection_id)?;
    if !is_vector_layer(layer) {
        return None;
    }
    if !layer.permits_op(ServiceOp::OgcFeaturesGetItems) {
        return None;
    }
    let dto = build_feature_collection_dto(cfg, ogc_cfg, manifest, layer, base_url);
    Some(serde_json::to_value(dto).unwrap_or(Value::Null))
}

fn build_feature_collection_dto(
    cfg: &Config,
    ogc_cfg: &OgcFeaturesConfig,
    manifest: &Manifest,
    layer: &Layer,
    base_url: &str,
) -> FeatureCollection {
    let id = layer.name.as_str();
    let native = native_crs_for_layer(cfg, layer);
    let storage_crs = native.as_str().to_owned();

    // wgs84-projected extent for the collection. prefer the manifest's
    // binding-level `combined_bbox` (matches reality), fall back to the
    // declared `layer.bbox` configured in cfg.
    let extent = manifest_extent_wgs84(manifest, layer)
        .or_else(|| layer.bbox.map(|bb| (bb, native.clone())))
        .and_then(|(bb, src_crs)| reproject_bbox_to_wgs84(bb, &src_crs).map(|w| (w, src_crs)))
        .map(|(wgs, _)| Extent {
            spatial: Some(SpatialExtent {
                bbox: vec![[wgs.min_x, wgs.min_y, wgs.max_x, wgs.max_y]],
                crs: Some(CRS84_URI.to_owned()),
            }),
            ..Default::default()
        });

    let mut crs_list: Vec<String> = vec![CRS84_URI.to_owned(), storage_crs.clone()];
    for declared in &ogc_cfg.declared_crs {
        if !crs_list.contains(declared) {
            crs_list.push(declared.clone());
        }
    }

    let mut links: Vec<Link> = vec![
        Link::new(format!("{base_url}/collections/{id}"), REL_SELF)
            .with_type(MEDIA_JSON)
            .with_title("Feature collection"),
        Link::new(format!("{base_url}/collections/{id}/items"), REL_ITEMS)
            .with_type(MEDIA_GEOJSON)
            .with_title("Features (GeoJSON)"),
        Link::new(format!("{base_url}/collections/{id}/queryables"), REL_QUERYABLES)
            .with_type(MEDIA_JSON)
            .with_title("Queryables"),
        Link::new(format!("{base_url}/collections/{id}/schema"), REL_SCHEMA)
            .with_type(MEDIA_JSON)
            .with_title("Feature schema"),
    ];
    if ogc_cfg.html {
        links.push(
            Link::new(format!("{base_url}/collections/{id}/items?f=html"), "alternate")
                .with_type(MEDIA_HTML)
                .with_title("Features (HTML)"),
        );
    }
    // cross-protocol links, gated on each sibling endpoint being enabled.
    let root = sibling_root(base_url);
    if cfg.interfaces.ogc_tiles.as_ref().is_some_and(|c| c.enabled) {
        links.push(
            Link::new(format!("{root}/ogc/tiles/collections/{id}"), REL_SELF)
                .with_type(MEDIA_JSON)
                .with_title("Tile collection"),
        );
    }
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
    if cfg.interfaces.wfs.enabled {
        links.push(
            Link::new(
                format!("{root}/wfs?service=WFS&request=GetFeature&typeNames={id}"),
                "alternate",
            )
            .with_type("application/gml+xml;version=3.2")
            .with_title("WFS GetFeature"),
        );
    }

    FeatureCollection {
        id: id.to_owned(),
        title: opt_nonempty(&layer.title),
        description: opt_nonempty(&layer.abstract_),
        item_type: "feature".to_owned(),
        extent,
        crs: crs_list,
        storage_crs: Some(storage_crs),
        links,
    }
}

fn is_vector_layer(layer: &Layer) -> bool {
    !layer.sources.is_empty() && layer.raster.is_none()
}

fn native_crs_for_layer(cfg: &Config, layer: &Layer) -> CrsCode {
    layer
        .sources
        .first()
        .and_then(|sb| cfg.sources.iter().find(|s| s.id == sb.source))
        .map(|s| s.native_crs.clone())
        .or_else(|| cfg.sources.first().map(|s| s.native_crs.clone()))
        .unwrap_or_else(|| CrsCode::new("EPSG:4326"))
}

/// derive a wgs84-projected extent from manifest binding metadata. unions
/// every binding whose `source_table` matches one of this layer's binding
/// descriptors; returns `None` when nothing aligns (empty manifest, or no
/// binding the runtime has seen yet).
fn manifest_extent_wgs84(manifest: &Manifest, layer: &Layer) -> Option<(Bbox, CrsCode)> {
    let mut acc: Option<(Bbox, CrsCode)> = None;
    for sb in &layer.sources {
        let descriptor = sb.source_descriptor();
        let Some(bm) = manifest
            .bindings
            .iter()
            .find(|b| binding_matches(b.source_table.as_str(), &descriptor))
        else {
            continue;
        };
        match acc.as_mut() {
            Some((bb, _)) => {
                *bb = union_bbox(*bb, bm.combined_bbox);
            }
            None => acc = Some((bm.combined_bbox, bm.native_crs.clone())),
        }
    }
    acc
}

/// match a manifest binding's `source_table` against a layer-binding
/// `source_descriptor()`. exact match wins; otherwise the prefix-match form
/// (postgis-sql descriptor includes `sql:` while the manifest table may be
/// the wrapped `(<sql>) AS src` form).
fn binding_matches(manifest_table: &str, descriptor: &str) -> bool {
    manifest_table == descriptor || manifest_table.contains(descriptor) || descriptor.contains(manifest_table)
}

/// reproject a bbox to wgs84 by sampling its four corners through
/// `mars_proj::transform_wkb`. wkb sampling avoids depending on a separate
/// envelope transformer.
fn reproject_bbox_to_wgs84(bb: Bbox, src: &CrsCode) -> Option<Bbox> {
    if is_wgs84(src) {
        return Some(bb);
    }
    let target = CrsCode::new("EPSG:4326");
    // wkb for a 4-vertex linestring covering the bbox corners. format is
    // little-endian, type=2 (linestring), npoints=4, then 4 (x,y) pairs.
    let mut buf: Vec<u8> = Vec::with_capacity(1 + 4 + 4 + 4 * 16);
    buf.push(1);
    buf.extend_from_slice(&2u32.to_le_bytes());
    buf.extend_from_slice(&4u32.to_le_bytes());
    for (x, y) in [
        (bb.min_x, bb.min_y),
        (bb.max_x, bb.min_y),
        (bb.max_x, bb.max_y),
        (bb.min_x, bb.max_y),
    ] {
        buf.extend_from_slice(&x.to_le_bytes());
        buf.extend_from_slice(&y.to_le_bytes());
    }
    let out = transform_wkb(&buf, src, &target).ok()?;
    // parse back: skip 9-byte header, then 4 (x,y) pairs.
    if out.len() < 9 + 4 * 16 {
        return None;
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for i in 0..4 {
        let base = 9 + i * 16;
        let x = f64::from_le_bytes(out[base..base + 8].try_into().ok()?);
        let y = f64::from_le_bytes(out[base + 8..base + 16].try_into().ok()?);
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
        return None;
    }
    Some(Bbox::new(min_x, min_y, max_x, max_y))
}

fn is_wgs84(crs: &CrsCode) -> bool {
    let s = crs.as_str();
    s.eq_ignore_ascii_case("OGC:CRS84")
        || s.eq_ignore_ascii_case("EPSG:4326")
        || s.eq_ignore_ascii_case("http://www.opengis.net/def/crs/OGC/1.3/CRS84")
}

fn union_bbox(a: Bbox, b: Bbox) -> Bbox {
    Bbox::new(
        a.min_x.min(b.min_x),
        a.min_y.min(b.min_y),
        a.max_x.max(b.max_x),
        a.max_y.max(b.max_y),
    )
}

fn opt_nonempty(s: &str) -> Option<String> {
    if s.is_empty() { None } else { Some(s.to_owned()) }
}

fn sibling_root(base_url: &str) -> &str {
    base_url.strip_suffix("/ogc/features").unwrap_or(base_url)
}

fn styles_for_layer(layer: &Layer) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for class in &layer.classes {
        if let mars_config::ClassStyle::Ref { name } = &class.style
            && !out.contains(&name.as_str())
        {
            out.push(name.as_str());
        }
    }
    out
}
