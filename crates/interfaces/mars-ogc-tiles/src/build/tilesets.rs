//! Build the tilesets list (`.../map/tiles`) and single tileset
//! (`.../map/tiles/{tms}`) documents. The same shape serves the
//! collection-rooted path and the per-style variant
//! (`.../styles/{styleId}/map/tiles`); only the URL prefix differs, plus a
//! reciprocal `styles` back-link on the styled tileset.

use mars_config::{Config, ServiceOp, TileMatrixSet};
use mars_ogc_common::ProtocolBase;
use mars_ogc_common::build::TRS_ISO8601_GREGORIAN_UTC;
use mars_types::{DimensionName, DimensionValue, LayerDimensionMetadata, Manifest};
use serde_json::Value;

use crate::dto::links::{
    Link, MEDIA_JSON, REL_GEODATA, REL_ITEM, REL_SELF, REL_STYLES, REL_TILESET, REL_TILING_SCHEME,
};
use crate::dto::tilesets::{TileMatrixLimits, Tileset, TilesetDimension, TilesetSummary, TilesetsList};

/// Where a tileset is rooted: the bare collection or its per-style variant.
/// Holds the optional style segment so link assembly stays shared between the
/// styled and non-styled builders.
struct TilesetScope<'a> {
    collection_id: &'a str,
    style_id: Option<&'a str>,
}

impl TilesetScope<'_> {
    /// Absolute prefix up to the tileset root: `{base}/collections/{id}` or
    /// `{base}/collections/{id}/styles/{styleId}`.
    fn prefix(&self, base_url: &str) -> String {
        match self.style_id {
            Some(style) => format!("{base_url}/collections/{}/styles/{style}", self.collection_id),
            None => format!("{base_url}/collections/{}", self.collection_id),
        }
    }
}

/// Build the tilesets list for `collection_id`. Returns `None` when the
/// collection is absent or denied (handlers turn that into 404).
#[must_use]
pub fn build_tilesets_json(cfg: &Config, base_url: &str, collection_id: &str) -> Option<Value> {
    build_tilesets_scoped(cfg, base_url, &scope(collection_id, None))
}

/// Per-style tilesets list at `.../styles/{styleId}/map/tiles`. Style
/// existence / exposure is gated at the HTTP edge; this builder only shapes
/// the styled URLs.
#[must_use]
pub fn build_styled_tilesets_json(cfg: &Config, base_url: &str, collection_id: &str, style_id: &str) -> Option<Value> {
    build_tilesets_scoped(cfg, base_url, &scope(collection_id, Some(style_id)))
}

/// Build the single tileset document for `(collection_id, tms_id)`. Returns
/// `None` when the collection is absent / denied or the TMS isn't exposed.
/// `manifest` provides the dimension buckets that surface as the tileset's
/// per-axis dimension metadata extension.
#[must_use]
pub fn build_tileset_json(
    cfg: &Config,
    manifest: &Manifest,
    base_url: &str,
    collection_id: &str,
    tms_id: &str,
) -> Option<Value> {
    build_tileset_scoped(cfg, manifest, base_url, &scope(collection_id, None), tms_id)
}

/// Per-style single tileset at `.../styles/{styleId}/map/tiles/{tms}`. Adds a
/// reciprocal `styles` back-link to the owning style document.
#[must_use]
pub fn build_styled_tileset_json(
    cfg: &Config,
    manifest: &Manifest,
    base_url: &str,
    collection_id: &str,
    style_id: &str,
    tms_id: &str,
) -> Option<Value> {
    build_tileset_scoped(cfg, manifest, base_url, &scope(collection_id, Some(style_id)), tms_id)
}

fn scope<'a>(collection_id: &'a str, style_id: Option<&'a str>) -> TilesetScope<'a> {
    TilesetScope {
        collection_id,
        style_id,
    }
}

