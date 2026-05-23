//! OWS Common substrate for OGC interface adapters (WMS, WMTS, future
//! WFS/WCS). Carries the protocol-agnostic machinery the interface crates
//! were copying instead of sharing: KVP parsing (case-insensitive keys,
//! percent-decoding, optional-typed accessors), an [`OwsParseError`] trait
//! the per-interface error types implement to slot into shared helpers,
//! and (in later modules) XML emit primitives and format negotiation.

#![forbid(unsafe_code)]

pub mod dimension;
pub mod formats;
pub mod parse;
pub mod public_url;
pub mod tile_math;
pub mod viewport;
pub mod xml;

pub use formats::{configured_formats, inject_default_format, negotiate_default_format};
pub use parse::{Kvp, OwsParseError, nonempty, parse_kvp, parse_optional_u32, pct_decode, require};
pub use public_url::PublicUrl;
pub use viewport::{parse_bbox_4tuple, parse_bgcolor_hex, parse_dimension, parse_transparent_bool};
pub use xml::{text_element, xml_err};
