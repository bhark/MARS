//! Feature-encoding re-exports. The GeoJSON and GML 3.2 writers live in the
//! shared `mars-feature-encode` crate; this module forwards them under
//! `mars_ogc_features::encode::*` for symmetry with the rest of the protocol
//! crates.

pub use mars_feature_encode::EncodeError;

pub mod geojson {
    //! GeoJSON FeatureCollection / Feature writer (re-export).
    pub use mars_feature_encode::geojson::{write_feature, write_feature_collection_geojson};
}

pub mod gml32 {
    //! GML 3.2 FeatureCollection writer (re-export).
    pub use mars_feature_encode::gml32::{write_feature, write_feature_collection_gml32};
}
