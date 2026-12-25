//! Handle-based file access. Only [`Deletable::delete`] changes anything.

use crate::fsops::strip_verbatim;
use std::{
    ffi::{OsString, c_void},
    fs::File,
    io,
    mem::offset_of,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
};
#[cfg(test)]
use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};
use windows::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_COMPLETE_IF_OPLOCKED, FILE_OPEN, FILE_OPEN_FOR_BACKUP_INTENT,
            FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
        },
    },
    Win32::{
        Foundation::{
            ERROR_CANNOT_BREAK_OPLOCK, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER,
            ERROR_NO_MORE_FILES, ERROR_NOT_SUPPORTED, FILETIME, HANDLE, OBJ_CASE_INSENSITIVE,
            RtlNtStatusToDosError, STATUS_OPLOCK_BREAK_IN_PROGRESS, UNICODE_STRING, WIN32_ERROR,
        },
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ACCESS_RIGHTS, FILE_BASIC_INFO,
            FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
            FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX, FILE_DISPOSITION_INFO_EX_FLAGS,
            FILE_FLAGS_AND_ATTRIBUTES, FILE_ID_BOTH_DIR_INFO, FILE_INFO_BY_HANDLE_CLASS,
            FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_DELETE,
            FILE_SHARE_MODE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_DATA, FileBasicInfo,
            FileDispositionInfo, FileDispositionInfoEx, FileIdBothDirectoryInfo,
            GETFINALPATHNAMEBYHANDLE_FLAGS, GetFileInformationByHandle,
            GetFileInformationByHandleEx, GetFinalPathNameByHandleW, SYNCHRONIZE,
            SetFileInformationByHandle,
        },
        System::IO::IO_STATUS_BLOCK,
    },
    core::PWSTR,
};

pub const ATTRIBUTE_READONLY: u32 = 0x1;
pub const ATTRIBUTE_HIDDEN: u32 = 0x2;
pub const ATTRIBUTE_SYSTEM: u32 = 0x4;
pub const ATTRIBUTE_DIRECTORY: u32 = 0x10;
pub const ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
pub const ATTRIBUTE_OFFLINE: u32 = 0x1000;
pub const ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x4_0000;
pub const ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;

/// One directory entry. Times are Windows FILETIME values (100 ns since 1601).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: OsString,
    pub attributes: u32,
    /// Identifies the file within its volume.
    pub id: u64,
    /// Length of the content.
    pub size: u64,
    /// Space occupied on disk.
    pub allocated: u64,
    pub created: i64,
    pub modified: i64,
    /// Also moves when the file is renamed, moved or gets other attributes.
    pub changed: i64,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.attributes & ATTRIBUTE_DIRECTORY != 0
    }
}

/// What Windows reports about an open file or folder right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    pub attributes: u32,
    pub volume: u32,
    pub id: u64,
    pub size: u64,
    pub modified: i64,
    /// Number of names (hard links) the file has.
    pub links: u32,
}

fn handle(file: &File) -> HANDLE {
    HANDLE(file.as_raw_handle())
}

/// Keeps the plain Win32 code, so that callers can tell the reasons apart.
fn plain(error: windows::core::Error) -> io::Error {
    match WIN32_ERROR::from_error(&error) {
        Some(code) => io::Error::from_raw_os_error(code.0 as i32),
        None => error.into(),
    }
}

/// Opens an existing file or folder. A link is opened itself, never its target.
///
/// `CreateFileW` waits if another program holds an oplock, which is a promise of Windows to ask
/// that program first. It may never answer, and so stop a cleanup forever. Only `NtCreateFile` can
/// be told not to wait. Windows does not reinterpret its paths, so `..` or `/` never work here.
fn open_without_waiting(path: &Path, access: u32, share: u32) -> io::Result<File> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let plain_path = strip_verbatim(path);
    let on_drive = matches!(
        plain_path.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_))
    );
    if !on_drive || !plain_path.is_absolute() {
        return Err(invalid());
    }
    let mut name: Vec<u16> = r"\??\".encode_utf16().collect();
    name.extend(plain_path.as_os_str().encode_wide());
    let bytes = u16::try_from(name.len() * 2).map_err(|_| invalid())?;
    let name = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: PWSTR(name.as_mut_ptr()),
    };
    let object = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        ObjectName: &name,
        Attributes: OBJ_CASE_INSENSITIVE as _,
        ..Default::default()
    };
    let mut file = HANDLE::default();
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: `object`, the name behind it and both results live until the call returns.
    let result = unsafe {
        NtCreateFile(
            &mut file,
            FILE_ACCESS_RIGHTS(access | SYNCHRONIZE.0),
            &object,
            &mut status,
            None,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            FILE_SHARE_MODE(share),
            FILE_OPEN,
            FILE_OPEN_REPARSE_POINT
                | FILE_OPEN_FOR_BACKUP_INTENT
                | FILE_SYNCHRONOUS_IO_NONALERT
                | FILE_COMPLETE_IF_OPLOCKED,
            None,
            0,
        )
    };
    if result.is_err() {
        // SAFETY: takes no pointers.
        let code = unsafe { RtlNtStatusToDosError(result) };
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    // SAFETY: the handle is valid and owned by nobody else.
    let file = unsafe { File::from_raw_handle(file.0) };
    if result == STATUS_OPLOCK_BREAK_IN_PROGRESS {
        // Opened, but the other program has not agreed yet.
        return Err(io::Error::from_raw_os_error(
            ERROR_CANNOT_BREAK_OPLOCK.0 as i32,
        ));
    }
    Ok(file)
}

