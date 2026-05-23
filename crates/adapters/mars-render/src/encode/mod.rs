//! image encoding for png, jpeg and webp.

mod jpeg;
mod png;
mod png8;
mod webp;

pub(crate) use jpeg::encode_jpeg;
pub(crate) use png::encode_png;
pub(crate) use png8::encode_png8;
pub(crate) use webp::encode_webp;

use wide::{CmpEq, CmpGt, f32x8, i32x8, u32x8};

/// 1/a * 255 in 8.8 fixed-point: `INV_ALPHA[a]` × channel × 1/256 ≈ channel * 255 / a.
/// the +0.5 correction keeps the average rounding error within 0.5 LSB across the
/// whole 0..=255 range; spot-checked against the prior f32 path on a uniform grid
/// of (channel, alpha) pairs and matches within ±1 LSB for a > 0.
const INV_ALPHA: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut a = 1usize;
    while a <= 255 {
        // (255 << 8) / a, rounded
        t[a] = ((255u32 << 8) + (a as u32 / 2)) / a as u32;
        a += 1;
    }
    t
};

/// pixels processed per simd step. 8 lanes of f32 -> 32 bytes of rgba.
const STRIDE_PIXELS: usize = 8;
const STRIDE_BYTES: usize = STRIDE_PIXELS * 4;

/// Convert premultiplied 8-bit RGBA into straight RGBA appended to `out`.
/// Shared by the PNG and WebP encoders. JPEG flattens over white instead and
/// stays in its own module.
///
/// the main loop processes 8 pixels (32 bytes) at a time via `wide::f32x8`;
/// the tail uses the integer LUT path. for a > 0 simd and scalar agree within
/// ±1 LSB; for a == 0 both produce a fully-transparent black pixel.
pub fn demultiply_into(premul: &[u8], out: &mut Vec<u8>) {
    let len = premul.len() / 4 * 4;
    out.reserve(len);
    let dst_start = out.len();

    let main_bytes = len / STRIDE_BYTES * STRIDE_BYTES;

    // simd body: pack the input into [u32; 8] (one pixel per lane), run the
    // math in f32x8, and store the packed result with a single bytemuck cast.
    // this keeps the load + store at vector width and avoids per-byte gathers.
    let prefix = out.len();
    out.resize(prefix + main_bytes, 0);
    for (in_chunk, out_chunk) in premul[..main_bytes]
        .chunks_exact(STRIDE_BYTES)
        .zip(out[prefix..prefix + main_bytes].chunks_exact_mut(STRIDE_BYTES))
    {
        demultiply_8(in_chunk, out_chunk);
    }

    // scalar tail; also covers the small-input case where main_bytes == 0.
    for px in premul[main_bytes..len].chunks_exact(4) {
        let a = px[3];
        let inv = INV_ALPHA[a as usize];
        let r = ((px[0] as u32 * inv + 128) >> 8).min(255) as u8;
        let g = ((px[1] as u32 * inv + 128) >> 8).min(255) as u8;
        let b = ((px[2] as u32 * inv + 128) >> 8).min(255) as u8;
        out.extend_from_slice(&[r, g, b, a]);
    }

    debug_assert_eq!(out.len() - dst_start, len);
}

/// demultiply one 32-byte (8-pixel) chunk in-vector.
///
/// pattern: bytemuck-cast 32 bytes -> [u32; 8] -> `u32x8`. each u32 encodes
/// one RGBA pixel (little-endian: low byte is R, high byte is A). extract
/// channels via shift+mask, lift through `i32x8::round_float` into `f32x8`,
/// compute `c * 255/a + 0.5` clamped to 255, then repack back into `u32x8`
/// via bit-or + shift and store with a single bytemuck cast.
#[inline]
fn demultiply_8(input: &[u8], output: &mut [u8]) {
    debug_assert_eq!(input.len(), STRIDE_BYTES);
    debug_assert_eq!(output.len(), STRIDE_BYTES);

    let in_arr: [u8; STRIDE_BYTES] = bytemuck::pod_read_unaligned(input);
    let pixels_u32: [u32; STRIDE_PIXELS] = bytemuck::cast(in_arr);
    let pixels = u32x8::new(pixels_u32);

    let mask = u32x8::splat(0xFF);
    let r_u = pixels & mask;
    let g_u = (pixels >> 8) & mask;
    let b_u = (pixels >> 16) & mask;
    let a_u: u32x8 = pixels >> 24;

    // u32 → i32 (values <= 255 so the sign bit is always 0) → f32. wide
    // exposes `i32x8::round_float` for the lift; bytemuck handles the u32/i32
    // bit-cast since the SIMD types are POD.
    let r_i: i32x8 = bytemuck::cast(r_u);
    let g_i: i32x8 = bytemuck::cast(g_u);
    let b_i: i32x8 = bytemuck::cast(b_u);
    let a_i: i32x8 = bytemuck::cast(a_u);

    // fully-opaque chunk: output == input verbatim. raster basemap tiles are
    // dominated by these so the early exit skips the vector divide + clamp
    // and is well-predicted in the hot case.
    if a_i.simd_eq(i32x8::splat(255)).all() {
        output.copy_from_slice(input);
        return;
    }

    let r = r_i.round_float();
    let g = g_i.round_float();
    let b = b_i.round_float();
    let a = a_i.round_float();

    let zero = f32x8::splat(0.0);
    let one = f32x8::splat(1.0);
    let max = f32x8::splat(255.0);
    let half = f32x8::splat(0.5);

    // mask the divisor up to 1 to dodge inf when a == 0, then zero the
    // result for those lanes so transparent pixels collapse to (0,0,0,0).
    let nonzero = a.simd_gt(zero);
    let a_safe = nonzero.blend(a, one);
    let inv_raw = f32x8::splat(255.0) / a_safe;
    let inv = nonzero.blend(inv_raw, zero);

    let r_out = r.mul_add(inv, half).fast_min(max);
    let g_out = g.mul_add(inv, half).fast_min(max);
    let b_out = b.mul_add(inv, half).fast_min(max);

    // round-to-nearest is already baked in via `+0.5`; truncate via fast_trunc_int.
    let r_i: u32x8 = bytemuck::cast(r_out.fast_trunc_int());
    let g_i: u32x8 = bytemuck::cast(g_out.fast_trunc_int());
    let b_i: u32x8 = bytemuck::cast(b_out.fast_trunc_int());

    let packed: u32x8 = r_i | (g_i << 8u32) | (b_i << 16u32) | (a_u << 24u32);
    let packed_arr: [u32; STRIDE_PIXELS] = packed.to_array();
    let out_bytes: [u8; STRIDE_BYTES] = bytemuck::cast(packed_arr);
    output.copy_from_slice(&out_bytes);
}

#[cfg(test)]
mod tests;
