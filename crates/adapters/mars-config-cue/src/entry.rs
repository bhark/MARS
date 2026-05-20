use std::collections::BTreeMap;
use std::path::PathBuf;

/// Input shape for [`crate::evaluate`].
///
/// Variants are exhaustive over what the operator and `mars validate` need:
///
/// - [`CueEntry::File`] — a single `.cue` file on disk.
/// - [`CueEntry::ModuleDir`] — a directory containing a `cue.mod/` and one or
///   more `.cue` files; multi-file packages and cross-package imports work.
/// - [`CueEntry::InlineBytes`] — a single file's source in memory; staged to a
///   tempdir before evaluation.
/// - [`CueEntry::MultiFile`] — a virtual module: relative path -> source bytes.
///   `entry` selects what to evaluate: either a relative file path present in
///   `files` (evaluated as that single file's package) or a CUE expression /
///   field reference passed via `-e`.
#[derive(Debug, Clone)]
pub enum CueEntry {
    File(PathBuf),
    ModuleDir(PathBuf),
    InlineBytes {
        name: String,
        source: String,
    },
    MultiFile {
        files: BTreeMap<String, String>,
        entry: String,
    },
}
