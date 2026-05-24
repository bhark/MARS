//! regen helper for the cli goldens.
//!
//! ignored by default; invoke explicitly when fixture semantics intentionally
//! change. mirrors the exact command advertised by `cli.rs` on assertion
//! failure:
//!
//! ```sh
//! cargo test -p mars-import-mapfile --test port_goldens \
//!     -- --ignored --nocapture port_goldens
//! ```
//!
//! globs `tests/fixtures/*.map` so newly added fixtures get a golden on the
//! next regen with no second list to maintain. `strict.map` is intentionally
//! goldenless (cli.rs only asserts its non-zero exit) and is skipped.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;
use std::process::Command;

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_mars-import-mapfile"))
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

#[test]
#[ignore = "regen goldens; run explicitly when fixture semantics intentionally change"]
fn port_goldens() {
    let dir = fixture_dir();
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .expect("read fixture dir")
        .filter_map(Result::ok)
        .collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);

    let mut regenerated: Vec<String> = Vec::new();
    for entry in entries {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("map") {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("utf8 stem")
            .to_string();
        // strict.map has no golden by design; cli.rs only asserts non-zero exit.
        if stem == "strict" {
            continue;
        }

        let out = Command::new(bin_path()).arg(&path).output().expect("run binary");
        assert!(
            out.status.success(),
            "regen for {stem} failed; stderr={}",
            String::from_utf8_lossy(&out.stderr),
        );
        let cue = String::from_utf8(out.stdout).expect("utf8 stdout");
        let golden = dir.join(format!("{stem}.expected.cue"));
        std::fs::write(&golden, &cue).expect("write golden");
        regenerated.push(stem);
    }

    eprintln!("regenerated {} goldens:", regenerated.len());
    for stem in &regenerated {
        eprintln!("  {stem}");
    }
}
