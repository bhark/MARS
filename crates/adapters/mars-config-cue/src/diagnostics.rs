use crate::error::{CueDiagnostic, CuePosition};

// cue stderr diagnostics come in two-line clumps:
//   <message line ending with ':'>
//       <file>:<line>:<col>
// multiple position lines may follow one message (e.g. conflicting values
// reference both sides). we attach the first position to the diagnostic and
// emit synthesised diagnostics for any extras so we never drop info.
//
// some warnings/errors are single-line `<file>:<line>:<col>: <msg>` instead;
// we handle that shape too.

pub(crate) fn parse_stderr(stderr: &str) -> Vec<CueDiagnostic> {
    let mut out: Vec<CueDiagnostic> = Vec::new();
    let mut pending_msg: Option<String> = None;

    for raw in stderr.lines() {
        let trimmed = raw.trim_end();
        if trimmed.is_empty() {
            continue;
        }

        // indented continuation: file:line:col only
        if trimmed.starts_with(' ') || trimmed.starts_with('\t') {
            if let Some(pos) = parse_position(trimmed.trim_start()) {
                match pending_msg.take() {
                    Some(msg) => out.push(CueDiagnostic {
                        message: msg,
                        position: Some(pos),
                    }),
                    None => {
                        // continuation without a preceding message: surface the
                        // position as a standalone diagnostic so it isn't lost.
                        out.push(CueDiagnostic {
                            message: String::new(),
                            position: Some(pos),
                        });
                    }
                }
                continue;
            }
            // indented but unparseable: treat as a free-form line
            if let Some(msg) = pending_msg.take() {
                out.push(CueDiagnostic {
                    message: msg,
                    position: None,
                });
            }
            out.push(CueDiagnostic {
                message: trimmed.trim_start().to_string(),
                position: None,
            });
            continue;
        }

        // flush any pending message that never got a position
        if let Some(msg) = pending_msg.take() {
            out.push(CueDiagnostic {
                message: msg,
                position: None,
            });
        }

        // try single-line shape: file:line:col: msg
        if let Some((pos, msg)) = parse_inline(trimmed) {
            out.push(CueDiagnostic {
                message: msg,
                position: Some(pos),
            });
            continue;
        }

        // otherwise this is a message line awaiting a position continuation.
        // strip a single trailing ':' for prettier display; the position line
        // will follow.
        let msg = trimmed.trim_end_matches(':').to_string();
        pending_msg = Some(msg);
    }

    if let Some(msg) = pending_msg.take() {
        out.push(CueDiagnostic {
            message: msg,
            position: None,
        });
    }

    out
}

// parses "file:line:col" with no trailing message. file may contain ':' on
// windows-style paths but we never deal with those; cue emits posix paths.
fn parse_position(s: &str) -> Option<CuePosition> {
    let mut parts = s.rsplitn(3, ':');
    let col = parts.next()?.parse::<u32>().ok()?;
    let line = parts.next()?.parse::<u32>().ok()?;
    let file = parts.next()?.to_string();
    if file.is_empty() {
        return None;
    }
    Some(CuePosition {
        file,
        line,
        column: col,
    })
}

// parses "file:line:col: msg". returns None if any of the three numeric-ish
// segments don't parse, leaving the line to be treated as a message head.
fn parse_inline(s: &str) -> Option<(CuePosition, String)> {
    let (head, msg) = s.split_once(": ")?;
    let pos = parse_position(head)?;
    Some((pos, msg.trim_start().to_string()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests;
