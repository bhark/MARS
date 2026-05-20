//! emit json-schema for the wire-format DTOs reachable from `mars-config`.
//!
//! consumed by `scripts/check-cue-schema.sh` (Phase A.4) to keep the
//! hand-curated `cue/mars-schema/` package in lockstep with the Rust types.
//! writes one file per top-level DTO to `target/schema/` (overridable via
//! `MARS_SCHEMA_OUT_DIR`).

use std::{fs, path::Path, path::PathBuf};

use mars_config::{Config, Deployment, RenderDefinition};
use schemars::{Schema, schema_for};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out_dir = std::env::var("MARS_SCHEMA_OUT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("target/schema"));
    fs::create_dir_all(&out_dir)?;

    write_schema(&out_dir, "config.json", schema_for!(Config))?;
    write_schema(&out_dir, "render_definition.json", schema_for!(RenderDefinition))?;
    write_schema(&out_dir, "deployment.json", schema_for!(Deployment))?;

    Ok(())
}

fn write_schema(dir: &Path, name: &str, schema: Schema) -> Result<(), Box<dyn std::error::Error>> {
    let path = dir.join(name);
    // schemars 1.x emits fields in declaration order; serde_json preserves
    // map order on serialize. no extra sort: keeping the rust order keeps the
    // diff readable.
    let mut json = serde_json::to_string_pretty(&schema)?;
    json.push('\n');
    fs::write(path, json)?;
    Ok(())
}
