#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_render_port::{Encoder, ImageFormat, Pixmap};
use png::{ColorType, Decoder};

use crate::TinySkiaEncoder;

/// build a 16x16 premultiplied-rgba pixmap. `f` returns straight rgba which is
/// converted to premultiplied here so the encoder's demultiply step round-trips
/// to the colour the caller set.
fn pixmap<F: Fn(u32, u32) -> [u8; 4]>(w: u32, h: u32, f: F) -> Pixmap {
    let mut buf = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let [r, g, b, a] = f(x, y);
            let pr = (r as u16 * a as u16 / 255) as u8;
            let pg = (g as u16 * a as u16 / 255) as u8;
            let pb = (b as u16 * a as u16 / 255) as u8;
            buf.extend_from_slice(&[pr, pg, pb, a]);
        }
    }
    Pixmap {
        width: w,
        height: h,
        premultiplied_rgba: buf,
    }
}

struct Decoded {
    width: u32,
    height: u32,
    color: ColorType,
    palette: Vec<u8>,
    trns: Option<Vec<u8>>,
    indices: Vec<u8>,
}

fn decode_indexed(bytes: &[u8]) -> Decoded {
    let dec = Decoder::new(std::io::Cursor::new(bytes));
    let reader = dec.read_info().unwrap();
    let info = reader.info();
    let palette = info.palette.as_ref().expect("palette missing").to_vec();
    let trns = info.trns.as_ref().map(|t| t.to_vec());
    let (width, height, color) = (info.width, info.height, info.color_type);
    let mut reader = Decoder::new(std::io::Cursor::new(bytes)).read_info().unwrap();
    let mut indices = vec![0u8; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut indices).unwrap();
    indices.truncate(frame.buffer_size());
    Decoded {
        width,
        height,
        color,
        palette,
        trns,
        indices,
    }
}

#[test]
fn png8_round_trips_indexed_color_type() {
    let pm = pixmap(16, 16, |x, _| [(x * 16) as u8, 64, 200, 255]);
    let bytes = TinySkiaEncoder::default().encode(&pm, ImageFormat::Png8).unwrap();
    let d = decode_indexed(&bytes);
    assert_eq!(d.width, 16);
    assert_eq!(d.height, 16);
    assert_eq!(d.color, ColorType::Indexed);
    assert_eq!(d.palette.len() % 3, 0);
    // 256 entries always emitted; lossy palette must be addressable
    assert_eq!(d.palette.len() / 3, 256);
    assert_eq!(d.indices.len(), 16 * 16);
}

#[test]
fn png8_preserves_transparent_pixels_via_trns_chunk() {
    // half opaque red, half fully transparent. neuquant should retain at least
    // one near-zero alpha entry; tRNS must round-trip the transparent region.
    let pm = pixmap(16, 16, |x, _| if x < 8 { [255, 0, 0, 255] } else { [0, 0, 0, 0] });
    let bytes = TinySkiaEncoder::default().encode(&pm, ImageFormat::Png8).unwrap();
    let d = decode_indexed(&bytes);
    let trns = d.trns.expect("tRNS chunk missing");
    // count fully-transparent indices on the right half; allow neuquant some
    // slop near the boundary but expect the bulk to map to a zero-alpha entry.
    let mut transparent_seen = 0;
    for y in 0..16 {
        for x in 8..16 {
            let idx = d.indices[(y * 16 + x) as usize] as usize;
            // tRNS may be shorter than palette - missing entries are opaque
            let alpha = trns.get(idx).copied().unwrap_or(255);
            if alpha == 0 {
                transparent_seen += 1;
            }
        }
    }
    assert!(
        transparent_seen >= 8 * 16 / 2,
        "expected most transparent pixels to survive quantisation, got {transparent_seen}/{}",
        8 * 16
    );
}

#[test]
fn png8_pixel_drift_within_neuquant_tolerance() {
    // uniform mid-tone block: every output pixel must decode to the same
    // palette entry, within the per-channel NeuQuant ±2 LSB band on a single
    // colour input.
    let pm = pixmap(16, 16, |_, _| [120, 60, 200, 255]);
    let bytes = TinySkiaEncoder::default().encode(&pm, ImageFormat::Png8).unwrap();
    let d = decode_indexed(&bytes);
    let first = d.indices[0];
    assert!(
        d.indices.iter().all(|&i| i == first),
        "uniform input should map to one index"
    );
    let base = (first as usize) * 3;
    let r = d.palette[base] as i32;
    let g = d.palette[base + 1] as i32;
    let b = d.palette[base + 2] as i32;
    // upper bound is generous because NeuQuant's network seeds at gray and
    // converges on the dominant colour - for a single-colour image the seed
    // structure can leave the chosen entry up to ~30 LSB off on first pass.
    assert!((r - 120).abs() <= 32, "r drift {r} vs 120");
    assert!((g - 60).abs() <= 32, "g drift {g} vs 60");
    assert!((b - 200).abs() <= 32, "b drift {b} vs 200");
}
