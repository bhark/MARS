//! build-side accumulator. emits a packed hilbert r-tree on `finish()`.

use bytes::Bytes;

use crate::ArtifactError;

use super::{HEADER_LEN, MAGIC, NODE_LEN, Node, VERSION};

const HILBERT_GRID: u32 = 1 << 16;

#[derive(Debug)]
pub struct SpatialIndexBuilder {
    node_size: u16,
    items: Vec<(u32, [f32; 4])>,
}

impl SpatialIndexBuilder {
    /// `node_size` must be in `2..=u16::MAX`. typical: `DEFAULT_NODE_SIZE`.
    pub fn new(node_size: u16) -> Result<Self, ArtifactError> {
        if node_size < 2 {
            return Err(ArtifactError::InvalidWriterState(
                "spatial index node_size must be >= 2",
            ));
        }
        Ok(Self {
            node_size,
            items: Vec::new(),
        })
    }

    /// caller-supplied `idx` is opaque to the codec; the same value is what
    /// each `query` returns. typical usage: feature index into the geometry
    /// payload.
    pub fn add(&mut self, idx: u32, bbox: [f32; 4]) -> &mut Self {
        self.items.push((idx, bbox));
        self
    }

    pub fn finish(self) -> Result<Bytes, ArtifactError> {
        let Self { node_size, items } = self;
        let n = items.len();
        let n_u32: u32 = n
            .try_into()
            .map_err(|_| ArtifactError::Malformed("spatial index: too many items"))?;

        // empty index: single sentinel level offset, no nodes.
        if n == 0 {
            let mut out = Vec::with_capacity(HEADER_LEN + 4);
            write_header(
                &mut out,
                node_size,
                0,
                0,
                0,
                [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY],
            );
            out.extend_from_slice(&0u32.to_le_bytes());
            return Ok(Bytes::from(out));
        }

        // reject non-finite item bboxes up front so hilbert + min/max stay sane.
        for (_, b) in &items {
            if !b[0].is_finite() || !b[1].is_finite() || !b[2].is_finite() || !b[3].is_finite() {
                return Err(ArtifactError::Malformed("spatial index: non-finite bbox"));
            }
        }

        // global extent, precise enough for hilbert quantisation.
        let mut g = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        for (_, b) in &items {
            if b[0] < g[0] {
                g[0] = b[0];
            }
            if b[1] < g[1] {
                g[1] = b[1];
            }
            if b[2] > g[2] {
                g[2] = b[2];
            }
            if b[3] > g[3] {
                g[3] = b[3];
            }
        }

        // hilbert key per item; sort by it.
        let width = f64::from(g[2]) - f64::from(g[0]);
        let height = f64::from(g[3]) - f64::from(g[1]);
        let scale = f64::from(HILBERT_GRID - 1);
        let mut keyed: Vec<(u32, u32, [f32; 4])> = Vec::with_capacity(n);
        for &(orig_idx, b) in &items {
            let cx = (f64::from(b[0]) + f64::from(b[2])) * 0.5;
            let cy = (f64::from(b[1]) + f64::from(b[3])) * 0.5;
            let hx = if width > 0.0 {
                (((cx - f64::from(g[0])) / width) * scale).clamp(0.0, scale) as u32
            } else {
                0
            };
            let hy = if height > 0.0 {
                (((cy - f64::from(g[1])) / height) * scale).clamp(0.0, scale) as u32
            } else {
                0
            };
            keyed.push((hilbert_xy_to_index(hx, hy), orig_idx, b));
        }
        keyed.sort_by_key(|&(k, _, _)| k);

        // bottom-up pack. levels[0] = leaves, levels[L-1] = root.
        let node_size_usize = node_size as usize;
        let mut cur: Vec<Node> = keyed
            .into_iter()
            .map(|(_, idx, bbox)| Node { bbox, child: idx })
            .collect();

        let mut prev_byte_start: u32 = 0;
        let mut byte_off: u32 = u32_from_usize(cur.len() * NODE_LEN)?;
        let mut level_byte_starts: Vec<u32> = vec![0];
        let mut levels: Vec<Vec<Node>> = Vec::new();

        while cur.len() > 1 {
            let prev_count = cur.len();
            let parents_count = prev_count.div_ceil(node_size_usize);
            let mut parents: Vec<Node> = Vec::with_capacity(parents_count);
            for p in 0..parents_count {
                let first = p * node_size_usize;
                let last = (first + node_size_usize).min(prev_count);
                let mut pbb = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
                for c in &cur[first..last] {
                    if c.bbox[0] < pbb[0] {
                        pbb[0] = c.bbox[0];
                    }
                    if c.bbox[1] < pbb[1] {
                        pbb[1] = c.bbox[1];
                    }
                    if c.bbox[2] > pbb[2] {
                        pbb[2] = c.bbox[2];
                    }
                    if c.bbox[3] > pbb[3] {
                        pbb[3] = c.bbox[3];
                    }
                }
                let child_byte_off = prev_byte_start
                    .checked_add(u32_from_usize(first * NODE_LEN)?)
                    .ok_or(ArtifactError::Malformed("spatial index: child offset overflow"))?;
                parents.push(Node {
                    bbox: pbb,
                    child: child_byte_off,
                });
            }
            level_byte_starts.push(byte_off);
            prev_byte_start = byte_off;
            byte_off = byte_off
                .checked_add(u32_from_usize(parents_count * NODE_LEN)?)
                .ok_or(ArtifactError::Malformed("spatial index: byte offset overflow"))?;
            levels.push(std::mem::replace(&mut cur, parents));
        }
        levels.push(cur);
        level_byte_starts.push(byte_off);

        let num_levels: u32 = u32_from_usize(levels.len())?;
        let total_nodes: usize = levels.iter().map(Vec::len).sum();
        let total_nodes_u32: u32 = u32_from_usize(total_nodes)?;

        let mut out = Vec::with_capacity(HEADER_LEN + level_byte_starts.len() * 4 + total_nodes * NODE_LEN);
        write_header(&mut out, node_size, n_u32, total_nodes_u32, num_levels, g);
        for &v in &level_byte_starts {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for level in &levels {
            for n in level {
                for v in n.bbox {
                    out.extend_from_slice(&v.to_le_bytes());
                }
                out.extend_from_slice(&n.child.to_le_bytes());
            }
        }

        Ok(Bytes::from(out))
    }
}

fn write_header(out: &mut Vec<u8>, node_size: u16, num_items: u32, num_nodes: u32, num_levels: u32, bbox: [f32; 4]) {
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.push(0);
    out.extend_from_slice(&node_size.to_le_bytes());
    out.extend_from_slice(&num_items.to_le_bytes());
    out.extend_from_slice(&num_nodes.to_le_bytes());
    out.extend_from_slice(&num_levels.to_le_bytes());
    for v in bbox {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn u32_from_usize(v: usize) -> Result<u32, ArtifactError> {
    v.try_into()
        .map_err(|_| ArtifactError::Malformed("spatial index: size exceeds u32"))
}

/// hilbert key over a 16-bit grid (flatbush convention). bit-twiddled
/// implementation of the d2xy inverse; safe over u32 with all wrapping ops.
fn hilbert_xy_to_index(x: u32, y: u32) -> u32 {
    let mut a = x ^ y;
    let mut b = 0xFFFF ^ a;
    let mut c = 0xFFFF ^ (x | y);
    let mut d = x & (y ^ 0xFFFF);

    let mut na = a | (b >> 1);
    let mut nb = (a >> 1) ^ a;
    let mut nc = ((c >> 1) ^ (b & (d >> 1))) ^ c;
    let mut nd = ((a & (c >> 1)) ^ (d >> 1)) ^ d;

    a = na;
    b = nb;
    c = nc;
    d = nd;
    na = (a & (a >> 2)) ^ (b & (b >> 2));
    nb = (a & (b >> 2)) ^ (b & ((a ^ b) >> 2));
    nc ^= (a & (c >> 2)) ^ (b & (d >> 2));
    nd ^= (b & (c >> 2)) ^ ((a ^ b) & (d >> 2));

    a = na;
    b = nb;
    c = nc;
    d = nd;
    na = (a & (a >> 4)) ^ (b & (b >> 4));
    nb = (a & (b >> 4)) ^ (b & ((a ^ b) >> 4));
    nc ^= (a & (c >> 4)) ^ (b & (d >> 4));
    nd ^= (b & (c >> 4)) ^ ((a ^ b) & (d >> 4));

    a = na;
    b = nb;
    c = nc;
    d = nd;
    nc ^= (a & (c >> 8)) ^ (b & (d >> 8));
    nd ^= (b & (c >> 8)) ^ ((a ^ b) & (d >> 8));

    a = nc ^ (nc >> 1);
    b = nd ^ (nd >> 1);

    let mut i0 = x ^ y;
    let mut i1 = b | (0xFFFF ^ (i0 | a));

    i0 = (i0 | (i0 << 8)) & 0x00FF_00FF;
    i0 = (i0 | (i0 << 4)) & 0x0F0F_0F0F;
    i0 = (i0 | (i0 << 2)) & 0x3333_3333;
    i0 = (i0 | (i0 << 1)) & 0x5555_5555;

    i1 = (i1 | (i1 << 8)) & 0x00FF_00FF;
    i1 = (i1 | (i1 << 4)) & 0x0F0F_0F0F;
    i1 = (i1 | (i1 << 2)) & 0x3333_3333;
    i1 = (i1 | (i1 << 1)) & 0x5555_5555;

    (i1 << 1) | i0
}
