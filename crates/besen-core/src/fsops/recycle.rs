//! Moves single files to the recycle bin.
//!
//! Windows deletes files permanently that are larger than the recycle bin, even though it
//! announces the opposite. So the file gets a second name (a hard link) first. That name is only
//! removed once the file is known to be in the bin; otherwise it brings the file back.

use super::{
    delete::PlannedEntry,
    is_in_recycle_bin, is_plain, is_same,
    protect::{Protection, is_browser_secret},
    strip_verbatim,
    walk::{SkipReason, refusal},
};
use crate::win::{
    self,
    fs::{ATTRIBUTE_READONLY, Deletable, Readable, Sharing},
    recycle::Identity,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

/// Added to the name while the file is on its way.
pub(crate) const SAFETY_SUFFIX: &str = ".besen-sicherung";

/// The recycle bin, exchangeable for tests.
pub(crate) trait Bin {
    /// Moves a file into the bin, but only if it is `expected`.
    fn recycle(&self, path: &Path, expected: Identity) -> crate::Result<()>;
    /// Whether a resolved path lies in the bin.
    fn holds(&self, resolved: &Path) -> bool;
    /// Bytes that still fit into the bin of the drive with `path`, and into the empty bin.
    fn room(&self, path: &Path) -> crate::Result<(u64, u64)>;
}

pub(crate) struct WindowsBin;

impl Bin for WindowsBin {
    fn recycle(&self, path: &Path, expected: Identity) -> crate::Result<()> {
        win::recycle::recycle(path, expected)
    }

    fn holds(&self, resolved: &Path) -> bool {
        is_in_recycle_bin(resolved)
    }

    fn room(&self, path: &Path) -> crate::Result<(u64, u64)> {
        win::shell::recycle_bin_room(path)
    }
}

/// Opens a file and checks that it is still exactly the planned one.
pub(crate) fn open_unchanged(
    entry: &PlannedEntry,
    protection: &Protection,
    sharing: Sharing,
) -> Result<Readable, SkipReason> {
    let failed = |error: io::Error| SkipReason::from(&error);
    let file = Readable::open(entry.path(), sharing).map_err(failed)?;
    let facts = file.facts().map_err(failed)?;
    if let Some(reason) = refusal(facts.attributes) {
        return Err(reason);
    }
    let real = file.final_path().map_err(failed)?;
    if protection.covers(&real) || real.file_name().is_none_or(is_browser_secret) {
        return Err(SkipReason::Protected);
    }
    if !is_same(&real, entry.path()) || !entry.matches(&facts) {
        return Err(SkipReason::Changed);
    }
    Ok(file)
}

/// Moves one file to the recycle bin, or leaves it where it is. A second name that could not be
/// removed is added to `leftovers`.
pub(crate) fn recycle(
    bin: &dyn Bin,
    protection: &Protection,
    entry: &PlannedEntry,
    leftovers: &mut Vec<PathBuf>,
) -> Result<(), SkipReason> {
    let failed = |error: io::Error| SkipReason::from(&error);
    let original = entry.path();
    if !is_plain(original) {
        return Err(SkipReason::Protected);
    }
    // While this is open, the content cannot change and no folder above can be exchanged. The name
    // could still be given to another file, so the bin compares the identity once more.
    let file = open_unchanged(entry, protection, Sharing::Recyclable)?;
    let facts = file.facts().map_err(failed)?;
    if entry.is_dir() || facts.attributes & ATTRIBUTE_READONLY != 0 {
        return Err(SkipReason::ReadOnly);
    }
    if facts.links != 1 {
        return Err(SkipReason::Changed);
    }
    let plain = strip_verbatim(original);
    let (room, limit) = bin.room(&plain).map_err(|error| {
        tracing::warn!(%error, "size of the recycle bin unknown");
        SkipReason::NoRecycleBin
    })?;
    let size = facts.size.max(entry.allocated);
    if size > room {
        return Err(if size > limit {
            SkipReason::NoRecycleBin
        } else {
            SkipReason::BinFull
        });
    }
    // Otherwise the second name could not be removed again either.
    Readable::check_removable(original).map_err(failed)?;
    let mut safety = original.as_os_str().to_owned();
    safety.push(SAFETY_SUFFIX);
    let safety = PathBuf::from(safety);
    // Fails if the name is taken. Without support for hard links there is no safe way.
    fs::hard_link(original, &safety).map_err(|error| match error.raw_os_error() {
        // Invalid function, not supported.
        Some(1 | 50) => SkipReason::NoRecycleBin,
        _ => failed(error),
    })?;
    let mut discard = |id| {
        if let Err(error) = remove_name(&safety, id) {
            tracing::warn!(%error, "second name could not be removed");
            leftovers.push(strip_verbatim(&safety));
        }
    };
    if !file.facts().is_ok_and(|now| now.links == 2) {
        // Another file got the name in the meantime, and with it the second name.
        discard(None);
        return Err(SkipReason::Changed);
    }
    let result = bin.recycle(&plain, (facts.volume, facts.id));
    let arrived = file.final_path().is_ok_and(|now| bin.holds(&now));
    drop(file);
    if let Err(error) = &result {
        tracing::warn!(%error, "file was not moved to the recycle bin");
    }
    if arrived && result.is_ok() {
        discard(Some(facts.id));
        return Ok(());
    }
    let current = Readable::open(original, Sharing::All).and_then(|file| file.facts());
    let reason = match (current, Readable::check_removable(original)) {
        (Ok(now), _) if now.id != facts.id => SkipReason::Changed,
        (Ok(_), Err(error)) => failed(error),
        _ => SkipReason::NoRecycleBin,
    };
    match fs::hard_link(&safety, original) {
        // The usual case: Windows refused and the original is untouched.
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
            // The content is safe under the second name.
            tracing::error!(%error, "original name could not be restored");
            return Err(SkipReason::Renamed);
        }
        _ => {}
    }
    discard(Some(facts.id));
    Err(reason)
}