fn facts(file: &File) -> io::Result<Facts> {
    let join = |high: u32, low: u32| u64::from(high) << 32 | u64::from(low);
    let time = |t: FILETIME| join(t.dwHighDateTime, t.dwLowDateTime) as i64;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open and `info` is live.
    unsafe { GetFileInformationByHandle(handle(file), &mut info) }.map_err(plain)?;
    Ok(Facts {
        attributes: info.dwFileAttributes,
        volume: info.dwVolumeSerialNumber,
        id: join(info.nFileIndexHigh, info.nFileIndexLow),
        size: join(info.nFileSizeHigh, info.nFileSizeLow),
        modified: time(info.ftLastWriteTime),
        links: info.nNumberOfLinks,
    })
}

/// Where the opened object really is, with all links in parent folders resolved.
fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0u16; 512];
    loop {
        // SAFETY: the handle is open and the buffer is passed with its real length.
        let length = unsafe {
            GetFinalPathNameByHandleW(handle(file), &mut buffer, GETFINALPATHNAMEBYHANDLE_FLAGS(0))
        } as usize;
        match length {
            0 => return Err(io::Error::last_os_error()),
            n if n < buffer.len() => return Ok(OsString::from_wide(&buffer[..n]).into()),
            // The buffer was too small and `n` is the required size.
            n => buffer.resize(n + 1, 0),
        }
    }
}

/// An open directory. If the path names a link, the link itself is opened, never its target.
#[derive(Debug)]
pub struct Dir(File);

impl Dir {
    /// Other programs may keep reading, writing and deleting while we look.
    ///
    /// # Errors
    /// Fails if the directory does not exist or cannot be opened.
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::open_shared(
            path,
            FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0,
        )
    }

    /// Like [`Self::open`], but nobody can delete, rename or replace the directory until the
    /// value is dropped.
    ///
    /// # Errors
    /// Also fails if another program has already opened the directory for deletion.
    pub fn open_locked(path: &Path) -> io::Result<Self> {
        Self::open_shared(path, FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
    }

    fn open_shared(path: &Path, share: u32) -> io::Result<Self> {
        let access = FILE_LIST_DIRECTORY.0 | FILE_READ_ATTRIBUTES.0;
        open_without_waiting(path, access, share).map(Self)
    }

    /// # Errors
    /// Fails if Windows cannot read the information.
    pub fn facts(&self) -> io::Result<Facts> {
        facts(&self.0)
    }

    /// # Errors
    /// Fails if Windows cannot determine the path.
    pub fn final_path(&self) -> io::Result<PathBuf> {
        final_path(&self.0)
    }

    /// Lists all entries except `.` and `..`.
    ///
    /// # Errors
    /// Fails if reading is interrupted. No partial result is returned then.
    pub fn entries(&self) -> io::Result<Vec<Entry>> {
        // u64 elements guarantee the 8-byte alignment that the records require.
        let mut buffer = vec![0u64; 8 * 1024];
        let size = size_of_val(buffer.as_slice());
        let mut entries = Vec::new();
        loop {
            // SAFETY: the buffer is live, writable and passed with its size in bytes.
            let result = unsafe {
                GetFileInformationByHandleEx(
                    handle(&self.0),
                    FileIdBothDirectoryInfo,
                    buffer.as_mut_ptr().cast::<c_void>(),
                    size as u32,
                )
            };
            match result {
                Ok(()) => parse(&buffer, &mut entries)?,
                Err(e) if e.code() == ERROR_NO_MORE_FILES.to_hresult() => return Ok(entries),
                Err(e) => return Err(plain(e)),
            }
        }
    }
}

