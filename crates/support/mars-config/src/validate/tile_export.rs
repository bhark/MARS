use std::collections::BTreeMap;

use crate::ConfigError;
use crate::model::{Layer, TileExport, TileMatrixSet};

/// Validate every `tile_export` job against the layer set and declared
/// tile-matrix-sets. Cross-cutting: needs both render-side (layers, TMS) and
/// the composed config, so it runs on [`Config`] rather than either half.
///
/// [`Config`]: crate::model::Config
pub(super) fn validate_tile_export(
    exports: &[TileExport],
    layers: &[Layer],
    tile_matrix_sets: &BTreeMap<String, TileMatrixSet>,
) -> Result<(), ConfigError> {
    for (idx, ex) in exports.iter().enumerate() {
        let label = format!("tile_export[{idx}] ({:?})", ex.name);
        if ex.name.trim().is_empty() {
            return Err(ConfigError::Invalid(format!("{label} name must not be empty")));
        }
        if ex.output.trim().is_empty() {
            return Err(ConfigError::Invalid(format!("{label} output path must not be empty")));
        }
        if !layers.iter().any(|l| l.name == ex.layer) {
            return Err(ConfigError::Invalid(format!(
                "{label} references unknown layer {:?}; declare it under `layers:`",
                ex.layer.as_str()
            )));
        }
        let tms = tile_matrix_sets.get(&ex.tile_matrix_set).ok_or_else(|| {
            ConfigError::Invalid(format!(
                "{label} references unknown tile_matrix_set {:?}; declare it under `tile_matrix_sets:`",
                ex.tile_matrix_set
            ))
        })?;

        let bbox = ex.bbox();
        if !(bbox.min_x.is_finite() && bbox.min_y.is_finite() && bbox.max_x.is_finite() && bbox.max_y.is_finite()) {
            return Err(ConfigError::Invalid(format!("{label} bbox values must be finite")));
        }
        if bbox.min_x >= bbox.max_x || bbox.min_y >= bbox.max_y {
            return Err(ConfigError::Invalid(format!(
                "{label} bbox must satisfy min_x < max_x and min_y < max_y"
            )));
        }

        let (lo, hi) = ex.zoom_range();
        if lo > hi {
            return Err(ConfigError::Invalid(format!("{label} zoom lo {lo} must be <= hi {hi}")));
        }
        for z in lo..=hi {
            if !tms.levels.iter().any(|lvl| lvl.id == z) {
                return Err(ConfigError::Invalid(format!(
                    "{label} zoom level {z} is not declared in tile_matrix_set {:?}",
                    ex.tile_matrix_set
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
