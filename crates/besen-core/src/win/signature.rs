//! Checks digital signatures without network access. Files of Windows itself mostly carry no
//! signature but are listed in signed catalogs, so both are looked at.

use super::{
    drives, from_wide,
    fs::{
        ATTRIBUTE_OFFLINE, ATTRIBUTE_RECALL_ON_DATA_ACCESS, ATTRIBUTE_RECALL_ON_OPEN,
        ATTRIBUTE_REPARSE_POINT, Readable, Sharing,
    },
};
use std::{io, path::Path, ptr};
use windows::{
    Win32::{
        Foundation::{
            ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, HANDLE, HWND, TRUST_E_NOSIGNATURE,
            TRUST_E_PROVIDER_UNKNOWN, TRUST_E_SUBJECT_FORM_UNKNOWN,
        },
        Security::{
            Cryptography::{
                CERT_NAME_SIMPLE_DISPLAY_TYPE,
                Catalog::{
                    CATALOG_INFO, CryptCATAdminAcquireContext2,
                    CryptCATAdminCalcHashFromFileHandle2, CryptCATAdminEnumCatalogFromHash,
                    CryptCATAdminReleaseCatalogContext, CryptCATAdminReleaseContext,
                    CryptCATCatalogInfoFromContext,
                },
                CertGetNameStringW,
            },
            WinTrust::{
                DRIVER_ACTION_VERIFY, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_CATALOG_INFO,
                WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_DATA_UNION_CHOICE, WINTRUST_FILE_INFO,
                WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_CATALOG, WTD_CHOICE_FILE,
                WTD_REVOCATION_CHECK_NONE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
                WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvSignerFromChain,
                WTHelperProvDataFromStateData, WinVerifyTrust,
            },
        },
    },
    core::{HRESULT, HSTRING, PCWSTR},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signature {
    /// Windows trusts the signature. Contains the name in the certificate.
    Valid(String),
    Unsigned,
    /// There is a signature, but Windows does not trust it, for example because the file was
    /// changed. Whether the certificate was revoked is not checked.
    Untrusted,
    /// The file does not exist.
    Missing,
    /// On a network drive, only in the cloud, a link or not readable.
    NotChecked,
}

/// Reads the whole file, so call it from a worker thread.
pub fn check(path: &Path) -> Signature {
    if !drives::is_local(path) {
        return Signature::NotChecked;
    }
    let file = match Readable::open(path, Sharing::All) {
        Ok(file) => file,
        Err(error) if is_missing(&error) => return Signature::Missing,
        Err(_) => return Signature::NotChecked,
    };
    let unusual = ATTRIBUTE_REPARSE_POINT
        | ATTRIBUTE_OFFLINE
        | ATTRIBUTE_RECALL_ON_OPEN
        | ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    if !file
        .facts()
        .is_ok_and(|facts| facts.attributes & unusual == 0)
    {
        return Signature::NotChecked;
    }
    match embedded(path, &file) {
        Signature::Unsigned => catalog(path, &file).unwrap_or(Signature::Unsigned),
        result => result,
    }
}

fn is_missing(error: &io::Error) -> bool {
    let code = error.raw_os_error().map(|code| code as u32);
    code == Some(ERROR_FILE_NOT_FOUND.0) || code == Some(ERROR_PATH_NOT_FOUND.0)
}

fn embedded(path: &Path, file: &Readable) -> Signature {
    let name = HSTRING::from(path.as_os_str());
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(name.as_ptr()),
        hFile: file.raw(),
        ..Default::default()
    };
    // `info` and everything it points to live until the end of this function.
    verify(WTD_CHOICE_FILE, WINTRUST_DATA_0 { pFile: &mut info })
}

