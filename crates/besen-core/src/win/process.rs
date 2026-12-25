use super::from_wide;
use crate::Result;
use windows::Win32::{
    Foundation::{CloseHandle, ERROR_NO_MORE_FILES, HANDLE},
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    },
};

struct Snapshot(HANDLE);

impl Drop for Snapshot {
    fn drop(&mut self) {
        // SAFETY: the handle is valid and closed exactly once.
        if let Err(error) = unsafe { CloseHandle(self.0) } {
            tracing::debug!(%error, "snapshot handle could not be closed");
        }
    }
}

/// File names of all running programs, such as `firefox.exe`.
///
/// # Errors
/// Fails if Windows cannot list all processes. An incomplete list is never returned.
pub fn running() -> Result<Vec<String>> {
    // SAFETY: no pointers are passed; the handle is owned by `Snapshot`.
    let snapshot = Snapshot(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }?);
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut names = Vec::new();
    // SAFETY: the snapshot is valid and `entry` is live with its size field set.
    let mut more = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    loop {
        match more {
            Ok(()) => {}
            Err(e) if e.code() == ERROR_NO_MORE_FILES.to_hresult() => return Ok(names),
            Err(e) => return Err(e.into()),
        }
        names.push(from_wide(&entry.szExeFile));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_the_current_process() {
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().to_string_lossy().into_owned();
        assert!(super::running().unwrap().contains(&name));
    }
}
