#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_style::{ChannelSelection, ColorMapMode, ContrastEnhancement};

use super::*;
use crate::ast;

fn opaque(text: &str) -> ast::Opaque {
    ast::Opaque {
        text: Some(text.into()),
    }
}

#[test]
fn empty_raster_symbolizer_lowers_to_default() {
    let sym = ast::RasterSymbolizer::default();
    let mut warnings = Vec::new();
    let raster = lower_raster(&sym, &mut warnings).unwrap();
    assert!(raster.opacity.is_none());
    assert!(raster.channel_selection.is_none());
    assert!(raster.contrast_enhancement.is_none());
    assert!(raster.color_map.is_none());
    assert!(warnings.is_empty());
}

#[test]
fn opacity_parses_and_clamps() {
    let sym = ast::RasterSymbolizer {
        opacity: Some(opaque("0.5")),
        ..Default::default()
    };
    let mut warnings = Vec::new();
    assert_eq!(lower_raster(&sym, &mut warnings).unwrap().opacity, Some(0.5));

    let sym = ast::RasterSymbolizer {
        opacity: Some(opaque("1.7")),
        ..Default::default()
    };
    assert_eq!(lower_raster(&sym, &mut warnings).unwrap().opacity, Some(1.0));

    let sym = ast::RasterSymbolizer {
        opacity: Some(opaque("nope")),
        ..Default::default()
    };
    let r = lower_raster(&sym, &mut warnings).unwrap();
    assert!(r.opacity.is_none());
    assert!(warnings.iter().any(|w| w.kind == "raster-opacity-non-numeric"));
}

#[test]
fn channel_selection_gray() {
    let sym = ast::RasterSymbolizer {
        channel_selection: Some(ast::ChannelSelection {
            gray: Some(ast::SelectedChannel {
                source_channel_name: Some("2".into()),
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut warnings = Vec::new();
    let raster = lower_raster(&sym, &mut warnings).unwrap();
    match raster.channel_selection {
        Some(ChannelSelection::Gray { source }) => assert_eq!(source, "2"),
        other => panic!("expected gray, got {other:?}"),
    }
}

#[test]
fn channel_selection_rgb() {
    let sym = ast::RasterSymbolizer {
        channel_selection: Some(ast::ChannelSelection {
            red: Some(ast::SelectedChannel {
                source_channel_name: Some("1".into()),
            }),
            green: Some(ast::SelectedChannel {
                source_channel_name: Some("2".into()),
            }),
            blue: Some(ast::SelectedChannel {
                source_channel_name: Some("3".into()),
            }),
            gray: None,
        }),
        ..Default::default()
    };
    let mut warnings = Vec::new();
    let raster = lower_raster(&sym, &mut warnings).unwrap();
    match raster.channel_selection {
        Some(ChannelSelection::Rgb { red, green, blue }) => {
            assert_eq!((red.as_str(), green.as_str(), blue.as_str()), ("1", "2", "3"));
        }
        other => panic!("expected rgb, got {other:?}"),
    }
}

#[test]
fn channel_selection_mixed_warns_and_drops() {
    let sym = ast::RasterSymbolizer {
        channel_selection: Some(ast::ChannelSelection {
            red: Some(ast::SelectedChannel {
                source_channel_name: Some("1".into()),
            }),
            gray: Some(ast::SelectedChannel {
                source_channel_name: Some("g".into()),
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut warnings = Vec::new();
    let raster = lower_raster(&sym, &mut warnings).unwrap();
    assert!(raster.channel_selection.is_none());
    assert!(warnings.iter().any(|w| w.kind == "raster-channel-selection-mixed"));
}

#[test]
fn contrast_gamma_parses() {
    let sym = ast::RasterSymbolizer {
        contrast_enhancement: Some(ast::ContrastEnhancement {
            gamma_value: Some("2.2".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut warnings = Vec::new();
    let raster = lower_raster(&sym, &mut warnings).unwrap();
    match raster.contrast_enhancement {
        Some(ContrastEnhancement::Gamma { value }) => assert!((value - 2.2).abs() < 1e-6),
        other => panic!("expected gamma, got {other:?}"),
    }
}

#[test]
fn contrast_normalize_marker() {
    let sym = ast::RasterSymbolizer {
        contrast_enhancement: Some(ast::ContrastEnhancement {
            normalize: Some(ast::Opaque::default()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut warnings = Vec::new();
    let raster = lower_raster(&sym, &mut warnings).unwrap();
    assert!(matches!(
        raster.contrast_enhancement,
        Some(ContrastEnhancement::Normalize)
    ));
}

#[test]
fn color_map_default_type_is_ramp() {
    let sym = ast::RasterSymbolizer {
        color_map: Some(ast::ColorMap {
            map_type: None,
            entries: vec![ast::ColorMapEntry {
                color: Some("#ff0000".into()),
                quantity: Some("0".into()),
                ..Default::default()
            }],
        }),
        ..Default::default()
    };
    let mut warnings = Vec::new();
    let raster = lower_raster(&sym, &mut warnings).unwrap();
    let cm = raster.color_map.expect("present");
    assert_eq!(cm.mode, ColorMapMode::Ramp);
    assert_eq!(cm.stops.len(), 1);
}

#[test]
fn color_map_intervals_and_values_modes() {
    let mut warnings = Vec::new();

    let sym = ast::RasterSymbolizer {
        color_map: Some(ast::ColorMap {
            map_type: Some("intervals".into()),
            entries: vec![],
        }),
        ..Default::default()
    };
    let cm = lower_raster(&sym, &mut warnings).unwrap().color_map.unwrap();
    assert_eq!(cm.mode, ColorMapMode::Intervals);

    let sym = ast::RasterSymbolizer {
        color_map: Some(ast::ColorMap {
            map_type: Some("values".into()),
            entries: vec![],
        }),
        ..Default::default()
    };
    let cm = lower_raster(&sym, &mut warnings).unwrap().color_map.unwrap();
    assert_eq!(cm.mode, ColorMapMode::Values);
}

#[test]
fn color_map_entry_invalid_quantity_drops() {
    let sym = ast::RasterSymbolizer {
        color_map: Some(ast::ColorMap {
            map_type: None,
            entries: vec![ast::ColorMapEntry {
                color: Some("red".into()),
                quantity: Some("not-a-number".into()),
                ..Default::default()
            }],
        }),
        ..Default::default()
    };
    let mut warnings = Vec::new();
    let raster = lower_raster(&sym, &mut warnings).unwrap();
    assert!(raster.color_map.unwrap().stops.is_empty());
    assert!(
        warnings
            .iter()
            .any(|w| w.kind == "raster-color-map-entry-invalid-quantity")
    );
}

#[test]
fn unknown_color_map_type_warns_and_defaults_to_ramp() {
    let sym = ast::RasterSymbolizer {
        color_map: Some(ast::ColorMap {
            map_type: Some("weird".into()),
            entries: vec![],
        }),
        ..Default::default()
    };
    let mut warnings = Vec::new();
    let raster = lower_raster(&sym, &mut warnings).unwrap();
    assert_eq!(raster.color_map.unwrap().mode, ColorMapMode::Ramp);
    assert!(warnings.iter().any(|w| w.kind == "raster-color-map-type-unknown"));
}
