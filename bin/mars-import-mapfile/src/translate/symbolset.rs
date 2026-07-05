//! SYMBOLSET loader.
//!
//! MapServer keeps reusable point symbols in an external file referenced by
//! `SYMBOLSET "path"` at MAP scope: a mapfile fragment of `SYMBOL { ... } END`
//! blocks (wrapped in an outer `SYMBOLSET ... END`) sharing the inline-symbol
//! namespace. This module scans the file and resolves each block through the
//! same parse/resolve path inline symbols use; a missing / unreadable file
//! warns and yields nothing, so genuinely-absent `STYLE.SYMBOL` references
//! still surface as undefined.

use std::path::Path;

use tracing::warn;

use crate::scanner::{Token, block_range, scan_file};

use super::resolved::{ResolvedSymbol, resolve_symbol};
use super::symbol::parse_symbol;

/// read + scan the symbolset at `path` and resolve every top-level SYMBOL
/// block. returns an empty vec (after a warn) when the file cannot be read;
/// INCLUDE cycles surface via `scan_file`'s error.
pub(crate) fn load(path: &Path) -> Vec<ResolvedSymbol> {
    match scan_file(path) {
        Ok(tokens) => resolve_symbols(&tokens),
        Err(e) => {
            warn!(path = %path.display(), error = %e, "symbolset file unreadable; symbol references will be undefined");
            Vec::new()
        }
    }
}

/// walk a scanned symbolset token stream, resolving each top-level `SYMBOL`
/// block. the outer `SYMBOLSET ... END` wrapper is not a scanner block opener,
/// so its opener token and trailing END fall through harmlessly.
fn resolve_symbols(tokens: &[Token]) -> Vec<ResolvedSymbol> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let t = &tokens[i];
        if t.keyword.eq_ignore_ascii_case("SYMBOL") && t.args.is_empty() {
            let range = block_range(tokens, i).unwrap_or(i..i + 1);
            let body: &[Token] = if range.end > range.start + 1 {
                &tokens[range.start + 1..range.end - 1]
            } else {
                &[]
            };
            if let Some(resolved) = resolve_symbol(parse_symbol(body)) {
                out.push(resolved);
            }
            i = range.end;
            continue;
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests;
