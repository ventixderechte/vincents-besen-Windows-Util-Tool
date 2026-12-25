//! Numbers in the registry that apply to all users.

use crate::Result;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows_registry::LOCAL_MACHINE;

fn is_missing(error: &windows::core::Error) -> bool {
    [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND]
        .iter()
        .any(|code| code.to_hresult() == error.code())
}

/// `None` if the value does not exist.
///
/// # Errors
/// Fails if the value exists but cannot be read as a number.
pub fn read(key: &str, name: &str) -> Result<Option<u32>> {
    match LOCAL_MACHINE.open(key).and_then(|key| key.get_u32(name)) {
        Ok(value) => Ok(Some(value)),
        Err(error) if is_missing(&error) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Needs administrator rights. `None` removes the value, so Windows uses its default again.
///
/// # Errors
/// Fails if Windows refuses the change.
pub fn write(key: &str, name: &str, value: Option<u32>) -> Result<()> {
    if let Some(value) = value {
        return Ok(LOCAL_MACHINE.create(key)?.set_u32(name, value)?);
    }
    let removed = LOCAL_MACHINE
        .options()
        .write()
        .open(key)
        .and_then(|key| key.remove_value(name));
    match removed {
        Err(error) if !is_missing(&error) => Err(error.into()),
        _ => Ok(()),
    }
}
