//! OGC API - Features request parsing. Resource-path forms only; the spec
//! does not define a KVP entry point.

mod path;
mod query;

pub use path::{ParsedItemPath, ParsedItemsPath, parse_feature_id, parse_item_path, parse_items_path};
pub use query::{
    FeaturesOutputFormat, ParsedBbox, ParsedDatetime, ParsedFilterLang, ParsedItemsQuery, ParsedSortDirective,
    parse_items_query,
};

#[cfg(test)]
mod tests;
