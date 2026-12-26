use super::com::Com;
use crate::Result;
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
pub use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_CommonStartup, FOLDERID_Desktop, FOLDERID_Documents,
    FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_LocalAppDataLow, FOLDERID_Music,
    FOLDERID_OneDrive, FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_ProgramData,
    FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_Programs, FOLDERID_Recent,
    FOLDERID_RoamingAppData, FOLDERID_Startup, FOLDERID_Videos, FOLDERID_Windows,
};
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND, RECT},
        Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumeNameForVolumeMountPointW},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::{
            HiDpi::GetDpiForSystem,
            Input::KeyboardAndMouse::GetActiveWindow,
            Shell::{
                Common::ITEMIDLIST, FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR,
                FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem,
                KF_FLAG_DEFAULT, SHARD_PATHW, SHAddToRecentDocs, SHERB_NOCONFIRMATION,
                SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW, SHGetKnownFolderPath,
                SHOpenFolderAndSelectItems, SHParseDisplayName, SHQUERYRBINFO, SHQueryRecycleBinW,
                SIGDN_FILESYSPATH, ShellExecuteW,
            },
            WindowsAndMessaging::{
                MB_ICONERROR, MB_OK, MessageBoxW, SPI_GETWORKAREA, SW_SHOWNORMAL,
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
            },
        },
    },
    core::{GUID, HSTRING, PCWSTR, h, w},
};
use windows_registry::CURRENT_USER;

/// Resolves a known folder, independent of environment variables.
///
/// # Errors
/// Fails if Windows cannot resolve the folder, for example because it does not exist.
pub fn known_folder(id: &GUID) -> Result<PathBuf> {
    // SAFETY: `id` is a valid reference and no token is passed.
    let raw = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }?;
    // SAFETY: on success `raw` is a valid NUL-terminated string owned by us.
    let path = PathBuf::from(OsString::from_wide(unsafe { raw.as_wide() }));
    // SAFETY: the documentation requires freeing the string with CoTaskMemFree, exactly once.
    unsafe { CoTaskMemFree(Some(raw.as_ptr().cast())) };
    Ok(path)
}

/// Number of items and total size of all recycle bins of the current user.
///
/// # Errors
/// Fails if the shell cannot query the recycle bin.
pub fn recycle_bin() -> Result<(u64, u64)> {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a null path means all drives; `info` is live and its size field is set.
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }?;
    let (items, size) = (info.i64NumItems, info.i64Size);
    Ok((
        items.try_into().unwrap_or_default(),
        size.try_into().unwrap_or_default(),
    ))
}

/// How many bytes still fit into the recycle bin of the drive that `path` lies on, and how many
/// would fit if it was empty. Beyond that, Windows removes older items for good a moment later.
///
/// The limit is where Explorer keeps it, which is not documented. It is
/// only read. If it is missing, a twentieth of the drive is assumed, less than the usual default.
///
/// # Errors
/// Fails if the drive has no recycle bin or the shell does not answer.
pub(crate) fn recycle_bin_room(path: &Path) -> Result<(u64, u64)> {
    let root: PathBuf = path.components().take(2).collect();
    let root = HSTRING::from(root.as_os_str());
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    let mut volume = [0u16; 64];
    let mut total = 0;
    // SAFETY: the path and all results outlive the calls; the size field of `info` is set and the
    // buffer is passed with its real length.
    unsafe {
        SHQueryRecycleBinW(&root, &mut info)?;
        GetVolumeNameForVolumeMountPointW(&root, &mut volume)?;
        GetDiskFreeSpaceExW(&root, None, Some(&mut total), None)?;
    }
    // Looks like `\\?\Volume{…}\`, the settings are named after the part in braces.
    let volume = String::from_utf16_lossy(&volume);
    let id = volume
        .find('{')
        .zip(volume.find('}'))
        .and_then(|(start, end)| volume.get(start..=end))
        .unwrap_or_default();
    let key = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{id}");
    let megabytes = CURRENT_USER
        .open(key)
        .and_then(|key| key.get_u32("MaxCapacity"));
    let limit = megabytes.map_or(total / 20, |mb| u64::from(mb) * 1024 * 1024);
    let used = u64::try_from(info.i64Size).unwrap_or_default();
    Ok((limit.saturating_sub(used), limit))
}

/// Number of files and folders that Windows lists as recently used.
///
/// # Errors
/// Fails if the list cannot be read.
pub fn recent_items() -> Result<u64> {
    let folder = known_folder(&FOLDERID_Recent)?;
    let failed = |error| crate::Error::io(&folder, error);
    let mut count = 0;
    for entry in std::fs::read_dir(&folder).map_err(failed)? {
        let name = entry.map_err(failed)?.file_name();
        let extension = Path::new(&name).extension();
        count += u64::from(extension.is_some_and(|e| e.eq_ignore_ascii_case("lnk")));
    }
    Ok(count)
}

/// Asks Windows to forget which files and folders were used recently. The caller must have asked.
/// There is no result, so look at [`recent_items`] afterwards.
pub fn clear_recent_items() {
    // SAFETY: a null pointer is documented to mean "clear everything", whatever the flag says.
    unsafe { SHAddToRecentDocs(SHARD_PATHW.0 as u32, None) };
}

/// Permanently deletes everything in all recycle bins of the current user, without asking.
/// The caller must have asked.
///
/// # Errors
/// Fails if the shell cannot empty the recycle bin.
pub fn empty_recycle_bin() -> Result<()> {
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    let _com = Com::new()?;
    // SAFETY: no window is passed and a null path means all drives.
    let result = unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), flags) };
    Ok(result?)
}

