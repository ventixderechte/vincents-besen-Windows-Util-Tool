use super::{Copy, Group};
use crate::{
    fsops::{
        protect::Protection,
        recycle::{Bin, WindowsBin, recycle},
        walk::{ScanControl, SkipReason},
    },
    win::fs::Sharing,
};
use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

/// The copies the user wants to get rid of. Cannot be changed any more.
#[derive(Debug)]
pub struct RemovalPlan {
    groups: Arc<[Group]>,
    selection: Vec<BTreeSet<usize>>,
}

impl RemovalPlan {
    /// `selection` holds the indexes of the selected copies for each group. A group without any
    /// copy left over is ignored as a whole, as are unknown indexes.
    pub fn new(groups: Arc<[Group]>, selection: Vec<BTreeSet<usize>>) -> Self {
        Self { groups, selection }
    }

    /// For each affected group the copies to be moved and those that stay. Both are never empty.
    fn parts(&self) -> impl Iterator<Item = (Vec<&Copy>, Vec<&Copy>)> {
        self.groups
            .iter()
            .zip(&self.selection)
            .map(|(group, selected)| {
                let (moved, kept): (Vec<_>, Vec<_>) = group
                    .copies
                    .iter()
                    .enumerate()
                    .partition(|(i, _)| selected.contains(i));
                let plain = |list: Vec<(usize, _)>| list.into_iter().map(|(_, c)| c).collect();
                (plain(moved), plain(kept))
            })
            .filter(|(moved, kept): &(Vec<_>, Vec<_>)| !moved.is_empty() && !kept.is_empty())
    }

    /// The copies that would be moved.
    pub fn copies(&self) -> Vec<&Copy> {
        self.parts().flat_map(|(moved, _)| moved).collect()
    }

    pub fn bytes(&self) -> u64 {
        self.copies().iter().map(|copy| copy.entry.allocated).sum()
    }

    /// Call this only after the user has seen the plan and agreed to it.
    pub fn confirm(self) -> ConfirmedRemoval {
        ConfirmedRemoval(self)
    }
}

/// A plan the user agreed to. The only thing that can be executed, and only once.
#[derive(Debug)]
pub struct ConfirmedRemoval(RemovalPlan);

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Files in the recycle bin now.
    pub files: u64,
    /// Becomes free when the recycle bin is emptied.
    pub bytes: u64,
    /// Files that stayed where they are.
    pub kept: Vec<(PathBuf, SkipReason)>,
    /// Second names that could not be removed. They occupy space until deleted by hand.
    pub leftovers: Vec<PathBuf>,
    /// The user stopped before the end.
    pub cancelled: bool,
    /// Stopped because the next file no longer fits into the recycle bin.
    pub bin_full: bool,
}

/// Moves the confirmed copies to the recycle bin of Windows, one after the other.
pub fn execute(plan: ConfirmedRemoval, protection: &Protection, control: &ScanControl) -> Report {
    execute_with(&plan, protection, &WindowsBin, control)
}

fn execute_with(
    plan: &ConfirmedRemoval,
    protection: &Protection,
    bin: &dyn Bin,
    control: &ScanControl,
) -> Report {
    let mut report = Report::default();
    'groups: for (moved, kept) in plan.0.parts() {
        // Held until the group is done, so nobody can delete or change the remaining copy.
        let remaining = kept
            .iter()
            .find_map(|copy| copy.open(protection, Sharing::ReadOnly).ok());
        for copy in moved {
            if control.is_cancelled() {
                report.cancelled = true;
                break 'groups;
            }
            let result = match remaining {
                Some(_) => copy.open(protection, Sharing::All).and_then(|file| {
                    drop(file);
                    recycle(bin, protection, &copy.entry, &mut report.leftovers)
                }),
                None => Err(SkipReason::LastCopy),
            };
            match result {
                Ok(()) => {
                    control.count_file();
                    report.files += 1;
                    report.bytes += copy.entry.allocated;
                }
                Err(SkipReason::BinFull) => {
                    report.bin_full = true;
                    break 'groups;
                }
                Err(reason) => report.kept.push((copy.path(), reason)),
            }
        }
    }
    let (files, bytes, kept) = (report.files, report.bytes, report.kept.len());
    tracing::info!(files, bytes, kept, "duplicates moved to the recycle bin");
    report
}

#[cfg(test)]
#[allow(clippy::disallowed_methods, reason = "tests remove their own files")]
mod tests {
    use super::*;
    use crate::{
        duplicates::{Found, Progress, find},
        fsops::recycle::tests::{Behavior, FolderBin},
        paths::KnownFolders,
    };
    use std::{fs, path::Path};
    use tempfile::TempDir;

    const KB: usize = 1024;

