//! integration tests against an installed `cue` binary. requires `cue` on
//! `PATH`; tests are skipped (with a warning printed) if it isn't there, so
//! the suite stays green on dev machines that haven't installed it yet.
//!
//! the four cases mirror Phase A of the encapsulated-creek plan:
//!   1. single-file CUE -> JSON
//!   2. multi-file module with cross-file unification
//!   3. cross-package import with `cue.mod/module.cue`
//!   4. error position fidelity

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use mars_config_cue::{ConfigCueError, CueEntry, evaluate};

fn cue_available() -> bool {
    std::process::Command::new("cue").arg("version").output().is_ok()
}

fn skip_if_no_cue() -> bool {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return true;
    }
    false
}

#[test]
fn single_file_inline_bytes() {
    if skip_if_no_cue() {
        return;
    }

    let entry = CueEntry::InlineBytes {
        name: "service.cue".into(),
        source: "package x\nconfig: { name: \"foo\", n: 42 }\n".into(),
    };

    let value = evaluate(entry).expect("evaluate ok");
    let cfg = value.get("config").expect("config key");
    assert_eq!(cfg.get("name").and_then(|v| v.as_str()), Some("foo"));
    assert_eq!(cfg.get("n").and_then(|v| v.as_i64()), Some(42));
}

#[test]
fn multi_file_unification_within_package() {
    if skip_if_no_cue() {
        return;
    }

    let mut files = BTreeMap::new();
    files.insert(
        "tokens.cue".into(),
        "package svc\n#Tokens: { palette: { water: string } }\n".into(),
    );
    files.insert(
        "service.cue".into(),
        "package svc\nconfig: #Tokens & { palette: { water: \"#dcf0ff\" } }\n".into(),
    );

    let entry = CueEntry::MultiFile {
        files,
        entry: "config".into(),
    };

    let value = evaluate(entry).expect("evaluate ok");
    let water = value
        .get("palette")
        .and_then(|p| p.get("water"))
        .and_then(|w| w.as_str());
    assert_eq!(water, Some("#dcf0ff"));
}

#[test]
fn cross_package_import() {
    if skip_if_no_cue() {
        return;
    }

    let mut files = BTreeMap::new();
    files.insert(
        "cue.mod/module.cue".into(),
        "module: \"example.com/mod\"\nlanguage: version: \"v0.10.0\"\n".into(),
    );
    files.insert(
        "mylib/tokens.cue".into(),
        "package mylib\n#road_primary: { stroke_width: float, stroke_color: string }\n".into(),
    );
    files.insert(
        "service.cue".into(),
        concat!(
            "package svc\n",
            "import \"example.com/mod/mylib\"\n",
            "config: mylib.#road_primary & { stroke_width: 2.0, stroke_color: \"#ff0000\" }\n",
        )
        .into(),
    );

    let entry = CueEntry::MultiFile {
        files,
        entry: "config".into(),
    };

    let value = evaluate(entry).expect("evaluate ok");
    assert_eq!(value.get("stroke_width").and_then(|v| v.as_f64()), Some(2.0));
    assert_eq!(value.get("stroke_color").and_then(|v| v.as_str()), Some("#ff0000"));
}

#[test]
fn error_position_fidelity() {
    if skip_if_no_cue() {
        return;
    }

    let entry = CueEntry::InlineBytes {
        name: "service.cue".into(),
        source: "package x\nconfig: undefined_name\n".into(),
    };

    let err = evaluate(entry).expect_err("undefined reference must fail");
    let diagnostics = match err {
        ConfigCueError::Eval { diagnostics } => diagnostics,
        other => panic!("expected Eval diagnostics, got {other:?}"),
    };

    assert!(!diagnostics.is_empty(), "expected at least one diagnostic");
    let with_pos = diagnostics
        .iter()
        .find(|d| d.position.is_some())
        .expect("at least one diagnostic must carry a position");
    let pos = with_pos.position.as_ref().unwrap();
    assert!(!pos.file.is_empty(), "file path populated");
    assert!(pos.line > 0, "line is one-based");
    assert!(pos.column > 0, "column is one-based");
}
