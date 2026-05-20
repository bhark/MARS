//! `${VAR}` and `${VAR:-default}` substitution over a parsed
//! `serde_json::Value` tree.
//!
//! Mirrors the YAML walk in [`crate::env_subst`] semantically: same regex,
//! same nested-defaults rejection, same `$$` escape, same EnvMissing error.
//!
//! Policy differences vs. the YAML side:
//! - operates on already-parsed structural JSON, so the YAML-text gates
//!   (`": "`, `" #"`, `"!!"`, `"---"`) do not apply - JSON quoting fully
//!   contains a string scalar regardless of those byte sequences.
//! - newline / carriage-return / tab in a substituted value are still
//!   rejected: even though JSON would happily escape them, a multi-line
//!   env var breaks the structural assumption that one variable -> one
//!   string scalar and is almost always a sign of misuse.
//! - object keys are intentionally NOT substituted. substitution is
//!   body-only; `${VAR}` literally appearing in a key is treated as a
//!   config error so authors cannot accidentally build dynamic schemas
//!   via env.

use std::env;

use serde_json::Value;

use crate::ConfigError;
use crate::env_subst::{detect_nested_defaults, env_re};

/// Walk `value` in place; for every string scalar, expand `${VAR}` /
/// `${VAR:-default}` tokens with the same rules as the YAML-side substitute.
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
