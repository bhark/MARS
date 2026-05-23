#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use mars_render_port::{DecodedImage, EmptyImageRegistry, ImageRegistry, RenderError};
use tiny_skia::Pixmap as SkPixmap;

use super::draw;

// 2x2 RGBA: top row opaque red, bottom row opaque blue.
#[derive(Debug)]
struct RedBlueRegistry;
impl ImageRegistry for RedBlueRegistry {
    fn get(&self, name: &str) -> Option<Arc<DecodedImage>> {
        if name != "sprite" {
            return None;
        }
        Some(Arc::new(DecodedImage {
            width: 2,
            height: 2,
            rgba: Arc::new(vec![
                255, 0, 0, 255, 255, 0, 0, 255, // row 0: red, red
                0, 0, 255, 255, 0, 0, 255, 255, // row 1: blue, blue
            ]),
        }))
    }
}

fn pm() -> SkPixmap {
    SkPixmap::new(32, 32).unwrap()
}

#[test]
fn missing_image_returns_typed_image_not_found() {
    let mut pm = pm();
    let err = draw(&mut pm, (16.0, 16.0), 0.0, "missing", 8.0, 1.0, &EmptyImageRegistry).expect_err("must error");
    assert!(matches!(err, RenderError::ImageNotFound { ref name } if name == "missing"));
}

#[test]
fn zero_size_is_a_silent_no_op() {
    let mut pm = pm();
    draw(&mut pm, (16.0, 16.0), 0.0, "sprite", 0.0, 1.0, &RedBlueRegistry).expect("ok");
    // every pixel still zero.
    assert!(pm.pixels().iter().all(|p| p.alpha() == 0));
}

#[test]
fn draws_centred_on_anchor() {
    let mut pm = pm();
    draw(&mut pm, (16.0, 16.0), 0.0, "sprite", 8.0, 1.0, &RedBlueRegistry).expect("ok");
    // sprite is 2x2 native, scaled to 8x8 centred at (16,16): dst is (12,12)..(20,20).
    // top half (y in 12..16) is red; bottom half is blue.
    let px = pm.pixels();
    let w = pm.width() as usize;
    let red = px[(13) * w + 14];
    let blue = px[(18) * w + 14];
    assert!(
        red.red() > 200 && red.green() < 40 && red.blue() < 40,
        "expected red top"
    );
    assert!(
        blue.blue() > 200 && blue.red() < 40 && blue.green() < 40,
        "expected blue bottom"
    );
}

#[test]
fn opacity_multiplies_alpha() {
    let mut pm = pm();
    draw(&mut pm, (16.0, 16.0), 0.0, "sprite", 8.0, 0.5, &RedBlueRegistry).expect("ok");
    let px = pm.pixels();
    let w = pm.width() as usize;
    let centre = px[16 * w + 16];
    assert!(
        centre.alpha() > 100 && centre.alpha() < 160,
        "alpha~128, got {}",
        centre.alpha()
    );
}

#[test]
fn rotation_shifts_painted_extent() {
    let mut upright = pm();
    draw(&mut upright, (16.0, 16.0), 0.0, "sprite", 12.0, 1.0, &RedBlueRegistry).expect("ok");
    let mut rotated = pm();
    draw(
        &mut rotated,
        (16.0, 16.0),
        std::f32::consts::FRAC_PI_2,
        "sprite",
        12.0,
        1.0,
        &RedBlueRegistry,
    )
    .expect("ok");
    // both must paint some red, but their painted regions should differ.
    let upright_red_top = upright.pixels()[10 * 32 + 16].red();
    let rotated_red_top = rotated.pixels()[10 * 32 + 16].red();
    assert_ne!(
        upright_red_top, rotated_red_top,
        "rotation must change top-row red coverage"
    );
}
