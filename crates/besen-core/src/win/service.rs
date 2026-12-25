//! Which services run and how they start.

use crate::Result;
use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::{ERROR_MORE_DATA, ERROR_SERVICE_DOES_NOT_EXIST},
        System::Services::{
            ChangeServiceConfigW, CloseServiceHandle, ENUM_SERVICE_STATUS_PROCESSW,
            ENUM_SERVICE_TYPE, EnumServicesStatusExW, OpenSCManagerW, OpenServiceW,
            QUERY_SERVICE_CONFIGW, QueryServiceConfig2W, QueryServiceConfigW, SC_ENUM_PROCESS_INFO,
            SC_HANDLE, SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE, SERVICE_ACTIVE,
            SERVICE_AUTO_START, SERVICE_CHANGE_CONFIG, SERVICE_CONFIG_DESCRIPTION,
            SERVICE_DEMAND_START, SERVICE_DESCRIPTIONW, SERVICE_DISABLED, SERVICE_ERROR,
            SERVICE_NO_CHANGE, SERVICE_QUERY_CONFIG, SERVICE_WIN32,
        },
    },
    core::{HSTRING, PCWSTR, PWSTR},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Start {
    Automatic,
    Manual,
    Disabled,
}

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is valid and closed only here. Nothing can be done about a failure.
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

