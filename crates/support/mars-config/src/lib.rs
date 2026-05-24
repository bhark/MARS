//! MARS service configuration.
//!
//! Owns the wire-format model, `${ENV:-default}` substitution and post-parse
//! validation. Filesystem and env access are why this lives in `support/`
//! rather than `domain/` - the model itself is data, but the loader is I/O.
//!
//! [`load_json`] is the on-disk entry point: read JSON -> deserialise to
//! `serde_json::Value` -> walk-substitute env tokens on string scalars ->
//! deserialise to [`Config`]. The operator emits JSON downstream of its CUE
//! evaluation, so JSON-side substitution keeps env handling on the pod
//! boundary where it belongs. CUE module dirs are dispatched at the bin
//! layer via `mars-config-cue`.
//!
//! [`validate()`] then performs cross-cutting checks that exceed serde's reach:
//! style refs resolve, source bindings reference known scale bands, and
//! every class `when:` string parses via [`mars_expr::parse`].

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

pub mod cgroup;
mod env_subst_json;
pub mod model;
pub mod units;

pub use model::*;
// re-export style value types operators reach for through mars-config so
// downstream crates (mars-compiler, bin/mars) need not depend on mars-style
// just to name a `Layer.label_survival` value.
pub use mars_style::{LabelStyle, LabelSurvival, Placement, PolygonStrategy};
// re-export mars-types' CrsCode so downstream crates (operator, runtime
// boot) can name reprojection allowlist entries without taking a direct
// mars-types dep.
pub use mars_types::CrsCode;

mars_types::impl_string_newtype!(
    /// Scale-band identifier used in binding configuration. Binding configs
    /// name a `ScaleBand` to declare which decimation level applies for which
    /// scale window. WMTS TMS uses its own `mars_grid::BandName` instead.
    pub ScaleBand
);

mars_types::impl_string_newtype!(
    /// Stable identifier for a configured source. Each entry in `Config.sources`
    /// carries a unique `id`; per-layer bindings reference it to route to the
    /// right backend.
    pub SourceId
);

/// Errors emitted by the configuration loader and validator.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// Filesystem error (read, canonicalize).
    #[error("io error: {context}")]
    Io {
        /// what operation failed.
        context: String,
        /// underlying std::io error.
        #[source]
        source: std::io::Error,
    },
    /// JSON parse error.
    #[error("json parse error in {path}")]
    ParseJson {
        /// file being parsed.
        path: String,
        /// underlying serde_json error.
        #[source]
        source: serde_json::Error,
    },
    /// Required env var was unset and had no default.
    #[error("env var not set and no default: {0}")]
    EnvMissing(String),
    /// Post-parse validation failure.
    #[error("validation: {0}")]
    Invalid(String),
    /// CUE evaluation failure surfaced by `mars-config-cue`. The variant carries
    /// a string so this crate does not have to depend on the CUE adapter; the
    /// caller (bin-shared) folds the adapter error into a formatted message.
    #[error("cue evaluation failed for {path}: {message}")]
    CueEval {
        /// source path the operator pointed at.
        path: String,
        /// formatted adapter-side diagnostics.
        message: String,
    },
    /// PROJ introspection failed; cannot determine whether a CRS is metric.
    /// Distinct from [`ConfigError::Invalid`] so operators can tell a "wrong
    /// CRS" mistake apart from a broken PROJ install / missing proj.db.
    #[error("proj unavailable for CRS {code:?}")]
    ProjUnavailable {
        /// CRS that PROJ failed to introspect.
        code: String,
        /// underlying mars-proj error.
        #[source]
        source: mars_proj::ProjError,
    },
}

/// Load a JSON configuration document from `path`. Read -> parse to
/// `serde_json::Value` -> env-substitute string scalars in place ->
/// deserialise into [`Config`].
pub fn load_json(path: impl AsRef<Path>) -> Result<Config, ConfigError> {
    let path = path.as_ref();
    let raw = std::fs::read_to_string(path).map_err(|e| ConfigError::Io {
        context: format!("read {}", path.display()),
        source: e,
    })?;
    let value: serde_json::Value = serde_json::from_str(&raw).map_err(|e| ConfigError::ParseJson {
        path: path.display().to_string(),
        source: e,
    })?;
    from_json_value_with_path(value, &path.display().to_string())
}

/// Deserialise [`Config`] from an in-memory `serde_json::Value`, walking the
/// tree to substitute `${VAR}` / `${VAR:-default}` tokens on string scalars
/// before deserialisation. The operator path feeds this with the JSON it
/// received from the CUE evaluator.
pub fn from_json_value(value: serde_json::Value) -> Result<Config, ConfigError> {
    from_json_value_with_path(value, "<value>")
}

fn from_json_value_with_path(mut value: serde_json::Value, path: &str) -> Result<Config, ConfigError> {
    env_subst_json::substitute_value(&mut value)?;
    serde_json::from_value(value).map_err(|e| ConfigError::ParseJson {
        path: path.to_string(),
        source: e,
    })
}

mod validate;

pub use validate::validate;

/// Helper exposing the config-file directory so includes resolve relative to it.
#[must_use]
pub fn config_dir(path: &Path) -> PathBuf {
    path.parent().map(PathBuf::from).unwrap_or_default()
}
