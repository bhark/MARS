#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use mars_render_port::{Canvas, DrawOp, Encoder, ImageFormat, Path as PortPath, Renderer, Subpath};
use mars_style::{Colour, FillPaint, FillSpec, GradientStop, Style};

use crate::{TinySkiaEncoder, TinySkiaRenderer};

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

fn render_rgba(canvas: Canvas, ops: &[DrawOp]) -> (u32, u32, Vec<u8>) {
    let pm = TinySkiaRenderer::new(Arc::new(mars_text::Fonts::with_default()))
        .render(canvas, ops)
        .unwrap();
    let bytes = TinySkiaEncoder::default().encode(&pm, ImageFormat::Png).unwrap();
    let dec = png::Decoder::new(std::io::Cursor::new(&bytes));
    let mut reader = dec.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

fn pixel(rgba: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) as usize) * 4;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

#[test]
fn linear_gradient_left_to_right_red_to_blue() {
    let canvas = Canvas {
        width: 16,
        height: 16,
        background: None,
    };
    let ops = vec![DrawOp::Path {
        path: square(8.0, 8.0, 7.5),
        style: Arc::new(
            Style {
                fill: Some(FillSpec::Literal(FillPaint::LinearGradient {
                    stops: vec![
                        GradientStop {
                            offset: 0.0,
                            colour: Colour::rgba(255, 0, 0, 255),
                        },
                        GradientStop {
                            offset: 1.0,
                            colour: Colour::rgba(0, 0, 255, 255),
                        },
                    ],
                    start: [0.0, 0.5],
                    end: [1.0, 0.5],
                })),
                ..Default::default()
            }
            .resolve(0),
        ),
    }];
    let (w, _, rgba) = render_rgba(canvas, &ops);
    let left = pixel(&rgba, w, 2, 8);
    let right = pixel(&rgba, w, 13, 8);
    assert!(left[0] > 200 && left[2] < 60, "left edge should be red, got {left:?}");
    assert!(
        right[2] > 200 && right[0] < 60,
        "right edge should be blue, got {right:?}"
    );
}

#[test]
fn radial_gradient_centre_differs_from_edge() {
    let canvas = Canvas {
        width: 32,
        height: 32,
        background: None,
    };
    let ops = vec![DrawOp::Path {
        path: square(16.0, 16.0, 15.5),
        style: Arc::new(
            Style {
                fill: Some(FillSpec::Literal(FillPaint::RadialGradient {
                    stops: vec![
                        GradientStop {
                            offset: 0.0,
                            colour: Colour::rgba(255, 255, 255, 255),
                        },
                        GradientStop {
                            offset: 1.0,
                            colour: Colour::rgba(0, 0, 0, 255),
                        },
                    ],
                    center: [0.5, 0.5],
                    radius: 0.5,
                })),
                ..Default::default()
            }
            .resolve(0),
        ),
    }];
    let (w, _, rgba) = render_rgba(canvas, &ops);
    let centre = pixel(&rgba, w, 16, 16);
    let edge = pixel(&rgba, w, 2, 16);
    assert!(centre[0] > 230, "radial centre should be near-white, got {centre:?}");
    assert!(edge[0] < 60, "radial edge should be near-black, got {edge:?}");
}

#[test]
fn linear_gradient_opacity_scales_alpha() {
    let canvas = Canvas {
        width: 16,
        height: 16,
        background: None,
    };
    let ops = vec![DrawOp::Path {
        path: square(8.0, 8.0, 6.0),
        style: Arc::new(
            Style {
                fill: Some(FillSpec::Literal(FillPaint::LinearGradient {
                    stops: vec![
                        GradientStop {
                            offset: 0.0,
                            colour: Colour::rgba(255, 0, 0, 255),
                        },
                        GradientStop {
                            offset: 1.0,
                            colour: Colour::rgba(255, 0, 0, 255),
                        },
                    ],
                    start: [0.0, 0.5],
                    end: [1.0, 0.5],
                })),
                opacity: Some(0.5),
                ..Default::default()
            }
            .resolve(0),
        ),
    }];
    let (w, _, rgba) = render_rgba(canvas, &ops);
    let p = pixel(&rgba, w, 8, 8);
    assert!(p[3] > 100 && p[3] < 160, "expected half alpha, got {p:?}");
}

#[test]
fn linear_gradient_with_too_few_stops_is_silent() {
    let canvas = Canvas {
        width: 16,
        height: 16,
        background: None,
    };
    let ops = vec![DrawOp::Path {
        path: square(8.0, 8.0, 6.0),
        style: Arc::new(
            Style {
                fill: Some(FillSpec::Literal(FillPaint::LinearGradient {
                    stops: vec![],
                    start: [0.0, 0.5],
                    end: [1.0, 0.5],
                })),
                ..Default::default()
            }
            .resolve(0),
        ),
    }];
    let (w, _, rgba) = render_rgba(canvas, &ops);
    let p = pixel(&rgba, w, 8, 8);
    assert_eq!(p[3], 0, "empty stops must paint nothing, got {p:?}");
}
