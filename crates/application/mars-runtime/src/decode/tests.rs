#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use bytes::Bytes;
use mars_source::{RasterTile, TileSamples};
use mars_style::{ColorMap, ColorMapMode, ColorMapStop, Colour, RasterSymbol};

use super::*;

fn encode_png_rgba(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(rgba).unwrap();
    drop(writer);
    out
}

#[test]
fn decode_png_roundtrips_2x2_rgba() {
    let rgba = vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 128];
    let bytes = encode_png_rgba(2, 2, &rgba);
    let decoded = decode_png_to_rgba(&bytes).unwrap();
    assert_eq!(decoded.width, 2);
    assert_eq!(decoded.height, 2);
    assert_eq!(decoded.rgba.as_slice(), rgba.as_slice());
}

#[test]
fn decode_to_rgba_routes_by_content_type() {
    let rgba = vec![10, 20, 30, 255];
    let png_bytes = encode_png_rgba(1, 1, &rgba);
    let d = decode_to_rgba(&png_bytes, "image/png").unwrap();
    assert_eq!(d.rgba.as_slice(), rgba.as_slice());
    let err = decode_to_rgba(&png_bytes, "image/webp").expect_err("unsupported");
    assert!(err.contains("unsupported"));
}

// --- tile_to_decoded_image: Encoded delegates to the legacy decoder.

#[test]
fn tile_encoded_png_passthrough_matches_legacy_decode() {
    let rgba = vec![1u8, 2, 3, 255, 4, 5, 6, 200];
    let png = encode_png_rgba(2, 1, &rgba);
    let tile = RasterTile::Encoded {
        bytes: Bytes::from(png),
        content_type: "image/png",
    };
    let d = tile_to_decoded_image(&tile, None).unwrap();
    assert_eq!(d.width, 2);
    assert_eq!(d.height, 1);
    assert_eq!(d.rgba.as_slice(), rgba.as_slice());
}

// --- scalar u8 reshape matches what PNG decode would produce.

#[test]
fn scalar_u8_gray_reshapes_to_rgba_with_opaque_alpha() {
    // 2x1 grayscale: pixel0=10, pixel1=200
    let tile = RasterTile::Scalar {
        width: 2,
        height: 1,
        bands: 1,
        samples: TileSamples::U8(vec![10, 200]),
        nodata: None,
    };
    let d = tile_to_decoded_image(&tile, None).unwrap();
    assert_eq!(d.rgba.as_slice(), &[10, 10, 10, 255, 200, 200, 200, 255]);
}

#[test]
fn scalar_u8_rgb_reshapes_to_rgba_with_opaque_alpha() {
    let tile = RasterTile::Scalar {
        width: 1,
        height: 1,
        bands: 3,
        samples: TileSamples::U8(vec![10, 20, 30]),
        nodata: None,
    };
    let d = tile_to_decoded_image(&tile, None).unwrap();
    assert_eq!(d.rgba.as_slice(), &[10, 20, 30, 255]);
}

#[test]
fn scalar_u8_rgba_passes_through() {
    let rgba = vec![1u8, 2, 3, 4, 5, 6, 7, 8];
    let tile = RasterTile::Scalar {
        width: 2,
        height: 1,
        bands: 4,
        samples: TileSamples::U8(rgba.clone()),
        nodata: None,
    };
    let d = tile_to_decoded_image(&tile, None).unwrap();
    assert_eq!(d.rgba.as_slice(), rgba.as_slice());
}

// --- scalar non-u8 default behaviour: linear stretch min..max to grayscale.

#[test]
fn scalar_u16_linear_stretch_when_no_symbol() {
    // ascending ramp 0..3 stretches to 0, 85, 170, 255
    let tile = RasterTile::Scalar {
        width: 4,
        height: 1,
        bands: 1,
        samples: TileSamples::U16(vec![0, 1, 2, 3]),
        nodata: None,
    };
    let d = tile_to_decoded_image(&tile, None).unwrap();
    let pixels: Vec<u8> = d.rgba.chunks_exact(4).map(|p| p[0]).collect();
    assert_eq!(pixels, vec![0, 85, 170, 255]);
    // alpha is opaque
    for chunk in d.rgba.chunks_exact(4) {
        assert_eq!(chunk[3], 255);
    }
}