/// Opens a folder in Explorer. Call it from a worker thread: it initializes COM for that thread.
///
/// # Errors
/// Fails if the path is not a directory or the shell refuses to open it.
pub fn open_folder(path: &Path) -> Result<()> {
    if !path.is_dir() {
        let source = std::io::ErrorKind::NotADirectory.into();
        return Err(crate::Error::io(path, source));
    }
    open(&HSTRING::from(path.as_os_str()))
}

/// Opens the page of the Windows settings where the user turns startup programs off and on.
/// Call it from a worker thread.
///
/// # Errors
/// Fails if the shell refuses.
pub fn open_startup_settings() -> Result<()> {
    open(h!("ms-settings:startupapps"))
}

/// Opens the list of services that comes with Windows. Windows may ask for permission first. Call
/// it from a worker thread.
///
/// # Errors
/// Fails if the shell refuses or the user declines.
pub fn open_service_manager() -> Result<()> {
    open_console("services.msc")
}

/// Opens the task scheduler that comes with Windows. Windows may ask for permission first. Call it
/// from a worker thread.
///
/// # Errors
/// Fails if the shell refuses or the user declines.
pub fn open_task_scheduler() -> Result<()> {
    open_console("taskschd.msc")
}

fn open_console(name: &str) -> Result<()> {
    let folder = super::elevate::system_folder()?;
    let list = format!("\"{}\"", folder.join(name).display());
    run(
        &HSTRING::from(folder.join("mmc.exe").as_path()),
        &HSTRING::from(list),
    )
}

fn open(file: &HSTRING) -> Result<()> {
    run(file, &HSTRING::new())
}

fn run(file: &HSTRING, arguments: &HSTRING) -> Result<()> {
    let _com = Com::new()?;
    // SAFETY: all strings are NUL-terminated and outlive the call.
    let code = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            file,
            arguments,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // The return value is not a real handle: values above 32 mean success.
    if code.0 as isize > 32 {
        Ok(())
    } else {
        Err(windows::core::Error::from_thread().into())
    }
}

/// Shows a file or folder in Explorer, selected within its parent folder. Never opens or starts
/// the file itself. Call it from a worker thread: it initializes COM for that thread.
///
/// # Errors
/// Fails if the object no longer exists or the shell cannot show it.
pub fn show_in_explorer(path: &Path) -> Result<()> {
    let _com = Com::new()?;
    let name = HSTRING::from(path.as_os_str());
    let mut item: *mut ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: `name` is NUL-terminated and `item` is live; both outlive the call.
    unsafe { SHParseDisplayName(&name, None, &mut item, 0, None) }?;
    // SAFETY: `item` is the valid list from above. Without children it names the item to select.
    let shown = unsafe { SHOpenFolderAndSelectItems(item, None, 0) };
    // SAFETY: the documentation requires freeing the list with CoTaskMemFree, exactly once.
    unsafe { CoTaskMemFree(Some(item.cast())) };
    Ok(shown?)
}

/// A window that dialogs belong to.
#[derive(Clone, Copy)]
pub struct Owner(isize);

impl Owner {
    /// The active window of the calling thread, so call it on the UI thread.
    pub fn active() -> Self {
        // SAFETY: takes no arguments.
        Self(unsafe { GetActiveWindow() }.0 as isize)
    }
}

/// Path of a shell item that stands for a file or folder.
pub(super) fn file_system_path(item: &IShellItem) -> Result<PathBuf> {
    // SAFETY: `item` is a live object.
    let raw = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }?;
    // SAFETY: on success `raw` is a valid NUL-terminated string owned by us.
    let path = PathBuf::from(OsString::from_wide(unsafe { raw.as_wide() }));
    // SAFETY: the documentation requires freeing the string with CoTaskMemFree, exactly once.
    unsafe { CoTaskMemFree(Some(raw.as_ptr().cast())) };
    Ok(path)
}

/// Lets the user choose a folder. Blocks until the dialog is closed, so call it from a worker
/// thread. Returns `None` if the user cancels.
///
/// # Errors
/// Fails if Windows cannot show the dialog.
pub fn pick_folder(owner: Owner, title: &str) -> Result<Option<PathBuf>> {
    let _com = Com::new()?;
    let title = HSTRING::from(title);
    // SAFETY: COM is initialized for this thread, all arguments outlive the calls. A window that
    // no longer exists is reported as an error.
    let item = unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let options = dialog.GetOptions()?;
        dialog.SetOptions(
            options
                | FOS_PICKFOLDERS
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_DONTADDTORECENT
                | FOS_NOCHANGEDIR,
        )?;
        dialog.SetTitle(&title)?;
        let window = (owner.0 != 0).then_some(HWND(owner.0 as *mut _));
        match dialog.Show(window) {
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
            result => result?,
        }
        dialog.GetResult()?
    };
    file_system_path(&item).map(Some)
}

/// Area of the primary screen in physical pixels without the taskbar: left, top, width, height.
///
/// # Errors
/// Fails if Windows does not report the area.
pub fn work_area() -> Result<(i32, i32, i32, i32)> {
    let mut area = RECT::default();
    // SAFETY: SPI_GETWORKAREA writes one RECT to the given pointer, which refers to a live variable.
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&raw mut area).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }?;
    Ok((
        area.left,
        area.top,
        area.right - area.left,
        area.bottom - area.top,
    ))
}

/// Scale factor of the primary screen, 1.0 at 96 DPI.
pub fn system_scale() -> f32 {
    // SAFETY: takes no arguments.
    unsafe { GetDpiForSystem() as f32 / 96.0 }
}

/// Last resort when the application window cannot be shown.
pub fn show_error(message: &str) {
    let text = HSTRING::from(message);
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe { MessageBoxW(None, &text, w!("Vincents Besen"), MB_OK | MB_ICONERROR) };
}
