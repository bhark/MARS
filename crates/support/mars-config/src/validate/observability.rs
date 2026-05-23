//! Observability validation. Refuses an exposed pprof listener by default:
//! a typo from `127.0.0.1:9095` to `0.0.0.0:9095` silently publishes stack
//! traces and memory layouts, so non-loopback binds require an explicit
//! `debug_pprof_allow_non_loopback: true` opt-in.

use std::net::SocketAddr;
use std::str::FromStr;

use crate::ConfigError;
use crate::model::Observability;

pub(super) fn validate_observability(obs: &Observability) -> Result<(), ConfigError> {
    let Some(raw) = obs.debug_pprof_listen.as_deref() else {
        return Ok(());
    };
    let addr = SocketAddr::from_str(raw).map_err(|e| {
        ConfigError::Invalid(format!(
            "observability.debug_pprof_listen {raw:?} is not a valid socket address: {e}"
        ))
    })?;
    if !addr.ip().is_loopback() && !obs.debug_pprof_allow_non_loopback {
        return Err(ConfigError::Invalid(format!(
            "observability.debug_pprof_listen {raw:?} binds a non-loopback address; \
             pprof exposes stack traces and memory layouts. Restrict the bind to a loopback \
             address (e.g. 127.0.0.1 or [::1]), or set \
             observability.debug_pprof_allow_non_loopback: true to acknowledge the risk."
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
