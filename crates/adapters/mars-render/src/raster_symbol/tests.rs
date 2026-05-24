#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use mars_render_port::DecodedImage;
use mars_style::{ColorMap, ColorMapMode, ColorMapStop, Colour, ContrastEnhancement, RasterSymbol};

use super::*;

fn gray_ramp_source(width: u32, height: u32) -> DecodedImage {
    // a horizontal gradient: leftmost column = 0, rightmost = 255. opaque.
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for _y in 0..height {
        for x in 0..width {
            let v = if width <= 1 { 0 } else { ((x * 255) / (width - 1)) as u8 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    DecodedImage {
        width,
        height,
        rgba: Arc::new(rgba),
    }
}

fn pixel(image: &DecodedImage, x: u32, y: u32) -> (u8, u8, u8, u8) {
    let i = ((y * image.width + x) * 4) as usize;
    (image.rgba[i], image.rgba[i + 1], image.rgba[i + 2], image.rgba[i + 3])
}

#[test]
fn empty_symbol_is_pass_through_and_shares_buffer() {
    let src = gray_ramp_source(16, 1);
    let out = apply(&src, &RasterSymbol::default());
    assert_eq!(out.width, src.width);
    assert_eq!(out.height, src.height);
    // pass-through preserves identity at every pixel
    for x in 0..16 {
        assert_eq!(pixel(&out, x, 0), pixel(&src, x, 0));
    }
    // and shares the underlying buffer (Arc::clone)
    assert!(Arc::ptr_eq(&src.rgba, &out.rgba));
}

#[test]
fn opacity_attenuates_alpha() {
    let src = gray_ramp_source(4, 1);
    let out = apply(
        &src,
        &RasterSymbol {
            opacity: Some(0.5),
            ..Default::default()
        },
    );
    // alpha halved (round nearest)
    for x in 0..4 {
        assert_eq!(pixel(&out, x, 0).3, 128);
    }
}

#[test]
fn ramp_blue_to_red_paints_endpoints() {
    let src = gray_ramp_source(256, 1);
    let symbol = RasterSymbol {
        color_map: Some(ColorMap {
            mode: ColorMapMode::Ramp,
            stops: vec![
                ColorMapStop {
                    value: 0.0,
                    colour: Colour::rgb(0, 0, 255),
                    opacity: None,
                    label: None,
                },
                ColorMapStop {
                    value: 255.0,
                    colour: Colour::rgb(255, 0, 0),
                    opacity: None,
                    label: None,
                },
            ],
        }),
        ..Default::default()
    };
    let out = apply(&src, &symbol);
    let left = pixel(&out, 0, 0);
    let right = pixel(&out, 255, 0);
    assert_eq!(left, (0, 0, 255, 255), "left endpoint should be pure blue");
    assert_eq!(right, (255, 0, 0, 255), "right endpoint should be pure red");

    // a mid value should sit between blue and red (purple-ish)
    let mid = pixel(&out, 128, 0);
    assert!(mid.0 > 100 && mid.0 < 160, "red component near middle: {mid:?}");
    assert!(mid.2 > 100 && mid.2 < 160, "blue component near middle: {mid:?}");
    assert_eq!(mid.1, 0, "green stays zero on a blue->red ramp");
    assert_eq!(mid.3, 255, "alpha stays opaque without symbol-wide opacity");
}

#[test]
fn ramp_clamps_below_min_and_above_max() {
    let src = gray_ramp_source(4, 1);
    let symbol = RasterSymbol {
        color_map: Some(ColorMap {
            mode: ColorMapMode::Ramp,
            stops: vec![
                ColorMapStop {
                    value: 100.0,
                    colour: Colour::rgb(10, 20, 30),
                    opacity: None,
                    label: None,
                },
                ColorMapStop {
                    value: 200.0,
                    colour: Colour::rgb(200, 210, 220),
                    opacity: None,
                    label: None,
                },
            ],
        }),
        ..Default::default()
    };
    let out = apply(&src, &symbol);
    // pixel x=0 has value 0 -> below first stop -> first colour
    assert_eq!(pixel(&out, 0, 0), (10, 20, 30, 255));
    // pixel x=3 has value 255 -> above last stop -> last colour
    assert_eq!(pixel(&out, 3, 0), (200, 210, 220, 255));
}

#[test]
fn ramp_values_mode_only_exact_matches() {
    let src = gray_ramp_source(4, 1);
    let symbol = RasterSymbol {
        color_map: Some(ColorMap {
            mode: ColorMapMode::Values,
            stops: vec![ColorMapStop {
                value: 0.0,
                colour: Colour::rgb(255, 255, 0),
                opacity: None,
                label: None,
            }],
        }),
        ..Default::default()
    };
    let out = apply(&src, &symbol);
    // x=0 -> luminance 0 matches stop value 0 (within 0.5 tolerance)
    assert_eq!(pixel(&out, 0, 0), (255, 255, 0, 255));
    // x=3 -> luminance 255 has no matching stop -> transparent
    assert_eq!(pixel(&out, 3, 0).3, 0, "non-match must be transparent");
}

#[test]
fn intervals_mode_picks_floor_stop() {
    let src = gray_ramp_source(4, 1);
    let symbol = RasterSymbol {
        color_map: Some(ColorMap {
            mode: ColorMapMode::Intervals,
            stops: vec![
                ColorMapStop {
                    value: 0.0,
                    colour: Colour::rgb(255, 0, 0),
                    opacity: None,
                    label: None,
                },
                ColorMapStop {
                    value: 128.0,
                    colour: Colour::rgb(0, 255, 0),
                    opacity: None,
                    label: None,
                },
            ],
        }),
        ..Default::default()
    };
    let out = apply(&src, &symbol);
    // pixel x=0 -> v=0 -> first stop (red)
    assert_eq!(pixel(&out, 0, 0).0, 255);
    // pixel x=3 -> v=255 -> second stop (green)
    assert_eq!(pixel(&out, 3, 0).1, 255);
}

#[test]
fn gamma_two_brightens_midtones() {
    let src = gray_ramp_source(16, 1);
    let bright = apply(
        &src,
        &RasterSymbol {
            contrast_enhancement: Some(ContrastEnhancement::Gamma { value: 2.0 }),
            ..Default::default()
        },
    );
    // mid sample: original value at x=8 is roughly 136. gamma 2.0 (inverse 0.5)
    // raises it because (136/255)^0.5 > 136/255.
    let v_in = pixel(&src, 8, 0).0;
    let v_out = pixel(&bright, 8, 0).0;
    assert!(v_out > v_in, "gamma 2 should brighten midtones: in={v_in}, out={v_out}");
}

#[test]
fn opacity_composes_with_ramp_stop_opacity() {
    let src = gray_ramp_source(2, 1);
    let symbol = RasterSymbol {
        opacity: Some(0.5),
        color_map: Some(ColorMap {
            mode: ColorMapMode::Ramp,
            stops: vec![ColorMapStop {
                value: 0.0,
                colour: Colour::rgb(255, 0, 0),
                opacity: Some(0.5),
                label: None,
            }],
        }),
        ..Default::default()
    };
    let out = apply(&src, &symbol);
    // stop alpha 128, source alpha 255 -> ~128; symbol opacity 0.5 -> ~64
    let a = pixel(&out, 0, 0).3;
    assert!((60..=70).contains(&a), "expected ~64, got {a}");
}
