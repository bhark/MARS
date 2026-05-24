//! Lowers `sld:RasterSymbolizer` into a [`mars_style::RasterSymbol`].
//!
//! Spec-meaningful children covered: `Opacity`, `ChannelSelection`,
//! `ContrastEnhancement` (`Normalize`/`Histogram`/`GammaValue`), and
//! `ColorMap` (`ramp`/`intervals`/`values`). The remaining children
//! (`OverlapBehavior`, `ShadedRelief`, `ImageOutline`, `Geometry`) are surfaced
//! as warnings and dropped - none of them have a representation in the MARS
//! raster model today.

use mars_style::{ChannelSelection, ColorMap, ColorMapMode, ColorMapStop, ContrastEnhancement, RasterSymbol};

use crate::ast;
use crate::colour::parse_colour;
use crate::error::{SldError, SldWarning};

pub(crate) fn lower_raster(
    sym: &ast::RasterSymbolizer,
    warnings: &mut Vec<SldWarning>,
) -> Result<RasterSymbol, SldError> {
    if sym.geometry.is_some() {
        warnings.push(SldWarning {
            kind: "geometry-dropped",
            message: "RasterSymbolizer/Geometry dropped - layer geometry binding is authoritative".into(),
            element_path: "RasterSymbolizer/Geometry".into(),
        });
    }
    if sym.overlap_behavior.is_some() {
        warnings.push(SldWarning {
            kind: "raster-overlap-behavior-dropped",
            message: "RasterSymbolizer/OverlapBehavior dropped - not modelled".into(),
            element_path: "RasterSymbolizer/OverlapBehavior".into(),
        });
    }
    if sym.shaded_relief.is_some() {
        warnings.push(SldWarning {
            kind: "raster-shaded-relief-dropped",
            message: "RasterSymbolizer/ShadedRelief dropped - not modelled".into(),
            element_path: "RasterSymbolizer/ShadedRelief".into(),
        });
    }
    if sym.image_outline.is_some() {
        warnings.push(SldWarning {
            kind: "raster-image-outline-dropped",
            message: "RasterSymbolizer/ImageOutline dropped - not modelled".into(),
            element_path: "RasterSymbolizer/ImageOutline".into(),
        });
    }

    Ok(RasterSymbol {
        opacity: lower_opacity(sym.opacity.as_ref(), warnings),
        channel_selection: sym
            .channel_selection
            .as_ref()
            .and_then(|cs| lower_channel_selection(cs, warnings)),
        contrast_enhancement: sym
            .contrast_enhancement
            .as_ref()
            .and_then(|ce| lower_contrast_enhancement(ce, warnings)),
        color_map: sym
            .color_map
            .as_ref()
            .map(|cm| lower_color_map(cm, warnings))
            .transpose()?,
    })
}

fn lower_opacity(raw: Option<&ast::Opaque>, warnings: &mut Vec<SldWarning>) -> Option<f32> {
    let text = raw?.text.as_deref()?.trim();
    if text.is_empty() {
        return None;
    }
    match text.parse::<f32>() {
        Ok(v) => Some(v.clamp(0.0, 1.0)),
        Err(_) => {
            warnings.push(SldWarning {
                kind: "raster-opacity-non-numeric",
                message: format!("RasterSymbolizer/Opacity `{text}` not numeric; dropped"),
                element_path: "RasterSymbolizer/Opacity".into(),
            });
            None
        }
    }
}

fn lower_channel_selection(cs: &ast::ChannelSelection, warnings: &mut Vec<SldWarning>) -> Option<ChannelSelection> {
    let gray = cs.gray.as_ref().and_then(channel_name);
    let red = cs.red.as_ref().and_then(channel_name);
    let green = cs.green.as_ref().and_then(channel_name);
    let blue = cs.blue.as_ref().and_then(channel_name);

    match (gray, red, green, blue) {
        (Some(g), None, None, None) => Some(ChannelSelection::Gray { source: g }),
        (None, Some(r), Some(g), Some(b)) => Some(ChannelSelection::Rgb {
            red: r,
            green: g,
            blue: b,
        }),
        (None, None, None, None) => {
            warnings.push(SldWarning {
                kind: "raster-channel-selection-empty",
                message: "RasterSymbolizer/ChannelSelection has no usable child; dropped".into(),
                element_path: "RasterSymbolizer/ChannelSelection".into(),
            });
            None
        }
        _ => {
            warnings.push(SldWarning {
                kind: "raster-channel-selection-mixed",
                message:
                    "RasterSymbolizer/ChannelSelection must be either GrayChannel alone or all of Red/Green/Blue; \
                     dropped"
                        .into(),
                element_path: "RasterSymbolizer/ChannelSelection".into(),
            });
            None
        }
    }
}

