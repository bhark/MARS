//! line-based scanner over a MapServer mapfile.
//!
//! mapfile syntax recap (only what we care about):
//! - keywords are case-insensitive
//! - `#` starts a comment to end-of-line, except inside double-quoted strings
//! - blocks open with a keyword (MAP, LAYER, CLASS, STYLE, PROJECTION, METADATA,
//!   LEGEND, LABEL, FEATURE, OUTPUTFORMAT, SYMBOL, WEB, REFERENCE, QUERYMAP,
//!   SCALEBAR, JOIN, COMPOSITE, CLUSTER, GRID, VALIDATION, CONFIG, SCALETOKEN)
//!   and close with END. VALUES is a sub-block opener inside SCALETOKEN.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Token {
    pub(crate) line: usize,
    pub(crate) keyword: String,
    pub(crate) args: Vec<String>,
}

const BLOCK_OPENERS: &[&str] = &[
    "MAP",
    "LAYER",
    "CLASS",
    "STYLE",
    "PROJECTION",
    "METADATA",
    "LEGEND",
    "LABEL",
    "FEATURE",
    "OUTPUTFORMAT",
    "SYMBOL",
    "WEB",
    "REFERENCE",
    "QUERYMAP",
    "SCALEBAR",
    "JOIN",
    "COMPOSITE",
    "CLUSTER",
    "GRID",
    "VALIDATION",
    "CONFIG",
    "SCALETOKEN",
    "VALUES",
    "POINTS",
    "PATTERN",
];

// per-block directive keyword registries used by the packed-directive splitter.
// each set mirrors the per-block `from_token` enums in `directive.rs`. when a
// line packs multiple directives ("FONT \"x\" SIZE 8 POSITION CC"), the
// scanner splits the args on any unquoted token that matches the enclosing
// block's set. quoted strings never trigger a split.
//
// blocks without a registry (METADATA, VALUES, PROJECTION, POINTS, ...) fall
// back to today's no-split behaviour - their bodies are positional or free-form
// key/value pairs where directive-keyword collisions would be a false positive.

const MAP_DIRECTIVES: &[&str] = &[
    "NAME",
    "TITLE",
    "LAYER",
    "SYMBOL",
    "METADATA",
    "FONTSET",
    "SYMBOLSET",
    "LEGEND",
    "PROJECTION",
    "OUTPUTFORMAT",
    "FEATURE",
    "JOIN",
    "COMPOSITE",
    "CLUSTER",
    "GRID",
    "VALIDATION",
];

const LAYER_DIRECTIVES: &[&str] = &[
    "NAME",
    "TITLE",
    "TYPE",
    "DATA",
    "FILTER",
    "CLASSITEM",
    "LABELITEM",
    "MINSCALEDENOM",
    "MAXSCALEDENOM",
    "PROCESSING",
    "SCALETOKEN",
    "CLASS",
    "LABEL",
    "GROUP",
    "STATUS",
    "METADATA",
];

const CLASS_DIRECTIVES: &[&str] = &["NAME", "MINSCALEDENOM", "MAXSCALEDENOM", "EXPRESSION", "STYLE", "LABEL"];

const STYLE_DIRECTIVES: &[&str] = &[
    "COLOR",
    "OUTLINECOLOR",
    "WIDTH",
    "OUTLINEWIDTH",
    "PATTERN",
    "SYMBOL",
    "ANGLE",
    "SIZE",
    "OPACITY",
    "OFFSET",
    "GAP",
    "INITIALGAP",
    "LINEJOIN",
    "LINECAP",
    "GEOMTRANSFORM",
    "MINWIDTH",
    "MAXWIDTH",
];

const LABEL_DIRECTIVES: &[&str] = &[
    "TEXT",
    "FONT",
    "SIZE",
    "COLOR",
    "OUTLINECOLOR",
    "OUTLINEWIDTH",
    "PRIORITY",
    "MINDISTANCE",
    "REPEATDISTANCE",
    "MAXOVERLAPANGLE",
    "ANGLE",
    "POSITION",
    "OFFSET",
    "PARTIALS",
    "FORCE",
    "TYPE",
];

const SYMBOL_DIRECTIVES: &[&str] = &[
    "NAME",
    "TYPE",
    "ANGLE",
    "SIZE",
    "FILLED",
    "POINTS",
    "ANCHORPOINT",
    "FONT",
    "CHARACTER",
    "IMAGE",
];

