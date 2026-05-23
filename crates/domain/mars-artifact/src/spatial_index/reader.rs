//! query-side handle over a built spatial index. zero-copy over the
//! section payload.

use bytes::Bytes;

use crate::ArtifactError;

use super::{HEADER_LEN, MAGIC, NODE_LEN, Node, VERSION};

#[derive(Debug, Clone)]
pub struct SpatialIndex {
    bytes: Bytes,
    node_size: u16,
    num_items: u32,
    num_levels: u32,
    bbox: [f32; 4],
    nodes_offset: usize,
    level_starts: Vec<u32>, // byte offsets within nodes region; len == num_levels + 1
}

impl SpatialIndex {
    pub fn open(bytes: Bytes) -> Result<Self, ArtifactError> {
        if bytes.len() < HEADER_LEN {
            return Err(ArtifactError::Truncated);
        }
        let h = &bytes[..HEADER_LEN];
        if &h[..4] != MAGIC {
            return Err(ArtifactError::Malformed("spatial index: bad magic"));
        }
        if h[4] != VERSION {
            return Err(ArtifactError::Malformed("spatial index: unsupported version"));
        }
        if h[5] != 0 {
            return Err(ArtifactError::Malformed("spatial index: nonzero flags"));
        }
        let node_size = u16::from_le_bytes([h[6], h[7]]);
        if node_size < 2 {
            return Err(ArtifactError::Malformed("spatial index: node_size < 2"));
        }
        let num_items = u32::from_le_bytes([h[8], h[9], h[10], h[11]]);
        let num_nodes = u32::from_le_bytes([h[12], h[13], h[14], h[15]]);
        let num_levels = u32::from_le_bytes([h[16], h[17], h[18], h[19]]);
        let bbox = [
            f32::from_le_bytes([h[20], h[21], h[22], h[23]]),
            f32::from_le_bytes([h[24], h[25], h[26], h[27]]),
            f32::from_le_bytes([h[28], h[29], h[30], h[31]]),
            f32::from_le_bytes([h[32], h[33], h[34], h[35]]),
        ];

        // empty: num_items == 0 implies num_nodes == 0, num_levels == 0,
        // exactly one sentinel level offset == 0.
        if num_items == 0 {
            if num_nodes != 0 || num_levels != 0 {
                return Err(ArtifactError::Malformed("spatial index: empty header inconsistent"));
            }
            let need = HEADER_LEN + 4;
            if bytes.len() < need {
                return Err(ArtifactError::Truncated);
            }
            let sentinel = u32::from_le_bytes([
                bytes[HEADER_LEN],
                bytes[HEADER_LEN + 1],
                bytes[HEADER_LEN + 2],
                bytes[HEADER_LEN + 3],
            ]);
            if sentinel != 0 {
                return Err(ArtifactError::Malformed("spatial index: empty sentinel nonzero"));
            }
            return Ok(Self {
                bytes,
                node_size,
                num_items: 0,
                num_levels: 0,
                bbox,
                nodes_offset: HEADER_LEN + 4,
                level_starts: vec![0],
            });
        }

        if num_levels == 0 {
            return Err(ArtifactError::Malformed("spatial index: zero levels with items"));
        }

        // level_offsets table: (num_levels + 1) u32 entries
        let levels_table_len = (num_levels as usize)
            .checked_add(1)
            .and_then(|v| v.checked_mul(4))
            .ok_or(ArtifactError::Malformed("spatial index: levels table overflow"))?;
        let table_off = HEADER_LEN;
        let nodes_offset = table_off
            .checked_add(levels_table_len)
            .ok_or(ArtifactError::Malformed("spatial index: nodes offset overflow"))?;
        if bytes.len() < nodes_offset {
            return Err(ArtifactError::Truncated);
        }

        let mut level_starts: Vec<u32> = Vec::with_capacity(num_levels as usize + 1);
        for i in 0..=num_levels as usize {
            let o = table_off + i * 4;
            level_starts.push(u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]));
        }

        // monotonic, first == 0, last == num_nodes * NODE_LEN.
        if level_starts[0] != 0 {
            return Err(ArtifactError::Malformed("spatial index: level_starts[0] != 0"));
        }
        let nodes_total_bytes = (num_nodes as u64).saturating_mul(NODE_LEN as u64);
        if u64::from(*level_starts.last().unwrap_or(&0)) != nodes_total_bytes {
            return Err(ArtifactError::Malformed("spatial index: level sentinel mismatch"));
        }
        for w in level_starts.windows(2) {
            if w[0] >= w[1] {
                return Err(ArtifactError::Malformed("spatial index: non-monotonic level_starts"));
            }
            // each level must contain a whole number of NODE_LEN-sized nodes.
            if (w[1] - w[0]) % (NODE_LEN as u32) != 0 {
                return Err(ArtifactError::Malformed("spatial index: level span not aligned"));
            }
        }
        // top level must have exactly one node (the root).
        let top_idx = num_levels as usize - 1;
        if level_starts[top_idx + 1] - level_starts[top_idx] != NODE_LEN as u32 {
            return Err(ArtifactError::Malformed("spatial index: top level not a single node"));
        }

        // total node-region bytes must fit in the buffer.
        let nodes_region_end = nodes_offset
            .checked_add(usize::try_from(nodes_total_bytes).map_err(|_| ArtifactError::Truncated)?)
            .ok_or(ArtifactError::Malformed("spatial index: nodes region overflow"))?;
        if bytes.len() < nodes_region_end {
            return Err(ArtifactError::Truncated);
        }

        Ok(Self {
            bytes,
            node_size,
            num_items,
            num_levels,
            bbox,
            nodes_offset,
            level_starts,
        })
    }

    #[must_use]
    pub fn len(&self) -> u32 {
        self.num_items
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.num_items == 0
    }

    #[must_use]
    pub fn node_size(&self) -> u16 {
        self.node_size
    }

    #[must_use]
    pub fn root_bbox(&self) -> [f32; 4] {
        self.bbox
    }

    /// returns indices of items whose stored bbox intersects `qbb`. allocates
    /// nothing beyond growing `out`.
    pub fn query(&self, qbb: [f32; 4], out: &mut Vec<u32>) {
        self.query_visit(qbb, |idx| out.push(idx));
    }

    /// visitor form. avoids the result-vec when the caller folds inline.
    pub fn query_visit(&self, qbb: [f32; 4], mut visit: impl FnMut(u32)) {
        if self.num_items == 0 {
            return;
        }
        let leaf_level_end = self.level_starts[1]; // first internal-level start, i.e. end of leaves
        let mut stack: Vec<u32> = Vec::with_capacity(32);
        // root is the last node; it sits at level_starts[num_levels - 1]
        let root_off = self.level_starts[self.num_levels as usize - 1];
        stack.push(root_off);

        while let Some(off) = stack.pop() {
            let node = self.read_node(off);
            if !bbox_intersects(node.bbox, qbb) {
                continue;
            }
            if off < leaf_level_end {
                visit(node.child);
                continue;
            }
            // internal node: descend. children sit contiguously at byte
            // offset `node.child` within nodes region; up to node_size of
            // them, capped by the next sibling group / level boundary.
            let max_children_bytes = u32::from(self.node_size) * (NODE_LEN as u32);
            let level_end = self.level_end_containing(node.child);
            let children_end = node.child.saturating_add(max_children_bytes).min(level_end);
            let mut c = node.child;
            while c < children_end {
                stack.push(c);
                c += NODE_LEN as u32;
            }
        }
    }

    fn read_node(&self, off: u32) -> Node {
        let abs = self.nodes_offset + off as usize;
        let s = &self.bytes[abs..abs + NODE_LEN];
        Node {
            bbox: [
                f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                f32::from_le_bytes([s[4], s[5], s[6], s[7]]),
                f32::from_le_bytes([s[8], s[9], s[10], s[11]]),
                f32::from_le_bytes([s[12], s[13], s[14], s[15]]),
            ],
            child: u32::from_le_bytes([s[16], s[17], s[18], s[19]]),
        }
    }

    /// returns the `level_starts[i+1]` boundary for the level that contains
    /// the byte offset `off`. used to cap how far children may extend.
    fn level_end_containing(&self, off: u32) -> u32 {
        // level_starts are strictly monotonic. find the first start that is
        // strictly > off; its index is `level + 1`.
        let mut lo = 0usize;
        let mut hi = self.level_starts.len();
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if self.level_starts[mid] <= off {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        // off is in [level_starts[lo], level_starts[lo + 1]); end is
        // level_starts[lo + 1]. saturate at the last entry for malformed
        // descent (defensive - open() already validated bounds).
        *self.level_starts.get(lo + 1).unwrap_or(&self.level_starts[lo])
    }
}

#[inline]
fn bbox_intersects(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] <= b[2] && a[1] <= b[3] && a[2] >= b[0] && a[3] >= b[1]
}
