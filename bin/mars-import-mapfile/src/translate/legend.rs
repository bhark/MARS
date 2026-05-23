//! `LEGEND { ... }` block parser.
//!
//! MARS does not render legends, so we emit a single, informative warning
//! that names every direct sub-directive seen (POSITION, SIZE, KEYSIZE,
//! IMAGECOLOR, LABEL, ...) and skip the body. nested block openers (e.g.
//! `LABEL { ... }` inside LEGEND) are listed by their opener keyword only;
//! their bodies are not recursed into.
//!
//! Callers pass the body slice between the LEGEND opener and its matching END
//! (exclusive of both). [`scan_legend`] returns the list of direct
//! sub-directives in source order, de-duplicated; the caller drives the
//! `tracing::warn!` so the diagnostic surface stays small and testable.

use crate::scanner::{Token, is_block_opener};

pub(crate) fn scan_legend(body: &[Token]) -> Vec<String> {
    let mut depth: usize = 0;
    let mut seen: Vec<String> = Vec::new();
    for t in body {
        let kw = t.keyword.to_ascii_uppercase();
        if kw == "END" {
            depth = depth.saturating_sub(1);
            continue;
        }
        if depth == 0 && !seen.iter().any(|s| s == &kw) {
            seen.push(kw.clone());
        }
        if is_block_opener(&kw) && t.args.is_empty() {
            depth += 1;
        }
    }
    seen
}

#[cfg(test)]
mod tests;