/// directive keyword set for an enclosing block kind, or `None` if the block
/// is free-form (METADATA, VALUES, ...) and packed-directive splitting must
/// be disabled.
fn block_directives(kind: &str) -> Option<&'static [&'static str]> {
    let up = kind.to_ascii_uppercase();
    match up.as_str() {
        "MAP" => Some(MAP_DIRECTIVES),
        "LAYER" => Some(LAYER_DIRECTIVES),
        "CLASS" => Some(CLASS_DIRECTIVES),
        "STYLE" => Some(STYLE_DIRECTIVES),
        "LABEL" => Some(LABEL_DIRECTIVES),
        "SYMBOL" => Some(SYMBOL_DIRECTIVES),
        _ => None,
    }
}

fn matches_directive(set: &[&str], piece: &str) -> bool {
    set.iter().any(|d| d.eq_ignore_ascii_case(piece))
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ScanError {
    #[error("include cycle detected: {path:?}")]
    IncludeCycle { path: PathBuf },
    #[error("missing path in INCLUDE at line {line}")]
    MissingIncludePath { line: usize },
    #[error("cannot read include {path:?}: {source}")]
    ReadInclude {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

pub(crate) fn is_block_opener(kw: &str) -> bool {
    let up = kw.to_ascii_uppercase();
    BLOCK_OPENERS.iter().any(|b| *b == up)
}

/// keywords that open a block in some scopes but act as a directive (with a
/// single string arg, no END) in others. today only SYMBOL: a MAP-scope
/// `SYMBOL ... END` block versus `SYMBOL "circle"` reference inside STYLE.
fn is_dual_role_opener(kw: &str) -> bool {
    kw.eq_ignore_ascii_case("SYMBOL")
}

/// strip a `#` comment that lies outside any double-quoted string. `in_str`
/// carries the open-quote state across physical lines - mapfile strings may
/// span newlines - and is updated to the state at end-of-line.
fn strip_comment<'a>(line: &'a str, in_str: &mut bool) -> &'a str {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => *in_str = !*in_str,
            b'#' if !*in_str => return &line[..i],
            _ => {}
        }
        i += 1;
    }
    line
}

/// one whitespace-separated piece of a line, plus whether it originated from
/// a double-quoted string. quoted pieces never act as directive boundaries.
#[derive(Debug, Clone)]
struct Piece {
    value: String,
    quoted: bool,
}

/// tokenize a single line into whitespace-separated pieces, honouring quoted
/// strings. each piece carries a `quoted` flag so the packed-directive
/// splitter can ignore boundaries that came from inside `"..."`.
fn tokenize(line: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_str = false;
    let mut have = false;
    for ch in line.chars() {
        if in_str {
            if ch == '"' {
                in_str = false;
                out.push(Piece {
                    value: std::mem::take(&mut cur),
                    quoted: true,
                });
                have = false;
            } else {
                cur.push(ch);
            }
        } else if ch == '"' {
            if have {
                out.push(Piece {
                    value: std::mem::take(&mut cur),
                    quoted: false,
                });
                have = false;
            }
            in_str = true;
        } else if ch.is_whitespace() {
            if have {
                out.push(Piece {
                    value: std::mem::take(&mut cur),
                    quoted: false,
                });
                have = false;
            }
        } else {
            cur.push(ch);
            have = true;
        }
    }
    if have {
        out.push(Piece {
            value: cur,
            quoted: false,
        });
    } else if in_str {
        // unterminated quote: preserve previous behaviour where the partial
        // string still produced a token; treat as quoted.
        out.push(Piece {
            value: cur,
            quoted: true,
        });
    }
    out
}

/// running block-kind stack used while scanning. `None` entries represent
/// block kinds we have no directive registry for; depth still tracks but
/// packed-directive splitting is disabled at that level.
#[derive(Default)]
struct BlockStack {
    stack: Vec<Option<&'static str>>,
}

impl BlockStack {
    fn current(&self) -> Option<&'static str> {
        self.stack.last().copied().flatten()
    }

    fn push(&mut self, kind: &str) {
        let canon = canonical_block_kind(kind);
        self.stack.push(canon);
    }

    fn pop(&mut self) {
        self.stack.pop();
    }
}

fn canonical_block_kind(kw: &str) -> Option<&'static str> {
    let up = kw.to_ascii_uppercase();
    BLOCK_OPENERS.iter().find(|b| **b == up).copied()
}

