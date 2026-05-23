//! Shared scaffolding for RFC 7807 `application/problem+json` type URIs across
//! the OGC API family error enums. The [`problem_type_uris!`] macro emits one
//! private const per (name, slug) pair plus a `type_uri` inherent method on
//! the error enum, eliminating the boilerplate that each interface crate would
//! otherwise repeat.
//!
//! URIs are stable identifiers operators can later 301 to their own docs site
//! without breaking clients that pinned the URI.

/// Generate per-variant `TYPE_URI_*` consts and an `impl <Enum> { fn type_uri }`
/// match for an OGC API error enum.
///
/// ```ignore
/// problem_type_uris! {
///     error_enum: OgcMapsError,
///     namespace: "ogc-maps",
///     base: "https://mars.example/errors",
///     arms {
///         TYPE_URI_MISSING_PARAM = "missing-param" => Self::MissingParam(_),
///         TYPE_URI_INVALID_PARAM = "invalid-param" => Self::InvalidParam { .. },
///         TYPE_URI_COLLECTION_NOT_FOUND = "collection-not-found"
///             => Self::CollectionNotFound(_) | Self::RasterOnly { .. },
///     }
/// }
/// ```
///
/// Each arm emits `const <NAME>: &str = "<base>/<namespace>/<slug>";` and a
/// corresponding match arm returning that const. Patterns may alternate with
/// `|` to map multiple variants to one URI.
#[macro_export]
macro_rules! problem_type_uris {
    (
        error_enum: $enum:ident,
        namespace: $ns:literal,
        base: $base:literal,
        arms {
            $( $name:ident = $slug:literal => $pat:pat ),+ $(,)?
        } $(,)?
    ) => {
        $(
            const $name: &str = concat!($base, "/", $ns, "/", $slug);
        )+

        impl $enum {
            /// Stable RFC 7807 `type` URI for this variant. Per-variant
            /// constants so clients can dispatch on URI rather than parsing
            /// `detail` text.
            #[must_use]
            pub fn type_uri(&self) -> &'static str {
                match self {
                    $( $pat => $name, )+
                }
            }
        }
    };
}
