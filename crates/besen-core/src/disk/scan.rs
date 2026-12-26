use super::{Folder, Gap, LARGE_FILE, LargeFile, Sum, Tree};
use crate::{
    fsops::walk::{ScanControl, SkipReason},
    win::fs::{
        ATTRIBUTE_OFFLINE, ATTRIBUTE_RECALL_ON_DATA_ACCESS, ATTRIBUTE_RECALL_ON_OPEN,
        ATTRIBUTE_REPARSE_POINT, Dir,
    },
};
use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    thread,
};

/// Folders with one of these are links or belong to a cloud service. Listing the latter could
/// start a download.
const NOT_ENTERED: u32 = ATTRIBUTE_REPARSE_POINT
    | ATTRIBUTE_OFFLINE
    | ATTRIBUTE_RECALL_ON_OPEN
    | ATTRIBUTE_RECALL_ON_DATA_ACCESS;

/// Eight were faster in the measurement, but keep weaker computers too busy.
const MAX_THREADS: usize = 4;

/// Leaves room for the user interface and other programs.
pub fn default_threads() -> usize {
    thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, MAX_THREADS))
}

struct FileRecord {
    /// Identifies the file within the volume. Zero if the file system has no such number.
    id: u64,
    bytes: u64,
    modified: i64,
    folder: u32,
    /// Only for large files.
    name: Option<Box<OsStr>>,
}

struct State {
    folders: Vec<Folder>,
    pending: Vec<(PathBuf, u32)>,
    /// Threads that are reading a folder and may still add to `pending`.
    active: usize,
    /// A thread panicked, so `active` will never become zero.
    broken: bool,
}

struct Shared<'a> {
    state: Mutex<State>,
    changed: Condvar,
    control: &'a ScanControl,
}

impl Shared<'_> {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Keeps the other threads from waiting forever if one panics.
struct Alarm<'a>(&'a Shared<'a>);

impl Drop for Alarm<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.lock().broken = true;
            self.0.changed.notify_all();
        }
    }
}

/// Reads all folders below `root`. Folders that cannot be read become a [`Gap`].
///
/// `hard_links` says that file numbers are reliable and a file may have several names (NTFS).
/// Returns `None` if the analysis was cancelled.
///
/// # Errors
/// Fails if `root` itself cannot be read.
pub fn analyze(
    root: &Path,
    hard_links: bool,
    threads: usize,
    control: &ScanControl,
) -> io::Result<Option<Tree>> {
    Dir::open(root)?;
    let shared = Shared {
        state: Mutex::new(State {
            folders: vec![Folder::new(root.as_os_str().into(), 0, 0, None)],
            pending: vec![(root.to_owned(), 0)],
            active: 0,
            broken: false,
        }),
        changed: Condvar::new(),
        control,
    };
    let mut files = vec![];
    thread::scope(|scope| -> io::Result<()> {
        let mut helpers = vec![];
        for _ in 1..threads.max(1) {
            let start = thread::Builder::new().name("disk".into());
            match start.spawn_scoped(scope, || work(&shared)) {
                Ok(helper) => helpers.push(helper),
                // Slower, but still correct.
                Err(error) => tracing::warn!(%error, "thread could not be started"),
            }
        }
        files = work(&shared);
        for helper in helpers {
            let found = helper
                .join()
                .map_err(|_| io::Error::other("a thread of the analysis crashed"))?;
            files.extend(found);
        }
        Ok(())
    })?;
    if control.is_cancelled() {
        return Ok(None);
    }
    let state = shared
        .state
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    Ok(Some(finish(state.folders, files, hard_links)))
}

