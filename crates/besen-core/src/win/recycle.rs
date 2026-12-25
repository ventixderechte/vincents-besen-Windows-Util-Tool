//! Moves files to the recycle bin through the shell.
//!
//! For drives without a recycle bin the shell would delete permanently, which a veto prevents. For
//! files larger than the bin it does so without giving notice [observed on build 26300]. That
//! can only be noticed afterwards, so `fsops::recycle` keeps a second name of the file.

use super::{
    com::Com,
    fs::{Readable, Sharing},
    shell::file_system_path,
};
use crate::{Error, Result};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::{
    Win32::{
        Foundation::E_ABORT,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::Shell::{
            FOF_NO_CONNECTED_ELEMENTS, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
            FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation,
            IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
            SHCreateItemFromParsingName, TSF_DELETE_RECYCLE_IF_POSSIBLE,
        },
    },
    core::{HRESULT, HSTRING, PCWSTR, Ref, implement},
};

#[implement(IFileOperationProgressSink)]
struct Guard {
    /// Set when the shell names the new place of the file in the recycle bin.
    recycled: Arc<AtomicBool>,
    expected: Identity,
}

/// Volume and number of a file.
pub(crate) type Identity = (u32, u64);

/// Which file the shell is really about to act on. Its idea of a path can differ from ours.
fn identity(item: &IShellItem) -> Result<Identity> {
    let path = file_system_path(item)?;
    let facts = Readable::open(&path, Sharing::All)
        .and_then(|file| file.facts())
        .map_err(|error| Error::io(path, error))?;
    Ok((facts.volume, facts.id))
}

type Done = windows::core::Result<()>;

impl IFileOperationProgressSink_Impl for Guard_Impl {
    fn PreDeleteItem(&self, flags: u32, item: Ref<IShellItem>) -> Done {
        if !identity(item.ok()?).is_ok_and(|found| found == self.expected) {
            return Err(E_ABORT.into());
        }
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            // The shell is about to delete permanently.
            return Err(E_ABORT.into());
        }
        Ok(())
    }

    fn PostDeleteItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        result: HRESULT,
        created: Ref<IShellItem>,
    ) -> Done {
        let moved = result.is_ok() && created.is_some();
        self.recycled.store(moved, Ordering::Relaxed);
        Ok(())
    }

    fn StartOperations(&self) -> Done {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Done {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Done {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Done {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Done {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Done {
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Done {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Done {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Done {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Done {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Done {
        Ok(())
    }
    fn ResetTimer(&self) -> Done {
        Ok(())
    }
    fn PauseTimer(&self) -> Done {
        Ok(())
    }
    fn ResumeTimer(&self) -> Done {
        Ok(())
    }
}

/// Moves the file `expected` at `path` to the recycle bin without asking. The caller must have asked and must have
/// checked the file and secured it against permanent deletion. Initializes COM for the calling thread.
///
/// # Errors
/// Fails if the shell refuses, if it would act on another file or if the file was deleted permanently.
pub(crate) fn recycle(path: &Path, expected: Identity) -> Result<()> {
    let _com = Com::new()?;
    let name = HSTRING::from(path.as_os_str());
    let recycled = Arc::new(AtomicBool::new(false));
    let guard: IFileOperationProgressSink = Guard {
        recycled: recycled.clone(),
        expected,
    }
    .into();
    // Without "no connected elements", the shell would take the folder `x_files` along with `x.htm`.
    let flags = FOFX_RECYCLEONDELETE
        | FOF_NO_CONNECTED_ELEMENTS
        | FOF_NOCONFIRMATION
        | FOF_SILENT
        | FOF_NOERRORUI
        | FOFX_EARLYFAILURE;
    // SAFETY: COM is initialized for this thread as an apartment, as the interface requires. All
    // arguments are live objects of the declared types and outlive the calls.
    let aborted = unsafe {
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        operation.SetOperationFlags(flags)?;
        let item: IShellItem = SHCreateItemFromParsingName(&name, None)?;
        operation.DeleteItem(&item, &guard)?;
        let performed = operation.PerformOperations();
        // Has to be asked in any case: success can also mean "stopped".
        let aborted = operation.GetAnyOperationsAborted()?.as_bool();
        performed?;
        aborted
    };
    if aborted || !recycled.load(Ordering::Relaxed) {
        return Err(windows::core::Error::from(E_ABORT).into());
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::disallowed_methods, reason = "tests remove their own files")]
mod tests {
    use super::*;
    use std::fs;

    /// Uses the real recycle bin, but only with its own files, and removes them from there again.
    #[test]
    #[ignore = "uses the real recycle bin"]
    fn real_recycle_bin() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Besen-Test Müll.htm");
        fs::write(&path, "duplicate").unwrap();
        let connected = dir.path().join("Besen-Test Müll_files");
        fs::create_dir(&connected).unwrap();
        fs::write(connected.join("a.txt"), "keep").unwrap();
        let held = Readable::open(&path, Sharing::Recyclable).unwrap();
        let facts = held.facts().unwrap();
        // Another file than expected stays.
        assert!(recycle(&path, (facts.volume, facts.id + 1)).is_err());
        assert!(path.exists());
        let (before, _) = crate::win::shell::recycle_bin_room(&path).unwrap();
        recycle(&path, (facts.volume, facts.id)).unwrap();
        let started = std::time::Instant::now();
        let (after, limit) = crate::win::shell::recycle_bin_room(&path).unwrap();
        println!(
            "room {before} -> {after} of {limit}, asked in {:?}",
            started.elapsed()
        );
        assert!(after < before && before <= limit);
        assert!(!path.exists());
        assert!(connected.join("a.txt").exists());
        let bin = held.final_path().unwrap();
        println!("now at {}", bin.display());
        assert!(crate::fsops::is_in_recycle_bin(&bin));
        assert_eq!(fs::read_to_string(&bin).unwrap(), "duplicate");
        drop(held);
        let name = bin.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("$R"));
        let info = bin.with_file_name(name.replacen("$R", "$I", 1));
        fs::remove_file(&bin).unwrap();
        fs::remove_file(info).unwrap();
    }
}
