//! CUE-language adapter for MARS service configuration.
//!
//! Sole responsibility: shell out to the `cue` CLI to evaluate a [`CueEntry`]
//! into a JSON value (or a typed `T: DeserializeOwned`). The `cue` binary must
//! be on `PATH` at runtime; this crate does not bundle or vendor it.
//!
//! Errors preserve `cue`-side file/line/column positions by parsing stderr.
#![deny(unsafe_code)]

mod diagnostics;
mod entry;
mod error;
mod eval;
mod staging;

pub use entry::CueEntry;
pub use error::{ConfigCueError, CueDiagnostic, CuePosition};
pub use eval::{evaluate, evaluate_to};
