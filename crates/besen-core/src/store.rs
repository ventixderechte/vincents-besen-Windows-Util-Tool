use crate::{Error, Result};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Write},
    path::Path,
};

/// Replaces a file as a whole: writes to `<name>.tmp` first and then renames it, so a crash never
/// leaves half a file. Creates the folder if necessary.
///
/// # Errors
/// Fails if the folder or file cannot be written. The previous file then stays intact.
pub(crate) fn replace(path: &Path, content: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    }
    let mut temp = OsString::from(path);
    temp.push(".tmp");
    let write = || -> io::Result<()> {
        let mut file = File::create(&temp)?;
        file.write_all(content)?;
        file.sync_all()
    };
    write().map_err(|e| Error::io(&temp, e))?;
    fs::rename(&temp, path).map_err(|e| Error::io(path, e))
}
