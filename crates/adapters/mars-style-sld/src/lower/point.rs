//! Lowers `sld:PointSymbolizer` into a `mars_style::Style`.
//!
//! Delegates the `<Graphic>` body to [`crate::lower::marker_shape::lower_graphic`]
//! and folds the resulting [`MarkerSpec`] onto the enclosing `Style`:
//! [`MarkerSpec::Marker`] populates `Style.marker` and mirrors `Mark/Fill`
//! and `Mark/Stroke` onto `Style.fill` / `Style.stroke` / `Style.stroke_width`
//! per renderer convention. [`MarkerSpec::Hatch`] and [`MarkerSpec::Image`]
//! have no point-marker representation in mars-style today and degrade with a
//! warning - the rule still emits a (markerless) Style so surrounding passes
//! survive.
//!
//! Drops `Geometry`, `AnchorPoint`, `Displacement` with stable-tag warnings;
//! these are recoverable lossy mappings, not errors.

// consumed by lower::mod once A9 lands.
#![allow(dead_code)]

use mars_style::{FillPaint, ScaledSize, Style};

use crate::GeomKindHint;
use crate::ast;
use crate::error::{SldError, SldWarning};
use crate::lower::marker_shape::{MarkerBits, MarkerSpec, lower_graphic};

/// Lower a `<PointSymbolizer>` body into a `Style` plus a geometry-kind hint.
/// Warnings for dropped / degraded subtrees push into `warnings`; only
/// malformed XML or unrecoverable nested failures surface as `SldError`.
#[allow(clippy::ptr_arg)]
pub(crate) fn lower_point(
    sym: &ast::PointSymbolizer,
    warnings: &mut Vec<SldWarning>,
) -> Result<(Style, GeomKindHint), SldError> {
    if sym.geometry.is_some() {
        warnings.push(SldWarning {
            kind: "geometry-dropped",
            message: "PointSymbolizer/Geometry dropped - layer geometry binding is authoritative".into(),
            element_path: "PointSymbolizer/Geometry".into(),
        });
    }

    let mut style = Style::default();

    if let Some(graphic) = sym.graphic.as_ref() {
        if graphic.anchor_point.is_some() {
            warnings.push(SldWarning {
                kind: "anchor-point-dropped",
                message: "Graphic/AnchorPoint dropped on PointSymbolizer".into(),
                element_path: "PointSymbolizer/Graphic/AnchorPoint".into(),
            });
        }
        if graphic.displacement.is_some() {
            warnings.push(SldWarning {
                kind: "displacement-dropped",
                message: "Graphic/Displacement dropped on PointSymbolizer".into(),
                element_path: "PointSymbolizer/Graphic/Displacement".into(),
            });
        }

        match lower_graphic(graphic, warnings)? {
            MarkerSpec::Marker(bits) => apply_marker(&mut style, bits),
            MarkerSpec::Hatch(hatch) => {
                warnings.push(SldWarning {
                    kind: "hatch-on-point-degraded",
                    message: "shape:// hatch WellKnownName used on PointSymbolizer - no point-marker representation, marker dropped".into(),
                    element_path: "PointSymbolizer/Graphic/Mark/WellKnownName".into(),
                });
                style.opacity = hatch.opacity;
            }
            MarkerSpec::Image(image) => {
                warnings.push(SldWarning {
                    kind: "external-image-on-point-degraded",
                    message: format!(
                        "ExternalGraphic image `{}` used on PointSymbolizer - no point-marker representation, marker dropped",
                        image.name
                    ),
                    element_path: "PointSymbolizer/Graphic/ExternalGraphic".into(),
                });
                style.opacity = image.opacity;
            }
        }
    }

    Ok((style, GeomKindHint::Point))
}

fn apply_marker(style: &mut Style, bits: MarkerBits) {
    style.marker = Some(bits.symbol);
    if let Some(colour) = bits.fill {
        style.fill = Some(FillPaint::Solid(colour));
    }
    style.stroke = bits.stroke;
    style.stroke_width = bits.stroke_width.map(ScaledSize::from_px);
    style.opacity = bits.opacity;
}

#[cfg(test)]
mod tests;
