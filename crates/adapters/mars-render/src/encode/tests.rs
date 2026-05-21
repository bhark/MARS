//! unit tests for the demultiply path. exercises a uniform (channel, alpha)
//! grid plus the simd/tail boundary so we catch lane-count edge cases.

use super::{INV_ALPHA, demultiply_into};

/// reference scalar implementation: the exact code we shipped before
/// vectorisation. lives here so the simd path can be diffed against it
/// without resurrecting the old version from git.
fn demultiply_scalar(premul: &[u8], out: &mut Vec<u8>) {
    let len = premul.len() / 4 * 4;
    out.reserve(len);
    for px in premul[..len].chunks_exact(4) {
        let a = px[3];
        match a {
            0 => out.extend_from_slice(&[0, 0, 0, 0]),
            255 => out.extend_from_slice(px),
            _ => {
                let inv = INV_ALPHA[a as usize];
                let r = ((px[0] as u32 * inv + 128) >> 8).min(255) as u8;
                let g = ((px[1] as u32 * inv + 128) >> 8).min(255) as u8;
                let b = ((px[2] as u32 * inv + 128) >> 8).min(255) as u8;
                out.extend_from_slice(&[r, g, b, a]);
            }
        }
    }
}

#[test]
fn simd_matches_scalar_within_1_lsb_for_full_alpha_grid() {
    // generate a tile holding every (channel, alpha) pair we care about.
    // pre-multiplied invariant c <= a holds in all cases. layout: one pixel
    // per (c, a) point, with c spanning 0..=a for each a.
    let mut input = Vec::new();
    for a in 0u8..=255 {
        for c in 0..=a {
            input.extend_from_slice(&[c, c, c, a]);
        }
    }

    let mut simd_out = Vec::new();
    let mut scalar_out = Vec::new();
    demultiply_into(&input, &mut simd_out);
    demultiply_scalar(&input, &mut scalar_out);

    assert_eq!(simd_out.len(), scalar_out.len());
    for (i, (&s, &r)) in simd_out.iter().zip(scalar_out.iter()).enumerate() {
        let diff = (s as i32 - r as i32).abs();
        assert!(
            diff <= 1,
            "byte {i} differs by {diff}: simd={s} scalar={r} (a={})",
            input[(i / 4) * 4 + 3]
        );
    }
}

#[test]
fn handles_short_input_with_no_simd_body() {
    // 3 pixels = 12 bytes < 32. forces the all-tail path.
    let input = [
        100, 80, 60, 200, // mid alpha
        0, 0, 0, 0, // transparent
        255, 255, 255, 255, // opaque white
    ];
    let mut out = Vec::new();
    demultiply_into(&input, &mut out);
    assert_eq!(out.len(), 12);
    // transparent stays (0,0,0,0)
    assert_eq!(&out[4..8], &[0, 0, 0, 0]);
    // opaque passes through unchanged
    assert_eq!(&out[8..12], &[255, 255, 255, 255]);
}

#[test]
fn handles_simd_body_plus_tail() {
    // 10 pixels: 8 in simd body, 2 in scalar tail. checks the split index.
    let mut input = Vec::new();
    for i in 0..10 {
        let a = 100 + i as u8 * 10;
        let c = a / 2;
        input.extend_from_slice(&[c, c, c, a]);
    }
    let mut simd_out = Vec::new();
    let mut scalar_out = Vec::new();
    demultiply_into(&input, &mut simd_out);
    demultiply_scalar(&input, &mut scalar_out);
    assert_eq!(simd_out.len(), 40);
    for (i, (&s, &r)) in simd_out.iter().zip(scalar_out.iter()).enumerate() {
        assert!((s as i32 - r as i32).abs() <= 1, "byte {i} simd={s} scalar={r}");
    }
}

#[test]
fn transparent_alpha_zeroes_rgb() {
    // a == 0 must produce (0,0,0,0) regardless of input rgb (defensive: real
    // pre-multiplied content has c == 0 when a == 0, but we honour the
    // historical contract).
    let input = [
        50, 50, 50, 0, // malformed: c > a, but a == 0
        0, 0, 0, 0,
    ];
    let mut out = Vec::new();
    demultiply_into(&input, &mut out);
    assert_eq!(out, vec![0, 0, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn opaque_alpha_passes_through() {
    let input: Vec<u8> = (0..8)
        .flat_map(|i| [i as u8 * 30, i as u8 * 20, i as u8 * 10, 255])
        .collect();
    let mut out = Vec::new();
    demultiply_into(&input, &mut out);
    assert_eq!(out, input);
}

#[test]
fn fast_path_does_not_leak_between_chunks() {
    // 16 pixels = 2 simd chunks. first chunk all-opaque (exercises the early
    // exit), second chunk all-translucent (exercises the divide path). a leak
    // in the fast path would corrupt the second chunk's output.
    let mut input = Vec::with_capacity(64);
    input.extend((0..8).flat_map(|i| [i as u8 * 30, i as u8 * 20, i as u8 * 10, 255]));
    // translucent chunk: alpha varies 1..=8 with c = a/2 (pre-multiplied invariant c <= a).
    for i in 0..8u8 {
        let a = i + 1;
        let c = a / 2;
        input.extend_from_slice(&[c, c, c, a]);
    }
    let mut simd_out = Vec::new();
    let mut scalar_out = Vec::new();
    demultiply_into(&input, &mut simd_out);
    demultiply_scalar(&input, &mut scalar_out);
    assert_eq!(simd_out.len(), 64);
    // opaque chunk passes through verbatim.
    assert_eq!(&simd_out[..32], &input[..32]);
    // translucent chunk matches the scalar reference within 1 LSB.
    for (i, (&s, &r)) in simd_out[32..].iter().zip(scalar_out[32..].iter()).enumerate() {
        assert!((s as i32 - r as i32).abs() <= 1, "byte {i} simd={s} scalar={r}");
    }
}

#[test]
fn ignores_trailing_partial_pixel() {
    // 9 bytes = 2 full pixels + 1 trailing byte (truncated to 8 bytes processed)
    let input = [10, 20, 30, 200, 40, 50, 60, 255, 99];
    let mut out = Vec::new();
    demultiply_into(&input, &mut out);
    assert_eq!(out.len(), 8);
}
