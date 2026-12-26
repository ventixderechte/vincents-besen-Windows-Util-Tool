//! Finds files of the user with identical content and moves selected copies to the recycle bin.
//!
//! Of every group at least one copy stays, and nothing is ever deleted for good.

mod remove;
mod search;
mod suggest;

pub use remove::{ConfirmedRemoval, RemovalPlan, Report, execute};
pub use search::{Found, Progress, find};
pub use suggest::{Keep, by_folder, by_space, type_name};

use crate::{
    fsops::{
        delete::PlannedEntry,
        protect::{Protection, is_personal},
        recycle::open_unchanged,
        strip_verbatim,
        walk::SkipReason,
    },
    win::fs::{Readable, Sharing},
};
use std::{ffi::OsStr, path::Path, path::PathBuf};

/// Smaller files hardly occupy any space, but there are lots of them.
pub const MIN_SIZE: u64 = 100 * 1024;

/// In addition to the types that count as personal.
const MORE_TYPES: [&str; 8] = ["arw", "dng", "heif", "iso", "m4v", "mpeg", "mpg", "msi"];

/// Passwords and keys. A backup copy of these is worth more than its space.
const SECRET_TYPES: [&str; 9] = [
    "asc", "gpg", "kdb", "kdbx", "key", "p12", "pem", "pfx", "ppk",
];

/// One of several files with the same content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    entry: PlannedEntry,
    created: i64,
    /// Time of the last change of any kind while the content was compared.
    changed: i64,
}

impl Copy {
    /// Opens the file if it is still the one that was compared.
    fn open(&self, protection: &Protection, sharing: Sharing) -> Result<Readable, SkipReason> {
        let file = open_unchanged(&self.entry, protection, sharing)?;
        match file.changed() {
            Ok(changed) if changed == self.changed => Ok(file),
            Ok(_) => Err(SkipReason::Changed),
            Err(error) => Err(SkipReason::from(&error)),
        }
    }

    pub fn path(&self) -> PathBuf {
        strip_verbatim(self.entry.path())
    }

    /// Windows FILETIME value (100 ns since 1601).
    pub fn modified(&self) -> i64 {
        self.entry.modified
    }
}

/// Files with identical content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Length of each file.
    pub size: u64,
    /// At least two, the oldest first.
    pub copies: Vec<Copy>,
}

impl Group {
    /// What would be free if only one copy was left.
    pub fn redundant(&self) -> u64 {
        let more = self.copies.len().saturating_sub(1) as u64;
        self.size.saturating_mul(more)
    }
}

/// Photos, videos, music, documents and archives. Parts of programs often exist several times for
/// a reason, so they are never offered.
fn is_wanted(name: &OsStr) -> bool {
    let extension = Path::new(name).extension().and_then(OsStr::to_str);
    let extension = extension.unwrap_or_default().to_ascii_lowercase();
    let extension = extension.as_str();
    !SECRET_TYPES.contains(&extension) && (is_personal(name) || MORE_TYPES.contains(&extension))
}

/// Folders of programs and version control, whose files belong together.
fn is_skipped_folder(name: &OsStr) -> bool {
    let name = name.to_string_lossy();
    name.starts_with('.') || name.eq_ignore_ascii_case("node_modules")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_and_keys_are_never_offered() {
        for name in ["a.jpg", "a.PDF", "a.iso"] {
            assert!(is_wanted(name.as_ref()), "{name}");
        }
        for name in [
            "a.kdbx", "a.KDB", "a.pfx", "a.p12", "a.pem", "a.ppk", "a.gpg", "a.dll",
        ] {
            assert!(!is_wanted(name.as_ref()), "{name}");
        }
    }
}
