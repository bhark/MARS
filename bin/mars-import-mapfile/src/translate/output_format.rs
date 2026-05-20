//! `OUTPUTFORMAT { ... }` block parser.
//!
//! Lifts `NAME` and `MIMETYPE`; the emitter does MIMETYPE filtering against
//! `mars_types::ImageFormat::from_mime`. `DRIVER`, `IMAGEMODE`, `EXTENSION`,
//! `TRANSPARENT` are silently absorbed (mars renders RGBA via its own
//! encoder dispatch). `FORMATOPTION "QUALITY=..."` surfaces a warning -
//! jpeg quality is a runtime renderer knob, not a per-mapfile setting.

use tracing::warn;

use crate::emitter::OutputFormat;
use crate::scanner::Token;

pub(crate) fn parse_output_format(body: &[Token], block_line: usize) -> Option<OutputFormat> {
    let mut name: Option<String> = None;
    let mut mimetype: Option<String> = None;

    for t in body {
        match t.keyword.to_ascii_uppercase().as_str() {
            "NAME" => {
                if name.is_none()
                    && let Some(v) = t.args.first()
                {
                    name = Some(v.clone());
                }
            }
            "MIMETYPE" => {
                if mimetype.is_none()
                    && let Some(v) = t.args.first()
                {
                    mimetype = Some(v.clone());
                }
            }
            "FORMATOPTION" => {
                if let Some(v) = t.args.first()
                    && v.to_ascii_uppercase().starts_with("QUALITY=")
                {
                    warn!(
                        line = t.line,
                        option = %v,
                        "OUTPUTFORMAT FORMATOPTION QUALITY ignored; jpeg quality is a runtime knob in MARS",
                    );
                }
            }
            "DRIVER" | "IMAGEMODE" | "EXTENSION" | "TRANSPARENT" => {
                // silently absorbed - none of these map onto a mars-config field.
            }
            other => {
                warn!(line = t.line, keyword = %other, "unknown OUTPUTFORMAT directive; skipping");
            }
        }
    }

    let name = match name {
        Some(n) => n,
        None => {
            warn!(line = block_line, "OUTPUTFORMAT block has no NAME; dropping");
            return None;
        }
    };
    let mimetype = match mimetype {
        Some(m) => m,
        None => {
            warn!(
                line = block_line,
                name = %name,
                "OUTPUTFORMAT has no MIMETYPE; dropping",
            );
            return None;
        }
    };

    Some(OutputFormat { name, mimetype })
}

#[cfg(test)]
mod tests;
