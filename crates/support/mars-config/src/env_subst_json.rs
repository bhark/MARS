//! `${VAR}` and `${VAR:-default}` substitution over a parsed
//! `serde_json::Value` tree.
//!
//! operates on already-parsed structural JSON, so string scalars are fully
//! contained by JSON quoting. newline / carriage-return / tab in a substituted
//! value are still rejected: a multi-line env var breaks the structural
//! assumption that one variable -> one string scalar and is almost always a
//! sign of misuse.
//!
//! object keys are intentionally NOT substituted. substitution is body-only;
//! `${VAR}` literally appearing in a key is treated as a config error so
//! authors cannot accidentally build dynamic schemas via env.
//!
//! nested defaults like `${A:-${B}}` are explicitly rejected: the current
//! regex cannot parse them safely and silent misparsing would be worse than
//! a clear error.

use std::env;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

use crate::ConfigError;

const ENV_RE_PATTERN: &str = r"\$\$|\$\{([A-Za-z_][A-Za-z0-9_]*)(?::-([^}]*))?\}";

/// compile the env-substitution regex once, surfacing failures as a typed
/// error rather than panicking at module init.
fn env_re() -> Result<&'static Regex, ConfigError> {
    static CELL: OnceLock<Result<Regex, String>> = OnceLock::new();
    match CELL.get_or_init(|| Regex::new(ENV_RE_PATTERN).map_err(|e| e.to_string())) {
        Ok(r) => Ok(r),
        Err(msg) => Err(ConfigError::Invalid(format!("env regex compile failed: {msg}"))),
    }
}

/// Walk `value` in place; for every string scalar, expand `${VAR}` /
/// `${VAR:-default}` tokens.
pub(crate) fn substitute_value(value: &mut Value) -> Result<(), ConfigError> {
    match value {
        Value::String(s) => {
            let expanded = substitute_string(s)?;
            *s = expanded;
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                substitute_value(item)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                reject_subst_in_key(k)?;
                substitute_value(v)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn substitute_string(src: &str) -> Result<String, ConfigError> {
    detect_nested_defaults(src)?;

    let mut missing: Option<String> = None;
    let mut out = String::with_capacity(src.len());
    let mut last_end = 0;

    for caps in env_re()?.captures_iter(src) {
        let Some(m) = caps.get(0) else {
            continue;
        };
        out.push_str(&src[last_end..m.start()]);

        if m.as_str() == "$$" {
            out.push('$');
            last_end = m.end();
            continue;
        }

        let name = &caps[1];
        let default = caps.get(2).map(|m| m.as_str().to_string());
        let value = match env::var(name) {
            Ok(v) => v,
            Err(_) => match default {
                Some(d) => d,
                None => {
                    if missing.is_none() {
                        missing = Some(name.to_string());
                    }
                    String::new()
                }
            },
        };

        validate_json_safe(&value).map_err(|reason| ConfigError::Invalid(format!("env var {name}: {reason}")))?;

        out.push_str(&value);
        last_end = m.end();
    }
    out.push_str(&src[last_end..]);

    if let Some(name) = missing {
        return Err(ConfigError::EnvMissing(name));
    }
    Ok(out)
}

fn reject_subst_in_key(key: &str) -> Result<(), ConfigError> {
    if env_re()?.is_match(key) {
        return Err(ConfigError::Invalid(format!(
            "env substitution is not allowed in object keys (found in {key:?})"
        )));
    }
    Ok(())
}

/// reject `${A:-${B}}`-style nested defaults: the current regex cannot
/// parse them and silent misparse (treating `${A:-${B}` as the match) is
/// worse than a clear error. scans for `${` followed by another `${` before
/// the matching `}`.
fn detect_nested_defaults(src: &str) -> Result<(), ConfigError> {
    let bytes = src.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        // skip the `$$` literal-dollar escape
        if bytes[i] == b'$' && bytes[i + 1] == b'$' {
            i += 2;
            continue;
        }
        if bytes[i] == b'$' && bytes[i + 1] == b'{' {
            let outer_start = i;
            let mut j = i + 2;
            while j < bytes.len() && bytes[j] != b'}' {
                if bytes[j] == b'$' && j + 1 < bytes.len() && bytes[j + 1] == b'{' {
                    let snippet_end = (outer_start + 32).min(bytes.len());
                    let snippet = String::from_utf8_lossy(&bytes[outer_start..snippet_end]);
                    return Err(ConfigError::Invalid(format!(
                        "nested ${{}} expansions are not supported (near {snippet:?}); flatten defaults to a single level"
                    )));
                }
                j += 1;
            }
            i = j.saturating_add(1);
            continue;
        }
        i += 1;
    }
    Ok(())
}

fn validate_json_safe(value: &str) -> Result<(), &'static str> {
    if value.contains('\n') || value.contains('\r') {
        return Err("contains newline");
    }
    if value.contains('\t') {
        return Err("contains tab");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
