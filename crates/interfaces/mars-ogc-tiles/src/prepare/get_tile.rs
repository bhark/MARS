//! GetTile resolver. Lowers a [`super::ParsedGetTile`] into a validated
//! [`ResolvedGetTile`] carrying a [`mars_render_plan::RenderPlan`].
//! Bbox math is delegated to `mars_ows_common::tile_math` so the WMTS and
//! OGC API protocols share the single source of truth.

use mars_config::ServiceOp;
use mars_ows_common::tile_math::{self, TileMathError};
use mars_render_plan::{OGC_STANDARDIZED_PIXEL_SIZE_M, PerRequestOverrides, RenderPlan};
use mars_types::LayerId;

use super::ParsedGetTile;
use crate::{OgcTilesConfig, OgcTilesError};

/// Fully-validated GetTile request.
#[derive(Debug, Clone)]
pub struct ResolvedGetTile {
    pub plan: RenderPlan,
}

/// Resolve a parsed request against the runtime config. Maps every
/// failure (gating, unknown TMS / level, bad geometry, denied format)
/// to an [`OgcTilesError`] variant the edge can translate to RFC 7807.
pub fn resolve_get_tile(p: ParsedGetTile, cfg: &OgcTilesConfig) -> Result<ResolvedGetTile, OgcTilesError> {
    if p.collection.is_empty() {
        return Err(OgcTilesError::MissingParam("collectionId"));
    }
    let layer = LayerId::new(p.collection.clone());
    if !cfg.permits(&layer, ServiceOp::OgcTilesGetTile) {
        return Err(OgcTilesError::OperationNotPermitted {
            layer,
            op: ServiceOp::OgcTilesGetTile,
        });
    }

    let format = match (p.format, cfg.default_format) {
        (Some(f), _) => f,
        (None, Some(d)) => d,
        (None, None) => return Err(OgcTilesError::MissingParam("f")),
    };
    if !cfg.formats.is_empty() && !cfg.formats.contains(&format) {
        return Err(OgcTilesError::UnsupportedMediaType(format.mime().to_owned()));
    }

    let tms_name = &p.tilematrixset;
    let tms = cfg
        .tile_matrix_sets
        .get(tms_name)
        .ok_or_else(|| OgcTilesError::TileMatrixSetNotFound(tms_name.clone()))?;

    let level_id: u32 = p.tilematrix.parse().map_err(|_| OgcTilesError::InvalidParam {
        name: "tileMatrix",
        reason: format!("expected integer level id, got `{}`", p.tilematrix),
    })?;
    let level = tms
        .levels
        .iter()
        .find(|l| l.id == level_id)
        .ok_or_else(|| OgcTilesError::InvalidParam {
            name: "tileMatrix",
            reason: format!("level {level_id} not declared in `{tms_name}`"),
        })?;

    let bbox = tile_math::tile_bbox(tms, level.scale_denominator, p.tilecol, p.tilerow, cfg.max_bbox_coord)
        .map_err(map_tile_math_error)?;

    let [w, h] = tms.tile_size;
    if w == 0 || h == 0 {
        return Err(OgcTilesError::InvalidParam {
            name: "tileMatrixSetId",
            reason: format!("`{tms_name}` declares zero tile_size"),
        });
    }

    // axis-name validation against the manifest's dimension metadata happens
    // at the runtime layer: this crate sits in `interfaces/` and the hex rules
    // forbid a `mars-runtime` adapter coupling here. the runtime resolver
    // surfaces unknown-axis hits as a typed error the http edge maps to 400.
    Ok(ResolvedGetTile {
        plan: RenderPlan {
            layers: vec![layer],
            bbox,
            width: w,
            height: h,
            crs: tms.crs.clone(),
            format,
            // ogc api - tiles inherits the wmts spec-fixed standardised
            // pixel size; service.scale_dpi cannot override it without
            // desyncing tile routing from the tilematrixset definition.
            scale_pixel_size_m: OGC_STANDARDIZED_PIXEL_SIZE_M,
            // ogc api - tiles 1.0: style is path-encoded (/styles/{id}/map/tiles/...),
            // bg/filter aren't per-tile params (would defeat tile caching); only
            // dimensions are per-request.
            overrides: PerRequestOverrides {
                dimensions: p.dimensions,
                ..Default::default()
            },
        },
    })
}

fn map_tile_math_error(e: TileMathError) -> OgcTilesError {
    match e {
        TileMathError::InvalidScale => OgcTilesError::InvalidParam {
            name: "tileMatrix",
            reason: "scale_denominator must be positive and finite".into(),
        },
        TileMathError::UnknownCrs(c) => OgcTilesError::InvalidParam {
            name: "tileMatrixSetId",
            reason: format!("no meters-per-unit known for crs `{c}`"),
        },
        TileMathError::NonFinite => OgcTilesError::InvalidParam {
            name: "tileRow|tileCol",
            reason: "computed bbox coordinate is non-finite".into(),
        },
        TileMathError::OverMax(m) => OgcTilesError::InvalidParam {
            name: "tileRow|tileCol",
            reason: format!("computed bbox coordinate magnitude exceeds {m}"),
        },
    }
}
