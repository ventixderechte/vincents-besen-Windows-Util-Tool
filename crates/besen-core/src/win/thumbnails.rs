//! The cache of thumbnails and icons, handled by the cleanup handler that belongs to Windows.
//! It is the one that Disk Cleanup lists as "Thumbnails". Explorer keeps the files open, so they
//! are left to this handler instead of being deleted directly.

use super::{com::Com, shell};
use crate::Result;
use std::path::{Component, Path};
use windows::{
    Win32::{
        Foundation::E_FAIL,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CLSIDFromString, CoCreateInstance, CoTaskMemFree},
            Registry::HKEY,
        },
        UI::LegacyWindowsEnvironmentFeatures::{
            EMPTY_VOLUME_CACHE_FLAGS, IEmptyVolumeCache, IEmptyVolumeCacheCallBack,
            IEmptyVolumeCacheCallBack_Impl,
        },
    },
    core::{HSTRING, PCWSTR, PWSTR, implement},
};
use windows_registry::{Key, LOCAL_MACHINE};

const HANDLER: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VolumeCaches\Thumbnail Cache";

/// The handler expects somebody who listens to its progress.
#[implement(IEmptyVolumeCacheCallBack)]
struct Listener;

impl IEmptyVolumeCacheCallBack_Impl for Listener_Impl {
    fn ScanProgress(&self, _: u64, _: u32, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn PurgeProgress(&self, _: u64, _: u64, _: u32, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
}

struct Handler {
    cache: IEmptyVolumeCache,
    listener: IEmptyVolumeCacheCallBack,
    // Dropped after the objects above.
    _key: Key,
    _com: Com,
}

impl Handler {
    fn open() -> Result<Self> {
        let com = Com::new()?;
        let key = LOCAL_MACHINE.open(HANDLER)?;
        let class = HSTRING::from(key.get_string("")?);
        // SAFETY: `class` is a NUL-terminated string that outlives the call.
        let class = unsafe { CLSIDFromString(&class) }?;
        // SAFETY: COM is initialized; the interface type matches the requested one.
        let cache: IEmptyVolumeCache =
            unsafe { CoCreateInstance(&class, None, CLSCTX_INPROC_SERVER) }?;

        let profile = shell::known_folder(&shell::FOLDERID_LocalAppData)?;
        let volume = HSTRING::from(volume_root(&profile).as_path());
        let (mut name, mut description) = (PWSTR::null(), PWSTR::null());
        // No flags: neither "out of disk space" nor the settings mode, which would clean at once.
        let mut flags = EMPTY_VOLUME_CACHE_FLAGS(0);
        // SAFETY: the key stays open as long as the handler; all out parameters are live.
        let result = unsafe {
            cache.Initialize(
                HKEY(key.as_raw()),
                &volume,
                &mut name,
                &mut description,
                &mut flags,
            )
        };
        for text in [name, description] {
            // SAFETY: null or allocated by the handler with CoTaskMemAlloc, and freed only here.
            unsafe { CoTaskMemFree(Some(text.as_ptr().cast())) };
        }
        result?;
        Ok(Self {
            cache,
            listener: Listener.into(),
            _key: key,
            _com: com,
        })
    }

    fn size(&self) -> Result<u64> {
        let mut size = 0;
        // SAFETY: the handler is initialized, `size` is live and the listener is a valid object.
        unsafe { self.cache.GetSpaceUsed(&mut size, &self.listener) }?;
        // -1 means "unknown" according to the documentation.
        if size == u64::MAX {
            return Err(windows::core::Error::from_hresult(E_FAIL).into());
        }
        Ok(size)
    }
}

impl Drop for Handler {
    fn drop(&mut self) {
        // SAFETY: the handler is initialized and not used afterwards. Its answer, whether the
        // registration should be removed, is deliberately ignored.
        if let Err(error) = unsafe { self.cache.Deactivate() } {
            tracing::debug!(%error, "thumbnail handler could not be deactivated");
        }
    }
}

/// `C:\` for a path on drive C.
fn volume_root(path: &Path) -> std::path::PathBuf {
    path.components()
        .take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
        .collect()
}

/// Size of the cache in bytes.
///
/// # Errors
/// Fails if Windows has no such handler or it does not know the size.
pub fn size() -> Result<u64> {
    Handler::open()?.size()
}

/// Empties the cache without asking. The caller must have asked.
/// Windows creates thumbnails and icons again when they are needed.
///
/// # Errors
/// Fails if Windows has no such handler or it cannot clean up.
pub fn empty() -> Result<()> {
    let handler = Handler::open()?;
    // SAFETY: the handler is initialized and the listener is a valid object. -1 means everything.
    Ok(unsafe { handler.cache.Purge(u64::MAX, &handler.listener) }?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_root_keeps_only_the_drive() {
        assert_eq!(volume_root(Path::new(r"C:\Users\a")), Path::new(r"C:\"));
    }

    /// Only asks for the size and changes nothing.
    #[test]
    fn size_can_be_queried_repeatedly() {
        if LOCAL_MACHINE.open(HANDLER).is_err() {
            eprintln!("übersprungen: Bereinigungshandler ist nicht registriert");
            return;
        }
        size().unwrap();
        size().unwrap();
    }
}