/// `None` if there is no such service.
fn open(name: &str, access: u32) -> Result<Option<Handle>> {
    // SAFETY: null stands for this computer and its active database.
    let manager =
        Handle(unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) }?);
    // SAFETY: the manager is open and the name is a live, terminated string.
    match unsafe { OpenServiceW(manager.0, &HSTRING::from(name), access) } {
        Ok(service) => Ok(Some(Handle(service))),
        Err(error) if error.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// `None` if there is no such service.
///
/// # Errors
/// Fails if Windows does not tell, or if it is a driver that starts in another way.
pub fn start(name: &str) -> Result<Option<Start>> {
    let Some(service) = open(name, SERVICE_QUERY_CONFIG)? else {
        return Ok(None);
    };
    match config(&service, |config| config.dwStartType)? {
        SERVICE_AUTO_START => Ok(Some(Start::Automatic)),
        SERVICE_DEMAND_START => Ok(Some(Start::Manual)),
        SERVICE_DISABLED => Ok(Some(Start::Disabled)),
        _ => Err(windows::core::Error::from(windows::Win32::Foundation::E_UNEXPECTED).into()),
    }
}

/// Zeroed memory that is aligned for every structure in this file.
struct Buffer(Vec<u64>);

impl Buffer {
    fn new(bytes: usize) -> Self {
        Self(vec![0; bytes / size_of::<u64>()])
    }

    fn bytes(&mut self) -> &mut [u8] {
        let length = size_of_val(self.0.as_slice());
        // SAFETY: the same memory, exclusively borrowed. Every byte is initialized and any value
        // is valid for both types.
        unsafe { std::slice::from_raw_parts_mut(self.0.as_mut_ptr().cast(), length) }
    }
}

/// The documented maximum of the two calls below is 8 KB, Windows refuses more.
const CONFIG_BYTES: usize = 8 * 1024;

fn config<T>(service: &Handle, read: impl FnOnce(&QUERY_SERVICE_CONFIGW) -> T) -> Result<T> {
    let mut buffer = Buffer::new(CONFIG_BYTES);
    let start = buffer.bytes().as_mut_ptr().cast();
    let mut needed = 0;
    // SAFETY: the buffer is aligned and passed with its real size.
    unsafe { QueryServiceConfigW(service.0, Some(start), CONFIG_BYTES as u32, &mut needed) }?;
    // SAFETY: the call has filled in the structure at the beginning of the buffer, which outlives
    // the reference.
    Ok(read(unsafe { &*start }))
}

fn text(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: only called with strings that Windows has terminated and that are still in memory.
    String::from_utf16_lossy(unsafe { text.as_wide() })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub name: String,
    pub display: String,
    pub process: u32,
}

/// The services that run at the moment, without drivers.
///
/// # Errors
/// Fails if Windows does not list them.
pub fn running() -> Result<Vec<Running>> {
    // SAFETY: null stands for this computer and its active database.
    let manager = Handle(unsafe {
        OpenSCManagerW(
            PCWSTR::null(),
            PCWSTR::null(),
            SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE,
        )
    }?);
    let mut found = vec![];
    // The documented maximum.
    let mut buffer = Buffer::new(256 * 1024);
    let (mut needed, mut count, mut resume) = (0, 0, 0);
    loop {
        // SAFETY: the buffer is aligned and passed with its real size, the numbers are live.
        let result = unsafe {
            EnumServicesStatusExW(
                manager.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_ACTIVE,
                Some(buffer.bytes()),
                &mut needed,
                &mut count,
                Some(&mut resume),
                PCWSTR::null(),
            )
        };
        let more = match result {
            Ok(()) => false,
            // Without any entry it would never end.
            Err(error) if error.code() == ERROR_MORE_DATA.to_hresult() && count > 0 => true,
            Err(error) => return Err(error.into()),
        };
        // SAFETY: Windows has written this many entries to the beginning of the buffer.
        let entries = unsafe {
            std::slice::from_raw_parts(
                buffer
                    .bytes()
                    .as_ptr()
                    .cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            )
        };
        found.extend(entries.iter().map(|entry| Running {
            name: text(entry.lpServiceName),
            display: text(entry.lpDisplayName),
            process: entry.ServiceStatusProcess.dwProcessId,
        }));
        if !more {
            return Ok(found);
        }
    }
}

/// Command line and description of a service. `None` if it has disappeared.
///
/// # Errors
/// Fails if Windows does not tell.
pub fn about(name: &str) -> Result<Option<(String, String)>> {
    let Some(service) = open(name, SERVICE_QUERY_CONFIG)? else {
        return Ok(None);
    };
    let command = config(&service, |config| text(config.lpBinaryPathName))?;
    let mut buffer = Buffer::new(CONFIG_BYTES);
    let mut needed = 0;
    // SAFETY: the buffer is aligned and its length is part of the slice.
    let described = unsafe {
        QueryServiceConfig2W(
            service.0,
            SERVICE_CONFIG_DESCRIPTION,
            Some(buffer.bytes()),
            &mut needed,
        )
    };
    // Some services point to a text that does not exist.
    if described.is_err() {
        return Ok(Some((command, String::new())));
    }
    let start = buffer.bytes().as_ptr().cast::<SERVICE_DESCRIPTIONW>();
    // SAFETY: the call has filled in the structure at the beginning of the buffer.
    let description = text(unsafe { &*start }.lpDescription);
    Ok(Some((command, description)))
}

/// The library with the actual service, if the process only hosts it.
pub fn library(name: &str) -> Option<String> {
    let key = format!(r"SYSTEM\CurrentControlSet\Services\{name}\Parameters");
    let key = windows_registry::LOCAL_MACHINE.open(key).ok()?;
    key.get_string("ServiceDll").ok()
}

/// Needs administrator rights. A running service keeps running until it ends or Windows restarts.
///
/// # Errors
/// Fails if there is no such service or Windows refuses the change.
pub fn set_start(name: &str, start: Start) -> Result<()> {
    let service = open(name, SERVICE_CHANGE_CONFIG)?
        .ok_or_else(|| windows::core::Error::from(ERROR_SERVICE_DOES_NOT_EXIST.to_hresult()))?;
    let start = match start {
        Start::Automatic => SERVICE_AUTO_START,
        Start::Manual => SERVICE_DEMAND_START,
        Start::Disabled => SERVICE_DISABLED,
    };
    // SAFETY: the handle allows the change. Null and SERVICE_NO_CHANGE leave the rest as it is.
    unsafe {
        ChangeServiceConfigW(
            service.0,
            ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
            start,
            SERVICE_ERROR(SERVICE_NO_CHANGE),
            PCWSTR::null(),
            PCWSTR::null(),
            None,
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
        )
    }?;
    Ok(())
}
