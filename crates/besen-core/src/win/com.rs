use crate::Result;
use std::marker::PhantomData;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};

/// COM is usable on this thread while the value exists. Declare it before any COM object, so that
/// it is dropped last.
pub struct Com(PhantomData<*const ()>);

impl Com {
    /// # Errors
    /// Fails if the thread already uses COM in another mode.
    pub fn new() -> Result<Self> {
        // SAFETY: balanced by CoUninitialize in `drop`, because `ok()?` only passes on success.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.ok()?;
        Ok(Self(PhantomData))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: `new` succeeded on this thread; the type cannot be sent to another one.
        unsafe { CoUninitialize() };
    }
}
