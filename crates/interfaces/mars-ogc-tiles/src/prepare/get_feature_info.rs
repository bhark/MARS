//! Tile feature-info resolver: lowers a [`super::ParsedGetFeatureInfo`] into
//! a validated [`ResolvedGetFeatureInfo`]. The inner tile coordinates resolve
//! through [`super::resolve_get_tile`] so tile serving and feature-info share
//! one bbox / TMS / level path; the per-op gate then re-checks
//! `OgcTilesGetFeatureInfo` against the same layer.

use mars_config::ServiceOp;
use mars_render_plan::RenderPlan;
use mars_types::LayerId;
use mars_wmts::{InfoFormat, MAX_FEATURE_COUNT};

use super::ParsedGetFeatureInfo;
use crate::{OgcTilesConfig, OgcTilesError};

/// Fully-validated tile feature-info request.
#[derive(Debug, Clone)]
pub struct ResolvedGetFeatureInfo {
    /// Render plan describing the queried tile (single layer, tile bbox /
    /// crs / size). The runtime walks this plan when picking the
    /// `(binding, level)` to hit-test.
    pub plan: RenderPlan,
    /// Pixel-space x of the query point within the tile (origin top-left).
    pub i: u32,
    /// Pixel-space y of the query point within the tile (origin top-left).
    pub j: u32,
    /// Negotiated info-format.
    pub info_format: InfoFormat,
    /// Maximum feature hits to return; default 1, capped at
    /// [`MAX_FEATURE_COUNT`].
    pub feature_count: u32,
}

pub fn resolve_get_feature_info(
    p: ParsedGetFeatureInfo,
    cfg: &OgcTilesConfig,
) -> Result<ResolvedGetFeatureInfo, OgcTilesError> {
    // tile-side resolution covers collection / format / tms / level / bbox and
    // gates `OgcTilesGetTile`; re-check the feature-info gate against the same
    // layer so a tile-readable layer can still deny info.
    let resolved_tile = super::resolve_get_tile(p.tile, cfg)?;
    let layer = resolved_tile
        .plan
        .layers
        .first()
        .cloned()
        .unwrap_or_else(|| LayerId::new(String::new()));
    if !cfg.permits(&layer, ServiceOp::OgcTilesGetFeatureInfo) {
        return Err(OgcTilesError::OperationNotPermitted {
            layer,
            op: ServiceOp::OgcTilesGetFeatureInfo,
        });
    }

    let plan = resolved_tile.plan;
    let i = p.i.ok_or(OgcTilesError::MissingParam("i"))?;
    let j = p.j.ok_or(OgcTilesError::MissingParam("j"))?;
    if i >= plan.width || j >= plan.height {
        return Err(OgcTilesError::InvalidParam {
            name: "i|j",
            reason: format!("({i},{j}) outside tile {}x{}", plan.width, plan.height),
        });
    }

    let info_format = match p.info_format {
        // ogc api - tiles info defaults to json when the client omits `f`.
        None => InfoFormat::ApplicationJson,
        Some(raw) => InfoFormat::from_mime(&raw).ok_or(OgcTilesError::UnsupportedMediaType(raw))?,
    };
    let feature_count = resolve_feature_count(p.feature_count)?;

    Ok(ResolvedGetFeatureInfo {
        plan,
        i,
        j,
        info_format,
        feature_count,
    })
}

fn resolve_feature_count(opt: Option<u32>) -> Result<u32, OgcTilesError> {
    let n = opt.unwrap_or(1);
    if n == 0 {
        return Err(OgcTilesError::InvalidParam {
            name: "featureCount",
            reason: "must be >= 1".into(),
        });
    }
    Ok(n.min(MAX_FEATURE_COUNT))
}

#[cfg(test)]
mod tests;
