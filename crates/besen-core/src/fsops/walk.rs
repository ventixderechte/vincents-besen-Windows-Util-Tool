//! Lists directory trees without ever following a link.

use super::{is_same, protect::Protection, strip_verbatim};
use crate::win::fs::{
    ATTRIBUTE_HIDDEN, ATTRIBUTE_OFFLINE, ATTRIBUTE_RECALL_ON_DATA_ACCESS, ATTRIBUTE_RECALL_ON_OPEN,
    ATTRIBUTE_REPARSE_POINT, ATTRIBUTE_SYSTEM, Dir, Entry,
};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

/// Deeper trees are not normal for temporary files.
const MAX_DEPTH: usize = 64;

/// Shared between the scanning thread and the UI.
#[derive(Debug, Default)]
pub struct ScanControl {
    cancelled: AtomicBool,
    files: AtomicU64,
}

impl ScanControl {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn count_file(&self) {
        self.files.fetch_add(1, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// Takes over the number from the elevated worker.
    pub(crate) fn set_files(&self, files: u64) {
        self.files.store(files, Ordering::Relaxed);
    }

    /// Files seen or deleted so far.
    pub fn files(&self) -> u64 {
        self.files.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SkipReason {
    AccessDenied,
    TooRecent,
    Protected,
    Link,
    CloudFile,
    SystemFile,
    TooDeep,
    ReadOnly,
    /// Open in another program, or the program itself is running.
    InUse,
    /// Not the same as before: vanished, moved, modified or replaced.
    Changed,
    /// The recycle bin has no room left. Windows would remove older items from it for good.
    BinFull,
    /// Windows would have deleted the file permanently instead of moving it to the recycle bin.
    NoRecycleBin,
    /// No unchanged copy would remain.
    LastCopy,
    /// The file kept its content but could not get its name back.
    Renamed,
    Io,
}

impl From<&io::Error> for SkipReason {
    fn from(error: &io::Error) -> Self {
        // Sharing violation, lock violation, "cannot break oplock" and "open as a mapped file".
        if matches!(error.raw_os_error(), Some(32 | 33 | 802 | 1224)) {
            return Self::InUse;
        }
        match error.kind() {
            io::ErrorKind::PermissionDenied => Self::AccessDenied,
            io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty => Self::Changed,
            _ => Self::Io,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RootError {
    #[error("folder does not exist")]
    Missing,
    #[error("folder is a link")]
    Link,
    #[error("folder is protected")]
    Protected,
    #[error("folder could not be opened: {0}")]
    Io(io::Error),
}

/// A checked starting point for a scan.
#[derive(Debug)]
pub struct ScanRoot<'a> {
    /// Resolved path in `\\?\` notation, so long paths work.
    path: PathBuf,
    volume: u32,
    protection: &'a Protection,
    control: &'a ScanControl,
    /// Kept open so the folder stays in place while [`LockedRoot`] exists.
    _dir: Dir,
}

/// A root that nobody can replace while it exists. Required for deleting.
#[derive(Debug)]
pub struct LockedRoot<'a>(ScanRoot<'a>);

impl<'a> LockedRoot<'a> {
    /// # Errors
    /// Fails like [`ScanRoot::open`], or if the folder is being deleted.
    pub fn open(
        path: &Path,
        protection: &'a Protection,
        control: &'a ScanControl,
    ) -> Result<Self, RootError> {
        ScanRoot::from_dir(Dir::open_locked(path), protection, control).map(Self)
    }
}

impl<'a> std::ops::Deref for LockedRoot<'a> {
    type Target = ScanRoot<'a>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

pub enum Event<'a> {
    /// A folder or file, each with the folder it is in.
    Dir(&'a Path, &'a Entry),
    File(&'a Path, &'a Entry),
    Skipped(SkipReason),
}

impl<'a> ScanRoot<'a> {
    /// # Errors
    /// Fails if the folder is missing, a link, protected or cannot be opened.
    pub fn open(
        path: &Path,
        protection: &'a Protection,
        control: &'a ScanControl,
    ) -> Result<Self, RootError> {
        Self::from_dir(Dir::open(path), protection, control)
    }

    fn from_dir(
        dir: io::Result<Dir>,
        protection: &'a Protection,
        control: &'a ScanControl,
    ) -> Result<Self, RootError> {
        let dir = dir.map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => RootError::Missing,
            _ => RootError::Io(e),
        })?;
        let facts = dir.facts().map_err(RootError::Io)?;
        if facts.attributes & ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(RootError::Link);
        }
        let real = dir.final_path().map_err(RootError::Io)?;
        if !super::is_on_drive(&real) || !protection.allows_root(&real) {
            return Err(RootError::Protected);
        }
        Ok(Self {
            volume: facts.volume,
            path: real,
            protection,
            control,
            _dir: dir,
        })
    }

    pub(crate) fn volume(&self) -> u32 {
        self.volume
    }

    pub(super) fn protection(&self) -> &Protection {
        self.protection
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Lists one folder. Entries that must not be touched are reported as skipped.
    ///
    /// # Errors
    /// Returns the reason why the whole folder cannot be used.
    pub fn list(
        &self,
        path: &Path,
        visit: &mut dyn FnMut(Event<'_>),
    ) -> Result<Vec<Entry>, SkipReason> {
        let read = || -> io::Result<Result<Vec<Entry>, SkipReason>> {
            let dir = Dir::open(path)?;
            // Someone may have replaced the folder or a parent by a link since it was listed.
            let facts = dir.facts()?;
            if facts.attributes & ATTRIBUTE_REPARSE_POINT != 0 {
                return Ok(Err(SkipReason::Link));
            }
            let real = dir.final_path()?;
            if !is_same(&real, path) {
                return Ok(Err(SkipReason::Changed));
            }
            if facts.volume != self.volume {
                return Ok(Err(SkipReason::Link));
            }
            if self.protection.covers(&real) {
                return Ok(Err(SkipReason::Protected));
            }
            dir.entries().map(Ok)
        };
        let entries = read().map_err(|error| {
            tracing::debug!(path = %strip_verbatim(path).display(), %error, "folder skipped");
            SkipReason::from(&error)
        })??;
        Ok(entries
            .into_iter()
            .filter(|entry| match refusal(entry.attributes) {
                Some(reason) => {
                    visit(Event::Skipped(reason));
                    false
                }
                None => true,
            })
            .collect())
    }

    /// Visits everything below `start`, which must be the root or a folder found by [`Self::list`].
    /// Stops early when the scan is cancelled.
    pub fn walk(&self, start: &Path, visit: &mut dyn FnMut(Event<'_>)) {
        let mut pending = vec![(start.to_owned(), 0)];
        while let Some((path, depth)) = pending.pop() {
            if self.control.is_cancelled() {
                return;
            }
            let entries = match self.list(&path, visit) {
                Ok(entries) => entries,
                Err(reason) => {
                    visit(Event::Skipped(reason));
                    continue;
                }
            };
            for entry in &entries {
                if !entry.is_dir() {
                    self.count_file();
                    visit(Event::File(&path, entry));
                } else if depth == MAX_DEPTH {
                    visit(Event::Skipped(SkipReason::TooDeep));
                } else {
                    visit(Event::Dir(&path, entry));
                    pending.push((path.join(&entry.name), depth + 1));
                }
            }
        }
    }

    pub fn count_file(&self) {
        self.control.count_file();
    }

    pub fn is_cancelled(&self) -> bool {
        self.control.is_cancelled()
    }
}

/// Why an entry with these attributes must be left alone.
pub(super) fn refusal(attributes: u32) -> Option<SkipReason> {
    const CLOUD: u32 =
        ATTRIBUTE_OFFLINE | ATTRIBUTE_RECALL_ON_OPEN | ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    const HIDDEN_SYSTEM: u32 = ATTRIBUTE_HIDDEN | ATTRIBUTE_SYSTEM;
    if attributes & CLOUD != 0 {
        Some(SkipReason::CloudFile)
    } else if attributes & ATTRIBUTE_REPARSE_POINT != 0 {
        Some(SkipReason::Link)
    } else if attributes & HIDDEN_SYSTEM == HIDDEN_SYSTEM {
        Some(SkipReason::SystemFile)
    } else {
        None
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::paths::KnownFolders;
    use std::{fs, process::Command};
    use tempfile::TempDir;

    pub(in crate::fsops) struct Fixture {
        pub dir: TempDir,
        pub protection: Protection,
        pub control: ScanControl,
    }

    impl Fixture {
        /// The protection list points to folders inside the temporary directory.
        pub fn new() -> Self {
            let dir = TempDir::new().unwrap();
            let protection = Protection::new(&KnownFolders::below(dir.path()));
            fs::create_dir(dir.path().join("root")).unwrap();
            Self {
                dir,
                protection,
                control: ScanControl::default(),
            }
        }

        pub fn path(&self, relative: &str) -> PathBuf {
            // cmd would read a forward slash as the start of an option.
            self.dir.path().join(relative.replace('/', "\\"))
        }

        pub fn file(&self, relative: &str) {
            let path = self.path(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "content").unwrap();
        }

        pub fn junction(&self, link: &str, target: &str) {
            let status = Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(self.path(link))
                .arg(self.path(target))
                .output()
                .unwrap()
                .status;
            assert!(status.success());
        }

        pub fn open(&self, relative: &str) -> Result<ScanRoot<'_>, RootError> {
            ScanRoot::open(&self.path(relative), &self.protection, &self.control)
        }

        pub fn walk(&self, relative: &str) -> (Vec<String>, Vec<SkipReason>) {
            let root = self.open(relative).unwrap();
            let (mut files, mut skipped) = (vec![], vec![]);
            root.walk(root.path(), &mut |event| match event {
                Event::File(_, entry) => files.push(entry.name.to_string_lossy().into_owned()),
                Event::Skipped(reason) => skipped.push(reason),
                Event::Dir(..) => {}
            });
            files.sort();
            (files, skipped)
        }
    }

    #[test]
    fn finds_nested_files_with_unusual_names() {
        let f = Fixture::new();
        f.file("root/a.tmp");
        f.file("root/sub/Müll 日本.tmp");
        f.file("root/sub/deep/c");
        assert_eq!(
            f.walk("root"),
            (
                vec!["Müll 日本.tmp".into(), "a.tmp".into(), "c".into()],
                vec![]
            )
        );
        assert_eq!(f.control.files(), 3);
    }

    #[test]
    fn lists_folders_larger_than_one_buffer() {
        let f = Fixture::new();
        for i in 0..1500 {
            f.file(&format!(
                "root/a-rather-long-file-name-to-fill-the-buffer-{i:05}.tmp"
            ));
        }
        assert_eq!(f.walk("root").0.len(), 1500);
    }

    #[test]
    fn handles_paths_longer_than_260_characters() {
        let f = Fixture::new();
        let mut path = f.path("root").canonicalize().unwrap();
        for _ in 0..6 {
            path.push("x".repeat(60));
        }
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("deep.tmp"), "x").unwrap();
        assert_eq!(f.walk("root").0, ["deep.tmp"]);
    }

    #[test]
    fn never_follows_junctions() {
        let f = Fixture::new();
        f.file("outside/victim.txt");
        f.junction("root/link", "outside");
        assert_eq!(f.walk("root"), (vec![], vec![SkipReason::Link]));
        assert!(matches!(f.open("root/link"), Err(RootError::Link)));
    }

    #[test]
    fn detects_a_folder_replaced_by_a_junction_after_listing() {
        let f = Fixture::new();
        f.file("outside/sub/victim.txt");
        f.file("root/dir/sub/a.tmp");
        let root = f.open("root").unwrap();
        let listed = root.path().join("dir").join("sub");
        fs::rename(f.path("root/dir"), f.path("moved")).unwrap();
        f.junction("root/dir", "outside");
        assert_eq!(root.list(&listed, &mut |_| {}), Err(SkipReason::Changed));
        let replaced = root.path().join("dir");
        assert_eq!(root.list(&replaced, &mut |_| {}), Err(SkipReason::Link));
    }

    #[test]
    fn a_junction_in_a_parent_cannot_lead_into_a_protected_place() {
        let f = Fixture::new();
        f.file("Users/Test/Documents/sub/letter.docx");
        f.junction("root/link", "Users/Test/Documents");
        assert!(matches!(f.open("root/link/sub"), Err(RootError::Protected)));
    }

    #[test]
    fn skips_hidden_system_files() {
        let f = Fixture::new();
        f.file("root/desktop.ini");
        let status = Command::new("attrib")
            .args(["+h", "+s"])
            .arg(f.path("root/desktop.ini"))
            .status();
        assert!(status.unwrap().success());
        assert_eq!(f.walk("root"), (vec![], vec![SkipReason::SystemFile]));
    }

    #[test]
    fn missing_folder_and_file_are_no_roots() {
        let f = Fixture::new();
        f.file("root/a.tmp");
        assert!(matches!(f.open("nothing"), Err(RootError::Missing)));
        assert!(
            f.open("root/a.tmp").is_err()
                || f.open("root/a.tmp")
                    .unwrap()
                    .list(&f.path("root/a.tmp"), &mut |_| {})
                    .is_err()
        );
    }

    #[test]
    fn cancelling_stops_the_walk() {
        let f = Fixture::new();
        f.file("root/a.tmp");
        f.control.cancel();
        assert_eq!(f.walk("root"), (vec![], vec![]));
    }

    #[test]
    fn denied_folders_are_skipped() {
        let f = Fixture::new();
        f.file("root/locked/a.tmp");
        f.file("root/b.tmp");
        let locked = f.path("root/locked");
        let icacls = |args: &[&str]| {
            let status = Command::new("icacls")
                .arg(&locked)
                .args(args)
                .output()
                .unwrap()
                .status;
            assert!(status.success());
        };
        // *S-1-1-0 is "Everyone" in every language.
        icacls(&["/deny", "*S-1-1-0:(RD)"]);
        let result = f.walk("root");
        icacls(&["/remove:d", "*S-1-1-0"]);
        assert_eq!(
            result,
            (vec!["b.tmp".into()], vec![SkipReason::AccessDenied])
        );
    }
}
