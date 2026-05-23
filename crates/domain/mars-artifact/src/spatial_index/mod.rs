//! packed hilbert r-tree. flatbush-style mmap-friendly layout.
//!
//! reference algorithm from flatbush (vladimir agafonkin, isc license).
//! all parsing avoids `unsafe` and uses `from_le_bytes` over byte slices.
//! the section payload (lives at `SectionKind::SpatialIndex`) is:
//!
//! ```text
//! +------------------------------------+   header (36 bytes)
//! | magic [4]u8  = b"SPIX"             |
//! | version u8   = 1                   |
//! | flags u8     = 0 (reserved)        |
//! | node_size u16                      |
//! | num_items u32                      |
//! | num_nodes u32                      |
//! | num_levels u32                     |
//! | bbox [4]f32                        |
//! +------------------------------------+
//! | level_offsets [num_levels + 1]u32  |   byte offsets within the nodes
//! |                                    |   region; trailing sentinel = end
//! +------------------------------------+
//! | nodes (level 0 = leaves first,     |
//! |        then level 1, ... root)     |
//! |   per node: bbox [4]f32 (16 B)     |
//! |             child u32  (4 B)       |   leaf:    caller-supplied index
//! |                                    |   internal byte offset of first
//! |                                    |   child within nodes region
//! +------------------------------------+
//! ```

mod builder;
mod reader;

pub use builder::SpatialIndexBuilder;
pub use reader::SpatialIndex;

/// default node size (children per node). flatbush default; per-binding
/// configurable per binding.
pub const DEFAULT_NODE_SIZE: u16 = 16;

const MAGIC: &[u8; 4] = b"SPIX";
const VERSION: u8 = 1;
const HEADER_LEN: usize = 36;
const NODE_LEN: usize = 20;

#[derive(Debug, Clone, Copy)]
struct Node {
    bbox: [f32; 4],
    child: u32,
}
