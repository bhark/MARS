//! OGC API - Maps request parsing. The collection (and optional style) come
//! from path captures; everything else comes from query KVP.

mod get_map;

pub use get_map::{ParsedGetMap, ParsedSubset, parse_collections_kvp, parse_get_map};

#[cfg(test)]
mod tests;
