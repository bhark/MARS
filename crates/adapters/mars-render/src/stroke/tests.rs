#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use mars_render_port::{Canvas, DrawOp, Encoder, ImageFormat, Path as PortPath, Renderer, Subpath};
use mars_style::{Colour, FillPaint, FillSpec, Style};

use crate::{TinySkiaEncoder, TinySkiaRenderer};

fn red() -> Colour {
    Colour::rgba(255, 0, 0, 255)
}

fn white() -> Colour {
    Colour::rgba(255, 255, 255, 255)
}

fn square(cx: f32, cy: f32, half: f32) -> PortPath {
    PortPath {
        subpaths: vec![Subpath {
            points: vec![
                (cx - half, cy - half),
                (cx + half, cy - half),
                (cx + half, cy + half),
                (cx - half, cy + half),
            ],
            closed: true,
        }],
    }
}

fn render_png(canvas: Canvas, ops: &[DrawOp]) -> Vec<u8> {
    let pm = TinySkiaRenderer::new(Arc::new(mars_text::Fonts::with_default()))
        .render(canvas, ops)
        .unwrap();
    TinySkiaEncoder::default().encode(&pm, ImageFormat::Png).unwrap()
}

fn decode(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let dec = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = dec.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

#[test]
fn stroked_line_has_pixels() {
    let canvas = Canvas {
        width: 64,
        height: 64,
        background: None,
    };
    let path = PortPath {
        subpaths: vec![Subpath {
            points: vec![(8.0, 32.0), (56.0, 32.0)],
            closed: false,
        }],
    };
    let ops = vec![DrawOp::Path {
        path,
        style: Arc::new(
            Style {
                stroke: Some(red()),
                stroke_width: Some(2.0.into()),
                ..Default::default()
            }
            .resolve(0),
        ),
    }];
    let (w, _, rgba) = decode(&render_png(canvas, &ops));
    let row = 32usize * w as usize * 4;
    let on_row: usize = rgba[row..row + w as usize * 4]
        .chunks_exact(4)
        .filter(|p| p[3] > 0)
        .count();
    assert!(on_row >= 40, "expected stroked pixels on row 32, got {on_row}");
}

#[test]
fn open_linestring_does_not_close() {
    let canvas = Canvas {
        width: 64,
        height: 64,
        background: None,
    };
    let path = PortPath {
        subpaths: vec![Subpath {
            points: vec![(10.0, 10.0), (30.0, 10.0), (30.0, 30.0)],
            closed: false,
        }],
    };
    let ops = vec![DrawOp::Path {
        path,
        style: Arc::new(
            Style {
                stroke: Some(red()),
                stroke_width: Some(1.0.into()),
                ..Default::default()
            }
            .resolve(0),
        ),
    }];
    let (w, _, rgba) = decode(&render_png(canvas, &ops));
    let br = ((w - 2) * 4) as usize + ((w * (canvas.height - 2)) * 4) as usize;
    assert_eq!(rgba[br + 3], 0, "open linestring must not close to bottom-right");
}

#[test]
fn subpixel_stroke_0_15_is_visible_and_soft() {
    // a 0.15 px stroke must be visible (regression: tiny-skia drops thin
    // strokes outright) AND must be soft, not full-intensity. AGG-style
    // emulation = 1px stroke at proportional alpha.
    let canvas = Canvas {
        width: 64,
        height: 64,
        background: Some(white()),
    };
    let ops = vec![DrawOp::Path {
        path: square(32.0, 32.0, 16.0),
        style: Arc::new(
            Style {
                fill: Some(FillSpec::Literal(FillPaint::Solid(Colour::rgb(220, 240, 255)))),
                stroke: Some(Colour::rgb(40, 150, 230)),
                stroke_width: Some(0.15.into()),
                ..Default::default()
            }
            .resolve(0),
        ),
    }];
    let (_, _, rgba) = decode(&render_png(canvas, &ops));

    let stroke_tinted = rgba.chunks_exact(4).filter(|p| p[0] < 220 && p[3] > 0).count();
    assert!(stroke_tinted > 0, "sub-pixel stroke produced no visible tint");

    let saturated = rgba.chunks_exact(4).filter(|p| p[0] < 120).count();
    assert_eq!(
        saturated, 0,
        "sub-pixel stroke is rendering at full intensity ({saturated} saturated px)"
    );
}

#[test]
fn dash_offset_shifts_where_first_on_segment_starts() {
    // baseline: no offset; dash pattern [8 on, 8 off] starting at x=8 means
    // x=8..15 is "on" and x=16..23 is "off". with dashoffset=8 the pattern
    // shifts so x=8..15 is now off and x=16..23 is on.
    let canvas = Canvas {
        width: 64,
        height: 64,
        background: None,
    };
    let path = PortPath {
        subpaths: vec![Subpath {
            points: vec![(8.0, 32.0), (56.0, 32.0)],
            closed: false,
        }],
    };
    fn pixel_is_painted(rgba: &[u8], w: u32, x: u32, y: u32) -> bool {
        let off = ((y * w + x) * 4) as usize;
        rgba[off + 3] > 0
    }

    let mk = |off: f32| {
        vec![DrawOp::Path {
            path: path.clone(),
            style: Arc::new(
                Style {
                    stroke: Some(red()),
                    stroke_width: Some(2.0.into()),
                    stroke_dasharray: Some(vec![8.0, 8.0]),
                    stroke_dashoffset_px: Some(off),
                    ..Default::default()
                }
                .resolve(0),
            ),
        }]
    };

    let (w, _, rgba0) = decode(&render_png(canvas, &mk(0.0)));
    let (_, _, rgba8) = decode(&render_png(canvas, &mk(8.0)));

    // probe well inside the first on-segment (x=10) and well inside the
    // first off-segment (x=18). they swap with an 8-px phase shift.
    assert!(
        pixel_is_painted(&rgba0, w, 10, 32),
        "no-offset: x=10 should be on (start of first dash)"
    );
    assert!(
        !pixel_is_painted(&rgba0, w, 18, 32),
        "no-offset: x=18 should be off (first gap)"
    );
    assert!(
        !pixel_is_painted(&rgba8, w, 10, 32),
        "offset=8: x=10 should now be off"
    );
    assert!(
        pixel_is_painted(&rgba8, w, 18, 32),
        "offset=8: x=18 should now be on"
    );
}

#[test]
fn dash_colors_paint_two_distinct_colour_runs() {
    use mars_style::Colour;
    let canvas = Canvas {
        width: 64,
        height: 32,
        background: None,
    };
    let path = PortPath {
        subpaths: vec![Subpath {
            points: vec![(0.0, 16.0), (64.0, 16.0)],
            closed: false,
        }],
    };
    let blue = Colour::rgba(0, 0, 255, 255);
    let ops = vec![DrawOp::Path {
        path,
        style: Arc::new(
            Style {
                stroke: Some(red()),
                stroke_width: Some(2.0.into()),
                stroke_dasharray: Some(vec![8.0, 8.0]),
                stroke_dash_colors: Some(vec![red(), blue]),
                ..Default::default()
            }
            .resolve(0),
        ),
    }];
    let (w, _, rgba) = decode(&render_png(canvas, &ops));
    let row = 16usize * w as usize * 4;
    let red_count = rgba[row..row + w as usize * 4]
        .chunks_exact(4)
        .filter(|p| p[0] > 200 && p[2] < 50 && p[3] > 200)
        .count();
    let blue_count = rgba[row..row + w as usize * 4]
        .chunks_exact(4)
        .filter(|p| p[2] > 200 && p[0] < 50 && p[3] > 200)
        .count();
    assert!(red_count > 4, "expected significant red coverage, got {red_count}");
    assert!(blue_count > 4, "expected significant blue coverage, got {blue_count}");
}

#[test]
fn stroke_offset_shifts_line_perpendicular() {
    let canvas = Canvas {
        width: 64,
        height: 64,
        background: None,
    };
    let path = PortPath {
        subpaths: vec![Subpath {
            points: vec![(8.0, 32.0), (56.0, 32.0)],
            closed: false,
        }],
    };
    let ops = vec![DrawOp::Path {
        path,
        style: Arc::new(
            Style {
                stroke: Some(red()),
                stroke_width: Some(2.0.into()),
                stroke_offset_px: Some(8.0),
                ..Default::default()
            }
            .resolve(0),
        ),
    }];
    let (w, _, rgba) = decode(&render_png(canvas, &ops));
    let row_has_pixels = |y: usize| {
        let off = y * w as usize * 4;
        rgba[off..off + w as usize * 4]
            .chunks_exact(4)
            .any(|p| p[3] > 0 && p[0] > 150)
    };
    assert!(!row_has_pixels(32), "stroke wasn't displaced from y=32");
    assert!(row_has_pixels(40), "stroke didn't land at y=40");
}
