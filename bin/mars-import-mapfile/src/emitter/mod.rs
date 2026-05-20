//! mapfile-to-CUE emitter.
//!
//! - `skeleton`: the IR the translator writes and `render` walks
//! - `style_model`: wire-shaped mirrors of `mars_style` enums used by the IR
//! - `bands`: derived view computed by `render`
//! - `cue_text`: low-level json-value -> cue text walker
//! - `render`: skeleton -> `RenderDefinition` -> CUE orchestrator

mod bands;
mod cue_text;
mod render;
mod skeleton;
mod style_model;

pub(crate) use render::{SourceIds, render};

pub(crate) use bands::default_bands;

pub(crate) use skeleton::{
    BindingSource, ClassSkeleton, ClassStyleAttach, IncludeItemsSkeleton, LabelSkeleton, LayerAttributionSkeleton,
    LayerGatingSkeleton, LayerOwsSkeleton, LayerSkeleton, LayerWmsSkeleton, OutputFormat, ServiceMetaSkeleton,
    Skeleton, SourceSkeleton, VectorFileBinding,
};

pub(crate) use style_model::{
    EmitFill, EmitLinePlacement, EmitMarker, EmitNumeric, EmitStrokeGap, MarkerKind, StyleDef, SymbolDef,
};

/// slugify a name for cue identifiers: lowercase, non-alnum -> '_'.
pub(crate) fn slugify(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect()
}

/// derive a cue package name from `s`, defaulting to `service` when the
/// slugified form is empty or begins with a digit (cue package identifiers
/// must match `[A-Za-z_][A-Za-z0-9_]*`).
pub(crate) fn package_name_from(s: &str) -> String {
    let slug = slugify(s);
    match slug.chars().next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => slug,
        _ => "service".to_string(),
    }
}