    struct Fixture {
        dir: TempDir,
        protection: Protection,
        progress: Progress,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = TempDir::new().unwrap();
            fs::create_dir(dir.path().join("bin")).unwrap();
            let protection = Protection::for_personal_files(&KnownFolders::below(dir.path()));
            let progress = Progress::default();
            Self {
                dir,
                protection,
                progress,
            }
        }

        fn file(&self, path: &str, content: &[u8]) -> PathBuf {
            let path = self.dir.path().join("root").join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            path
        }

        fn find(&self, folders: &[&str]) -> Found {
            let folders: Vec<_> = folders
                .iter()
                .map(|f| self.dir.path().join(f.replace('/', "\\")))
                .collect();
            find(&folders, &self.protection, &self.progress).unwrap()
        }

        fn names(&self, found: &Found) -> Vec<Vec<String>> {
            let root = self.dir.path().canonicalize().unwrap();
            let root = crate::fsops::strip_verbatim(&root).join("root");
            let name = |copy: &Copy| {
                let path = copy.path();
                let path = path.strip_prefix(&root).unwrap().to_owned();
                path.to_string_lossy().replace('\\', "/")
            };
            let groups = found.groups.iter();
            groups
                .map(|group| {
                    let mut names: Vec<_> = group.copies.iter().map(name).collect();
                    names.sort();
                    names
                })
                .collect()
        }

        fn remove(&self, found: Found, selection: &[&[usize]], behavior: Behavior) -> Report {
            let selection = selection.iter().map(|s| s.iter().copied().collect());
            let plan = RemovalPlan::new(found.groups.into(), selection.collect());
            let bin = FolderBin {
                folder: self.dir.path().join("bin"),
                behavior,
            };
            execute_with(
                &plan.confirm(),
                &self.protection,
                &bin,
                &ScanControl::default(),
            )
        }

