//! Build `/ogc/maps/collections` and `/ogc/maps/collections/{id}` JSON.
//!
//! Collection filtering uses [`mars_config::Layer::permits_op`] for
//! `OgcMapsGetMap`: denied layers are absent from the listing AND a direct
//! lookup must 404 at the HTTP edge (existence-leak protection - handlers
//! collapse "absent" and "denied" into the same 404 regardless of cause).
//!
//! Pagination follows OGC API - Common Part 2 (Collections). `limit` defaults
//! to 10 and is clamped to [`MAX_LIMIT`]; `offset` skips ahead. `rel="next"`
//! and `rel="prev"` links surface when additional pages exist.

use std::collections::BTreeMap;

use mars_config::{ClassStyle, Config, Layer, ServiceOp};
use mars_ogc_common::PublicRoot;
use mars_ogc_common::media::{MEDIA_GEOJSON, MEDIA_GML32};
use mars_ogc_common::rels::REL_ITEMS;
use mars_types::{Bbox, DimensionName, DimensionValue, LayerDimensionMetadata, LayerId, Manifest};
use serde_json::Value;

use crate::OgcMapsConfig;
use crate::dto::collections::{Collection, Collections, DimensionExtent, Extent, SpatialExtent, TemporalExtent};
use crate::dto::links::{
    Link, MEDIA_JSON, REL_ALTERNATE, REL_MAP, REL_SELF, REL_STYLED_MAP, REL_STYLESHEET, REL_TILESETS_MAP,
};

const MIME_PNG: &str = "image/png";
const NATIVE_STYLE_MIME: &str = "application/vnd.mars.style+json";
// wfs gml output format requested by the cross-protocol link
const WFS_GML32_OUTPUT_FORMAT: &str = "application/gml+xml;version=3.2";
/// OGC API - Common Part 2 default temporal reference system URI: ISO 8601
/// Gregorian UTC. emitted as `trs` when we publish a temporal extent so
/// clients can disambiguate from non-default TRSes once they appear.
const TRS_ISO8601_GREGORIAN_UTC: &str = "http://www.opengis.net/def/uom/ISO-8601/0/Gregorian";

/// pagination defaults for the `/collections` list. mirror ogc-tiles to keep
/// the two protocols structurally aligned: default 10, cap 1000. local
/// constants until `OgcMapsConfig` grows knobs - keeps operator yaml clean.
const DEFAULT_LIMIT: usize = 10;
const MAX_LIMIT: usize = 1000;

/// Build the `/collections` listing. Filters out layers denied by
/// `OgcMapsGetMap` gating. Unpaginated convenience wrapper around
/// [`build_collections_json_paged`] so existing callers keep working.
#[must_use]
pub fn build_collections_json(cfg: &Config, ogc_cfg: &OgcMapsConfig, manifest: &Manifest, base_url: &str) -> Value {
    build_collections_json_paged(cfg, ogc_cfg, manifest, base_url, None, None)
}

