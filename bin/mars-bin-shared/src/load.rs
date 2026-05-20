//! Pod-side and bin-side entry for reading a `Config` off disk.
//!
//! Routes by path shape:
//! - directory or `.cue` extension -> evaluate via `mars-config-cue`, extract
//!   the top-level `config:` field, deserialise via `from_json_value`.
//! - `.json` -> `mars_config::load_json`.
//! - `.yaml` / `.yml` -> `mars_config::load` (legacy; kept alive during
//!   the CUE migration).
//!
//! Each branch parses + env-substitutes only. The caller still runs
//! `mars_config::validate` for cross-cutting checks. Keeping validation out
//! of this helper preserves the "parse here, validate at the call site"
//! contract used by every existing caller.

use std::path::Path;

use mars_config::{Config, ConfigError};
use mars_config_cue::{ConfigCueError, CueEntry};

/// Read and deserialise a [`Config`] from `path`, dispatching by file shape.
/// Does not run cross-cutting validation - callers must invoke
/// [`mars_config::validate`] after.
pub fn load_config_from_disk(path: &Path) -> Result<Config, ConfigError> {
    match classify(path)? {
        Kind::Cue => load_cue(path),
        Kind::Json => mars_config::load_json(path),
        Kind::Yaml => mars_config::load(path),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Cue,
    Json,
    Yaml,
}

fn classify(path: &Path) -> Result<Kind, ConfigError> {
    if path.is_dir() {
        return Ok(Kind::Cue);
    }
    match path.extension().and_then(|e| e.to_str()) {
        Some("cue") => Ok(Kind::Cue),
        Some("json") => Ok(Kind::Json),
        Some("yaml" | "yml") => Ok(Kind::Yaml),
        _ => Err(ConfigError::Invalid(format!(
            "unsupported config format: {} (expected .yaml, .yml, .json, .cue, or a module directory)",
            path.display()
        ))),
    }
}

fn load_cue(path: &Path) -> Result<Config, ConfigError> {
    let entry = if path.is_dir() {
        CueEntry::ModuleDir(path.to_path_buf())
    } else {
        CueEntry::File(path.to_path_buf())
    };
    let value = mars_config_cue::evaluate(entry).map_err(|e| cue_error(e, path))?;
    let config_value = value.get("config").cloned().ok_or_else(|| {
        ConfigError::Invalid(format!(
            "{}: CUE evaluation produced no top-level `config:` field",
            path.display()
        ))
    })?;
    mars_config::from_json_value(config_value)
}

fn cue_error(err: ConfigCueError, path: &Path) -> ConfigError {
    ConfigError::CueEval {
        path: path.display().to_string(),
        message: format!("{err}"),
    }
}