fn build_tilesets_scoped(cfg: &Config, base_url: &str, scope: &TilesetScope) -> Option<Value> {
    let layer = cfg.layers.iter().find(|l| l.name.as_str() == scope.collection_id)?;
    if !layer.permits_op(ServiceOp::OgcTilesGetCollection) {
        return None;
    }
    let prefix = scope.prefix(base_url);
    let tilesets = exposed_tile_matrix_sets(cfg)
        .into_iter()
        .map(|(name, tms)| build_tileset_summary(base_url, &prefix, scope.collection_id, &name, &tms))
        .collect();
    let body = TilesetsList {
        tilesets,
        links: vec![
            Link::new(format!("{prefix}/map/tiles"), REL_SELF)
                .with_type(MEDIA_JSON)
                .with_title("Tilesets"),
        ],
    };
    Some(serde_json::to_value(body).unwrap_or(Value::Null))
}

fn build_tileset_scoped(
    cfg: &Config,
    manifest: &Manifest,
    base_url: &str,
    scope: &TilesetScope,
    tms_id: &str,
) -> Option<Value> {
    let layer = cfg.layers.iter().find(|l| l.name.as_str() == scope.collection_id)?;
    if !layer.permits_op(ServiceOp::OgcTilesGetCollection) {
        return None;
    }
    let exposed = exposed_tile_matrix_sets(cfg);
    let (name, tms) = exposed.iter().find(|(n, _)| n == tms_id)?;

    let prefix = scope.prefix(base_url);
    let collection_id = scope.collection_id;
    let mut links = vec![
        Link::new(format!("{prefix}/map/tiles/{name}"), REL_SELF)
            .with_type(MEDIA_JSON)
            .with_title("Tileset"),
        Link::new(format!("{base_url}/tileMatrixSets/{name}"), REL_TILING_SCHEME)
            .with_type(MEDIA_JSON)
            .with_title("Tiling scheme"),
        // back-link from the tileset to its owning collection. spec uses the
        // ogc `geodata` rel since the collection itself is the data resource
        // the tileset tiles.
        Link::new(format!("{base_url}/collections/{collection_id}"), REL_GEODATA)
            .with_type(MEDIA_JSON)
            .with_title("Owning collection"),
        // url template per OGC API - Tiles. clients substitute the placeholders.
        Link::new(
            format!("{prefix}/map/tiles/{name}/{{tileMatrix}}/{{tileRow}}/{{tileCol}}"),
            REL_ITEM,
        )
        .with_title("Map tile template"),
    ];
    if let Some(style) = scope.style_id {
        let styles_root = ProtocolBase::new(base_url, "/ogc/tiles").styles();
        links.push(
            Link::new(format!("{styles_root}/styles/{style}"), REL_STYLES)
                .with_type(MEDIA_JSON)
                .with_title("Owning style"),
        );
    }

    let dimensions = manifest
        .dimension_metadata
        .get(&layer.name)
        .map(derive_tileset_dimensions)
        .unwrap_or_default();

    let body = Tileset {
        title: format!("{collection_id} tiles in {name}"),
        tile_matrix_set_uri: format!("{base_url}/tileMatrixSets/{name}"),
        crs: tms.crs.as_str().to_owned(),
        data_type: "map".into(),
        tile_matrix_set_limits: Vec::<TileMatrixLimits>::new(),
        dimensions,
        links,
    };
    Some(serde_json::to_value(body).unwrap_or(Value::Null))
}

fn build_tileset_summary(
    base_url: &str,
    prefix: &str,
    collection_id: &str,
    name: &str,
    tms: &TileMatrixSet,
) -> TilesetSummary {
    TilesetSummary {
        title: format!("{collection_id} tiles in {name}"),
        tile_matrix_set_uri: format!("{base_url}/tileMatrixSets/{name}"),
        crs: tms.crs.as_str().to_owned(),
        data_type: "map".into(),
        links: vec![
            Link::new(format!("{prefix}/map/tiles/{name}"), REL_TILESET)
                .with_type(MEDIA_JSON)
                .with_title("Tileset"),
            Link::new(format!("{base_url}/tileMatrixSets/{name}"), REL_TILING_SCHEME)
                .with_type(MEDIA_JSON)
                .with_title("Tiling scheme"),
        ],
    }
}

