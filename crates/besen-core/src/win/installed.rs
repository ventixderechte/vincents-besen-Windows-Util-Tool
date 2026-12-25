//! Names of the installed programs, as far as Windows keeps them. Only reads.

use crate::Result;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows_registry::{CURRENT_USER, LOCAL_MACHINE};

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const UNINSTALL_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";

/// Name, publisher, folder and identifier of every installed program, in no particular order.
///
/// # Errors
/// Fails if one of the lists exists but cannot be read. A partial result would be misleading.
pub fn names() -> Result<Vec<String>> {
    let missing = [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND].map(|code| code.to_hresult());
    let mut names = vec![];
    for (hive, path) in [
        (LOCAL_MACHINE, UNINSTALL),
        (LOCAL_MACHINE, UNINSTALL_32),
        (CURRENT_USER, UNINSTALL),
    ] {
        let list = match hive.open(path) {
            Ok(list) => list,
            Err(error) if missing.contains(&error.code()) => continue,
            Err(error) => return Err(error.into()),
        };
        for id in list.keys()? {
            if let Ok(program) = list.open(&id) {
                let values = ["DisplayName", "Publisher", "InstallLocation"];
                names.extend(values.iter().filter_map(|v| program.get_string(v).ok()));
            }
            names.push(id);
        }
    }
    Ok(names)
}
