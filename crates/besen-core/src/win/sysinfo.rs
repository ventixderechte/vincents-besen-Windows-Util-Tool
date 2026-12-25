use super::from_wide;
use crate::{
    Result,
    lang::{self, Language},
};
use windows::{
    UI::ViewManagement::{UIColorType, UISettings},
    Wdk::System::SystemServices::RtlGetVersion,
    Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME},
        Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, IDXGIFactory1,
        },
        System::SystemInformation::{
            GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX, OSVERSIONINFOW,
        },
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    },
    core::PWSTR,
};
use windows_registry::LOCAL_MACHINE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
}

pub struct VersionStrings {
    pub product_name: String,
    pub display_version: Option<String>,
    pub revision: Option<u32>,
}

/// Current local date and time such as `25.12.2026, 01:05`, in English `2026-12-25, 01:05`.
pub fn local_time() -> String {
    // SAFETY: the function has no preconditions.
    let t = unsafe { GetLocalTime() };
    format!("{}, {:02}:{:02}", date(&t), t.wHour, t.wMinute)
}

/// Day of a Windows FILETIME value in the time zone of the user, only for display.
pub fn local_date(time: i64) -> Option<String> {
    let time = u64::try_from(time).ok()?;
    let time = FILETIME {
        dwLowDateTime: time as u32,
        dwHighDateTime: (time >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: all pointers refer to live local variables.
    unsafe {
        FileTimeToSystemTime(&time, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(date(&local))
}

fn date(t: &SYSTEMTIME) -> String {
    match lang::current() {
        Language::German => format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear),
        // Unambiguous for readers from all countries.
        Language::English => format!("{}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay),
    }
}

/// Whether the user has chosen dark colors for apps. Windows documents this way of finding out:
/// the text color is bright then.
pub fn prefers_dark() -> bool {
    let text = UISettings::new().and_then(|s| s.GetColorValue(UIColorType::Foreground));
    text.is_ok_and(|c| 5 * u32::from(c.G) + 2 * u32::from(c.R) + u32::from(c.B) > 8 * 128)
}

/// Name of the display language that the user prefers, such as `de-DE`.
pub fn ui_language() -> Option<String> {
    let (mut count, mut buffer) = (0, [0u16; 256]);
    let mut length = buffer.len() as u32;
    // SAFETY: the buffer is passed with its real length, all pointers refer to live variables.
    unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut length,
        )
    }
    .ok()?;
    // Several names follow each other, the preferred one first.
    Some(from_wide(&buffer)).filter(|name| !name.is_empty())
}

/// # Errors
/// Fails if Windows does not report its version.
pub fn build_number() -> Result<u32> {
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a live structure whose size field is set as documented.
    unsafe { RtlGetVersion(&mut info) }.ok()?;
    Ok(info.dwBuildNumber)
}

/// # Errors
/// Fails if the registry key or the product name is missing.
pub fn version_strings() -> Result<VersionStrings> {
    let key = LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")?;
    Ok(VersionStrings {
        product_name: key.get_string("ProductName")?,
        display_version: key.get_string("DisplayVersion").ok(),
        revision: key.get_u32("UBR").ok(),
    })
}

/// # Errors
/// Fails if the registry does not contain a processor name.
pub fn cpu_name() -> Result<String> {
    let key = LOCAL_MACHINE.open(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")?;
    Ok(key.get_string("ProcessorNameString")?.trim().to_owned())
}

/// # Errors
/// Fails if Windows does not report the memory status.
pub fn memory() -> Result<Memory> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is a live structure whose length field is set as documented.
    unsafe { GlobalMemoryStatusEx(&mut status) }?;
    Ok(Memory {
        total: status.ullTotalPhys,
        available: status.ullAvailPhys,
    })
}

/// Names of the hardware graphics adapters without duplicates.
///
/// # Errors
/// Fails if DXGI is not available.
pub fn gpu_names() -> Result<Vec<String>> {
    // SAFETY: no preconditions; the returned interface is reference counted.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }?;
    let mut names = Vec::new();
    for index in 0.. {
        // SAFETY: `factory` is a valid interface; the end is reported as an error value.
        let adapter = match unsafe { factory.EnumAdapters1(index) } {
            Ok(adapter) => adapter,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(e) => return Err(e.into()),
        };
        // SAFETY: `adapter` is a valid interface.
        let desc = unsafe { adapter.GetDesc1() }?;
        let name = from_wide(&desc.Description);
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 && !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names)
}
