//! Safe access to the file system. `delete` is the only place that removes files.
//! Links are never followed, cloud files never opened, and no rule can lift the protection.

pub mod delete;
pub mod protect;
pub(crate) mod recycle;
pub mod walk;

use crate::win::text::eq_ignore_case;
use std::path::{Component, Path, PathBuf, Prefix};

/// Turns `\\?\C:\x` into `C:\x`. Other paths stay as they are.
pub fn strip_verbatim(path: &Path) -> PathBuf {
    let mut components = path.components();
    match components.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(letter) => {
                let mut plain = PathBuf::from(format!("{}:\\", letter as char));
                plain.extend(components.filter(|c| !matches!(c, Component::RootDir)));
                plain
            }
            _ => path.to_owned(),
        },
        _ => path.to_owned(),
    }
}

/// Whether `path` is `base` or lies below it. Compares whole components and ignores case.
/// Both paths must be absolute and in the same notation, see [`strip_verbatim`].
pub fn is_within(path: &Path, base: &Path) -> bool {
    let mut path = path.components();
    base.components().all(|expected| {
        path.next()
            .is_some_and(|actual| eq_ignore_case(actual.as_os_str(), expected.as_os_str()))
    })
}

/// Whether a resolved path lies on a drive of this computer. Windows resolves network paths,
/// including mapped drive letters, to `\\?\UNC\…`.
pub fn is_on_drive(resolved: &Path) -> bool {
    matches!(
        resolved.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::VerbatimDisk(_))
    )
}

/// Whether the shell and other programs understand this resolved path as it is. Windows drops dots
/// and spaces at the end of names, so that `Photos.` would become its neighbor `Photos`.
pub(crate) fn is_plain(path: &Path) -> bool {
    let path = strip_verbatim(path);
    let odd = |name: &std::ffi::OsStr| matches!(name.as_encoded_bytes().last(), Some(b'.' | b' '));
    !path.iter().any(odd) && std::path::absolute(&path).is_ok_and(|p| p.as_os_str() == path)
}

/// Whether a resolved path lies in the recycle bin of a drive.
pub(crate) fn is_in_recycle_bin(resolved: &Path) -> bool {
    let plain = strip_verbatim(resolved);
    let mut names = plain
        .components()
        .filter(|c| matches!(c, Component::Normal(_)));
    names
        .next()
        .is_some_and(|name| eq_ignore_case(name.as_os_str(), "$Recycle.Bin".as_ref()))
}

/// Whether both paths name the same place, ignoring case.
pub fn is_same(a: &Path, b: &Path) -> bool {
    is_within(a, b) && is_within(b, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbatim_prefix_is_removed_for_drives_only() {
        let strip = |p: &str| strip_verbatim(Path::new(p)).to_string_lossy().into_owned();
        assert_eq!(strip(r"\\?\C:\a\b"), r"C:\a\b");
        assert_eq!(strip(r"\\?\C:\"), r"C:\");
        assert_eq!(strip(r"C:\a"), r"C:\a");
        assert_eq!(strip(r"\\?\UNC\server\share\a"), r"\\?\UNC\server\share\a");
    }

    #[test]
    fn network_paths_are_not_on_a_drive() {
        assert!(is_on_drive(Path::new(r"\\?\C:\a")));
        for path in [
            r"\\?\UNC\server\share\a",
            r"\\server\share\a",
            r"\\?\Volume{1}\a",
            "a",
        ] {
            assert!(!is_on_drive(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn containment_is_decided_by_whole_components() {
        let within = |a: &str, b: &str| is_within(Path::new(a), Path::new(b));
        assert!(within(r"C:\Temp", r"C:\Temp"));
        assert!(within(r"c:\TEMP\a", r"C:\Temp"));
        assert!(!within(r"C:\Temporary\a", r"C:\Temp"));
        assert!(!within(r"D:\Temp\a", r"C:\Temp"));
        assert!(!within(r"C:\", r"C:\Temp"));
    }
}
