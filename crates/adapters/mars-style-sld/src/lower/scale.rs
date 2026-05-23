//! parse `sld:MinScaleDenominator` and `sld:MaxScaleDenominator` bodies into
//! `u64` for `RuleImport.{min,max}_scale_denom`.
//!
//! authoring tools emit both integer literals and scientific notation
//! (`1.0E5`) - we accept either via an f64 path with a bounds check, then
//! cast. negative, NaN, infinite, or non-numeric input is rejected as
//! [`SldError::Malformed`].

use crate::error::SldError;

pub(crate) fn parse_scale_denom(raw: &str, name: &str) -> Result<u64, SldError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SldError::Malformed(format!("{name}: empty body")));
    }
    let value = trimmed
        .parse::<f64>()
        .map_err(|_| SldError::Malformed(format!("{name} `{raw}` is not numeric")))?;
    if !value.is_finite() {
        return Err(SldError::Malformed(format!("{name} `{raw}` is not finite")));
    }
    if value < 0.0 {
        return Err(SldError::Malformed(format!("{name} `{raw}` is negative")));
    }
    // u64::MAX as f64 loses precision; the practical ceiling for a scale
    // denominator is well below 2^53, so cap at f64::from(u64::MAX) which
    // round-trips losslessly up to a comfortable margin.
    if value > 9_007_199_254_740_992.0 {
        return Err(SldError::Malformed(format!("{name} `{raw}` overflows u64")));
    }
    Ok(value as u64)
}

#[cfg(test)]
mod tests;
