//! Errors produced by feature-source adapters.

/// Errors produced by `FeatureSource` adapters. Mirrors the variant shape of
/// `mars_source::SourceError` so callers can plumb both ports through the
/// same upstream error handling without bespoke conversions.
#[derive(Debug, thiserror::Error)]
pub enum FeatureError {
    /// The adapter does not implement this method yet. Used by stubs and
    /// adapters that gate the feature surface behind a feature flag.
    #[error("not implemented: {what}")]
    NotImplemented {
        /// Human-readable name of the unimplemented operation.
        what: &'static str,
    },
    /// Connectivity, transport, or driver error. `what` is a stable short
    /// label callers can match on; `source` carries the original adapter
    /// error chain so `anyhow`'s `{:#}` walks the backend cause without
    /// forcing a port-level dependency on a specific driver.
    #[error("backend: {what}")]
    Backend {
        /// Stable short label for what was being attempted.
        what: &'static str,
        /// Original error chain.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync + 'static>,
    },
    /// Invalid binding configuration (mirrors the matching `SourceError`
    /// variant; surfaced separately so the request path can map it to a
    /// 400-class response without crossing port boundaries).
    #[error("invalid binding: {0}")]
    InvalidBinding(String),
    /// The request asked for an output CRS the adapter cannot honour. The
    /// adapter is expected to pass geometries through without reprojection;
    /// callers reproject via `mars-proj`. Surfaced here when the adapter
    /// nevertheless detects an unsupported native CRS up front.
    #[error("unsupported crs: {crs}")]
    UnsupportedCrs {
        /// Authority code that was rejected.
        crs: String,
    },
    /// A filter expression referenced an identifier outside the binding's
    /// allowlist (`binding.attributes ∪ {binding.id_field}`). Mirrors the
    /// `SourceError::UnknownIdent` invariant: filter lowering refuses to
    /// inject unknown identifiers into the backend query.
    #[error("unknown identifier: {name}")]
    UnknownIdent {
        /// Identifier that was not present in the allowlist.
        name: String,
    },
    /// The request asked for more rows than the adapter (or its policy)
    /// will return in a single page. Carries the requested and effective
    /// caps so the request path can shape an informative error.
    #[error("limit {requested} exceeds adapter cap {cap}")]
    LimitTooLarge {
        /// Limit the caller requested.
        requested: u32,
        /// Cap the adapter (or its config) imposes.
        cap: u32,
    },
}

/// String-only error usable as a `Backend.source` chain when the originating
/// site has no real `Error` to wrap. Kept private; callers go through
/// [`FeatureError::backend_msg`].
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct BackendMessage(String);

impl FeatureError {
    /// Build a `Backend` error wrapping an existing error chain. `what` is a
    /// stable short label for the operation; `source` carries the original
    /// driver / adapter error so the chain survives.
    pub fn backend(what: &'static str, source: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self::Backend {
            what,
            source: Box::new(source),
        }
    }

    /// Build a `Backend` error from a static label and a free-form message
    /// for sites that have no inner error to wrap.
    pub fn backend_msg(what: &'static str, msg: impl Into<String>) -> Self {
        Self::Backend {
            what,
            source: Box::new(BackendMessage(msg.into())),
        }
    }
}