/// scan source into a flat token stream, comments removed. double-quoted
/// strings may span physical lines (mapfile DATA / SCALETOKEN values do);
/// continuation lines are folded, space-joined, into one logical line keyed
/// to the opening line number before tokenization.
pub(crate) fn scan(src: &str) -> Vec<Token> {
    let mut toks = Vec::new();
    let mut stack = BlockStack::default();
    let mut in_str = false;
    let mut pending = String::new();
    let mut pending_line = 0usize;
    for (idx, raw) in src.lines().enumerate() {
        let line_no = idx + 1;
        let was_in_str = in_str;
        let cleaned = strip_comment(raw, &mut in_str);
        if was_in_str {
            pending.push(' ');
            pending.push_str(cleaned.trim());
        }
        if in_str {
            // string still open at end of line: buffer and keep folding.
            if !was_in_str {
                pending.clear();
                pending.push_str(cleaned.trim());
                pending_line = line_no;
            }
            continue;
        }
        let (logical, log_line) = if was_in_str {
            (pending.trim(), pending_line)
        } else {
            (cleaned.trim(), line_no)
        };
        if logical.is_empty() {
            continue;
        }
        let pieces = tokenize(logical);
        if !pieces.is_empty() {
            emit_line(&pieces, log_line, &mut stack, &mut toks);
        }
    }
    // unterminated string at EOF: flush the buffer; tokenize handles the
    // dangling quote so a malformed tail still surfaces as tokens.
    if in_str && !pending.trim().is_empty() {
        let pieces = tokenize(pending.trim());
        if !pieces.is_empty() {
            emit_line(&pieces, pending_line, &mut stack, &mut toks);
        }
    }
    toks
}

/// turn a tokenized line into one-or-more `Token`s. Three splitting rules
/// run together:
///   1. paired opener/END inside the same line (`PATTERN 4 5 END`,
///      `STYLE COLOR ... END`) are emitted as opener[] + body + END[] so
///      the depth bookkeeping balances. pairing matches an unquoted END to
///      the most recent unmatched unquoted block-opener piece.
///   2. any remaining unquoted END is emitted as its own token (it closes
///      an enclosing block from a prior line); without this, a trailing
///      END in a packed directive line like `WIDTH 0.25 END` would be
///      absorbed into the last directive's args and never close the
///      surrounding block.
///   3. unquoted pieces that match a directive keyword for the enclosing
///      block split the accumulated `(keyword, args)` token, so packed
///      directive sequences like `FONT "x" SIZE 8 POSITION CC` emit one
///      directive per piece.
fn emit_line(pieces: &[Piece], line_no: usize, stack: &mut BlockStack, toks: &mut Vec<Token>) {
    // pair pass: mark openers and ENDs that pair on this line. dual-role
    // keywords (today: SYMBOL) followed by a quoted argument are the
    // directive form (`SYMBOL "circle"` inside STYLE) - exclude them from
    // pairing so the trailing END closes the enclosing block, not the
    // dual-role keyword.
    let n = pieces.len();
    let mut paired_opener = vec![false; n];
    let mut paired_end = vec![false; n];
    {
        let mut open_idxs: Vec<usize> = Vec::new();
        for (i, p) in pieces.iter().enumerate() {
            if p.quoted {
                continue;
            }
            if p.value.eq_ignore_ascii_case("END") {
                if let Some(opener_idx) = open_idxs.pop() {
                    paired_opener[opener_idx] = true;
                    paired_end[i] = true;
                }
            } else if is_block_opener(&p.value) {
                let next = pieces.get(i + 1);
                if is_dual_role_opener(&p.value) && matches!(next, Some(np) if np.quoted) {
                    continue;
                }
                open_idxs.push(i);
            }
        }
    }

    let mut keyword: Option<String> = None;
    let mut args: Vec<String> = Vec::new();
    let flush = |kw: &mut Option<String>, args: &mut Vec<String>, stack: &mut BlockStack, toks: &mut Vec<Token>| {
        if let Some(k) = kw.take() {
            emit_token(&k, std::mem::take(args), line_no, stack, toks);
        }
    };

    for (i, piece) in pieces.iter().enumerate() {
        // paired opener: emit opener[] (pushes depth) so its matching END
        // pops it back. interrupts any pending accumulation.
        if paired_opener[i] {
            flush(&mut keyword, &mut args, stack, toks);
            emit_token(&piece.value, Vec::new(), line_no, stack, toks);
            continue;
        }
        // paired END (or standalone unquoted END): flush pending, emit END.
        if paired_end[i] || (!piece.quoted && piece.value.eq_ignore_ascii_case("END")) {
            flush(&mut keyword, &mut args, stack, toks);
            emit_token("END", Vec::new(), line_no, stack, toks);
            continue;
        }
        // normal piece: directive accumulation with packed-directive split.
        match &keyword {
            None => keyword = Some(piece.value.clone()),
            Some(kw) => {
                // checking the pending keyword lets a packed opener like
                // `LAYER NAME "x" TYPE LINE` split against the LAYER registry
                // even though LAYER has not yet been pushed onto the stack.
                let enclosing = effective_enclosing(kw, stack);
                if !piece.quoted
                    && let Some(set) = block_directives(enclosing.unwrap_or(""))
                    && matches_directive(set, &piece.value)
                {
                    emit_token(kw, std::mem::take(&mut args), line_no, stack, toks);
                    keyword = Some(piece.value.clone());
                    continue;
                }
                args.push(piece.value.clone());
            }
        }
    }
    flush(&mut keyword, &mut args, stack, toks);
}

