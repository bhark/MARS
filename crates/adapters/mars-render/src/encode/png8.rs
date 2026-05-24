//! 8-bit indexed png encoding via NeuQuant palette quantisation.

use std::cell::RefCell;

use color_quant::NeuQuant;
use mars_render_port::{EncodeError, Pixmap};

use super::demultiply_into;

thread_local! {
    static SCRATCH_STRAIGHT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static SCRATCH_INDEXED: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

// NeuQuant `samplefac`: 1 = best quality / slowest, 30 = fastest / worst.
// 10 is the upstream-recommended balance and matches what `image` and `gif`
// use for transparent quantisation.
const SAMPLEFAC: i32 = 10;
// 256 palette entries; the maximum addressable from a single byte index.
const PALETTE_SIZE: usize = 256;

pub(crate) fn encode_png8(pm: &Pixmap) -> Result<Vec<u8>, EncodeError> {
    let pixel_count = (pm.width as usize) * (pm.height as usize);
    let mut out = Vec::with_capacity(pixel_count / 2);

    let src = pm.premultiplied_rgba();
    SCRATCH_STRAIGHT.with(|s| -> Result<(), EncodeError> {
        let mut straight = s.borrow_mut();
        straight.clear();
        straight.reserve(src.len());
        demultiply_into(src, &mut straight);

        let nq = NeuQuant::new(SAMPLEFAC, PALETTE_SIZE, &straight);

        SCRATCH_INDEXED.with(|i| -> Result<(), EncodeError> {
            let mut indexed = i.borrow_mut();
            indexed.clear();
            indexed.reserve(pixel_count);
            for px in straight.chunks_exact(4) {
                indexed.push(nq.index_of(px) as u8);
            }

            let mut enc = ::png::Encoder::new(&mut out, pm.width, pm.height);
            enc.set_color(::png::ColorType::Indexed);
            enc.set_depth(::png::BitDepth::Eight);
            enc.set_palette(nq.color_map_rgb());
            // trns mirrors the palette's alpha column so per-entry transparency
            // round-trips. trailing 0xff entries can be omitted but the chunk
            // shape is more legible at full length and the overhead is 256B.
            enc.set_trns(nq.color_map_alpha());
            let mut writer = enc
                .write_header()
                .map_err(|e| EncodeError::Backend(format!("png8 header: {e}")))?;
            writer
                .write_image_data(&indexed)
                .map_err(|e| EncodeError::Backend(format!("png8 write: {e}")))?;
            Ok(())
        })
    })?;
    Ok(out)
}

#[cfg(test)]
mod tests;
