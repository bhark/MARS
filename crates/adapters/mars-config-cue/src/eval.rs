use std::path::Path;
use std::process::{Command, Output};

use serde::de::DeserializeOwned;

use crate::diagnostics::parse_stderr;
use crate::entry::CueEntry;
use crate::error::{ConfigCueError, CueDiagnostic};
use crate::staging::{stage_files, stage_inline};

const CUE_BIN: &str = "cue";

/// Evaluate a [`CueEntry`] and return the JSON-shaped result.
///
/// Shells out to `cue export --out json`. The crate makes no attempt to
/// recover from a missing `cue` binary; callers must ensure it is on `PATH`.
pub fn evaluate(entry: CueEntry) -> Result<serde_json::Value, ConfigCueError> {
    match entry {
        CueEntry::File(path) => evaluate_file(&path),
        CueEntry::ModuleDir(path) => evaluate_module_dir(&path, None),
        CueEntry::InlineBytes { name, source } => {
            let staged = stage_inline(&name, &source)?;
            evaluate_module_dir(staged.dir(), None)
        }
        CueEntry::MultiFile { files, entry } => {
            let staged = stage_files(&files)?;
            let dir = staged.dir();
            // if `entry` names a file present in `files`, evaluate that single
            // file; otherwise treat it as a CUE expression and pass via -e.
            if files.contains_key(&entry) {
                evaluate_file(&dir.join(&entry))
            } else {
                evaluate_module_dir(dir, Some(&entry))
            }
        }
    }
}

/// Convenience wrapper: evaluate and deserialize into a concrete type.
pub fn evaluate_to<T: DeserializeOwned>(entry: CueEntry) -> Result<T, ConfigCueError> {
    let value = evaluate(entry)?;
    serde_json::from_value(value).map_err(|source| ConfigCueError::Deserialize { source })
}

fn evaluate_file(path: &Path) -> Result<serde_json::Value, ConfigCueError> {
    // cue resolves cue.mod by walking upward from the *current working
    // directory*, not from the file argument. cd into the file's parent so
    // imports work regardless of where the caller is invoked from.
    let (workdir, filename) = match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => (parent.to_path_buf(), name.to_os_string()),
        _ => (
            std::env::current_dir().unwrap_or_else(|_| Path::new(".").to_path_buf()),
            path.as_os_str().to_os_string(),
        ),
    };
    let mut cmd = Command::new(CUE_BIN);
    cmd.current_dir(&workdir)
        .arg("export")
        .arg("--out")
        .arg("json")
        .arg(filename);
    run(cmd)
}

fn evaluate_module_dir(dir: &Path, expression: Option<&str>) -> Result<serde_json::Value, ConfigCueError> {
    let mut cmd = Command::new(CUE_BIN);
    cmd.current_dir(dir).arg("export").arg("--out").arg("json");
    if let Some(expr) = expression {
        cmd.arg("-e").arg(expr);
    }
    cmd.arg(".");
    run(cmd)
}

fn run(mut cmd: Command) -> Result<serde_json::Value, ConfigCueError> {
    let output = cmd.output().map_err(map_spawn_error)?;
    interpret(output)
}

fn map_spawn_error(source: std::io::Error) -> ConfigCueError {
    if source.kind() == std::io::ErrorKind::NotFound {
        ConfigCueError::CueNotFound
    } else {
        ConfigCueError::Io {
            context: format!("spawn `{CUE_BIN}`"),
            source,
        }
    }
}

fn interpret(output: Output) -> Result<serde_json::Value, ConfigCueError> {
    let stderr = String::from_utf8_lossy(&output.stderr);

    if !output.status.success() {
        let mut diagnostics = parse_stderr(&stderr);
        if diagnostics.is_empty() && !stderr.trim().is_empty() {
            // never drop info: surface the raw stderr as a single diagnostic.
            diagnostics.push(CueDiagnostic {
                message: stderr.trim().to_string(),
                position: None,
            });
        }
        return Err(ConfigCueError::Eval { diagnostics });
    }

    if output.stdout.is_empty() {
        return Err(ConfigCueError::EmptyResult);
    }

    serde_json::from_slice(&output.stdout).map_err(|source| ConfigCueError::Deserialize { source })
}
