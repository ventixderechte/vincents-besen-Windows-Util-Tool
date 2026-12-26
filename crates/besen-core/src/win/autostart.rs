//! Reads the places in the registry and the start menu whose entries start with Windows.

use super::{com::Com, from_wide, shell};
use crate::{Error, Result};
use std::path::Path;
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND},
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ},
            Environment::ExpandEnvironmentStringsW,
        },
        UI::Shell::{IShellLinkW, SLGP_RAWPATH, ShellLink},
    },
    core::{HSTRING, Interface},
};
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE, Type};

/// Not documented. The task manager keeps here what the user turned off. It is only read.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

/// Windows allows no longer command line.
const LONGEST: usize = 1 << 15;

fn hive(all_users: bool) -> &'static Key {
    if all_users {
        LOCAL_MACHINE
    } else {
        CURRENT_USER
    }
}

/// Names and command lines. A command that is not text is `None`. A missing key has no entries.
///
/// # Errors
/// Fails if the key exists but cannot be read.
pub fn values(all_users: bool, key: &str) -> Result<Vec<(String, Option<String>)>> {
    let missing = [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND].map(|code| code.to_hresult());
    let key = match hive(all_users).open(key) {
        Ok(key) => key,
        Err(error) if missing.contains(&error.code()) => return Ok(vec![]),
        Err(error) => return Err(error.into()),
    };
    let values = key.values()?;
    Ok(values
        .map(|(name, value)| {
            let expands = value.ty() == Type::ExpandString;
            let text = String::try_from(value).ok();
            let text = text.map(|text| if expands { expand(&text) } else { text });
            (name, text)
        })
        .collect())
}

/// The note about an entry, if there is one.
pub fn approval(all_users: bool, kind: &str, name: &str) -> Option<Vec<u8>> {
    let key = hive(all_users).open(format!(r"{APPROVED}\{kind}")).ok()?;
    let value = key.get_value(name).ok()?;
    Some(value.to_vec())
}

/// Files in the startup folder and what they start, as a command line. The target of a link is read,
/// not searched.
///
/// # Errors
/// Fails if the folder exists but cannot be read.
pub fn folder(all_users: bool) -> Result<Vec<(String, Option<String>)>> {
    let id = if all_users {
        &shell::FOLDERID_CommonStartup
    } else {
        &shell::FOLDERID_Startup
    };
    let folder = shell::known_folder(id)?;
    let _com = Com::new()?;
    let failed = |error| Error::io(&folder, error);
    let mut files = vec![];
    for entry in std::fs::read_dir(&folder).map_err(failed)? {
        let path = entry.map_err(failed)?.path();
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if name.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }
        let is_link = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"));
        let target = if is_link {
            link_target(&path)
                .inspect_err(|error| tracing::debug!(%error, "link not readable"))
                .ok()
                .filter(|(target, _)| !target.is_empty())
                .map(|(target, arguments)| {
                    format!("\"{target}\" {arguments}").trim_end().to_owned()
                })
        } else {
            Some(format!("\"{}\"", path.to_string_lossy()))
        };
        files.push((name, target));
    }
    Ok(files)
}

/// The program and its arguments. COM must be initialized.
fn link_target(path: &Path) -> Result<(String, String)> {
    let name = HSTRING::from(path.as_os_str());
    let mut target = [0u16; 1024];
    let mut arguments = vec![0u16; LONGEST];
    // SAFETY: COM is initialized by the caller. All arguments are live and the buffers are passed
    // with their real length. `Resolve`, which would search for the target, is not called.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?.Load(&name, STGM_READ)?;
        link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
        link.GetArguments(&mut arguments)?;
    }
    Ok((expand(&from_wide(&target)), expand(&from_wide(&arguments))))
}

/// Replaces variables such as `%windir%`. Returns the text unchanged if that fails.
pub fn expand(text: &str) -> String {
    let source = HSTRING::from(text);
    let mut buffer = vec![0u16; LONGEST];
    // SAFETY: the text is NUL-terminated and the buffer is passed with its real length.
    let length = unsafe { ExpandEnvironmentStringsW(&source, Some(&mut buffer)) } as usize;
    if length == 0 || length > buffer.len() {
        return text.to_owned();
    }
    from_wide(&buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_keys_are_empty() {
        assert!(
            values(false, r"Software\VincentsBesenTest\Missing")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn variables_are_replaced() {
        let path = expand(r"%windir%\a.exe");
        assert!(path.ends_with(r"\a.exe") && !path.contains('%'));
        assert_eq!(expand("100 %"), "100 %");
    }

    #[test]
    fn reads_the_target_of_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.lnk");
        // Longer than the limit of the window in Explorer.
        let arguments = format!("-x {}", "y".repeat(5000));
        let _com = Com::new().unwrap();
        // SAFETY: COM is initialized and all arguments are live.
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(&HSTRING::from(r"C:\gone\Müll.exe")).unwrap();
            link.SetArguments(&HSTRING::from(&arguments)).unwrap();
            let file = link.cast::<IPersistFile>().unwrap();
            file.Save(&HSTRING::from(path.as_os_str()), true).unwrap();
        }
        let expected = (r"C:\gone\Müll.exe".to_owned(), arguments);
        assert_eq!(link_target(&path).unwrap(), expected);
    }
}
