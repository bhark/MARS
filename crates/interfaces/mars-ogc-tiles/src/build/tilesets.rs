//! Build `/collections/{id}/map/tiles` (tilesets list) and
//! `/collections/{id}/map/tiles/{tms}` (single tileset). One tileset per
//! exposed TileMatrixSet for the resolved layer.

use mars_config::{Config, ServiceOp, TileMatrixSet};
use serde_json::Value;

use crate::dto::links::{Link, MEDIA_JSON, REL_ITEM, REL_SELF, REL_TILESET, REL_TILING_SCHEME};
use crate::dto::tilesets::{Tileset, TilesetSummary, TilesetsList};

/// Build the tilesets list for `collection_id`. Returns `None` when the
/// collection is absent or denied (handlers turn that into 404).
#[must_use]
pub fn build_tilesets_json(cfg: &Config, base_url: &str, collection_id: &str) -> Option<Value> {
    let layer = cfg.layers.iter().find(|l| l.name.as_str() == collection_id)?;
    if !layer.permits_op(ServiceOp::OgcTilesGetCollection) {
        return None;
    }
    let tilesets = exposed_tile_matrix_sets(cfg)
        .into_iter()
        .map(|(name, tms)| build_tileset_summary(base_url, collection_id, &name, &tms))
        .collect();
    let body = TilesetsList {
        tilesets,
        links: vec![
            Link::new(format!("{base_url}/collections/{collection_id}/map/tiles"), REL_SELF)
                .with_type(MEDIA_JSON)
                .with_title("Tilesets"),
        ],
    };
    Some(serde_json::to_value(body).unwrap_or(Value::Null))
}

/// Build the single tileset document for `(collection_id, tms_id)`. Returns
/// `None` when the collection is absent / denied or the TMS isn't exposed.
#[must_use]
pub fn build_tileset_json(cfg: &Config, base_url: &str, collection_id: &str, tms_id: &str) -> Option<Value> {
    let layer = cfg.layers.iter().find(|l| l.name.as_str() == collection_id)?;
    if !layer.permits_op(ServiceOp::OgcTilesGetCollection) {
        return None;
    }
    let exposed = exposed_tile_matrix_sets(cfg);
    let (name, tms) = exposed.iter().find(|(n, _)| n == tms_id)?;

    let links = vec![
        Link::new(
            format!("{base_url}/collections/{collection_id}/map/tiles/{name}"),
            REL_SELF,
        )
        .with_type(MEDIA_JSON)
        .with_title("Tileset"),
        Link::new(format!("{base_url}/tileMatrixSets/{name}"), REL_TILING_SCHEME)
            .with_type(MEDIA_JSON)
            .with_title("Tiling scheme"),
        // url template per OGC API - Tiles. clients substitute the placeholders.
        Link::new(
            format!("{base_url}/collections/{collection_id}/map/tiles/{name}/{{tileMatrix}}/{{tileRow}}/{{tileCol}}"),
            REL_ITEM,
        )
        .with_title("Map tile template"),
    ];

    let body = Tileset {
        title: format!("{collection_id} tiles in {name}"),
        tile_matrix_set_uri: format!("{base_url}/tileMatrixSets/{name}"),
        crs: tms.crs.as_str().to_owned(),
        data_type: "map".into(),
        tile_matrix_set_limits: Vec::new(),
        links,
    };
    Some(serde_json::to_value(body).unwrap_or(Value::Null))
}

fn build_tileset_summary(base_url: &str, collection_id: &str, name: &str, tms: &TileMatrixSet) -> TilesetSummary {
    TilesetSummary {
        title: format!("{collection_id} tiles in {name}"),
        tile_matrix_set_uri: format!("{base_url}/tileMatrixSets/{name}"),
        crs: tms.crs.as_str().to_owned(),
        data_type: "map".into(),
        links: vec![
            Link::new(
                format!("{base_url}/collections/{collection_id}/map/tiles/{name}"),
                REL_TILESET,
            )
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
