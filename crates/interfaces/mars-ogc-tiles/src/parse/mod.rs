//! OGC API - Tiles request parsing. Only the resource-path GetTile form is
//! supported - there is no KVP fallback.

mod get_tile;

pub use get_tile::parse_get_tile_path;

#[cfg(test)]
mod tests;
