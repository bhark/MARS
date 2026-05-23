//! Build `/tileMatrixSets` (catalog) and `/tileMatrixSets/{id}` (TMS 2.0 JSON).

use mars_config::{Config, TileMatrixSet};
use mars_ows_common::tile_math;
use serde_json::Value;

use crate::dto::links::{Link, MEDIA_JSON, REL_SELF, REL_TILING_SCHEME};
use crate::dto::tilematrixsets::{TileMatrixDoc, TileMatrixSetDoc};

/// Build the TileMatrixSets catalog. Each entry carries `self` + a
/// `tiling-scheme` link to the full document.
#[must_use]
pub fn build_tilematrixsets_json(cfg: &Config, base_url: &str) -> Value {
    let entries: Vec<Value> = exposed_tile_matrix_sets(cfg)
        .into_iter()
        .map(|(name, tms)| {
            serde_json::json!({
                "id": name,
                "crs": tms.crs.as_str(),
                "links": [
                    {
                        "href": format!("{base_url}/tileMatrixSets/{name}"),
                        "rel": REL_SELF,
                        "type": MEDIA_JSON,
                    }
                ],
            })
        })
        .collect();
    serde_json::json!({
        "tileMatrixSets": entries,
        "links": [
            {
                "href": format!("{base_url}/tileMatrixSets"),
                "rel": REL_SELF,
                "type": MEDIA_JSON,
            }
        ],
    })
}

/// Build the TMS 2.0 document for `tms_id`. Returns `None` when the TMS
/// isn't exposed.
#[must_use]
pub fn build_tilematrixset_json(cfg: &Config, base_url: &str, tms_id: &str) -> Option<Value> {
    let exposed = exposed_tile_matrix_sets(cfg);
    let (name, tms) = exposed.iter().find(|(n, _)| n == tms_id)?;
    let tile_matrices: Vec<TileMatrixDoc> = tms
        .levels
        .iter()
        .map(|l| TileMatrixDoc {
            id: l.id.to_string(),
            scale_denominator: l.scale_denominator,
            // cell_size: ground span of a single pixel at this level. fall
            // back to 0.0 when the CRS isn't in the meters-per-unit lookup;
            // the level still serialises so capabilities consumers can see
            // it, but the field is meaningless and shouldn't drive math.
            cell_size: tile_math::cell_size_for(tms, l.scale_denominator).unwrap_or(0.0),
            point_of_origin: [tms.top_left[0], tms.top_left[1]],
            tile_width: tms.tile_size[0],
            tile_height: tms.tile_size[1],
            matrix_width: l.matrix_width,
            matrix_height: l.matrix_height,
        })
        .collect();
    let body = TileMatrixSetDoc {
        id: name.clone(),
        title: None,
        crs: tms.crs.as_str().to_owned(),
        ordered_axes: ordered_axes_for(tms.crs.as_str()),
        tile_matrices,
        links: vec![
            Link::new(format!("{base_url}/tileMatrixSets/{name}"), REL_SELF)
                .with_type(MEDIA_JSON)
                .with_title("TileMatrixSet"),
            Link::new(format!("{base_url}/tileMatrixSets/{name}"), REL_TILING_SCHEME).with_type(MEDIA_JSON),
        ],
    };
    Some(serde_json::to_value(body).unwrap_or(Value::Null))
}

/// Per-spec ordered axes for the small CRS allowlist v1 supports. EPSG:4326
/// is `["Lat","Lon"]` per spec strict-mode; CRS84 is `["Lon","Lat"]`. Other
/// CRSes default to `["X","Y"]` (projected metric, axis order x-east y-north
/// per ISO 19111 convention used by web mercator). `mars_proj` does not yet
/// expose axis-order introspection; revisit when it does.
fn ordered_axes_for(crs: &str) -> Vec<String> {
    match crs {
        "EPSG:4326" | "urn:ogc:def:crs:EPSG::4326" => vec!["Lat".into(), "Lon".into()],
        "CRS84" | "urn:ogc:def:crs:OGC:1.3:CRS84" => vec!["Lon".into(), "Lat".into()],
        _ => vec!["X".into(), "Y".into()],
    }
}

/// Mirrors `tilesets::exposed_tile_matrix_sets`. Duplicated rather than
/// shared to keep each builder self-contained; the body is six lines.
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
