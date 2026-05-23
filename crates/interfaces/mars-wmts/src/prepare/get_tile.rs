//! GetTile normalisation: takes a [`super::ParsedGetTile`] and produces a
//! validated [`ResolvedGetTile`]. KVP and REST both lower to `ParsedGetTile`
//! at the parse layer, then flow through this single resolver - so REST and
//! KVP cache keys / bbox math can never drift.

use mars_config::ServiceOp;
use mars_ows_common::tile_math::{self, TileMathError};
use mars_runtime::RenderPlan;
use mars_types::LayerId;

use super::ParsedGetTile;
use crate::{WmtsConfig, WmtsError};

/// Fully-validated GetTile request.
#[derive(Debug, Clone)]
pub struct ResolvedGetTile {
    pub plan: RenderPlan,
}

pub(crate) fn resolve_get_tile(p: ParsedGetTile, cfg: &WmtsConfig) -> Result<ResolvedGetTile, WmtsError> {
    if let Some(v) = &p.version
        && v != "1.0.0"
    {
        return Err(WmtsError::InvalidParam {
            name: "version",
            reason: format!("only 1.0.0 supported, got {v}"),
        });
    }

    let layer_raw = p.layer.as_deref().ok_or(WmtsError::MissingParam("layer"))?;
    if layer_raw.is_empty() {
        return Err(WmtsError::MissingParam("layer"));
    }
    let layer = LayerId::new(layer_raw.to_owned());
    if !cfg.permits(&layer, ServiceOp::WmtsGetTile) {
        return Err(WmtsError::OperationNotPermitted {
            layer,
            op: ServiceOp::WmtsGetTile,
        });
    }

    let format = p.format.ok_or(WmtsError::MissingParam("format"))?;
    if !cfg.formats.is_empty() && !cfg.formats.contains(&format) {
        return Err(WmtsError::InvalidParam {
            name: "format",
            reason: format!("{} not enabled", format.mime()),
        });
    }

    let tms_name = p
        .tilematrixset
        .as_deref()
        .ok_or(WmtsError::MissingParam("tilematrixset"))?;
    let tms = cfg
        .tile_matrix_sets
        .get(tms_name)
        .ok_or_else(|| WmtsError::InvalidParam {
            name: "tilematrixset",
            reason: format!("unknown tile matrix set `{tms_name}`"),
        })?;

    let tm_raw = p.tilematrix.as_deref().ok_or(WmtsError::MissingParam("tilematrix"))?;
    // tilematrix is the level identifier. The OGC spec models it as a string
    // (matrix identifier); MARS config uses numeric `id`. Accept the bare
    // integer form; string identifiers can land here when they're supported.
    let level_id: u32 = tm_raw.parse().map_err(|_| WmtsError::InvalidParam {
        name: "tilematrix",
        reason: format!("expected integer level id, got `{tm_raw}`"),
    })?;
    let level = tms
        .levels
        .iter()
        .find(|l| l.id == level_id)
        .ok_or_else(|| WmtsError::InvalidParam {
            name: "tilematrix",
            reason: format!("level {level_id} not declared in `{tms_name}`"),
        })?;

    let tile_col = p.tilecol.ok_or(WmtsError::MissingParam("tilecol"))?;
    let tile_row = p.tilerow.ok_or(WmtsError::MissingParam("tilerow"))?;

    let bbox = tile_math::tile_bbox(tms, level.scale_denominator, tile_col, tile_row, cfg.max_bbox_coord)
        .map_err(map_tile_math_error)?;

    let [w, h] = tms.tile_size;
    if w == 0 || h == 0 {
        return Err(WmtsError::InvalidParam {
            name: "tilematrixset",
            reason: format!("`{tms_name}` declares zero tile_size"),
        });
    }

    Ok(ResolvedGetTile {
        plan: RenderPlan {
            layers: vec![layer],
            bbox,
            width: w,
            height: h,
            crs: tms.crs.clone(),
            format,
            // WMTS scale denominators are spec-fixed at the OGC standardised
            // pixel size; honouring service.scale_dpi would desync routing
            // from the TileMatrixSet definition.
            scale_pixel_size_m: mars_runtime::OGC_STANDARDIZED_PIXEL_SIZE_M,
            background: None,
            filter: None,
            buffer_px: 0,
            styles: Vec::new(),
            dimensions: std::collections::BTreeMap::new(),
        },
    })
}

// preserve historical field names so existing WMTS callers + tests match.
fn map_tile_math_error(e: TileMathError) -> WmtsError {
    match e {
        TileMathError::InvalidScale => WmtsError::InvalidParam {
            name: "tilematrix",
            reason: "scale_denominator must be positive and finite".into(),
        },
        TileMathError::UnknownCrs(c) => WmtsError::InvalidParam {
            name: "tilematrixset",
            reason: format!("no meters-per-unit known for crs `{c}`"),
        },
        TileMathError::NonFinite => WmtsError::InvalidParam {
            name: "tilerow|tilecol",
            reason: "computed bbox coordinate is non-finite".into(),
        },
        TileMathError::OverMax(m) => WmtsError::InvalidParam {
            name: "tilerow|tilecol",
            reason: format!("computed bbox coordinate magnitude exceeds {m}"),
        },
    }
}
