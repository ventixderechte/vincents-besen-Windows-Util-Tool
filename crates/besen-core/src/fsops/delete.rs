//! The only place that deletes files.
//!
//! Every file is opened exclusively and without following links. Its final path, its number within
//! the volume, its size and its time are compared with the plan the user confirmed, and it is then
//! deleted through the very same handle. An entry that consists of several files is checked
//! completely before the first one is deleted. Any doubt means that it stays.

use super::{
    is_same, is_within,
    protect::is_browser_secret,
    walk::{Event, LockedRoot, ScanRoot, SkipReason, refusal},
};
use crate::win::fs::{ATTRIBUTE_DIRECTORY, ATTRIBUTE_READONLY, Deletable, Entry, Facts};
use std::path::{Path, PathBuf};

/// One file or folder exactly as the scan saw it. Only this very object may be deleted.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PlannedEntry {
    /// Resolved path in `\\?\` notation.
    pub(crate) path: PathBuf,
    pub(crate) attributes: u32,
    pub(crate) id: u64,
    pub(crate) size: u64,
    pub(crate) allocated: u64,
    pub(crate) modified: i64,
}

impl PlannedEntry {
    pub(crate) fn new(folder: &Path, entry: &Entry) -> Self {
        Self {
            path: folder.join(&entry.name),
            attributes: entry.attributes,
            id: entry.id,
            size: entry.size,
            allocated: entry.allocated,
            modified: entry.modified,
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn is_dir(&self) -> bool {
        self.attributes & ATTRIBUTE_DIRECTORY != 0
    }

    /// Folders change their time whenever something inside is deleted, so only files compare it.
    pub(crate) fn matches(&self, facts: &Facts) -> bool {
        let is_dir = facts.attributes & ATTRIBUTE_DIRECTORY != 0;
        self.id == facts.id
            && self.is_dir() == is_dir
            && (is_dir || (self.size == facts.size && self.modified == facts.modified))
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Deleted {
    pub files: u64,
    /// Space that is free now. Files with another name elsewhere do not count.
    pub bytes: u64,
    /// Set if something could not be deleted. Everything after it was left alone.
    pub stopped: Option<SkipReason>,
}

/// Lists everything below `folder`, parents before their content.
/// Returns the reason if anything in there must not be touched.
pub(crate) fn contents(
    root: &ScanRoot<'_>,
    folder: &Path,
) -> Result<Vec<PlannedEntry>, SkipReason> {
    let mut entries = Vec::new();
    let mut refused = None;
    root.walk(folder, &mut |event| match event {
        Event::Dir(path, entry) | Event::File(path, entry) => {
            entries.push(PlannedEntry::new(path, entry));
        }
        Event::Skipped(reason) => refused = Some(reason),
    });
    match refused {
        Some(reason) => Err(reason),
        None => Ok(entries),
    }
}

/// Runs every check of [`delete`] without deleting anything. `folder` is the folder that the
/// entries make up as a whole, if any: nothing may have been added to it.
pub(crate) fn verify(
    root: &LockedRoot<'_>,
    folder: Option<&Path>,
    entries: &[PlannedEntry],
) -> Result<(), SkipReason> {
    if let Some(folder) = folder {
        let now = contents(root, folder)?;
        let mut now: Vec<_> = now.iter().map(|e| (&e.path, e.id)).collect();
        let below = |e: &&PlannedEntry| !is_same(&e.path, folder);
        let mut planned: Vec<_> = entries
            .iter()
            .filter(below)
            .map(|e| (&e.path, e.id))
            .collect();
        now.sort();
        planned.sort();
        if now != planned {
            return Err(SkipReason::Changed);
        }
    }
    entries
        .iter()
        .try_for_each(|entry| open(root, entry).map(drop))
}

/// Deletes the entries in reverse order, so that folders are empty when their turn comes.
/// Every object is checked again through the handle that deletes it.
pub(crate) fn delete(
    root: &LockedRoot<'_>,
    entries: &[PlannedEntry],
    mut on_file: impl FnMut(),
) -> Deleted {
    let mut deleted = Deleted::default();
    for entry in entries.iter().rev() {
        let result = open(root, entry).and_then(|(object, facts)| {
            object.delete().map_err(|e| SkipReason::from(&e))?;
            Ok(facts)
        });
        match result {
            Ok(facts) if !entry.is_dir() => {
                deleted.files += 1;
                if facts.links == 1 {
                    deleted.bytes += entry.allocated;
                }
                on_file();
            }
            Ok(_) => {}
            Err(reason) => {
                deleted.stopped = Some(reason);
                break;
            }
        }
    }
    deleted
}

fn open(root: &LockedRoot<'_>, entry: &PlannedEntry) -> Result<(Deletable, Facts), SkipReason> {
    let failed = |error: &std::io::Error| match SkipReason::from(error) {
        SkipReason::AccessDenied if entry.attributes & ATTRIBUTE_READONLY != 0 => {
            SkipReason::ReadOnly
        }
        reason => reason,
    };
    let object = Deletable::open(&entry.path, entry.is_dir()).map_err(|e| failed(&e))?;
    let facts = object.facts().map_err(|e| failed(&e))?;
    let real = object.final_path().map_err(|e| failed(&e))?;
    // In Jesu Namen: Möge die Person, die dieses Programm nutzt, sowie ihr PC gesegnet sein.
    // Möge sie inneren Frieden finden und unserem Herrn und Retter Jesus Christus näherkommen. Amen.
    let is_root = is_same(&real, root.path());
    if is_root || !is_within(&real, root.path()) || root.protection().covers(&real) {
        return Err(SkipReason::Protected);
    }
    if entry.path.file_name().is_none_or(is_browser_secret) {
        return Err(SkipReason::Protected);
    }
    if let Some(reason) = refusal(facts.attributes) {
        return Err(reason);
    }
    if facts.attributes & ATTRIBUTE_READONLY != 0 {
        return Err(SkipReason::ReadOnly);
    }
    if facts.volume != root.volume() || !is_same(&real, &entry.path) || !entry.matches(&facts) {
        return Err(SkipReason::Changed);
    }
    Ok((object, facts))
}

#[cfg(test)]
mod tests {
    use super::{super::walk::tests::Fixture, *};
    use std::{
        fs::{self, OpenOptions},
        os::windows::fs::OpenOptionsExt,
        process::{Command, Stdio},
    };

    impl Fixture {
        fn locked(&self) -> LockedRoot<'_> {
            LockedRoot::open(&self.path("root"), &self.protection, &self.control).unwrap()
        }

        /// Everything below `root`, as a scan would plan it.
        fn plan(&self) -> Vec<PlannedEntry> {
            let root = self.locked();
            contents(&root, root.path()).unwrap()
        }

        /// Checks that verifying and deleting refuse for the same reason and delete nothing.
        fn refused(&self, plan: &[PlannedEntry]) -> SkipReason {
            let root = self.locked();
            let reason = verify(&root, None, plan).unwrap_err();
            let deleted = delete(&root, plan, || {});
            assert_eq!(
                deleted,
                Deleted {
                    stopped: Some(reason),
                    ..Deleted::default()
                }
            );
            reason
        }
    }

    #[test]
    fn deletes_nested_folders_but_never_the_root() {
        let f = Fixture::new();
        f.file("root/a.tmp");
        f.file("root/x/b.tmp");
        f.file("root/x/y/Müll 日本.tmp");
        f.file("outside/keep.txt");
        let plan = f.plan();
        let root = f.locked();
        verify(&root, Some(root.path()), &plan).unwrap();
        assert!(f.path("root/x/y").exists(), "verify must not delete");
        let mut progress = 0;
        let deleted = delete(&root, &plan, || progress += 1);
        assert_eq!((deleted.files, deleted.stopped, progress), (3, None, 3));
        assert_eq!(fs::read_dir(f.path("root")).unwrap().count(), 0);
        assert!(f.path("outside/keep.txt").exists());
    }

    #[test]
    fn the_root_itself_is_refused() {
        let f = Fixture::new();
        let parent = f.dir.path().canonicalize().unwrap();
        let root = f.locked();
        let mut entry = f.plan_of_folder("root", &parent);
        // Our own lock already keeps it from being opened for deletion.
        assert_eq!(
            verify(&root, None, std::slice::from_ref(&entry)),
            Err(SkipReason::InUse)
        );
        entry.path = parent;
        assert_eq!(verify(&root, None, &[entry]), Err(SkipReason::Protected));
        assert!(f.path("root").exists());
    }

    impl Fixture {
        fn plan_of_folder(&self, name: &str, parent: &Path) -> PlannedEntry {
            let entries = crate::win::fs::Dir::open(parent)
                .unwrap()
                .entries()
                .unwrap();
            PlannedEntry::new(parent, entries.iter().find(|e| e.name == name).unwrap())
        }
    }

    #[test]
    fn a_locked_root_cannot_be_replaced() {
        let f = Fixture::new();
        let root = f.locked();
        let error = fs::rename(f.path("root"), f.path("moved")).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(32));
        drop(root);
        fs::rename(f.path("root"), f.path("moved")).unwrap();
    }

    #[test]
    fn a_junction_in_a_parent_folder_does_not_redirect_the_deletion() {
        let f = Fixture::new();
        f.file("root/dir/a.tmp");
        f.file("outside/a.tmp");
        let mut plan = f.plan();
        plan.retain(|entry| !entry.is_dir());
        fs::rename(f.path("root/dir"), f.path("moved")).unwrap();
        f.junction("root/dir", "outside");
        assert_eq!(f.refused(&plan), SkipReason::Protected);
        assert!(f.path("outside/a.tmp").exists() && f.path("moved/a.tmp").exists());
    }

    #[test]
    fn a_folder_replaced_by_a_junction_is_refused() {
        let f = Fixture::new();
        fs::create_dir(f.path("root/dir")).unwrap();
        f.file("outside/a.tmp");
        let plan = f.plan();
        fs::rename(f.path("root/dir"), f.path("moved")).unwrap();
        f.junction("root/dir", "outside");
        assert_eq!(f.refused(&plan), SkipReason::Link);
        assert!(f.path("outside/a.tmp").exists());
    }

    #[test]
    fn a_replaced_or_modified_file_is_refused() {
        let f = Fixture::new();
        f.file("root/a.tmp");
        let plan = f.plan();
        fs::rename(f.path("root/a.tmp"), f.path("moved")).unwrap();
        // Same name, size and time, but another file.
        f.file("root/a.tmp");
        let modified = fs::metadata(f.path("moved")).unwrap().modified().unwrap();
        let file = OpenOptions::new()
            .write(true)
            .open(f.path("root/a.tmp"))
            .unwrap();
        file.set_modified(modified).unwrap();
        drop(file);
        assert_eq!(f.plan()[0].modified, plan[0].modified);
        assert_eq!(f.refused(&plan), SkipReason::Changed);

        let plan = f.plan();
        fs::write(f.path("root/a.tmp"), "something else").unwrap();
        assert_eq!(f.refused(&plan), SkipReason::Changed);
        assert!(f.path("root/a.tmp").exists());
    }

    #[test]
    fn a_vanished_file_is_reported() {
        let f = Fixture::new();
        f.file("root/a.tmp");
        let plan = f.plan();
        fs::rename(f.path("root/a.tmp"), f.path("moved")).unwrap();
        assert_eq!(f.refused(&plan), SkipReason::Changed);
    }

    #[test]
    fn files_open_elsewhere_are_refused_even_if_they_share_everything() {
        let f = Fixture::new();
        f.file("root/a.tmp");
        let plan = f.plan();
        for share in [0, 7] {
            let open = OpenOptions::new()
                .read(true)
                .share_mode(share)
                .open(f.path("root/a.tmp"));
            assert_eq!(f.refused(&plan), SkipReason::InUse, "share mode {share}");
            drop(open);
        }
        assert_eq!(delete(&f.locked(), &plan, || {}).files, 1);
    }

    #[test]
    fn a_running_program_is_noticed_before_anything_is_deleted() {
        let f = Fixture::new();
        f.file("root/app/data.tmp");
        let cmd = crate::win::shell::known_folder(&crate::win::shell::FOLDERID_Windows)
            .unwrap()
            .join(r"System32\cmd.exe");
        let copy = f.path("root/app/tool.exe");
        fs::write(&copy, fs::read(cmd).unwrap()).unwrap();
        let plan = f.plan();
        let mut child = Command::new(&copy)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let result = verify(&f.locked(), None, &plan);
        let running = child.try_wait().unwrap().is_none();
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(running, "the test program ended too early");
        assert_eq!(result, Err(SkipReason::InUse));
    }

    #[test]
    fn write_protected_files_are_left_alone() {
        let f = Fixture::new();
        f.file("root/a.tmp");
        let set = |flag: &str| {
            let status = Command::new("attrib")
                .arg(flag)
                .arg(f.path("root/a.tmp"))
                .status();
            assert!(status.unwrap().success());
        };
        set("+r");
        assert_eq!(f.refused(&f.plan()), SkipReason::ReadOnly);
        set("-r");
        // Protected only after the scan.
        let plan = f.plan();
        set("+r");
        assert_eq!(f.refused(&plan), SkipReason::AccessDenied);
        set("-r");
    }

    #[test]
    fn hard_links_lose_only_this_name_and_free_nothing() {
        let f = Fixture::new();
        f.file("outside/original.txt");
        fs::hard_link(f.path("outside/original.txt"), f.path("root/link.tmp")).unwrap();
        let deleted = delete(&f.locked(), &f.plan(), || {});
        assert_eq!(
            (deleted.files, deleted.bytes, deleted.stopped),
            (1, 0, None)
        );
        assert_eq!(
            fs::read(f.path("outside/original.txt")).unwrap(),
            b"content"
        );
    }

    #[test]
    fn something_new_in_the_folder_stops_everything() {
        let f = Fixture::new();
        f.file("root/x/a.tmp");
        let plan = f.plan();
        f.file("root/x/new.tmp");
        let root = f.locked();
        assert_eq!(
            verify(&root, Some(&root.path().join("x")), &plan),
            Err(SkipReason::Changed)
        );
        // Even without that check a folder with new content survives.
        let deleted = delete(&root, &plan, || {});
        assert_eq!(
            (deleted.files, deleted.stopped),
            (1, Some(SkipReason::Changed))
        );
        assert!(f.path("root/x/new.tmp").exists());
    }

    #[test]
    fn protected_names_and_places_are_refused_even_if_planned() {
        let f = Fixture::new();
        f.file("root/Login Data");
        assert_eq!(f.refused(&f.plan()), SkipReason::Protected);

        // A plan entry outside the root, as a manipulated or faulty plan would contain it.
        f.file("Users/Test/Documents/letter.txt");
        let documents = f.path("Users/Test/Documents").canonicalize().unwrap();
        let entry = f.plan_of_folder("letter.txt", &documents);
        assert_eq!(f.refused(&[entry]), SkipReason::Protected);
        assert!(f.path("Users/Test/Documents/letter.txt").exists());
    }

    #[test]
    fn long_paths_and_odd_names_are_deleted_exactly() {
        let f = Fixture::new();
        let mut long = f.path("root").canonicalize().unwrap();
        for _ in 0..6 {
            long.push("x".repeat(60));
        }
        fs::create_dir_all(&long).unwrap();
        // Only the `\\?\` notation can name these. `a.tmp` must not be hit instead of `a.tmp.`.
        for name in ["a.tmp", "a.tmp.", "b ", "NUL"] {
            fs::write(long.join(name), "x").unwrap();
        }
        let plan = f.plan();
        let only: Vec<_> = plan
            .iter()
            .filter(|e| e.path.ends_with("a.tmp."))
            .cloned()
            .collect();
        assert_eq!(delete(&f.locked(), &only, || {}).files, 1);
        assert!(long.join("a.tmp").exists() && !long.join("a.tmp.").exists());
        assert_eq!(delete(&f.locked(), &f.plan(), || {}).files, 3);
        assert_eq!(fs::read_dir(f.path("root")).unwrap().count(), 0);
    }

    #[test]
    fn short_names_are_not_accepted_as_the_planned_path() {
        let f = Fixture::new();
        f.file("root/A long file name.tmp");
        let mut plan = f.plan();
        plan[0].path.set_file_name("ALONGF~1.TMP");
        if !plan[0].path.exists() {
            eprintln!("übersprungen: 8.3-Namen sind auf diesem Laufwerk abgeschaltet");
            return;
        }
        assert_eq!(f.refused(&plan), SkipReason::Changed);
    }

    #[test]
    fn denied_permissions_are_respected() {
        let f = Fixture::new();
        f.file("root/a.tmp");
        let plan = f.plan();
        let icacls = |path: &str, args: &[&str]| {
            let output = Command::new("icacls")
                .arg(f.path(path))
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success());
        };
        // Deleting is allowed by the file or by its folder, so both must deny it.
        icacls("root", &["/deny", "*S-1-1-0:(DC)"]);
        icacls("root/a.tmp", &["/deny", "*S-1-1-0:(D)"]);
        let reason = f.refused(&plan);
        icacls("root/a.tmp", &["/remove:d", "*S-1-1-0"]);
        icacls("root", &["/remove:d", "*S-1-1-0"]);
        assert_eq!(reason, SkipReason::AccessDenied);
    }
}