fn emit_token(keyword: &str, args: Vec<String>, line_no: usize, stack: &mut BlockStack, toks: &mut Vec<Token>) {
    if keyword.eq_ignore_ascii_case("END") {
        stack.pop();
    } else if is_block_opener(keyword) && args.is_empty() {
        // dual-role: a block-opener keyword with args is a directive (e.g.
        // `SYMBOL "circle"` inside STYLE), not a block opener.
        stack.push(keyword);
    }
    toks.push(Token {
        line: line_no,
        keyword: keyword.to_string(),
        args,
    });
}

/// the block kind that would enclose the *next* piece on the line, assuming
/// the pending `(keyword, args)` is flushed first. if the pending keyword is
/// itself a block opener, the next piece is inside that block.
fn effective_enclosing(pending: &str, stack: &BlockStack) -> Option<&'static str> {
    if let Some(opener) = canonical_block_kind(pending) {
        Some(opener)
    } else {
        stack.current()
    }
}

/// read a mapfile from disk and recursively inline INCLUDE directives.
pub(crate) fn scan_file(path: &Path) -> Result<Vec<Token>, ScanError> {
    let mut visited = HashSet::new();
    scan_file_recursive(path, &mut visited)
}

fn scan_file_recursive(path: &Path, visited: &mut HashSet<PathBuf>) -> Result<Vec<Token>, ScanError> {
    let canonical = path.canonicalize().map_err(|e| ScanError::ReadInclude {
        path: path.to_path_buf(),
        source: e,
    })?;
    if !visited.insert(canonical.clone()) {
        return Err(ScanError::IncludeCycle { path: canonical });
    }

    let src = std::fs::read_to_string(path).map_err(|e| ScanError::ReadInclude {
        path: path.to_path_buf(),
        source: e,
    })?;
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut out = Vec::new();

    for tok in scan(&src) {
        if tok.keyword.eq_ignore_ascii_case("INCLUDE") {
            let rel = tok
                .args
                .first()
                .ok_or(ScanError::MissingIncludePath { line: tok.line })?
                .trim_matches('"');
            let resolved = base_dir.join(rel);
            let included = scan_file_recursive(&resolved, visited)?;
            out.extend(included);
        } else {
            out.push(tok);
        }
    }

    visited.remove(&canonical);
    Ok(out)
}

/// find the matching END for the block whose opener is at `start`. returns the
/// inclusive range covering [opener .. END].
///
/// SYMBOL (and the other dual-role keywords) opens a block at MAP scope but
/// is a directive when used inside STYLE / CLASS scope with args
/// (`SYMBOL "arrow"`). A bare keyword with no args is the block-opener form;
/// args present means the line is a directive. Reading args here keeps the
/// depth counter accurate without needing scope context.
pub(crate) fn block_range(tokens: &[Token], start: usize) -> Option<Range<usize>> {
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate().skip(start) {
        let kw = t.keyword.to_ascii_uppercase();
        if is_block_opener(&kw) && t.args.is_empty() {
            depth += 1;
        } else if kw == "END" {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(start..i + 1);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;
