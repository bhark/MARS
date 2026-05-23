#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::paint::crop_buffer;
use super::*;

#[test]
fn class_scale_window_gates_at_denom() {
    // half-open [25001, 100001): denom 25001 active, 100001 not.
    let s = ScaleWindow {
        min: Some(25_001),
        max: Some(100_001),
    };
    assert!(scale_window_contains(&s, 25_001));
    assert!(scale_window_contains(&s, 100_000));
    assert!(!scale_window_contains(&s, 25_000));
    assert!(!scale_window_contains(&s, 100_001));
}

#[test]
fn class_scale_window_open_bounds() {
    let s_no_min = ScaleWindow {
        min: None,
        max: Some(50),
    };
    assert!(scale_window_contains(&s_no_min, 0));
    assert!(scale_window_contains(&s_no_min, 49));
    assert!(!scale_window_contains(&s_no_min, 50));

    let s_no_max = ScaleWindow {
        min: Some(50),
        max: None,
    };
    assert!(!scale_window_contains(&s_no_max, 49));
    assert!(scale_window_contains(&s_no_max, 1_000_000));
}

#[test]
fn crop_buffer_zero_returns_input_unchanged() {
    let pm = mars_render_port::Pixmap {
        width: 4,
        height: 4,
        premultiplied_rgba: (0..64).map(|i| i as u8).collect(),
    };
    let out = crop_buffer(pm.clone(), 0);
    assert_eq!(out.width, pm.width);
    assert_eq!(out.height, pm.height);
    assert_eq!(out.premultiplied_rgba, pm.premultiplied_rgba);
}

#[test]
fn crop_buffer_strips_gutter_on_each_axis() {
    // 4x4 -> inner 2x2 with buffer_px=1. each pixel encodes its (y,x).
    let mut data = Vec::with_capacity(4 * 4 * 4);
    for y in 0..4u8 {
        for x in 0..4u8 {
            data.extend_from_slice(&[y, x, 0, 0xff]);
        }
    }
    let pm = mars_render_port::Pixmap {
        width: 4,
        height: 4,
        premultiplied_rgba: data,
    };
    let out = crop_buffer(pm, 1);
    assert_eq!(out.width, 2);
    assert_eq!(out.height, 2);
    // inner rows are y=1,2; inner cols are x=1,2.
    assert_eq!(out.premultiplied_rgba[0..4], [1, 1, 0, 0xff]);
    assert_eq!(out.premultiplied_rgba[4..8], [1, 2, 0, 0xff]);
    assert_eq!(out.premultiplied_rgba[8..12], [2, 1, 0, 0xff]);
    assert_eq!(out.premultiplied_rgba[12..16], [2, 2, 0, 0xff]);
}
