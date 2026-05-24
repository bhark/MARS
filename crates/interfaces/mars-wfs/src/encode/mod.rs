//! Feature-encoding re-exports from the shared `mars-feature-encode` crate.
//!
//! The GeoJSON + GML 3.2 writers themselves live in `mars-feature-encode` so
//! that both WFS and OGC API Features can consume one implementation. This
//! module keeps the historical `mars_wfs::encode::{geojson, gml32}` import
//! path intact for existing call sites; new code should depend on
//! `mars-feature-encode` directly.

pub use mars_feature_encode::EncodeError;

pub mod geojson {
    //! GeoJSON FeatureCollection / Feature writer (re-export).
    pub use mars_feature_encode::geojson::{write_feature, write_feature_collection_geojson};
}

pub mod gml32 {
    //! GML 3.2 FeatureCollection writer (re-export).
    pub use mars_feature_encode::gml32::{write_feature, write_feature_collection_gml32};
}
