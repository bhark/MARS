//! Protocol -> port translation. Turns parsed `GetFeatureParams` into a
//! `FeatureQuery` ready for the `FeatureSource` adapter, after applying
//! per-layer gating, max-feature caps, and attribute-projection validation.

mod get_feature;

pub use get_feature::{ResolvedGetFeature, ResolvedLayerQuery, resolve_get_feature};

#[cfg(test)]
mod tests;
