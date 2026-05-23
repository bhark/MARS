#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use mars_render_port::{Canvas, DrawOp, Encoder, ImageFormat, Path as PortPath, Pixmap, Renderer, Subpath};
use mars_style::{Colour, FillPaint, FillSpec, Style};

use crate::{Compression, TinySkiaEncoder, TinySkiaRenderer};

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

fn decode(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let dec = ::png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = dec.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

#[test]
fn compression_levels_decode_to_identical_pixels() {
    let canvas = Canvas {
        width: 32,
        height: 32,
        background: Some(white()),
    };
    let ops = vec![DrawOp::Path {
        path: square(16.0, 16.0, 8.0),
        style: Arc::new(
            Style {
                fill: Some(FillSpec::Literal(FillPaint::Solid(red()))),
                ..Default::default()
            }
            .resolve(0),
        ),
    }];
    let pm = TinySkiaRenderer::new(Arc::new(mars_text::Fonts::with_default()))
        .render(canvas, &ops)
        .unwrap();
    let levels = [Compression::Fast, Compression::Balanced, Compression::Compact];
    let decoded: Vec<_> = levels
        .iter()
        .map(|&c| {
            let enc = TinySkiaEncoder::new(85, c);
            let bytes = enc.encode(&pm, ImageFormat::Png).unwrap();
            decode(&bytes)
        })
        .collect();
    // every level must round-trip to the same pixel buffer; encoded bytes
    // legitimately differ.
    let (w0, h0, ref rgba0) = decoded[0];
    for (i, (w, h, rgba)) in decoded.iter().enumerate().skip(1) {
        assert_eq!((*w, *h), (w0, h0), "level {i} dimension mismatch");
        assert_eq!(rgba, rgba0, "level {i} pixel mismatch");
    }
}

#[test]
fn compact_at_most_balanced_strictly_less_than_fast_on_sparse_pixmap() {
    // 256x256 fully-transparent pixmap with a small opaque rect in the
    // middle. mostly-zero alpha + a single solid-colour region is the
    // shape where NoFilter strictly beats Adaptive at every deflate level
    // - the positive control for the size-win claim made on `Balanced`
    // and `Compact`.
    const W: u32 = 256;
    const H: u32 = 256;
    let mut buf = vec![0u8; (W * H * 4) as usize];
    for y in 100..156 {
        for x in 100..156 {
            let i = ((y * W + x) * 4) as usize;
            buf[i] = 200;
            buf[i + 1] = 50;
            buf[i + 2] = 40;
            buf[i + 3] = 255;
        }
    }
    let pm = Pixmap {
        width: W,
        height: H,
        premultiplied_rgba: buf,
    };

    let sz = |c| TinySkiaEncoder::new(85, c).encode(&pm, ImageFormat::Png).unwrap().len();
    let fast = sz(Compression::Fast);
    let balanced = sz(Compression::Balanced);
    let compact = sz(Compression::Compact);

    assert!(
        balanced < fast,
        "expected balanced({balanced}) < fast({fast}) on sparse pixmap"
    );
    assert!(
        compact <= balanced,
        "expected compact({compact}) <= balanced({balanced})"
    );
}