/// Runs the check of Windows. `subject` must fit `choice`, and what it points to must be live.
fn verify(choice: WINTRUST_DATA_UNION_CHOICE, subject: WINTRUST_DATA_0) -> Signature {
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: choice,
        Anonymous: subject,
        dwStateAction: WTD_STATEACTION_VERIFY,
        // Documented as the way to prevent any network access.
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: both callers pass a live structure of the matching type with its size set.
    let code = unsafe { WinVerifyTrust(HWND::default(), &mut action, (&raw mut data).cast()) };
    let result = match HRESULT(code) {
        HRESULT(0) => Signature::Valid(signer(data.hWVTStateData).unwrap_or_default()),
        TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN => {
            Signature::Unsigned
        }
        _ => Signature::Untrusted,
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: as above. This releases the state that the first call created.
    unsafe { WinVerifyTrust(HWND::default(), &mut action, (&raw mut data).cast()) };
    result
}

/// Name in the certificate of the first signer. The state must not have been closed yet.
fn signer(state: HANDLE) -> Option<String> {
    let mut name = [0u16; 256];
    // SAFETY: the state is open, and every pointer is checked before it is followed. All of them
    // belong to the state and stay valid until it is closed. The buffer has its real length.
    unsafe {
        let data = WTHelperProvDataFromStateData(state);
        if data.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(data, 0, false, 0).as_ref()?;
        if signer.csCertChain == 0 {
            return None;
        }
        let certificate = signer.pasCertChain.as_ref()?.pCert;
        if certificate.is_null() {
            return None;
        }
        CertGetNameStringW(
            certificate,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            None,
            Some(&mut name),
        );
    }
    Some(from_wide(&name)).filter(|name| !name.is_empty())
}

struct Admin(isize);

impl Drop for Admin {
    fn drop(&mut self) {
        // SAFETY: the context is valid and released exactly once.
        let _ = unsafe { CryptCATAdminReleaseContext(self.0, 0) };
    }
}

/// Looks for the file in the catalogs of Windows. `None` if none lists it.
fn catalog(path: &Path, file: &Readable) -> Option<Signature> {
    let mut admin = 0;
    // SAFETY: `admin` is live; without an algorithm Windows chooses it, as recommended.
    unsafe {
        CryptCATAdminAcquireContext2(
            &mut admin,
            Some(&DRIVER_ACTION_VERIFY),
            PCWSTR::null(),
            None,
            None,
        )
    }
    .ok()?;
    let admin = Admin(admin);
    let mut hash = vec![0u8; 64];
    let mut length = hash.len() as u32;
    // SAFETY: the file is open and the buffer is passed with its real length.
    unsafe {
        CryptCATAdminCalcHashFromFileHandle2(
            admin.0,
            file.raw(),
            &mut length,
            Some(hash.as_mut_ptr()),
            None,
        )
    }
    .ok()?;
    hash.truncate(length as usize);
    let tag: String = hash.iter().map(|byte| format!("{byte:02X}")).collect();
    let tag = HSTRING::from(tag);
    let name = HSTRING::from(path.as_os_str());
    let mut best = None;
    let mut previous = 0;
    loop {
        let link = if previous == 0 {
            None
        } else {
            Some(&raw mut previous)
        };
        // SAFETY: the context is valid. The previous entry is released by this call.
        let entry = unsafe { CryptCATAdminEnumCatalogFromHash(admin.0, &hash, None, link) };
        if entry == 0 {
            return best;
        }
        let mut info = CATALOG_INFO {
            cbStruct: size_of::<CATALOG_INFO>() as u32,
            ..Default::default()
        };
        // SAFETY: the entry is valid and `info` is live with its size set.
        if unsafe { CryptCATCatalogInfoFromContext(entry, &mut info, 0) }.is_ok() {
            let mut subject = WINTRUST_CATALOG_INFO {
                cbStruct: size_of::<WINTRUST_CATALOG_INFO>() as u32,
                pcwszCatalogFilePath: PCWSTR(info.wszCatalogFile.as_ptr()),
                pcwszMemberTag: PCWSTR(tag.as_ptr()),
                pcwszMemberFilePath: PCWSTR(name.as_ptr()),
                hMemberFile: file.raw(),
                pbCalculatedFileHash: hash.as_mut_ptr(),
                cbCalculatedFileHash: length,
                pcCatalogContext: ptr::null_mut(),
                hCatAdmin: admin.0,
                ..Default::default()
            };
            let result = verify(
                WTD_CHOICE_CATALOG,
                WINTRUST_DATA_0 {
                    pCatalog: &mut subject,
                },
            );
            if matches!(result, Signature::Valid(_)) {
                // SAFETY: both contexts are valid, and the loop ends here.
                let _ = unsafe { CryptCATAdminReleaseCatalogContext(admin.0, entry, 0) };
                return Some(result);
            }
            best = Some(result);
        }
        previous = entry;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::shell::{FOLDERID_Windows, known_folder};
    use std::{fs, path::PathBuf};

    fn windows(path: &str) -> PathBuf {
        known_folder(&FOLDERID_Windows).unwrap().join(path)
    }

    #[test]
    fn files_of_windows_are_signed_directly_or_by_catalog() {
        for path in [
            "explorer.exe",
            r"System32\ipconfig.exe",
            r"System32\cmd.exe",
        ] {
            let Signature::Valid(name) = check(&windows(path)) else {
                panic!("{path}: {:?}", check(&windows(path)));
            };
            assert!(name.starts_with("Microsoft"), "{path}: {name}");
        }
    }

    #[test]
    fn unsigned_changed_and_missing_files() {
        let own = std::env::current_exe().unwrap();
        assert_eq!(check(&own), Signature::Unsigned);
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(check(&dir.path().join("a.exe")), Signature::Missing);
        assert_eq!(check(&dir.path().join("a/b.exe")), Signature::NotChecked);
        assert_eq!(
            check(Path::new(r"\\server\share\a.exe")),
            Signature::NotChecked
        );
        let changed = dir.path().join("explorer.exe");
        let mut content = fs::read(windows("explorer.exe")).unwrap();
        let middle = content.len() / 2;
        content[middle] ^= 1;
        fs::write(&changed, content).unwrap();
        assert_eq!(check(&changed), Signature::Untrusted);
    }
}
