#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::colour::Colour;

#[test]
fn default_raster_symbol_is_pass_through() {
    let r = RasterSymbol::default();
    assert!(r.opacity.is_none());
    assert!(r.channel_selection.is_none());
    assert!(r.contrast_enhancement.is_none());
    assert!(r.color_map.is_none());
}

#[test]
fn color_map_roundtrips_through_yaml() {
    let r = RasterSymbol {
        opacity: Some(0.75),
        channel_selection: Some(ChannelSelection::Gray { source: "1".into() }),
        contrast_enhancement: Some(ContrastEnhancement::Gamma { value: 2.0 }),
        color_map: Some(ColorMap {
            mode: ColorMapMode::Ramp,
            stops: vec![
                ColorMapStop {
                    value: 0.0,
                    colour: Colour::rgb(0, 0, 0),
                    opacity: None,
                    label: Some("low".into()),
                },
                ColorMapStop {
                    value: 1.0,
                    colour: Colour::rgb(255, 255, 255),
                    opacity: Some(0.5),
                    label: None,
                },
            ],
        }),
    };
    let yaml = serde_yaml_ng::to_string(&r).unwrap();
    let back: RasterSymbol = serde_yaml_ng::from_str(&yaml).unwrap();
    assert_eq!(back, r);
}

#[test]
fn channel_selection_rgb_tags_kind() {
    let cs = ChannelSelection::Rgb {
        red: "1".into(),
        green: "2".into(),
        blue: "3".into(),
    };
    let json = serde_json::to_string(&cs).unwrap();
    assert!(json.contains("\"kind\":\"rgb\""), "{json}");
    let back: ChannelSelection = serde_json::from_str(&json).unwrap();
    assert_eq!(back, cs);
}

#[test]
fn contrast_enhancement_tags_kind() {
    let ce = ContrastEnhancement::Normalize;
    let json = serde_json::to_string(&ce).unwrap();
    assert!(json.contains("\"kind\":\"normalize\""), "{json}");

    let ce = ContrastEnhancement::Gamma { value: 1.5 };
    let json = serde_json::to_string(&ce).unwrap();
    assert!(json.contains("\"kind\":\"gamma\""), "{json}");
    let back: ContrastEnhancement = serde_json::from_str(&json).unwrap();
    assert_eq!(back, ce);
}

#[test]
fn color_map_mode_serialises_snake_case() {
    assert_eq!(serde_json::to_string(&ColorMapMode::Ramp).unwrap(), "\"ramp\"");
    assert_eq!(
        serde_json::to_string(&ColorMapMode::Intervals).unwrap(),
        "\"intervals\""
    );
    assert_eq!(serde_json::to_string(&ColorMapMode::Values).unwrap(), "\"values\"");
}
