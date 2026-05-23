//! raster symbolizer is unsupported end-to-end. the rule dispatcher catches
//! the typed `Unsupported` and demotes it to a warning in lenient parsing.

use crate::ast;
use crate::error::SldError;

pub(crate) fn lower_raster(_sym: &ast::RasterSymbolizer) -> Result<(), SldError> {
    Err(SldError::Unsupported {
        what: "RasterSymbolizer".into(),
    })
}
