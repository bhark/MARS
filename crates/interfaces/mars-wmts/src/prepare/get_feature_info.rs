//! GetFeatureInfo normalisation: takes a [`super::ParsedGetFeatureInfo`]
//! and produces a validated [`ResolvedGetFeatureInfo`]. The inner tile
//! parameters are resolved via [`super::resolve_get_tile`] so KVP-GetTile,
//! REST-GetTile, and KVP-GetFeatureInfo share one bbox / TMS / level
//! validation path. The per-op gate then re-checks the `WmtsGetFeatureInfo`
//! operation against the same layer.

use mars_config::ServiceOp;
use mars_render_plan::RenderPlan;
use mars_types::LayerId;

use super::ParsedGetFeatureInfo;
use crate::{InfoFormat, MAX_FEATURE_COUNT, WmtsConfig, WmtsError};

/// Fully-validated GetFeatureInfo request.
#[derive(Debug, Clone)]
pub struct ResolvedGetFeatureInfo {
    /// Render plan describing the clicked tile (single layer, tile bbox /
    /// crs / size). The runtime walks this plan when picking the
    /// `(binding, level)` to query.
    pub plan: RenderPlan,
    /// Pixel-space x coordinate of the click within the tile (origin top-left).
    pub i: u32,
    /// Pixel-space y coordinate of the click within the tile (origin top-left).
    pub j: u32,
    /// Negotiated info-format.
    pub info_format: InfoFormat,
    /// Maximum feature hits to return; spec default 1, capped at
    /// [`MAX_FEATURE_COUNT`].
    pub feature_count: u32,
}

pub(crate) fn resolve_get_feature_info(
    p: ParsedGetFeatureInfo,
    cfg: &WmtsConfig,
) -> Result<ResolvedGetFeatureInfo, WmtsError> {
    // tile-side resolution covers Layer / Format / TileMatrixSet /
    // TileMatrix / TileRow / TileCol and yields the bbox + crs + tile size
    // we hit-test against. it also gates `WmtsGetTile`; re-check the
    // feature-info gate against the same layer to honour per-op denials.
    let resolved_tile = super::resolve_get_tile(p.tile, cfg)?;
    let layer = resolved_tile
        .plan
        .layers
        .first()
        .cloned()
        .unwrap_or_else(|| LayerId::new(String::new()));
    if !cfg.permits(&layer, ServiceOp::WmtsGetFeatureInfo) {
        return Err(WmtsError::OperationNotPermitted {
            layer,
            op: ServiceOp::WmtsGetFeatureInfo,
        });
    }

    let plan = resolved_tile.plan;
    let i = p.i.ok_or(WmtsError::MissingParam("i"))?;
    let j = p.j.ok_or(WmtsError::MissingParam("j"))?;
    if i >= plan.width || j >= plan.height {
        return Err(WmtsError::InvalidParam {
            name: "i|j",
            reason: format!("({i},{j}) outside tile {}x{}", plan.width, plan.height),
        });
    }

    let info_format_raw = p.info_format.as_deref().ok_or(WmtsError::MissingParam("infoformat"))?;
    let info_format = InfoFormat::from_mime(info_format_raw).ok_or(WmtsError::InvalidParam {
        name: "infoformat",
        reason: format!("unsupported `{info_format_raw}`"),
    })?;

    let feature_count = resolve_feature_count(p.feature_count)?;

    Ok(ResolvedGetFeatureInfo {
        plan,
        i,
        j,
        info_format,
        feature_count,
    })
}

fn resolve_feature_count(opt: Option<u32>) -> Result<u32, WmtsError> {
    let n = opt.unwrap_or(1);
    if n == 0 {
        return Err(WmtsError::InvalidParam {
            name: "featurecount",
            reason: "must be >= 1".into(),
        });
    }
    Ok(n.min(MAX_FEATURE_COUNT))
}

#[cfg(test)]
mod tests;