/// Reads folders until none is left. Returns the files found by this thread.
fn work(shared: &Shared<'_>) -> Vec<FileRecord> {
    let _alarm = Alarm(shared);
    let mut files = vec![];
    let mut state = shared.lock();
    loop {
        if shared.control.is_cancelled() || state.broken {
            return files;
        }
        if let Some((path, index)) = state.pending.pop() {
            state.active += 1;
            drop(state);
            let result = list(&path, index, &mut files, shared.control);
            state = shared.lock();
            state.active -= 1;
            match result {
                Ok(found) => add(&mut state, &path, index, found),
                Err(gap) => {
                    let folder = &mut state.folders[index as usize];
                    folder.gap = Some(gap);
                    folder.unread = 1;
                }
            }
            shared.changed.notify_all();
        } else if state.active == 0 {
            return files;
        } else {
            state = shared
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

type SubFolder = (Box<OsStr>, Option<Gap>);

fn list(
    path: &Path,
    index: u32,
    files: &mut Vec<FileRecord>,
    control: &ScanControl,
) -> Result<Vec<SubFolder>, Gap> {
    // A folder that was replaced by a link meanwhile is opened as the link itself and looks empty.
    let entries = Dir::open(path)
        .and_then(|dir| dir.entries())
        .map_err(|error| {
            tracing::debug!(path = %path.display(), %error, "folder not analyzed");
            match SkipReason::from(&error) {
                SkipReason::AccessDenied => Gap::AccessDenied,
                _ => Gap::Failed,
            }
        })?;
    let mut folders = vec![];
    for entry in entries {
        if entry.is_dir() {
            let gap = (entry.attributes & NOT_ENTERED != 0).then_some(Gap::Link);
            folders.push((entry.name.into(), gap));
        } else {
            control.count_file();
            files.push(FileRecord {
                id: entry.id,
                bytes: entry.allocated,
                modified: entry.modified,
                folder: index,
                name: (entry.allocated >= LARGE_FILE).then(|| entry.name.into()),
            });
        }
    }
    Ok(folders)
}

fn add(state: &mut State, path: &Path, parent: u32, found: Vec<SubFolder>) {
    let depth = state.folders[parent as usize].depth.saturating_add(1);
    for (name, gap) in found {
        // Four billion folders do not fit on any drive.
        let Ok(index) = u32::try_from(state.folders.len()) else {
            return;
        };
        if gap.is_none() {
            state.pending.push((path.join(&*name), index));
        }
        state.folders.push(Folder::new(name, parent, depth, gap));
        state.folders[parent as usize].folders.push(index);
    }
}

fn finish(folders: Vec<Folder>, mut files: Vec<FileRecord>, hard_links: bool) -> Tree {
    let mut tree = Tree { folders };
    if hard_links {
        files = merge_links(&tree, files);
    }
    for file in files {
        let folder = &mut tree.folders[file.folder as usize];
        let sum = Sum {
            files: 1,
            bytes: file.bytes,
        };
        folder.total.add(sum);
        match file.name {
            Some(name) => folder.files.push(LargeFile {
                name,
                bytes: file.bytes,
                modified: file.modified,
            }),
            None => folder.small.add(sum),
        }
    }
    // Every folder comes after its parent, so backwards each one is complete when it is added.
    for i in (1..tree.folders.len()).rev() {
        let (total, unread) = (tree.folders[i].total, tree.folders[i].unread);
        let parent = tree.folders[i].parent as usize;
        tree.folders[parent].total.add(total);
        tree.folders[parent].unread += unread;
    }
    tree
}

/// Keeps one record per file: the one closest to the root. That does not depend on the order in
/// which the threads found them, and shows `System32` rather than `WinSxS`.
fn merge_links(tree: &Tree, mut files: Vec<FileRecord>) -> Vec<FileRecord> {
    let place = |file: &FileRecord| tree.path(super::FolderId(file.folder));
    let depth = |file: &FileRecord| tree.folders[file.folder as usize].depth;
    files.sort_unstable_by_key(|file| file.id);
    let mut unique: Vec<FileRecord> = Vec::with_capacity(files.len());
    for file in files {
        let Some(last) = unique.last_mut().filter(|l| l.id == file.id && l.id != 0) else {
            unique.push(file);
            continue;
        };
        // Windows updates only the listing of the name that was used for writing.
        let bytes = last.bytes.max(file.bytes);
        let modified = last.modified.max(file.modified);
        let order = depth(&file)
            .cmp(&depth(last))
            .then_with(|| place(&file).cmp(&place(last)))
            .then_with(|| file.name.cmp(&last.name));
        if order.is_lt() {
            *last = file;
        }
        last.bytes = bytes;
        last.modified = modified;
    }
    unique
}

#[cfg(test)]
mod tests {
    use super::super::{Filter, FolderId, Kind};
    use super::*;
    use std::{fs, process::Command};
    use tempfile::TempDir;

    const MB: usize = 1024 * 1024;

    fn file(dir: &TempDir, path: &str, size: usize) {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![1u8; size]).unwrap();
    }

    fn tree(dir: &TempDir) -> Tree {
        analyze(dir.path(), true, 4, &ScanControl::default())
            .unwrap()
            .unwrap()
    }

    fn names(tree: &Tree, id: FolderId) -> Vec<String> {
        let parts = tree.parts(id, 100);
        parts
            .iter()
            .map(|part| match part.kind {
                Kind::SmallFiles => format!("small:{}", part.sum.files),
                Kind::Others => format!("others:{}", part.sum.files),
                _ => part.name.to_string_lossy().into_owned(),
            })
            .collect()
    }

    fn child(tree: &Tree, id: FolderId, name: &str) -> FolderId {
        let parts = tree.parts(id, 100);
        let part = parts.iter().find(|part| part.name == name).unwrap();
        match part.kind {
            Kind::Folder(id) => id,
            _ => panic!("{name} is no folder"),
        }
    }

    #[test]
    fn sums_up_nested_folders_largest_first() {
        let dir = TempDir::new().unwrap();
        file(&dir, "a/x/big.bin", 3 * MB);
        file(&dir, "a/small.txt", 10_000);
        file(&dir, "b/Müll 日本.bin", 2 * MB);
        file(&dir, "c.bin", 5 * MB);
        file(&dir, "tiny.txt", 20_000);
        let tree = tree(&dir);
        let root = Tree::ROOT;
        assert_eq!(names(&tree, root), ["c.bin", "a", "b", "small:1"]);
        assert_eq!(tree.total(root).files, 5);
        assert!(tree.total(root).bytes >= 10 * MB as u64);
        let x = child(&tree, child(&tree, root, "a"), "x");
        assert_eq!(names(&tree, x), ["big.bin"]);
        assert_eq!(tree.total(x).bytes, 3 * MB as u64);
        assert_eq!(tree.path(x), dir.path().join("a").join("x"));
        assert_eq!(tree.parent(x), Some(child(&tree, root, "a")));
        assert_eq!(tree.parent(root), None);
        let found = tree.find(&Filter::default(), 2);
        assert_eq!(found.total.files, 3);
        assert_eq!(
            (found.files[0].name, found.files[1].name),
            ("c.bin".as_ref(), "big.bin".as_ref())
        );
    }

    #[test]
    fn more_entries_than_the_limit_are_summed_up() {
        let dir = TempDir::new().unwrap();
        for i in 1..=5 {
            file(&dir, &format!("{i}/f.bin"), i * MB);
        }
        let tree = tree(&dir);
        let parts = tree.parts(Tree::ROOT, 3);
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[2].kind, Kind::Others);
        assert_eq!(parts[2].sum.bytes, 6 * MB as u64);
        assert_eq!(parts[2].sum.files, 3);
        assert_eq!(tree.parts(Tree::ROOT, 5).len(), 5);
    }

    #[test]
    fn a_file_with_two_names_counts_once_and_nearest_to_the_root() {
        let dir = TempDir::new().unwrap();
        file(&dir, "store/deep/lib.dll", 2 * MB);
        fs::create_dir(dir.path().join("system")).unwrap();
        fs::hard_link(
            dir.path().join("store/deep/lib.dll"),
            dir.path().join("system/lib.dll"),
        )
        .unwrap();
        for _ in 0..5 {
            let tree = tree(&dir);
            assert_eq!(tree.total(Tree::ROOT).files, 1);
            assert_eq!(tree.total(Tree::ROOT).bytes, 2 * MB as u64);
            let system = child(&tree, Tree::ROOT, "system");
            assert_eq!(tree.total(system).files, 1);
        }
        let without = analyze(dir.path(), false, 2, &ScanControl::default());
        assert_eq!(without.unwrap().unwrap().total(Tree::ROOT).files, 2);
    }

    #[test]
    fn the_date_of_the_last_change_is_kept() {
        let dir = TempDir::new().unwrap();
        file(&dir, "old.bin", MB);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(200 * 86_400);
        let path = dir.path().join("old.bin");
        let handle = fs::File::options().write(true).open(path).unwrap();
        handle.set_modified(old).unwrap();
        drop(handle);
        file(&dir, "new.bin", MB);
        let tree = tree(&dir);
        let count = |days| {
            let filter = Filter {
                unchanged_days: Some(days),
                ..Filter::default()
            };
            tree.find(&filter, 9).total.files
        };
        assert_eq!((count(184), count(366)), (1, 0));
    }

    #[test]
    fn links_are_shown_but_never_entered() {
        let outside = TempDir::new().unwrap();
        file(&outside, "secret.bin", 4 * MB);
        let dir = TempDir::new().unwrap();
        file(&dir, "a.bin", MB);
        for (link, target) in [("link", outside.path()), ("loop", dir.path())] {
            let status = Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(dir.path().join(link))
                .arg(target)
                .output()
                .unwrap()
                .status;
            assert!(status.success());
        }
        let tree = tree(&dir);
        assert_eq!(tree.total(Tree::ROOT).files, 1);
        assert_eq!(names(&tree, Tree::ROOT), ["a.bin", "link", "loop"]);
        assert_eq!(tree.parts(Tree::ROOT, 9)[1].gap, Some(Gap::Link));
        assert_eq!(tree.unread(Tree::ROOT), 0);
    }

    #[test]
    fn denied_folders_are_a_visible_gap() {
        let dir = TempDir::new().unwrap();
        file(&dir, "a/locked/x.bin", MB);
        file(&dir, "a/open.bin", MB);
        let locked = dir.path().join("a/locked").canonicalize().unwrap();
        let icacls = |args: &[&str]| {
            let output = Command::new("icacls").arg(&locked).args(args).output();
            assert!(output.unwrap().status.success());
        };
        // *S-1-1-0 is "Everyone" in every language.
        icacls(&["/deny", "*S-1-1-0:(RD)"]);
        let tree = tree(&dir);
        icacls(&["/remove:d", "*S-1-1-0"]);
        let a = child(&tree, Tree::ROOT, "a");
        assert_eq!(names(&tree, a), ["open.bin", "locked"]);
        assert_eq!(tree.parts(a, 9)[1].gap, Some(Gap::AccessDenied));
        assert_eq!((tree.unread(a), tree.unread(Tree::ROOT)), (1, 1));
    }

    #[test]
    fn an_unreadable_root_is_an_error_and_cancelling_gives_no_result() {
        let dir = TempDir::new().unwrap();
        let control = ScanControl::default();
        assert!(analyze(&dir.path().join("nothing"), true, 2, &control).is_err());
        control.cancel();
        assert!(analyze(dir.path(), true, 2, &control).unwrap().is_none());
    }

    #[test]
    fn a_crashing_thread_does_not_block_the_others() {
        let control = ScanControl::default();
        let shared = Shared {
            state: Mutex::new(State {
                folders: vec![Folder::new(OsStr::new("x").into(), 0, 0, None)],
                pending: vec![],
                active: 1,
                broken: false,
            }),
            changed: Condvar::new(),
            control: &control,
        };
        thread::scope(|scope| {
            let waiting = scope.spawn(|| work(&shared).len());
            let crashed = scope.spawn(|| {
                let _alarm = Alarm(&shared);
                panic!("expected by the test");
            });
            assert!(crashed.join().is_err());
            assert_eq!(waiting.join().unwrap(), 0);
        });
    }

    /// Reads the real system drive, or the path in `BESEN_DISK`, without changing anything.
    #[test]
    #[ignore = "measurement, takes a while"]
    fn disk_speed() {
        let root = std::env::var_os("BESEN_DISK").map_or("C:\\".into(), PathBuf::from);
        for threads in [4, 1, 2, 4, 8] {
            let start = std::time::Instant::now();
            let tree = analyze(&root, true, threads, &ScanControl::default());
            let tree = tree.unwrap().unwrap();
            println!(
                "{threads} threads: {:?}, {} folders, {:?}, {} unread",
                start.elapsed(),
                tree.folders.len(),
                tree.total(Tree::ROOT),
                tree.unread(Tree::ROOT)
            );
        }
    }
}
