//! Mouse and power plan of the current user.

use crate::Result;
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        System::Power::{PowerGetActiveScheme, PowerReadFriendlyName, PowerSetActiveScheme},
        UI::WindowsAndMessaging::{
            SPI_GETMOUSE, SPI_SETMOUSE, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW,
        },
    },
    core::GUID,
};

/// Two thresholds and the acceleration.
///
/// # Errors
/// Fails if Windows does not tell.
pub fn mouse() -> Result<[i32; 3]> {
    let mut values = [0i32; 3];
    // SAFETY: Windows writes three integers, exactly as many as there are.
    unsafe {
        SystemParametersInfoW(
            SPI_GETMOUSE,
            0,
            Some(values.as_mut_ptr().cast()),
            Default::default(),
        )
    }?;
    Ok(values)
}

/// Takes effect at once and stays after a restart.
///
/// # Errors
/// Fails if Windows refuses the change.
pub fn set_mouse(mut values: [i32; 3]) -> Result<()> {
    // SAFETY: Windows reads three integers, exactly as many as there are.
    unsafe {
        SystemParametersInfoW(
            SPI_SETMOUSE,
            0,
            Some(values.as_mut_ptr().cast()),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    }?;
    Ok(())
}

/// # Errors
/// Fails if Windows does not tell.
pub fn power_plan() -> Result<GUID> {
    let mut plan = std::ptr::null_mut();
    // SAFETY: Windows allocates the result. It is only used after success and freed once.
    unsafe {
        PowerGetActiveScheme(None, &mut plan).ok()?;
        let result = *plan;
        LocalFree(Some(HLOCAL(plan.cast())));
        Ok(result)
    }
}

/// Computers with Modern Standby only know plans that are derived from "Balanced".
pub fn has_power_plan(plan: &GUID) -> bool {
    let mut size = 0;
    // SAFETY: without a buffer, only the size of the name is written.
    unsafe { PowerReadFriendlyName(None, Some(plan), None, None, None, &mut size) }.is_ok()
        && size > 0
}

/// # Errors
/// Fails if there is no such plan or Windows refuses the change.
pub fn set_power_plan(plan: &GUID) -> Result<()> {
    // SAFETY: the identifier is live for the duration of the call.
    unsafe { PowerSetActiveScheme(None, Some(plan)) }.ok()?;
    Ok(())
}