/// A file or folder opened exclusively, so that it can be checked and then deleted through the
/// same handle. Opening alone changes nothing. A link is opened itself, never its target.
pub struct Deletable(File);

impl Deletable {
    /// # Errors
    /// Fails if anybody else has the object open, if it is a running program, if it is
    /// write-protected or if the user may not delete it.
    pub fn open(path: &Path, is_dir: bool) -> io::Result<Self> {
        let mut access = DELETE.0 | FILE_READ_ATTRIBUTES.0;
        if !is_dir {
            // Windows refuses write access to running programs even if nobody holds a handle.
            // Without this they would only be noticed when deleting. Nothing is ever written.
            access |= FILE_WRITE_DATA.0;
        }
        open_without_waiting(path, access, 0).map(Self)
    }

    /// # Errors
    /// Fails if Windows cannot read the information.
    pub fn facts(&self) -> io::Result<Facts> {
        facts(&self.0)
    }

    /// # Errors
    /// Fails if Windows cannot determine the path.
    pub fn final_path(&self) -> io::Result<PathBuf> {
        final_path(&self.0)
    }

    /// Deletes exactly the opened object, wherever it may be by now.
    ///
    /// # Errors
    /// Fails if Windows refuses, for example because a folder is not empty.
    pub fn delete(self) -> io::Result<()> {
        let flags = FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0;
        let modern = FILE_DISPOSITION_INFO_EX {
            Flags: FILE_DISPOSITION_INFO_EX_FLAGS(flags),
        };
        let unsupported = [
            ERROR_INVALID_PARAMETER,
            ERROR_NOT_SUPPORTED,
            ERROR_INVALID_FUNCTION,
        ];
        match self.set(FileDispositionInfoEx, &modern) {
            Err(e) if unsupported.iter().any(|code| e.code() == code.to_hresult()) => {
                // File systems such as exFAT. The object disappears when the handle is closed.
                self.set(
                    FileDispositionInfo,
                    &FILE_DISPOSITION_INFO { DeleteFile: 1 },
                )
            }
            result => result,
        }
        .map_err(plain)
    }

    fn set<T>(&self, class: FILE_INFO_BY_HANDLE_CLASS, info: &T) -> windows::core::Result<()> {
        // SAFETY: `info` is live for the call. Both callers pass the structure of their class.
        unsafe {
            SetFileInformationByHandle(
                handle(&self.0),
                class,
                (&raw const *info).cast::<c_void>(),
                size_of::<T>() as u32,
            )
        }
    }
}

/// What others may do with a file while it is open here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sharing {
    /// Everything. For reading without getting in the way of anybody.
    All,
    /// Only reading: the file can neither be changed, renamed nor deleted.
    ReadOnly,
    /// Like `ReadOnly`, except that the file may be moved to the recycle bin.
    Recyclable,
}

/// A file opened for reading. A link is opened itself, never its target.
#[derive(Debug)]
pub struct Readable(File);

impl Readable {
    /// # Errors
    /// Fails if the file does not exist, may not be read or is in use in a way that `sharing`
    /// rules out.
    pub fn open(path: &Path, sharing: Sharing) -> io::Result<Self> {
        let share = match sharing {
            Sharing::All => FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            Sharing::ReadOnly => FILE_SHARE_READ,
            Sharing::Recyclable => FILE_SHARE_READ | FILE_SHARE_DELETE,
        };
        let access = FILE_READ_DATA.0 | FILE_READ_ATTRIBUTES.0;
        open_without_waiting(path, access, share.0).map(Self)
    }

    /// For other wrappers in this module. Only valid while `self` lives.
    pub(super) fn raw(&self) -> HANDLE {
        handle(&self.0)
    }

    /// Checks that nobody prevents the file from being moved or deleted. Changes nothing.
    ///
    /// # Errors
    /// Fails if another program forbids it at the moment or if the user has no right to do it.
    pub fn check_removable(path: &Path) -> io::Result<()> {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        open_without_waiting(path, DELETE.0 | FILE_READ_ATTRIBUTES.0, share.0).map(drop)
    }

    /// # Errors
    /// Fails if Windows cannot read the information.
    pub fn facts(&self) -> io::Result<Facts> {
        facts(&self.0)
    }

