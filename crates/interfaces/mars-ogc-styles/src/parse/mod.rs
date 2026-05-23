//! OGC API - Styles request parsing. Style id arrives as a single path
//! segment; an optional `?f=` selects the alternate encoding (today only
//! the native `application/vnd.mars.style+json` is shipped).

pub mod get_style;

pub use get_style::parse_get_style_path;

#[cfg(test)]
mod tests;
