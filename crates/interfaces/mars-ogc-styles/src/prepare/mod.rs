//! Request-side prepare layer. Lowers `ParsedGetStyle` from the parser into
//! a `ResolvedGetStyle` carrying the StyleEntry and the reverse-index of
//! layers using it. Every default applied, every semantic check made exactly
//! once.

pub mod get_style;

pub use get_style::{ResolvedGetStyle, resolve_get_style};

/// Option-heavy GetStyle shape produced by the parser. The resolver applies
/// allowlist / lookup / encoding checks against `Config` + `OgcStylesConfig`
/// and emits the validated `ResolvedGetStyle`.
#[derive(Debug, Clone)]
pub struct ParsedGetStyle {
    pub style_id: String,
    /// `None` means the caller did not specify `f=`; the resolver applies
    /// the native encoding.
    pub encoding: Option<String>,
}

#[cfg(test)]
mod tests;
