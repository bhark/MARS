use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use crate::error::ConfigCueError;

// minimal cue module manifest written when MultiFile / InlineBytes inputs
// don't supply one. `cue` requires a cue.mod/module.cue with a non-empty
// `module:` field to allow imports; we use a synthetic anchor.
const DEFAULT_MODULE_MANIFEST: &str = "module: \"mars.local/staged\"\nlanguage: version: \"v0.10.0\"\n";

pub(crate) struct StagedModule {
    dir: TempDir,
}

impl StagedModule {
    pub(crate) fn dir(&self) -> &Path {
        self.dir.path()
    }
}

pub(crate) fn stage_inline(name: &str, source: &str) -> Result<StagedModule, ConfigCueError> {
    let mut files = BTreeMap::new();
    files.insert(name.to_string(), source.to_string());
    stage_files(&files)
}

pub(crate) fn stage_files(files: &BTreeMap<String, String>) -> Result<StagedModule, ConfigCueError> {
    let dir = tempfile::Builder::new()
        .prefix("mars-config-cue-")
        .tempdir()
        .map_err(|source| ConfigCueError::TempDir { source })?;

    let root = dir.path();
    let mut has_module_manifest = false;

    for (rel, contents) in files {
        let rel_path = sanitize_relpath(rel)?;
        if rel_path == Path::new("cue.mod/module.cue") {
            has_module_manifest = true;
        }
        let target = root.join(&rel_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|source| ConfigCueError::Io {
                context: format!("create staging dir {}", parent.display()),
                source,
            })?;
        }
        std::fs::write(&target, contents).map_err(|source| ConfigCueError::Io {
            context: format!("write staged file {}", target.display()),
            source,
        })?;
    }

    if !has_module_manifest {
        let mod_dir = root.join("cue.mod");
        std::fs::create_dir_all(&mod_dir).map_err(|source| ConfigCueError::Io {
            context: format!("create cue.mod dir {}", mod_dir.display()),
            source,
        })?;
        let mod_file = mod_dir.join("module.cue");
        std::fs::write(&mod_file, DEFAULT_MODULE_MANIFEST).map_err(|source| ConfigCueError::Io {
            context: format!("write default module manifest {}", mod_file.display()),
            source,
        })?;
    }

    Ok(StagedModule { dir })
}

// rejects absolute paths and parent traversal so a malicious or careless
// caller can't escape the tempdir. relpaths are normalised to native
// separators; cue itself accepts forward slashes on every platform.
fn sanitize_relpath(rel: &str) -> Result<PathBuf, ConfigCueError> {
    let path = Path::new(rel);
    if path.is_absolute() {
        return Err(ConfigCueError::Io {
            context: format!("staged file path must be relative: {rel}"),
            source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "absolute path"),
        });
    }
    for comp in path.components() {
        use std::path::Component;
        match comp {
            Component::Normal(_) => {}
            Component::CurDir => {}
            _ => {
                return Err(ConfigCueError::Io {
                    context: format!("staged file path may not traverse: {rel}"),
                    source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "path traversal"),
                });
            }
        }
    }
    Ok(path.to_path_buf())
}
