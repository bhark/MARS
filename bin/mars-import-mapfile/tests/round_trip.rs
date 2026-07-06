//! every emitted golden passes the full `mars validate` gate: cue eval ->
//! compose with a synthetic deployment -> `mars_config::validate`.
//!
//! the importer emits the render half only, so the render-side `def.validate()`
//! cannot reach the config-level semantic checks `mars validate` runs (binding
//! source-shape / single-table refs, interface coherence). we pair the emitted
//! definition with a minimal deployment that declares one source per referenced
//! binding id and run the same validator the `mars validate` subcommand uses.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use mars_config::{
    ArtifactCache, ArtifactStore, Artifacts, BindingKind, Compiler, CrsCode, Deployment, Observability, PostgisBackend,
    Render, RenderDefinition, Reprojection, Source, SourceBackend, SourceId, VectorFileBackend, compose,
};
use mars_config_cue::{CueEntry, evaluate};

// metric crs, so validate_native_crs passes; TMS-crs coherence rides the allowlist below.
const SYNTH_NATIVE_CRS: &str = "EPSG:25832";

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn cue_available() -> bool {
    Command::new("cue").arg("version").output().is_ok()
}

/// Pair the render-only definition with the minimal deployment `mars validate`
/// needs to reach config-level checks: one source per referenced binding id
/// (backend matched to the binding kind), and a reprojection allowlist covering
/// every declared TMS crs so coherence passes without asserting a policy.
fn synthetic_deployment(def: &RenderDefinition) -> Deployment {
    let mut backends: BTreeMap<String, SourceBackend> = BTreeMap::new();
    for layer in &def.layers {
        for binding in &layer.sources {
            let backend = match binding.kind {
                BindingKind::PostgisTable { .. } | BindingKind::PostgisSql { .. } => {
                    SourceBackend::Postgis(PostgisBackend {
                        dsn: "postgres://mars-validate/db".to_string(),
                        ..Default::default()
                    })
                }
                BindingKind::Vectorfile { .. } => SourceBackend::VectorFile(VectorFileBackend {
                    cache_dir: "/tmp/mars-validate-cache".to_string(),
                    ..Default::default()
                }),
            };
            backends.entry(binding.source.as_str().to_string()).or_insert(backend);
        }
    }

    let sources = backends
        .into_iter()
        .map(|(id, backend)| Source {
            id: SourceId::new(id),
            native_crs: CrsCode::new(SYNTH_NATIVE_CRS),
            backend,
        })
        .collect();

    let allowlist = def.tile_matrix_sets.values().map(|tms| tms.crs.clone()).collect();

    Deployment {
        sources,
        artifacts: Artifacts {
            store: ArtifactStore {
                kind: "fs".to_string(),
                path: Some("/tmp/mars-validate-store".to_string()),
                ..Default::default()
            },
            cache: ArtifactCache {
                path: "/tmp/mars-validate-cache".to_string(),
                max_size: "1GiB".to_string(),
                trust_path_hash: true,
            },
        },
        observability: Observability::default(),
        render: Render::default(),
        compiler: Compiler::default(),
        reprojection: Reprojection { allowlist },
        tile_export: Vec::new(),
    }
}

#[test]
fn every_golden_passes_mars_validate() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }

    let dir = fixture_dir();
    let entries = std::fs::read_dir(&dir).expect("read fixture dir");

    let mut goldens: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".expected.cue"))
        })
        .collect();
    goldens.sort();

    assert!(!goldens.is_empty(), "no goldens found in {}", dir.display());

    let mut failures: Vec<String> = Vec::new();
    for path in &goldens {
        let value = match evaluate(CueEntry::File(path.clone())) {
            Err(e) => {
                failures.push(format!("eval  {}: {e}", path.display()));
                continue;
            }
            Ok(v) => v,
        };
        let render = match value {
            serde_json::Value::Object(mut map) => match map.remove("render") {
                Some(v) => v,
                None => {
                    failures.push(format!("shape {}: missing `render` key", path.display()));
                    continue;
                }
            },
            other => {
                failures.push(format!("shape {}: top is {other:?}", path.display()));
                continue;
            }
        };
        let def = match RenderDefinition::from_json_value(render) {
            Err(e) => {
                failures.push(format!("parse  {}: {e}", path.display()));
                continue;
            }
            Ok(def) => def,
        };
        let dep = synthetic_deployment(&def);
        let mut cfg = compose(def, dep);
        if let Err(e) = mars_config::validate(&mut cfg, &dir) {
            failures.push(format!("valid {}: {e}", path.display()));
        }
    }
    assert!(
        failures.is_empty(),
        "mars validate failures:\n  {}",
        failures.join("\n  ")
    );
}
