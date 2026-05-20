use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CuePosition {
    pub file: String,
    pub line: u32,
    pub column: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CueDiagnostic {
    pub message: String,
    pub position: Option<CuePosition>,
}

impl fmt::Display for CueDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.position {
            Some(p) => write!(f, "{}:{}:{}: {}", p.file, p.line, p.column, self.message),
            None => write!(f, "{}", self.message),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigCueError {
    #[error("io error ({context}): {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },

    #[error("`cue` binary not found on PATH")]
    CueNotFound,

    #[error("{}", FormatDiagnostics(diagnostics))]
    Eval { diagnostics: Vec<CueDiagnostic> },

    #[error("CUE evaluated to an empty result")]
    EmptyResult,

    #[error("failed to deserialize CUE-produced JSON: {source}")]
    Deserialize {
        #[source]
        source: serde_json::Error,
    },

    #[error("failed to create tempdir for CUE staging: {source}")]
    TempDir {
        #[source]
        source: std::io::Error,
    },
}

struct FormatDiagnostics<'a>(&'a [CueDiagnostic]);

impl fmt::Display for FormatDiagnostics<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return write!(f, "CUE evaluation failed (no diagnostics parsed)");
        }
        for (i, d) in self.0.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{d}")?;
        }
        Ok(())
    }
}
