//! Composition helpers shared by the `mars` and `mars-compile` bin crates.
//!
//! Both bins are composition roots that wire concrete adapters from parsed
//! configuration. The wiring is identical; this crate keeps it in one place
//! so the two bins cannot drift.
//!
//! Lives under `bin/` because it names concrete adapter types
//! (`PgSource`, `FsStore`, `S3Store`, ...) which the hexagonal-architecture
//! rules forbid in `crates/`.

#![forbid(unsafe_code)]

mod feeds;
mod fonts;
mod load;
mod sources;
mod stores;
mod stylesheet;

pub use feeds::{FeatureHandles, build_feature_handles};
pub use fonts::load_fonts;
pub use load::load_config_from_disk;
pub use sources::{build_pg_source, build_sources, unique_postgis_source};
pub use stores::{build_store_and_publisher, build_tile_sink};
pub use stylesheet::build_stylesheet;
