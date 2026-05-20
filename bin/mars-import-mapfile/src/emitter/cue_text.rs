//! json-value -> canonical-form cue text. drops null fields so the emitted
//! document unifies cleanly against the `mars-schema` defs (optionals carry no
//! `null` constructor in cue).

use std::fmt::Write as _;

use serde_json::Value;

/// 2-space indent.
const INDENT: &str = "  ";

/// emit `value` as a cue struct body at the top level - braces NOT included.
/// callers wrap this in `render: mars.#RenderDefinition & { <body> }`.
pub(crate) fn emit_struct_body(value: &Value, indent: usize) -> String {
    let Value::Object(map) = value else {
        return String::new();
    };
    let mut out = String::new();
    for (k, v) in map {
        if v.is_null() {
            continue;
        }
        push_indent(&mut out, indent);
        push_key(&mut out, k);
        out.push_str(": ");
        emit_value(&mut out, v, indent);
        out.push('\n');
    }
    out
}

fn emit_value(out: &mut String, v: &Value, indent: usize) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => push_quoted(out, s),
        Value::Array(items) => emit_array(out, items, indent),
        Value::Object(_) => emit_object(out, v, indent),
    }
}

fn emit_array(out: &mut String, items: &[Value], indent: usize) {
    if items.is_empty() {
        out.push_str("[]");
        return;
    }
    out.push('[');
    out.push('\n');
    let inner = indent + 1;
    for item in items {
        push_indent(out, inner);
        emit_value(out, item, inner);
        out.push_str(",\n");
    }
    push_indent(out, indent);
    out.push(']');
}

fn emit_object(out: &mut String, obj: &Value, indent: usize) {
    let Value::Object(map) = obj else {
        out.push_str("{}");
        return;
    };
    let entries: Vec<(&String, &Value)> = map.iter().filter(|(_, v)| !v.is_null()).collect();
    if entries.is_empty() {
        out.push_str("{}");
        return;
    }
    out.push('{');
    out.push('\n');
    let inner = indent + 1;
    for (k, v) in entries {
        push_indent(out, inner);
        push_key(out, k);
        out.push_str(": ");
        emit_value(out, v, inner);
        out.push('\n');
    }
    push_indent(out, indent);
    out.push('}');
}

fn push_indent(out: &mut String, n: usize) {
    for _ in 0..n {
        out.push_str(INDENT);
    }
}

/// cue identifier keys may be unquoted when they match `[A-Za-z_][A-Za-z0-9_]*`
/// and are not a cue keyword. otherwise quote.
fn push_key(out: &mut String, key: &str) {
    if is_bare_identifier(key) {
        out.push_str(key);
    } else {
        push_quoted(out, key);
    }
}

fn is_bare_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return false;
    }
    !is_cue_keyword(s)
}

fn is_cue_keyword(s: &str) -> bool {
    matches!(
        s,
        "package"
            | "import"
            | "for"
            | "in"
            | "if"
            | "let"
            | "null"
            | "true"
            | "false"
            | "_"
            | "_|_"
            | "div"
            | "mod"
            | "quo"
            | "rem"
    )
}

fn push_quoted(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests;
