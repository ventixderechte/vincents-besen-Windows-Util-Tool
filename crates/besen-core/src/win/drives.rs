use super::from_wide;
use crate::Result;
use std::path::{Component, Path, Prefix};
use windows::{
    Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    },
    core::HSTRING,
};

// Documented return values of GetDriveTypeW.
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// Root path such as `C:\`.
    pub root: String,
    pub label: String,
    pub file_system: String,
    pub total: u64,
    pub free: u64,
}

impl Drive {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }
}

/// Whether the path lies on a drive of this computer, so that using it needs no network.
pub fn is_local(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let root = HSTRING::from(format!("{}:\\", letter as char));
    // SAFETY: `root` is a valid NUL-terminated string for the duration of the call.
    let kind = unsafe { GetDriveTypeW(&root) };
    kind == DRIVE_FIXED || kind == DRIVE_REMOVABLE
}

/// Lists local fixed and removable drives. Network drives are skipped because an unreachable
/// server would block the query; drives without a medium are skipped silently.
///
/// # Errors
/// Fails if Windows does not report any drive letters.
pub fn list() -> Result<Vec<Drive>> {
    // SAFETY: takes no arguments.
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        return Err(windows::core::Error::from_thread().into());
    }
    Ok((b'A'..=b'Z')
        .enumerate()
        .filter(|(bit, _)| mask & (1 << bit) != 0)
        .filter_map(|(_, letter)| query(&format!("{}:\\", letter as char)))
        .collect())
}

fn query(root: &str) -> Option<Drive> {
    let wide = HSTRING::from(root);
    // SAFETY: `wide` is a valid NUL-terminated string for the duration of the call.
    let kind = unsafe { GetDriveTypeW(&wide) };
    if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
        return None;
    }
    let (mut total, mut free) = (0u64, 0u64);
    // SAFETY: both out pointers refer to live local variables.
    unsafe { GetDiskFreeSpaceExW(&wide, None, Some(&mut total), Some(&mut free)) }.ok()?;

    let mut label = [0u16; 261];
    let mut file_system = [0u16; 261];
    // SAFETY: the buffers are passed as slices with their real length.
    let named = unsafe {
        GetVolumeInformationW(
            &wide,
            Some(&mut label),
            None,
            None,
            None,
            Some(&mut file_system),
        )
    };
    if let Err(error) = named {
        tracing::debug!(%error, "volume name not available");
    }
    Some(Drive {
        root: root.to_owned(),
        label: from_wide(&label),
        file_system: from_wide(&file_system),
        total,
        free,
    })
}
