use crate::ConfigError;
use crate::model::Interfaces;

pub(super) fn validate_interfaces(interfaces: &Interfaces) -> Result<(), ConfigError> {
    interfaces.wfs.validate()?;
    Ok(())
}