fn channel_name(sc: &ast::SelectedChannel) -> Option<String> {
    sc.source_channel_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn lower_contrast_enhancement(
    ce: &ast::ContrastEnhancement,
    warnings: &mut Vec<SldWarning>,
) -> Option<ContrastEnhancement> {
    // exactly one of normalize / histogram / gamma should appear in a well-formed
    // SLD. when multiple are present, prefer the most specific (gamma > normalize
    // > histogram) and warn.
    let mut count = 0;
    if ce.normalize.is_some() {
        count += 1;
    }
    if ce.histogram.is_some() {
        count += 1;
    }
    if ce.gamma_value.is_some() {
        count += 1;
    }
    if count > 1 {
        warnings.push(SldWarning {
            kind: "raster-contrast-enhancement-ambiguous",
            message: "RasterSymbolizer/ContrastEnhancement has multiple modes; gamma > normalize > histogram".into(),
            element_path: "RasterSymbolizer/ContrastEnhancement".into(),
        });
    }

    if let Some(raw) = ce.gamma_value.as_deref() {
        let text = raw.trim();
        return match text.parse::<f32>() {
            Ok(v) if v > 0.0 && v.is_finite() => Some(ContrastEnhancement::Gamma { value: v }),
            _ => {
                warnings.push(SldWarning {
                    kind: "raster-gamma-invalid",
                    message: format!("RasterSymbolizer/ContrastEnhancement/GammaValue `{text}` not a positive number"),
                    element_path: "RasterSymbolizer/ContrastEnhancement/GammaValue".into(),
                });
                None
            }
        };
    }
    if ce.normalize.is_some() {
        return Some(ContrastEnhancement::Normalize);
    }
    if ce.histogram.is_some() {
        return Some(ContrastEnhancement::Histogram);
    }
    None
}

fn lower_color_map(cm: &ast::ColorMap, warnings: &mut Vec<SldWarning>) -> Result<ColorMap, SldError> {
    let mode = match cm.map_type.as_deref().map(str::trim).unwrap_or("ramp") {
        "" | "ramp" => ColorMapMode::Ramp,
        "intervals" => ColorMapMode::Intervals,
        "values" => ColorMapMode::Values,
        other => {
            warnings.push(SldWarning {
                kind: "raster-color-map-type-unknown",
                message: format!("RasterSymbolizer/ColorMap/@type `{other}` unknown; treated as `ramp`"),
                element_path: "RasterSymbolizer/ColorMap".into(),
            });
            ColorMapMode::Ramp
        }
    };

    let mut stops = Vec::with_capacity(cm.entries.len());
    for (i, entry) in cm.entries.iter().enumerate() {
        match lower_color_map_entry(entry, i, warnings) {
            Some(stop) => stops.push(stop),
            None => continue,
        }
    }
    Ok(ColorMap { mode, stops })
}

fn lower_color_map_entry(
    entry: &ast::ColorMapEntry,
    index: usize,
    warnings: &mut Vec<SldWarning>,
) -> Option<ColorMapStop> {
    let colour_text = entry.color.as_deref().map(str::trim).unwrap_or("");
    if colour_text.is_empty() {
        warnings.push(SldWarning {
            kind: "raster-color-map-entry-missing-color",
            message: format!("RasterSymbolizer/ColorMap/ColorMapEntry[{index}] missing @color; dropped"),
            element_path: "RasterSymbolizer/ColorMap/ColorMapEntry".into(),
        });
        return None;
    }
    let colour = match parse_colour(colour_text) {
        Ok(c) => c,
        Err(_) => {
            warnings.push(SldWarning {
                kind: "raster-color-map-entry-invalid-color",
                message: format!(
                    "RasterSymbolizer/ColorMap/ColorMapEntry[{index}] @color `{colour_text}` invalid; dropped"
                ),
                element_path: "RasterSymbolizer/ColorMap/ColorMapEntry".into(),
            });
            return None;
        }
    };

    let value = match entry.quantity.as_deref().map(str::trim) {
        Some(text) if !text.is_empty() => match text.parse::<f32>() {
            Ok(v) if v.is_finite() => v,
            _ => {
                warnings.push(SldWarning {
                    kind: "raster-color-map-entry-invalid-quantity",
                    message: format!(
                        "RasterSymbolizer/ColorMap/ColorMapEntry[{index}] @quantity `{text}` invalid; dropped"
                    ),
                    element_path: "RasterSymbolizer/ColorMap/ColorMapEntry".into(),
                });
                return None;
            }
        },
        _ => {
            warnings.push(SldWarning {
                kind: "raster-color-map-entry-missing-quantity",
                message: format!("RasterSymbolizer/ColorMap/ColorMapEntry[{index}] missing @quantity; dropped"),
                element_path: "RasterSymbolizer/ColorMap/ColorMapEntry".into(),
            });
            return None;
        }
    };

    let opacity = match entry.opacity.as_deref().map(str::trim) {
        Some(text) if !text.is_empty() => match text.parse::<f32>() {
            Ok(v) => Some(v.clamp(0.0, 1.0)),
            Err(_) => {
                warnings.push(SldWarning {
                    kind: "raster-color-map-entry-invalid-opacity",
                    message: format!(
                        "RasterSymbolizer/ColorMap/ColorMapEntry[{index}] @opacity `{text}` not numeric; ignored"
                    ),
                    element_path: "RasterSymbolizer/ColorMap/ColorMapEntry".into(),
                });
                None
            }
        },
        _ => None,
    };

    Some(ColorMapStop {
        value,
        colour,
        opacity,
        label: entry
            .label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    })
}

#[cfg(test)]
mod tests;