        fn count(&self, folder: &str) -> usize {
            fs::read_dir(self.dir.path().join(folder)).unwrap().count()
        }
    }

    #[test]
    fn finds_identical_files_only() {
        let f = Fixture::new();
        let photo = vec![1; 300 * KB];
        f.file("a/Müll 日本.jpg", &photo);
        f.file("b/copy.jpg", &photo);
        f.file("b/deep/third.jpg", &photo);
        // Same length and same ends, but different in the middle.
        let mut similar = photo.clone();
        similar[150 * KB] = 2;
        f.file("b/similar.jpg", &similar);
        // Compared completely in the first step.
        f.file("small/1.pdf", &vec![3; 110 * KB]);
        f.file("small/2.pdf", &vec![3; 110 * KB]);
        let mut other = vec![3; 110 * KB];
        other[55 * KB] = 4;
        f.file("small/3.pdf", &other);
        let found = f.find(&["root"]);
        assert_eq!(
            f.names(&found),
            [
                vec!["a/Müll 日本.jpg", "b/copy.jpg", "b/deep/third.jpg"],
                vec!["small/1.pdf", "small/2.pdf"],
            ]
        );
        assert_eq!(found.groups[0].redundant(), 600 * KB as u64);
        let (read, total) = f.progress.compared();
        assert_eq!(read, total);
        assert!(found.skipped.is_empty());
    }

    #[test]
    fn leaves_out_small_files_programs_and_several_names_of_one_file() {
        let f = Fixture::new();
        let data = vec![7; 200 * KB];
        for name in ["1", "2"] {
            f.file(&format!("{name}/library.dll"), &data);
            f.file(&format!("{name}/tiny.jpg"), &[1; KB]);
            f.file(&format!("{name}/node_modules/image.png"), &data);
            f.file(&format!("{name}/.git/image.png"), &data);
            f.file(&format!("{name}/key4.db"), &data);
        }
        let first = f.file("1/linked.png", &data);
        fs::hard_link(first, f.dir.path().join("root/2/linked.png")).unwrap();
        assert!(f.find(&["root"]).groups.is_empty());
    }

    #[test]
    fn overlapping_and_forbidden_folders() {
        let f = Fixture::new();
        f.file("a/1.jpg", &vec![1; 200 * KB]);
        f.file("a/b/2.jpg", &vec![1; 200 * KB]);
        fs::create_dir_all(f.dir.path().join("Windows")).unwrap();
        let found = f.find(&["root/a/b", "root", "root", "root/a", "Windows", "gone"]);
        assert_eq!(f.names(&found), [["a/1.jpg", "a/b/2.jpg"]]);
        assert_eq!(found.refused.len(), 2);
    }

    #[test]
    fn moves_only_what_was_selected() {
        let f = Fixture::new();
        for name in ["1.jpg", "2.jpg", "3.jpg"] {
            f.file(name, &vec![1; 200 * KB]);
        }
        let found = f.find(&["root"]);
        let gone = found.groups[0].copies[1].path();
        let report = f.remove(found, &[&[1]], Behavior::Normal);
        assert_eq!(
            (report.files, report.kept, report.leftovers),
            (1, vec![], vec![])
        );
        assert!(report.bytes >= 200 * KB as u64);
        assert!(!gone.exists());
        assert_eq!((f.count("root"), f.count("bin")), (2, 1));
    }

    #[test]
    fn a_group_never_loses_all_copies() {
        let f = Fixture::new();
        for name in ["1.jpg", "2.jpg"] {
            f.file(name, &vec![1; 200 * KB]);
        }
        let report = f.remove(f.find(&["root"]), &[&[0, 1]], Behavior::Normal);
        assert_eq!(report, Report::default());

        // The copy that should stay disappears after the search.
        let found = f.find(&["root"]);
        fs::remove_file(found.groups[0].copies[0].path()).unwrap();
        let report = f.remove(found, &[&[1]], Behavior::Normal);
        assert_eq!(report.files, 0);
        assert_eq!(report.kept[0].1, SkipReason::LastCopy);

        // Or it gets another content.
        f.file("4.jpg", &vec![1; 200 * KB]);
        let found = f.find(&["root"]);
        fs::write(found.groups[0].copies[0].path(), "edited").unwrap();
        let report = f.remove(found, &[&[1]], Behavior::Normal);
        assert_eq!(report.kept[0].1, SkipReason::LastCopy);
        assert_eq!((f.count("root"), f.count("bin")), (2, 0));
    }

    #[test]
    fn what_the_bin_does_not_take_stays() {
        let f = Fixture::new();
        for name in ["1.jpg", "2.jpg"] {
            f.file(name, &vec![1; 200 * KB]);
        }
        let report = f.remove(f.find(&["root"]), &[&[1]], Behavior::DeletesForever);
        assert_eq!(report.files, 0);
        assert_eq!(report.kept[0].1, SkipReason::NoRecycleBin);
        assert_eq!(f.count("root"), 2);
    }

    #[test]
    fn stops_when_the_bin_is_full() {
        let f = Fixture::new();
        for name in ["1.jpg", "2.jpg", "3.jpg"] {
            f.file(name, &vec![1; 200 * KB]);
        }
        let report = f.remove(f.find(&["root"]), &[&[1, 2]], Behavior::Full);
        assert_eq!((report.files, report.bin_full), (1, true));
        assert_eq!(f.count("root"), 2);
    }

    #[test]
    fn changes_behind_a_restored_time_are_noticed() {
        for index in [0, 1] {
            let f = Fixture::new();
            for name in ["1.jpg", "2.jpg"] {
                f.file(name, &vec![1; 200 * KB]);
            }
            let found = f.find(&["root"]);
            let path = found.groups[0].copies[index].path();
            let time = fs::metadata(&path).unwrap().modified().unwrap();
            fs::write(&path, vec![2; 200 * KB]).unwrap();
            let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
            file.set_modified(time).unwrap();
            drop(file);
            let report = f.remove(found, &[&[1]], Behavior::Normal);
            let reason = [SkipReason::LastCopy, SkipReason::Changed][index];
            assert_eq!((report.files, report.kept[0].1), (0, reason));
        }
    }

    #[test]
    fn files_with_further_names_and_remains_of_an_interruption() {
        let f = Fixture::new();
        let data = vec![7; 200 * KB];
        f.file("1.jpg", &data);
        let second = f.file("2.jpg", &data);
        let safety = f.dir.path().join("root/2.jpg.besen-sicherung");
        fs::hard_link(second, safety).unwrap();
        let found = f.find(&["root"]);
        assert!(found.groups.is_empty());
        assert_eq!(found.skipped[&SkipReason::Link], 1);
        assert_eq!(found.leftovers.len(), 1);
    }

    #[test]
    fn cancelling_gives_no_result() {
        let f = Fixture::new();
        f.file("1.jpg", &vec![1; 200 * KB]);
        f.progress.control.cancel();
        let folders = [f.dir.path().join("root")];
        assert!(find(&folders, &f.protection, &f.progress).is_none());
    }

    /// Searches the folders in `BESEN_FOLDERS`, separated by `;`, without changing anything.
    #[test]
    #[ignore = "measurement on real folders"]
    fn duplicates_speed() {
        let folders = std::env::var("BESEN_FOLDERS").unwrap();
        let folders: Vec<_> = folders.split(';').map(PathBuf::from).collect();
        let known = KnownFolders::from_system().unwrap();
        let progress = Progress::default();
        let start = std::time::Instant::now();
        let found = find(&folders, &Protection::for_personal_files(&known), &progress).unwrap();
        let redundant: u64 = found.groups.iter().map(Group::redundant).sum();
        println!(
            "{:?}, {} files, {} groups, {redundant} bytes redundant, {:?} read, skipped {:?}",
            start.elapsed(),
            progress.control.files(),
            found.groups.len(),
            progress.compared(),
            found.skipped
        );
        assert!(folders.iter().all(|f| Path::new(f).exists()));
    }
}