/// Removes one of several names of a file, never the last one. `id` is the expected file.
fn remove_name(path: &Path, id: Option<u64>) -> io::Result<()> {
    let mut attempts = 0;
    loop {
        let result = Deletable::open(path, false).and_then(|name| {
            let facts = name.facts()?;
            if id.is_some_and(|id| facts.id != id) || facts.links < 2 {
                return Err(io::Error::other("this is not a second name"));
            }
            name.delete()
        });
        match result {
            // Virus scanners like to look at new files for a moment.
            Err(e) if attempts < 20 && SkipReason::from(&e) == SkipReason::InUse => {
                attempts += 1;
                thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods, reason = "tests remove their own files")]
pub(crate) mod tests {
    use super::*;
    use crate::{paths::KnownFolders, win::fs::Dir};
    use tempfile::TempDir;

    #[derive(Clone, Copy, PartialEq)]
    pub enum Behavior {
        Normal,
        /// Has room for one small file only.
        Full,
        /// Another program saves a new file under this name at the last moment.
        NameTaken,
        Refuses,
        /// What Windows does with files that are too large.
        DeletesForever,
        /// Like above, but claims to have succeeded.
        Lies,
    }

    /// Moves files into a folder instead of the real recycle bin.
    pub struct FolderBin {
        pub folder: PathBuf,
        pub behavior: Behavior,
    }

    impl Bin for FolderBin {
        fn recycle(&self, path: &Path, expected: Identity) -> crate::Result<()> {
            let refused = || Err(crate::Error::io(path, io::ErrorKind::Other.into()));
            let target = self.folder.join(path.file_name().unwrap());
            if self.behavior == Behavior::NameTaken {
                let new = path.with_extension("new");
                fs::write(&new, "saved").unwrap();
                fs::rename(&new, path).unwrap();
            }
            let facts = Readable::open(path, Sharing::All).unwrap().facts().unwrap();
            if (facts.volume, facts.id) != expected {
                return refused();
            }
            match self.behavior {
                Behavior::Normal | Behavior::Full | Behavior::NameTaken => {
                    fs::rename(path, target).map_err(|e| crate::Error::io(path, e))
                }
                Behavior::Refuses => refused(),
                Behavior::DeletesForever => {
                    fs::remove_file(path).unwrap();
                    refused()
                }
                Behavior::Lies => {
                    fs::remove_file(path).unwrap();
                    Ok(())
                }
            }
        }

        fn holds(&self, resolved: &Path) -> bool {
            super::super::is_within(
                &strip_verbatim(resolved),
                &strip_verbatim(&self.folder.canonicalize().unwrap()),
            )
        }

        fn room(&self, _: &Path) -> crate::Result<(u64, u64)> {
            let limit = if self.behavior == Behavior::Full {
                300 * 1024
            } else {
                1 << 40
            };
            let items = fs::read_dir(&self.folder).unwrap();
            let used: u64 = items
                .map(|item| item.unwrap().metadata().unwrap().len())
                .sum();
            Ok((limit - used, limit))
        }
    }

    struct Fixture {
        dir: TempDir,
        protection: Protection,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = TempDir::new().unwrap();
            fs::create_dir(dir.path().join("bin")).unwrap();
            fs::create_dir(dir.path().join("files")).unwrap();
            let protection = Protection::for_personal_files(&KnownFolders::below(dir.path()));
            Self { dir, protection }
        }

        fn entry(&self, name: &str) -> PlannedEntry {
            let folder = self.dir.path().join("files").canonicalize().unwrap();
            fs::write(folder.join(name), "content").unwrap();
            let entries = Dir::open(&folder).unwrap().entries().unwrap();
            PlannedEntry::new(&folder, entries.iter().find(|e| e.name == name).unwrap())
        }

        fn bin(&self, behavior: Behavior) -> FolderBin {
            FolderBin {
                folder: self.dir.path().join("bin"),
                behavior,
            }
        }

        fn names(&self, folder: &str) -> Vec<String> {
            let mut names: Vec<_> = fs::read_dir(self.dir.path().join(folder))
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    fn run(f: &Fixture, bin: &dyn Bin, entry: &PlannedEntry) -> Result<(), SkipReason> {
        let mut leftovers = vec![];
        let result = recycle(bin, &f.protection, entry, &mut leftovers);
        assert!(leftovers.is_empty());
        result
    }

    #[test]
    fn moves_exactly_one_file_and_leaves_no_trace() {
        let f = Fixture::new();
        let entry = f.entry("Müll 日本.txt");
        f.entry("other.txt");
        let result = run(&f, &f.bin(Behavior::Normal), &entry);
        assert_eq!(result, Ok(()));
        assert_eq!(f.names("bin"), ["Müll 日本.txt"]);
        assert_eq!(f.names("files"), ["other.txt"]);
        let moved = f.dir.path().join("bin").join("Müll 日本.txt");
        assert_eq!(fs::read_to_string(moved).unwrap(), "content");
    }

    #[test]
    fn a_file_that_windows_deletes_forever_comes_back() {
        for behavior in [Behavior::Refuses, Behavior::DeletesForever, Behavior::Lies] {
            let f = Fixture::new();
            let entry = f.entry("a.txt");
            let result = run(&f, &f.bin(behavior), &entry);
            assert_eq!(result, Err(SkipReason::NoRecycleBin));
            assert_eq!(f.names("files"), ["a.txt"]);
            let content = fs::read_to_string(entry.path()).unwrap();
            assert_eq!(content, "content");
            let file = open_unchanged(&entry, &f.protection, Sharing::All).unwrap();
            assert_eq!(file.facts().unwrap().links, 1);
        }
    }

    #[test]
    fn changed_used_protected_and_read_only_files_stay() {
        let f = Fixture::new();
        let bin = f.bin(Behavior::Normal);
        let refusal = |entry: &PlannedEntry| run(&f, &bin, entry).unwrap_err();

        let changed = f.entry("changed.txt");
        fs::write(changed.path(), "other content").unwrap();
        assert_eq!(refusal(&changed), SkipReason::Changed);

        let replaced = f.entry("replaced.txt");
        fs::remove_file(replaced.path()).unwrap();
        fs::write(replaced.path(), "content").unwrap();
        assert_eq!(refusal(&replaced), SkipReason::Changed);

        let used = f.entry("used.txt");
        let writer = fs::OpenOptions::new()
            .append(true)
            .open(used.path())
            .unwrap();
        assert_eq!(refusal(&used), SkipReason::InUse);
        drop(writer);

        let read_only = f.entry("read-only.txt");
        let attrib = |flag: &str| {
            let path = strip_verbatim(read_only.path());
            let done = std::process::Command::new("attrib")
                .arg(flag)
                .arg(path)
                .status();
            assert!(done.unwrap().success());
        };
        attrib("+r");
        assert_eq!(refusal(&read_only), SkipReason::ReadOnly);
        attrib("-r");

        let secret = f.entry("key4.db");
        assert_eq!(refusal(&secret), SkipReason::Protected);
        assert_eq!(f.names("files").len(), 5);
        assert!(f.names("bin").is_empty());
    }

    #[test]
    fn a_taken_safety_name_is_never_overwritten() {
        let f = Fixture::new();
        let entry = f.entry("a.txt");
        f.entry("a.txt.besen-sicherung");
        let result = run(&f, &f.bin(Behavior::Normal), &entry);
        assert!(result.is_err());
        assert_eq!(f.names("files"), ["a.txt", "a.txt.besen-sicherung"]);
    }

    #[test]
    fn folders_above_an_open_file_cannot_be_exchanged() {
        let f = Fixture::new();
        let entry = f.entry("a.txt");
        let _file = open_unchanged(&entry, &f.protection, Sharing::Recyclable).unwrap();
        let folder = f.dir.path().join("files");
        assert!(fs::rename(&folder, f.dir.path().join("moved")).is_err());
    }

    #[test]
    fn a_file_open_in_a_viewer_stays_without_a_second_name() {
        let f = Fixture::new();
        let entry = f.entry("a.pdf");
        // Reading is shared, moving is not.
        let viewer = Readable::open(entry.path(), Sharing::ReadOnly).unwrap();
        let bin = f.bin(Behavior::Normal);
        assert_eq!(run(&f, &bin, &entry), Err(SkipReason::InUse));
        assert_eq!(f.names("files"), ["a.pdf"]);
        drop(viewer);
        assert_eq!(run(&f, &bin, &entry), Ok(()));
    }

    #[test]
    fn a_new_file_under_the_same_name_stays() {
        let f = Fixture::new();
        let entry = f.entry("a.pdf");
        let mut leftovers = vec![];
        let bin = f.bin(Behavior::NameTaken);
        let result = recycle(&bin, &f.protection, &entry, &mut leftovers);
        assert_eq!(result, Err(SkipReason::Changed));
        // The old content has no other name any more, so it is reported instead of deleted.
        assert_eq!(leftovers.len(), 1);
        assert_eq!(fs::read_to_string(&leftovers[0]).unwrap(), "content");
        assert_eq!(fs::read_to_string(entry.path()).unwrap(), "saved");
        assert!(f.names("bin").is_empty());
    }

    /// For Windows, `Photos.` and `Photos` are the same folder unless asked very precisely.
    #[test]
    fn names_that_windows_reinterprets_are_refused() {
        let f = Fixture::new();
        let files = f.dir.path().join("files").canonicalize().unwrap();
        for name in ["Photos.", "Photos ", "Photos"] {
            let folder = files.join(name);
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("a.jpg"), name).unwrap();
        }
        for name in ["Photos.", "Photos "] {
            let folder = files.join(name);
            let entries = Dir::open(&folder).unwrap().entries().unwrap();
            let entry = PlannedEntry::new(&folder, &entries[0]);
            let result = run(&f, &f.bin(Behavior::Normal), &entry);
            assert_eq!(result, Err(SkipReason::Protected));
            assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
            fs::remove_dir_all(folder).unwrap();
        }
        let neighbor = fs::read_to_string(files.join("Photos").join("a.jpg"));
        assert_eq!(neighbor.unwrap(), "Photos");
        for name in [r"C:\a\NUL", r"C:\a \b", r"C:\a\b."] {
            assert!(!is_plain(Path::new(name)), "{name}");
        }
        assert!(is_plain(Path::new(r"\\?\C:\Müll.alt\a b.jpg")));
    }

    /// The real recycle bin and a file that claims to be larger than it, but occupies nothing.
    #[test]
    #[ignore = "uses the real recycle bin"]
    fn a_file_too_large_for_the_real_bin_stays() {
        let f = Fixture::new();
        f.entry("Besen-Test riesig.bin");
        let path = f.dir.path().join("files").join("Besen-Test riesig.bin");
        let sparse = std::process::Command::new("fsutil")
            .args(["sparse", "setflag"])
            .arg(&path)
            .output()
            .unwrap();
        assert!(sparse.status.success());
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(4 << 40).unwrap();
        drop(file);
        let folder = f.dir.path().join("files").canonicalize().unwrap();
        let entries = Dir::open(&folder).unwrap().entries().unwrap();
        let entry = PlannedEntry::new(&folder, &entries[0]);
        let result = run(&f, &WindowsBin, &entry);
        assert_eq!(result, Err(SkipReason::NoRecycleBin));
        assert_eq!(f.names("files"), ["Besen-Test riesig.bin"]);
        assert_eq!(fs::metadata(&path).unwrap().len(), 4 << 40);
    }

    /// Moves files into the real bin until it is full. They reserve that much space for a moment,
    /// but nothing is written. Runs only if the bin is empty, and removes its own files again.
    #[test]
    #[ignore = "uses the real recycle bin and needs a lot of free space"]
    fn nothing_is_pushed_out_of_the_real_bin() {
        let f = Fixture::new();
        let files = f.dir.path().join("files");
        let (room, limit) = WindowsBin.room(&files).unwrap();
        if room != limit {
            println!("skipped: the recycle bin is not empty");
            return;
        }
        let part = limit * 36 / 100;
        let mut results = vec![];
        for i in 0..3 {
            let name = format!("Besen-Test {i}.bin");
            f.entry(&name);
            let path = files.join(&name);
            let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
            file.set_len(part).unwrap();
            drop(file);
            let folder = files.canonicalize().unwrap();
            let entries = Dir::open(&folder).unwrap().entries().unwrap();
            let entry = entries.iter().find(|e| e.name == *name).unwrap();
            results.push(run(&f, &WindowsBin, &PlannedEntry::new(&folder, entry)));
        }
        // Windows takes a moment before it removes anything.
        thread::sleep(Duration::from_secs(5));
        let (left, _) = WindowsBin.room(&files).unwrap();
        println!("{results:?}, {left} of {limit} left");
        remove_own_items(f.dir.path());
        assert_eq!(results, [Ok(()), Ok(()), Err(SkipReason::BinFull)]);
        assert!(limit - left >= 2 * part, "both are still there");
        assert_eq!(WindowsBin.room(&files).unwrap(), (limit, limit));
    }

    /// Removes everything from the bins of all users we can read that came from `folder`.
    fn remove_own_items(folder: &Path) {
        let folder = strip_verbatim(&folder.canonicalize().unwrap());
        let mut bin: PathBuf = folder.components().take(2).collect();
        bin.push("$Recycle.Bin");
        let origin: Vec<u8> = std::os::windows::ffi::OsStrExt::encode_wide(folder.as_os_str())
            .flat_map(u16::to_le_bytes)
            .collect();
        for user in fs::read_dir(bin).unwrap().flatten() {
            for item in fs::read_dir(user.path()).into_iter().flatten().flatten() {
                let name = item.file_name().into_string().unwrap();
                let Some(rest) = name.strip_prefix("$I") else {
                    continue;
                };
                let info = fs::read(item.path()).unwrap_or_default();
                if info.windows(origin.len()).any(|part| part == origin) {
                    let _ = fs::remove_file(item.path().with_file_name(format!("$R{rest}")));
                    fs::remove_file(item.path()).unwrap();
                }
            }
        }
    }
}