    /// When anything about the file changed. Programs that put back the time of the last
    /// modification usually leave this one alone.
    ///
    /// # Errors
    /// Fails if Windows cannot read the information.
    pub fn changed(&self) -> io::Result<i64> {
        let mut info = FILE_BASIC_INFO::default();
        // SAFETY: the handle is open, `info` is live and passed with the size of its class.
        unsafe {
            GetFileInformationByHandleEx(
                handle(&self.0),
                FileBasicInfo,
                (&raw mut info).cast::<c_void>(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )
        }
        .map_err(plain)?;
        Ok(info.ChangeTime)
    }

    /// # Errors
    /// Fails if Windows cannot determine the path.
    pub fn final_path(&self) -> io::Result<PathBuf> {
        final_path(&self.0)
    }
}

impl io::Read for Readable {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

impl io::Seek for Readable {
    fn seek(&mut self, position: io::SeekFrom) -> io::Result<u64> {
        self.0.seek(position)
    }
}

/// Reads the chain of records that Windows wrote into `buffer`, checking every bound.
fn parse(buffer: &[u64], entries: &mut Vec<Entry>) -> io::Result<()> {
    const HEADER: usize = size_of::<FILE_ID_BOTH_DIR_INFO>();
    const NAME: usize = offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
    let base = buffer.as_ptr().cast::<u8>();
    let size = size_of_val(buffer);
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let mut offset = 0usize;
    loop {
        if !offset.is_multiple_of(align_of::<FILE_ID_BOTH_DIR_INFO>()) || offset + HEADER > size {
            return Err(invalid());
        }
        // SAFETY: the check above keeps the aligned record inside the initialized buffer, and the
        // structure consists only of integers, so every bit pattern is valid.
        let record = unsafe { &*base.add(offset).cast::<FILE_ID_BOTH_DIR_INFO>() };
        let units = record.FileNameLength as usize / 2;
        if offset + NAME + units * 2 > size {
            return Err(invalid());
        }
        // SAFETY: the name lies inside the initialized buffer (checked above) and is 2-aligned
        // because both the record and the field offset are.
        let name = unsafe { std::slice::from_raw_parts(base.add(offset + NAME).cast(), units) };
        let name = OsString::from_wide(name);
        if name != "." && name != ".." {
            entries.push(Entry {
                name,
                attributes: record.FileAttributes,
                id: record.FileId as u64,
                size: record.EndOfFile.try_into().unwrap_or(0),
                allocated: record.AllocationSize.try_into().unwrap_or(0),
                created: record.CreationTime,
                modified: record.LastWriteTime,
                changed: record.ChangeTime,
            });
        }
        if record.NextEntryOffset == 0 {
            return Ok(());
        }
        offset += record.NextEntryOffset as usize;
    }
}

/// Sets all times of a file or folder, including the change time that `std` cannot set.
#[cfg(test)]
pub fn set_times(path: &Path, created: i64, modified: i64, changed: i64) {
    use windows::Win32::Storage::FileSystem::{
        FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES, FileBasicInfo,
    };
    let file = OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .unwrap();
    let info = FILE_BASIC_INFO {
        CreationTime: created,
        LastWriteTime: modified,
        ChangeTime: changed,
        // Zero leaves the access time and the attributes as they are.
        ..Default::default()
    };
    // SAFETY: `info` is live and matches the information class and size.
    unsafe {
        SetFileInformationByHandle(
            handle(&file),
            FileBasicInfo,
            (&raw const info).cast::<c_void>(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    }
    .unwrap();
}

/// Takes an oplock on a file: others who open it have to wait until the holder agrees.
/// The holder never does here. Ends with the returned value.
#[cfg(test)]
pub fn hold_oplock(path: &Path) -> File {
    use windows::Win32::{
        Foundation::ERROR_IO_PENDING,
        Storage::FileSystem::FILE_FLAG_OVERLAPPED,
        System::{IO::DeviceIoControl, IO::OVERLAPPED, Ioctl::FSCTL_REQUEST_BATCH_OPLOCK},
    };
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(FILE_FLAG_OVERLAPPED.0)
        .open(path)
        .unwrap();
    // Windows writes to it when the oplock ends, at an unknown time, so it lives forever.
    let overlapped = Box::leak(Box::new(OVERLAPPED::default()));
    // SAFETY: the handle is open and `overlapped` is never freed.
    let result = unsafe {
        DeviceIoControl(
            handle(&file),
            FSCTL_REQUEST_BATCH_OPLOCK,
            None,
            0,
            None,
            0,
            None,
            Some(overlapped),
        )
    };
    assert_eq!(
        result.unwrap_err().code(),
        ERROR_IO_PENDING.to_hresult(),
        "the oplock was not granted"
    );
    file
}
