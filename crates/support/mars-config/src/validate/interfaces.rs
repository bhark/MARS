use crate::ConfigError;
use crate::model::Interfaces;

pub(super) fn validate_interfaces(interfaces: &Interfaces) -> Result<(), ConfigError> {
    interfaces.wfs.validate()?;
    if let Some(rl) = &interfaces.rate_limit {
        rl.validate()?;
    }
    Ok(())
}
