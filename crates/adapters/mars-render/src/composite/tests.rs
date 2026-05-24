#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_render_port::{Canvas, Pixmap, Renderer};
use mars_style::Colour;
use mars_text::Fonts;
use std::sync::Arc;

use super::composite_layers;
use crate::TinySkiaRenderer;

fn solid_layer(w: u32, h: u32, r: u8, g: u8, b: u8, a: u8) -> Pixmap {
    // straight rgba and premultiplied agree for opaque colours; for partial
    // alpha we premultiply manually so the test asserts source-over math on
    // already-premultiplied bytes (matches the production contract).
    let pr = (u32::from(r) * u32::from(a) / 255) as u8;
    let pg = (u32::from(g) * u32::from(a) / 255) as u8;
    let pb = (u32::from(b) * u32::from(a) / 255) as u8;
    let mut buf = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        buf.extend_from_slice(&[pr, pg, pb, a]);
    }
    Pixmap::new_owned(w, h, buf)
}

#[test]
fn composite_stacks_opaque_layers_in_order() {
    let bg = solid_layer(4, 4, 255, 0, 0, 255);
    let top = solid_layer(4, 4, 0, 0, 255, 255);
    let canvas = Canvas {
        width: 4,
        height: 4,
        background: None,
    };
    let out = composite_layers(canvas, &[&bg, &top]).expect("composite");
    let px = out.premultiplied_rgba();
    // opaque top wins
    assert_eq!(&px[0..4], &[0, 0, 255, 255]);
}

#[test]
fn composite_blends_translucent_top_over_opaque() {
    let bg = solid_layer(2, 2, 255, 0, 0, 255);
    let top = solid_layer(2, 2, 0, 0, 255, 128);
    let canvas = Canvas {
        width: 2,
        height: 2,
        background: None,
    };
    let out = composite_layers(canvas, &[&bg, &top]).expect("composite");
    let px = out.premultiplied_rgba();
    // src_over: out = src + dst*(1-src_a). src_a=128 -> dst factor ~127/255
    // red channel: 0 + 255*127/255 = 127, blue: 128 + 0 = 128, a: 255
    assert_eq!(px[3], 255);
    assert!((px[0] as i32 - 127).abs() <= 1);
    assert!((px[2] as i32 - 128).abs() <= 1);
}

#[test]
fn composite_applies_background_under_layers() {
    let top = solid_layer(2, 2, 0, 0, 0, 0);
    let canvas = Canvas {
        width: 2,
        height: 2,
        background: Some(Colour {
            r: 10,
            g: 20,
            b: 30,
            a: 255,
        }),
    };
    let out = composite_layers(canvas, &[&top]).expect("composite");
    let px = out.premultiplied_rgba();
    assert_eq!(&px[0..4], &[10, 20, 30, 255]);
}

#[test]
fn composite_rejects_size_mismatch() {
    let mismatched = solid_layer(3, 3, 0, 0, 0, 255);
    let canvas = Canvas {
        width: 4,
        height: 4,
        background: None,
    };
    let err = composite_layers(canvas, &[&mismatched]).unwrap_err();
    assert!(format!("{err}").contains("mismatches"));
}

#[test]
fn renderer_composite_dispatches_to_module() {
    let renderer = TinySkiaRenderer::new(Arc::new(Fonts::with_default()));
    let layer = solid_layer(2, 2, 200, 100, 50, 255);
    let canvas = Canvas {
        width: 2,
        height: 2,
        background: None,
    };
    let out = renderer.composite(canvas, &[&layer]).expect("composite");
    assert_eq!(out.premultiplied_rgba()[3], 255);
}