/// Build the `/collections` listing with OGC Common 2.0 pagination. `limit`
/// caps the per-page count (default 10, clamp at [`MAX_LIMIT`]); `offset`
/// skips ahead. Emits `rel="next"` / `rel="prev"` when more pages exist.
#[must_use]
pub fn build_collections_json_paged(
    cfg: &Config,
    ogc_cfg: &OgcMapsConfig,
    manifest: &Manifest,
    base_url: &str,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Value {
    let visible: Vec<&Layer> = cfg
        .layers
        .iter()
        .filter(|l| l.permits_op(ServiceOp::OgcMapsGetMap))
        .collect();
    let total = visible.len();
    let lim = clamp_limit(limit);
    let off = offset.unwrap_or(0) as usize;
    let start = off.min(total);
    let end = start.saturating_add(lim).min(total);
    let page = &visible[start..end];
    let collections: Vec<Collection> = page
        .iter()
        .map(|l| build_collection_dto(cfg, ogc_cfg, l, manifest, base_url))
        .collect();

    let mut links = vec![
        Link::new(self_href(base_url, lim, off), REL_SELF)
            .with_type(MEDIA_JSON)
            .with_title("Collections"),
    ];
    if end < total {
        let next_off = end;
        links.push(
            Link::new(self_href(base_url, lim, next_off), "next")
                .with_type(MEDIA_JSON)
                .with_title("Next page"),
        );
    }
    if start > 0 {
        let prev_off = start.saturating_sub(lim);
        links.push(
            Link::new(self_href(base_url, lim, prev_off), "prev")
                .with_type(MEDIA_JSON)
                .with_title("Previous page"),
        );
    }

    let body = Collections { links, collections };
    serde_json::to_value(body).unwrap_or(Value::Null)
}

fn clamp_limit(limit: Option<u32>) -> usize {
    let raw = limit.map_or(DEFAULT_LIMIT, |n| n as usize);
    raw.clamp(1, MAX_LIMIT)
}

fn self_href(base_url: &str, limit: usize, offset: usize) -> String {
    if offset == 0 && limit == DEFAULT_LIMIT {
        // canonical bare /collections href when paging is at defaults
        return format!("{base_url}/collections");
    }
    format!("{base_url}/collections?limit={limit}&offset={offset}")
}

/// Build `/collections/{id}` for a single layer. Returns `None` when the
/// layer is absent or denied; handlers translate that to 404.
#[must_use]
pub fn build_collection_json(
    cfg: &Config,
    ogc_cfg: &OgcMapsConfig,
    manifest: &Manifest,
    layer_id: &str,
    base_url: &str,
) -> Option<Value> {
    let layer = cfg.layers.iter().find(|l| l.name.as_str() == layer_id)?;
    if !layer.permits_op(ServiceOp::OgcMapsGetMap) {
        return None;
    }
    let dto = build_collection_dto(cfg, ogc_cfg, layer, manifest, base_url);
    Some(serde_json::to_value(dto).unwrap_or(Value::Null))
}

fn build_collection_dto(
    cfg: &Config,
    ogc_cfg: &OgcMapsConfig,
    layer: &Layer,
    manifest: &Manifest,
    base_url: &str,
) -> Collection {
    let id = layer.name.as_str();
    let spatial_bb = layer.bbox;
    let dim_meta = manifest.dimension_metadata.get(&layer.name);
    let temporal = dim_meta.and_then(derive_temporal_extent);
    let custom = dim_meta.map(derive_custom_extents).unwrap_or_default();
    let extent = if spatial_bb.is_some() || temporal.is_some() || !custom.is_empty() {
        Some(Extent {
            spatial: spatial_bb.map(|bb: Bbox| SpatialExtent {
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
    let root = PublicRoot::from_protocol_base(base_url, "/ogc/maps");
    if cfg.interfaces.ogc_tiles.as_ref().is_some_and(|c| c.enabled) {
        links.push(
            Link::new(
                format!("{}/collections/{id}/map/tiles", root.tiles()),
                REL_TILESETS_MAP,
            )
            .with_type(MEDIA_JSON)
            .with_title("Map tilesets"),
        );
    }
    if cfg.interfaces.ogc_styles.as_ref().is_some_and(|c| c.enabled) {
        for style in styles_for_layer(layer) {
            links.push(
                Link::new(format!("{}/styles/{style}", root.styles()), REL_STYLESHEET)
                    .with_type(NATIVE_STYLE_MIME)
                    .with_title(format!("Stylesheet: {style}")),
            );
        }
    }
    if cfg.interfaces.ogc_features.enabled {
        links.push(
            Link::new(
                format!("{}/ogc/features/collections/{id}/items", root.as_str()),
                REL_ITEMS,
            )
            .with_type(MEDIA_GEOJSON)
            .with_title("Features as GeoJSON"),
        );
    }
    if cfg.interfaces.wfs.enabled {
        links.push(
            Link::new(
                format!(
                    "{}/wfs?service=WFS&version=2.0.0&request=GetFeature&typeNames={id}&outputFormat={WFS_GML32_OUTPUT_FORMAT}",
                    root.as_str()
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

/// Build a `TemporalExtent` from the manifest's observed time buckets. emits
/// `None` when the layer has no `Time` dimension declared or the bucket set
/// is empty (a fresh deploy that hasn't produced any instants yet).
fn derive_temporal_extent(meta: &LayerDimensionMetadata) -> Option<TemporalExtent> {
    let buckets = meta.available_buckets.get(&DimensionName::Time)?;
    let mut min_ms: Option<i64> = None;
    let mut max_ms: Option<i64> = None;
    for v in buckets {
        if let DimensionValue::Instant(ms) = v {
            min_ms = Some(min_ms.map_or(*ms, |m| m.min(*ms)));
            max_ms = Some(max_ms.map_or(*ms, |m| m.max(*ms)));
        }
    }
    let min = min_ms?;
    let max = max_ms?;
    Some(TemporalExtent {
        interval: vec![[
            Some(mars_config::format_ms_as_iso8601(min)),
            Some(mars_config::format_ms_as_iso8601(max)),
        ]],
        trs: Some(TRS_ISO8601_GREGORIAN_UTC.to_owned()),
    })
}

/// Build the custom-axis extent map from the manifest's observed buckets.
/// `Elevation` (numeric) emits as a closed interval. `Custom(name)` emits as
/// an enumerated `values` list (text) or an interval (numeric). axes with
/// empty bucket sets are omitted entirely.
fn derive_custom_extents(meta: &LayerDimensionMetadata) -> BTreeMap<String, DimensionExtent> {
    let mut out = BTreeMap::new();
    for (name, buckets) in &meta.available_buckets {
        if buckets.is_empty() {
            continue;
        }
        let (key, ext) = match name {
            DimensionName::Time => continue, // handled separately on the TemporalExtent
            DimensionName::Elevation => ("elevation".to_owned(), numeric_interval_extent(buckets)),
            DimensionName::Custom(n) => (n.clone(), dynamic_extent(buckets)),
        };
        if ext.interval.is_some() || ext.values.is_some() {
            out.insert(key, ext);
        }
    }
    out
}

/// emit a closed numeric interval for a bucket set known to be numeric.
fn numeric_interval_extent(buckets: &std::collections::BTreeSet<DimensionValue>) -> DimensionExtent {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut any = false;
    for v in buckets {
        if let DimensionValue::Number(n) = v {
            any = true;
            if *n < min {
                min = *n;
            }
            if *n > max {
                max = *n;
            }
        }
    }
    if !any {
        return DimensionExtent {
            interval: None,
            values: None,
            reference: None,
        };
    }
    DimensionExtent {
        interval: Some([Some(min.to_string()), Some(max.to_string())]),
        values: None,
        reference: None,
    }
}

/// pick the right shape for a custom axis: numeric -> interval; text/mixed
/// -> enumerated values. preserves bucket iteration order (BTreeSet is sorted).
fn dynamic_extent(buckets: &std::collections::BTreeSet<DimensionValue>) -> DimensionExtent {
    let all_numeric = buckets.iter().all(|v| matches!(v, DimensionValue::Number(_)));
    if all_numeric {
        return numeric_interval_extent(buckets);
    }
    let values: Vec<Value> = buckets
        .iter()
        .map(|v| match v {
            DimensionValue::Instant(ms) => Value::String(mars_config::format_ms_as_iso8601(*ms)),
            DimensionValue::Number(n) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
            DimensionValue::Text(s) => Value::String(s.clone()),
        })
        .collect();
    DimensionExtent {
        interval: None,
        values: Some(values),
        reference: None,
    }
}