#[test]
fn scalar_f32_color_ramp_with_symbol() {
    // u16-style values, ramp mapping 0 -> red and 100 -> blue with
    // interpolation midpoint
    let tile = RasterTile::Scalar {
        width: 3,
        height: 1,
        bands: 1,
        samples: TileSamples::F32(vec![0.0, 50.0, 100.0]),
        nodata: None,
    };
    let symbol = RasterSymbol {
        color_map: Some(ColorMap {
            mode: ColorMapMode::Ramp,
            stops: vec![
                ColorMapStop {
                    value: 0.0,
                    colour: Colour::rgba(255, 0, 0, 255),
                    opacity: None,
                    label: None,
                },
                ColorMapStop {
                    value: 100.0,
                    colour: Colour::rgba(0, 0, 255, 255),
                    opacity: None,
                    label: None,
                },
            ],
        }),
        ..Default::default()
    };
    let d = tile_to_decoded_image(&tile, Some(&symbol)).unwrap();
    let pixels: Vec<(u8, u8, u8, u8)> = d.rgba.chunks_exact(4).map(|p| (p[0], p[1], p[2], p[3])).collect();
    assert_eq!(pixels[0], (255, 0, 0, 255));
    assert_eq!(pixels[2], (0, 0, 255, 255));
    // midpoint should be ~ (128, 0, 128) under linear lerp.
    assert!(pixels[1].0 > 100 && pixels[1].0 < 160, "got {:?}", pixels[1]);
    assert!(pixels[1].2 > 100 && pixels[1].2 < 160, "got {:?}", pixels[1]);
}

#[test]
fn scalar_nodata_becomes_transparent() {
    let tile = RasterTile::Scalar {
        width: 3,
        height: 1,
        bands: 1,
        samples: TileSamples::F32(vec![-9999.0, 0.5, 1.0]),
        nodata: Some(-9999.0),
    };
    let d = tile_to_decoded_image(&tile, None).unwrap();
    // first pixel transparent
    assert_eq!(d.rgba[3], 0);
    // others opaque
    assert_eq!(d.rgba[7], 255);
    assert_eq!(d.rgba[11], 255);
}

#[test]
fn scalar_symbol_opacity_scales_alpha() {
    let tile = RasterTile::Scalar {
        width: 1,
        height: 1,
        bands: 1,
        samples: TileSamples::U16(vec![100]),
        nodata: None,
    };
    let symbol = RasterSymbol {
        opacity: Some(0.5),
        ..Default::default()
    };
    let d = tile_to_decoded_image(&tile, Some(&symbol)).unwrap();
    // single-pixel stretch collapses to (0, 1) extent -> v=0, so RGB=(0,0,0). Alpha is 255 * 0.5 = 128.
    assert_eq!(d.rgba[3], 128);
}

#[test]
fn scalar_u8_opacity_scales_alpha() {
    let tile = RasterTile::Scalar {
        width: 1,
        height: 1,
        bands: 4,
        samples: TileSamples::U8(vec![10, 20, 30, 200]),
        nodata: None,
    };
    let symbol = RasterSymbol {
        opacity: Some(0.5),
        ..Default::default()
    };
    let d = tile_to_decoded_image(&tile, Some(&symbol)).unwrap();
    assert_eq!(d.rgba.as_slice(), &[10, 20, 30, 100]);
}

#[test]
fn scalar_shape_mismatch_surfaces_error() {
    // claim 2x2 but only supply 3 samples
    let tile = RasterTile::Scalar {
        width: 2,
        height: 2,
        bands: 1,
        samples: TileSamples::U8(vec![1, 2, 3]),
        nodata: None,
    };
    let err = tile_to_decoded_image(&tile, None).expect_err("shape mismatch");
    assert!(err.contains("sample count"), "got: {err}");
}