/// Allowlist-aware listing of TileMatrixSet entries. Mirrors
/// `mars-wmts/capabilities.rs::exposed_tile_matrix_sets`.
fn exposed_tile_matrix_sets(cfg: &Config) -> Vec<(String, TileMatrixSet)> {
    let allow: Option<Vec<&str>> = cfg
        .interfaces
        .ogc_tiles
        .as_ref()
        .map(|w| w.tile_matrix_sets.iter().map(String::as_str).collect());
    cfg.tile_matrix_sets
        .iter()
        .filter(|(name, _)| match &allow {
            Some(names) if !names.is_empty() => names.contains(&name.as_str()),
            _ => true,
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Derive the per-axis `TilesetDimension` list from the layer's manifest
/// metadata. mirrors the `/collections/{id}` derivation in `collections.rs`
/// shape-for-shape so a client sees identical extents on both endpoints.
fn derive_tileset_dimensions(meta: &LayerDimensionMetadata) -> Vec<TilesetDimension> {
    let mut out = Vec::new();
    for (name, buckets) in &meta.available_buckets {
        if buckets.is_empty() {
            continue;
        }
        let dim = match name {
            DimensionName::Time => time_dimension(buckets),
            DimensionName::Elevation => elevation_dimension(buckets),
            DimensionName::Custom(n) => custom_dimension(n, buckets),
        };
        out.push(dim);
    }
    out
}

fn time_dimension(buckets: &std::collections::BTreeSet<DimensionValue>) -> TilesetDimension {
    let mut min_ms: Option<i64> = None;
    let mut max_ms: Option<i64> = None;
    for v in buckets {
        if let DimensionValue::Instant(ms) = v {
            min_ms = Some(min_ms.map_or(*ms, |m| m.min(*ms)));
            max_ms = Some(max_ms.map_or(*ms, |m| m.max(*ms)));
        }
    }
    let interval = match (min_ms, max_ms) {
        (Some(min), Some(max)) => Some([
            Some(mars_config::format_ms_as_iso8601(min)),
            Some(mars_config::format_ms_as_iso8601(max)),
        ]),
        _ => None,
    };
    TilesetDimension {
        name: DimensionName::Time.wire_name().to_owned(),
        interval,
        values: None,
        reference: Some(TRS_ISO8601_GREGORIAN_UTC.to_owned()),
    }
}

fn elevation_dimension(buckets: &std::collections::BTreeSet<DimensionValue>) -> TilesetDimension {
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
    let interval = any.then(|| [Some(min.to_string()), Some(max.to_string())]);
    TilesetDimension {
        name: DimensionName::Elevation.wire_name().to_owned(),
        interval,
        values: None,
        reference: None,
    }
}

fn custom_dimension(axis: &str, buckets: &std::collections::BTreeSet<DimensionValue>) -> TilesetDimension {
    let all_numeric = buckets.iter().all(|v| matches!(v, DimensionValue::Number(_)));
    if all_numeric {
        let mut elev = elevation_dimension(buckets);
        elev.name = axis.to_owned();
        return elev;
    }
    let values: Vec<Value> = buckets
        .iter()
        .map(|v| match v {
            DimensionValue::Instant(ms) => Value::String(mars_config::format_ms_as_iso8601(*ms)),
            DimensionValue::Number(n) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
            DimensionValue::Text(s) => Value::String(s.clone()),
        })
        .collect();
    TilesetDimension {
        name: axis.to_owned(),
        interval: None,
        values: Some(values),
        reference: None,
    }
}
