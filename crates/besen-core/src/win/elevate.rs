//! Processes and administrator rights.

use super::com::Com;
use crate::Result;
use std::{
    ffi::OsString,
    io,
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HANDLE, HWND},
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::{
            Environment::SetEnvironmentVariableW,
            LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories},
            SystemInformation::{GetSystemDirectoryW, GetSystemWindowsDirectoryW},
            Threading::{
                GetCurrentProcess, GetProcessId, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
            },
        },
        UI::{
            Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
            WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, SW_HIDE},
        },
    },
    core::{HSTRING, PWSTR, w},
};

/// Longest path Windows supports, in UTF-16 units.
const LONGEST_PATH: usize = 32_768;

/// A process that is held open, so its number cannot be given to another one.
#[derive(Debug)]
pub struct Process(OwnedHandle);

impl Process {
    /// # Errors
    /// Fails if there is no such process or it may not be queried.
    pub fn open(id: u32) -> io::Result<Self> {
        let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        // SAFETY: no pointers are passed.
        let handle = unsafe { OpenProcess(rights, false, id) }?;
        // SAFETY: the handle is valid and owned by nobody else.
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(handle.0) }))
    }

    /// # Errors
    /// Fails if Windows refuses the query.
    pub fn current() -> io::Result<Self> {
        Self::open(std::process::id())
    }

    /// 0 if Windows does not tell it.
    pub fn id(&self) -> u32 {
        // SAFETY: the handle is open.
        unsafe { GetProcessId(self.handle()) }
    }

    /// Path of the program file.
    ///
    /// # Errors
    /// Fails if Windows refuses the query.
    pub fn program(&self) -> io::Result<PathBuf> {
        let mut buffer = vec![0u16; LONGEST_PATH];
        let mut length = buffer.len() as u32;
        // SAFETY: the buffer is passed with its real length.
        unsafe {
            QueryFullProcessImageNameW(
                self.handle(),
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut length,
            )
        }?;
        Ok(OsString::from_wide(&buffer[..length as usize]).into())
    }

    pub(super) fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
}

/// Starts a program with administrator rights. Windows asks the user first.
/// Returns `None` if the user declines.
///
/// # Errors
/// Fails if Windows cannot start the program.
pub fn run_as_administrator(program: &Path, parameters: &str) -> Result<Option<Process>> {
    let _com = Com::new()?;
    let (file, parameters) = (
        HSTRING::from(program.as_os_str()),
        HSTRING::from(parameters),
    );
    let folder = HSTRING::from(system_folder()?.as_path());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        hwnd: own_foreground_window().unwrap_or_default(),
        lpVerb: w!("runas"),
        lpFile: windows::core::PCWSTR(file.as_ptr()),
        lpParameters: windows::core::PCWSTR(parameters.as_ptr()),
        lpDirectory: windows::core::PCWSTR(folder.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: the size field is set and all strings outlive the call.
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) if !info.hProcess.is_invalid() => {
            // SAFETY: SEE_MASK_NOCLOSEPROCESS makes us the only owner of this handle.
            let handle = unsafe { OwnedHandle::from_raw_handle(info.hProcess.0) };
            Ok(Some(Process(handle)))
        }
        Ok(()) => {
            Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_HANDLE).into())
        }
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// The question of Windows only comes to the front if it belongs to the active window.
fn own_foreground_window() -> Option<HWND> {
    // SAFETY: takes no arguments.
    let window = unsafe { GetForegroundWindow() };
    let mut owner = 0;
    // SAFETY: an invalid window is allowed and `owner` is live.
    unsafe { GetWindowThreadProcessId(window, Some(&mut owner)) };
    (owner == std::process::id()).then_some(window)
}

/// Whether this process has administrator rights.
///
/// # Errors
/// Fails if Windows refuses the query.
pub fn is_elevated() -> Result<bool> {
    let mut token = HANDLE::default();
    // SAFETY: the pseudo handle is always valid and `token` is live.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }?;
    // SAFETY: the handle is valid and owned by nobody else.
    let token = unsafe { OwnedHandle::from_raw_handle(token.0) };
    let mut elevation = TOKEN_ELEVATION::default();
    let mut length = 0;
    // SAFETY: the structure belongs to this information class and is passed with its real size.
    unsafe {
        GetTokenInformation(
            HANDLE(token.as_raw_handle()),
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut length,
        )
    }?;
    Ok(elevation.TokenIsElevated != 0)
}

/// Removes influence of the user on this process. Call it before anything else, in particular
/// before the first known folder is resolved: Windows remembers the first answer.
///
/// Environment variables of an elevated process can come from the registry of the user. Windows
/// stores the location of `ProgramData` as `%SystemDrive%\ProgramData`, so a changed variable
/// would lead somewhere else.
///
/// # Errors
/// Fails if Windows refuses one of the changes.
pub fn shed_user_influence() -> Result<()> {
    // SAFETY: no pointers are passed.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) }?;
    // SAFETY: the buffer is passed with its real length.
    let windows = folder_from(|buffer| unsafe { GetSystemWindowsDirectoryW(Some(buffer)) })?;
    let drive: PathBuf = windows.components().take(1).collect();
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe { SetEnvironmentVariableW(w!("SystemDrive"), &HSTRING::from(drive.as_path())) }?;
    Ok(())
}

pub(super) fn system_folder() -> Result<PathBuf> {
    // SAFETY: the buffer is passed with its real length.
    folder_from(|buffer| unsafe { GetSystemDirectoryW(Some(buffer)) })
}

fn folder_from(query: impl FnOnce(&mut [u16]) -> u32) -> Result<PathBuf> {
    let mut buffer = vec![0u16; LONGEST_PATH];
    match query(&mut buffer) as usize {
        n if n > 0 && n < buffer.len() => Ok(OsString::from_wide(&buffer[..n]).into()),
        _ => Err(windows::core::Error::from_thread().into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::shell::{FOLDERID_ProgramData, FOLDERID_Windows, known_folder};
    use std::process::Command;

    const FIX: &str = "BESEN_TEST_FIX";

    /// Runs in a process of its own, because it depends on the environment and because Windows
    /// remembers the first answer.
    #[test]
    #[ignore = "started by a_changed_system_drive_has_no_effect"]
    fn child_with_changed_system_drive() {
        if std::env::var_os(FIX).is_some() {
            shed_user_influence().unwrap();
        }
        let drive = |path: PathBuf| path.components().next().map(|c| c.as_os_str().to_owned());
        assert_eq!(
            drive(known_folder(&FOLDERID_ProgramData).unwrap()),
            drive(known_folder(&FOLDERID_Windows).unwrap())
        );
    }

    #[test]
    fn a_changed_system_drive_has_no_effect() {
        let run = |fix: bool| {
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--exact",
                    "win::elevate::tests::child_with_changed_system_drive",
                    "--ignored",
                ])
                .env("SystemDrive", "Q:");
            if fix {
                command.env(FIX, "1");
            }
            let output = command.output().unwrap();
            let text = String::from_utf8_lossy(&output.stdout).into_owned();
            assert!(text.contains("running 1 test"), "{text}");
            output.status.success()
        };
        assert!(!run(false), "the variable has no influence any more");
        assert!(run(true));
    }

    #[test]
    fn process_knows_its_program_and_number() {
        let process = Process::current().unwrap();
        assert_eq!(process.id(), std::process::id());
        let program = process.program().unwrap().canonicalize().unwrap();
        let expected = std::env::current_exe().unwrap().canonicalize().unwrap();
        assert_eq!(program, expected);
        is_elevated().unwrap();
    }
}
