use std::{ffi::OsStr, os::windows::ffi::OsStrExt};
use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};

/// Compares names the way Windows file systems do: by code unit, ignoring case.
pub fn eq_ignore_case(a: &OsStr, b: &OsStr) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    if a.is_ascii() && b.is_ascii() {
        return false;
    }
    let a: Vec<u16> = a.encode_wide().collect();
    let b: Vec<u16> = b.encode_wide().collect();
    // SAFETY: both strings are passed as slices with their real length.
    unsafe { CompareStringOrdinal(&a, &b, true) == CSTR_EQUAL }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_case_beyond_ascii() {
        let eq = |a: &str, b: &str| eq_ignore_case(a.as_ref(), b.as_ref());
        assert!(eq("Temp", "tEMP"));
        assert!(eq("Übergröße", "ÜBERGRÖßE"));
        assert!(!eq("Temp", "Temp2"));
        assert!(!eq("Müll", "Mull"));
        assert!(eq("", ""));
    }
}
