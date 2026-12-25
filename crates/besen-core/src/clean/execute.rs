use super::{Area, CleanPlan, ConfirmedPlan, Content, Item};
use crate::{
    Result,
    fsops::{
        delete::{self, Deleted, PlannedEntry},
        is_same,
        protect::Protection,
        strip_verbatim,
        walk::{LockedRoot, RootError, ScanControl, SkipReason},
    },
    paths::KnownFolders,
    rules::NativeAction,
    win::{process, shell, text::eq_ignore_case, thumbnails},
};
use std::collections::BTreeMap;

/// Actions outside the file system. Tests replace them, so they never touch the real recycle bin.
pub trait Host {
    /// Number and size of the items in the recycle bin.
    ///
    /// # Errors
    /// Fails if the recycle bin cannot be queried.
    fn recycle_bin(&self) -> Result<(u64, u64)>;

    /// # Errors
    /// Fails if the recycle bin cannot be emptied.
    fn empty_recycle_bin(&self) -> Result<()>;

    /// Size of the cache for thumbnails and icons.
    ///
    /// # Errors
    /// Fails if Windows does not know the size.
    fn thumbnail_cache(&self) -> Result<u64>;

    /// # Errors
    /// Fails if Windows cannot empty the cache.
    fn empty_thumbnail_cache(&self) -> Result<()>;

    /// # Errors
    /// Fails if the running programs cannot be listed.
    fn running(&self) -> Result<Vec<String>>;
}

pub struct WindowsHost;

impl Host for WindowsHost {
    fn recycle_bin(&self) -> Result<(u64, u64)> {
        shell::recycle_bin()
    }

    fn empty_recycle_bin(&self) -> Result<()> {
        shell::empty_recycle_bin()
    }

    fn thumbnail_cache(&self) -> Result<u64> {
        thumbnails::size()
    }

    fn empty_thumbnail_cache(&self) -> Result<()> {
        thumbnails::empty()
    }

    fn running(&self) -> Result<Vec<String>> {
        process::running()
    }
}

#[derive(Debug, Default)]
pub struct CleanReport {
    pub areas: Vec<AreaReport>,
    /// The user stopped the cleanup. Items not reached are missing from the report.
    pub cancelled: bool,
    pub worker: WorkerState,
}

/// What became of the elevated worker, if one was needed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorkerState {
    #[default]
    Fine,
    /// It had ended before the cleanup, so it has deleted nothing.
    Gone,
    /// It did not report back, so it is unknown what it has deleted.
    Lost,
}

/// What happened to the selected items of one group.
#[derive(Debug, PartialEq, Eq)]
pub struct AreaReport {
    pub id: String,
    pub name: String,
    pub is_recycle_bin: bool,
    /// Selected items that are completely gone.
    pub items: u64,
    pub files: u64,
    /// Space that is free now.
    pub bytes: u64,
    /// Items that were left alone, by reason.
    pub skipped: BTreeMap<SkipReason, u64>,
}

/// Deletes what the user confirmed, except for the part of the elevated worker. Every item is checked completely before its first file is
/// deleted. Cancelling takes effect between two items, so none is left half deleted.
pub fn execute(
    plan: ConfirmedPlan,
    folders: &KnownFolders,
    host: &dyn Host,
    control: &ScanControl,
) -> CleanReport {
    run(&plan.0, folders, host, control, true)
}

/// Does the same checks as [`execute`] but deletes nothing (dry run).
/// The report tells what would be deleted.
pub fn rehearse(
    plan: &CleanPlan,
    folders: &KnownFolders,
    host: &dyn Host,
    control: &ScanControl,
) -> CleanReport {
    run(plan, folders, host, control, false)
}

fn run(
    plan: &CleanPlan,
    folders: &KnownFolders,
    host: &dyn Host,
    control: &ScanControl,
    for_real: bool,
) -> CleanReport {
    // Known folders may have been moved since the search.
    let protection = Protection::new(folders);
    let mut report = CleanReport::default();
    for area in plan.areas() {
        if area.group.is_elevated() {
            continue;
        }
        let mut result = AreaReport {
            id: area.group.log_id().to_owned(),
            name: area.group.name.clone(),
            is_recycle_bin: area.group.is_recycle_bin(),
            items: 0,
            files: 0,
            bytes: 0,
            skipped: BTreeMap::new(),
        };
        for item in &area.items {
            if control.is_cancelled() {
                report.cancelled = true;
                break;
            }
            let done = clean_item(&area, item, &protection, host, control, for_real);
            result.files += done.files;
            result.bytes += done.bytes;
            match done.stopped {
                Some(reason) => *result.skipped.entry(reason).or_default() += 1,
                None => result.items += 1,
            }
        }
        tracing::info!(
            rule = result.id,
            files = result.files,
            bytes = result.bytes,
            skipped = result.skipped.values().sum::<u64>(),
            for_real,
            "cleaned"
        );
        report.areas.push(result);
        if report.cancelled {
            break;
        }
    }
    report
}

fn clean_item(
    area: &Area<'_>,
    item: &Item,
    protection: &Protection,
    host: &dyn Host,
    control: &ScanControl,
    for_real: bool,
) -> Deleted {
    let refuse = |reason| Deleted {
        stopped: Some(reason),
        ..Deleted::default()
    };
    let all = Deleted {
        files: item.files,
        bytes: item.bytes,
        stopped: None,
    };
    if let Some(process) = &area.group.process {
        match host.running() {
            Ok(names)
                if !names
                    .iter()
                    .any(|n| eq_ignore_case(n.as_ref(), process.as_ref())) => {}
            Ok(_) => return refuse(SkipReason::InUse),
            Err(error) => {
                tracing::warn!(%error, "running programs unknown");
                return refuse(SkipReason::Io);
            }
        }
    }
    match &item.content {
        Content::Native(NativeAction::ThumbnailCache) => {
            // The size changes all the time and nothing in it is unique, so it need not match.
            let result = host.thumbnail_cache().and_then(|before| {
                if !for_real {
                    return Ok(Deleted {
                        bytes: before,
                        ..Deleted::default()
                    });
                }
                host.empty_thumbnail_cache()?;
                let bytes = before.saturating_sub(host.thumbnail_cache()?);
                // Explorer may keep files open.
                let stopped = (bytes == 0 && before > 0).then_some(SkipReason::InUse);
                Ok(Deleted {
                    files: 0,
                    bytes,
                    stopped,
                })
            });
            result.unwrap_or_else(|error| {
                tracing::warn!(%error, "thumbnail cache could not be emptied");
                refuse(SkipReason::Io)
            })
        }
        Content::Native(NativeAction::RecycleBin) => {
            let result = host.recycle_bin().and_then(|now| {
                // Something may have been put there after the user confirmed.
                if now != (item.files, item.bytes) {
                    return Ok(refuse(SkipReason::Changed));
                }
                if !for_real {
                    return Ok(all);
                }
                host.empty_recycle_bin()?;
                // The documentation does not say whether partial failures are reported.
                let (files, bytes) = host.recycle_bin()?;
                Ok(Deleted {
                    files: item.files.saturating_sub(files),
                    bytes: item.bytes.saturating_sub(bytes),
                    stopped: (files > 0).then_some(SkipReason::InUse),
                })
            });
            result.unwrap_or_else(|error| {
                tracing::warn!(%error, "recycle bin could not be emptied");
                refuse(SkipReason::Io)
            })
        }
        Content::Elevated => refuse(SkipReason::AccessDenied),
        Content::Files { root, entries } => {
            // A cancellation must not interrupt the checks of an item, so they have their own.
            let checks = ScanControl::default();
            let locked = match LockedRoot::open(root, protection, &checks) {
                Ok(locked) if is_same(locked.path(), root) => locked,
                Ok(_) | Err(RootError::Missing) => return refuse(SkipReason::Changed),
                Err(RootError::Link) => return refuse(SkipReason::Link),
                Err(RootError::Protected) => return refuse(SkipReason::Protected),
                Err(RootError::Io(error)) => return refuse((&error).into()),
            };
            // The cache folder of a browser is a root itself; other folders lie below their root.
            let folder = if !item.is_dir {
                None
            } else if is_same(&item.path, &strip_verbatim(root)) {
                Some(root.as_path())
            } else {
                entries.first().map(PlannedEntry::path)
            };
            if let Err(reason) = delete::verify(&locked, folder, entries) {
                return refuse(reason);
            }
            if !for_real {
                return all;
            }
            delete::delete(&locked, entries, || control.count_file())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        browser,
        clean::{Group, Status, scan::tests::Fixture, scan_browsers, scan_rules},
        rules::RuleSet,
    };
    use std::{cell::Cell, collections::BTreeSet, fs, sync::Arc};

    #[derive(Default)]
    struct FakeHost {
        bin: Cell<(u64, u64)>,
        emptied: Cell<bool>,
        /// What emptying leaves behind.
        stuck: (u64, u64),
        /// Size of the thumbnail cache before and after emptying.
        thumbnails: Cell<(u64, u64)>,
        running: Vec<String>,
    }

    impl Host for FakeHost {
        fn recycle_bin(&self) -> Result<(u64, u64)> {
            Ok(self.bin.get())
        }

        fn empty_recycle_bin(&self) -> Result<()> {
            self.emptied.set(true);
            self.bin.set(self.stuck);
            Ok(())
        }

        fn thumbnail_cache(&self) -> Result<u64> {
            Ok(self.thumbnails.get().0)
        }

        fn empty_thumbnail_cache(&self) -> Result<()> {
            let (_, after) = self.thumbnails.get();
            self.thumbnails.set((after, after));
            Ok(())
        }

        fn running(&self) -> Result<Vec<String>> {
            Ok(self.running.clone())
        }
    }

    fn select_all(groups: Vec<Group>) -> CleanPlan {
        let selection = groups
            .iter()
            .map(|g| (0..g.items.len()).collect())
            .collect();
        CleanPlan::new(groups.into(), selection)
    }

    impl Fixture {
        fn groups(&self, id: &str) -> Vec<Group> {
            vec![self.scan(id)]
        }

        fn execute(&self, plan: CleanPlan, host: &FakeHost) -> CleanReport {
            execute(plan.confirm(), &self.folders, host, &self.control)
        }
    }

    #[test]
    fn deletes_only_what_was_selected() {
        let f = Fixture::new();
        for name in ["a.dmp", "b.dmp", "c.txt"] {
            f.file(&format!(r"CrashDumps\{name}"), 9, 9);
        }
        let groups = f.groups("windows.crash-dumps");
        let b = groups[0]
            .items
            .iter()
            .position(|i| i.path.ends_with("b.dmp"))
            .unwrap();
        let plan = CleanPlan::new(groups.into(), vec![BTreeSet::from([b, 99])]);
        assert_eq!(plan.areas()[0].files(), 1);
        let report = f.execute(plan, &FakeHost::default());
        assert_eq!(
            (report.areas[0].files, report.areas[0].skipped.len()),
            (1, 0)
        );
        assert!(report.areas[0].bytes >= 5000);
        let left = |name: &str| f.local("CrashDumps").join(name).exists();
        assert!(left("a.dmp") && !left("b.dmp") && left("c.txt"));
    }

    #[test]
    fn rehearsal_reports_the_same_but_deletes_nothing() {
        let f = Fixture::new();
        f.file(r"Temp\dir\old.tmp", 9, 9);
        super::super::scan::tests::age(&f.local(r"Temp\dir"), 9, 9);
        let plan = select_all(f.groups("windows.user-temp"));
        let rehearsed = rehearse(&plan, &f.folders, &FakeHost::default(), &f.control);
        assert!(f.local(r"Temp\dir\old.tmp").exists());
        let report = f.execute(plan, &FakeHost::default());
        assert_eq!(report.areas, rehearsed.areas);
        assert_eq!(report.areas[0].files, 1);
        assert!(f.local("Temp").exists() && !f.local(r"Temp\dir").exists());
    }

    #[test]
    fn one_open_file_keeps_its_whole_folder_but_not_the_others() {
        let f = Fixture::new();
        for path in [r"D3DSCache\x\1", r"D3DSCache\x\2", r"D3DSCache\y\1"] {
            f.file(path, 0, 0);
        }
        let plan = select_all(f.groups("windows.d3d-shader-cache"));
        let open = fs::File::open(f.local(r"D3DSCache\x\2")).unwrap();
        let report = f.execute(plan, &FakeHost::default());
        drop(open);
        assert_eq!(report.areas[0].files, 1);
        assert_eq!(
            report.areas[0].skipped,
            BTreeMap::from([(SkipReason::InUse, 1)])
        );
        assert!(f.local(r"D3DSCache\x\1").exists() && !f.local(r"D3DSCache\y").exists());
    }

    #[test]
    fn a_file_added_after_the_search_keeps_the_folder() {
        let f = Fixture::new();
        f.file(r"D3DSCache\x\1", 0, 0);
        let plan = select_all(f.groups("windows.d3d-shader-cache"));
        f.file(r"D3DSCache\x\new", 0, 0);
        let report = f.execute(plan, &FakeHost::default());
        assert_eq!(
            report.areas[0].skipped,
            BTreeMap::from([(SkipReason::Changed, 1)])
        );
        assert!(f.local(r"D3DSCache\x\1").exists());
    }

    #[test]
    fn a_folder_that_became_personal_is_protected() {
        let mut f = Fixture::new();
        f.file(r"CrashDumps\a.dmp", 0, 0);
        let plan = select_all(f.groups("windows.crash-dumps"));
        f.folders.personal.push(f.local("CrashDumps"));
        let report = f.execute(plan, &FakeHost::default());
        assert_eq!(
            report.areas[0].skipped,
            BTreeMap::from([(SkipReason::Protected, 1)])
        );
        assert!(f.local(r"CrashDumps\a.dmp").exists());
    }

    #[test]
    fn browser_caches_are_emptied_only_while_the_browser_is_closed() {
        let f = Fixture::new();
        let data = r"Vivaldi\User Data";
        f.file(&format!(r"{data}\Default\Cache\Cache_Data\data_1"), 0, 0);
        f.file(&format!(r"{data}\Default\Login Data"), 0, 0);
        fs::write(
            f.local(data).join("Local State"),
            r#"{"profile":{"info_cache":{"Default":{}}}}"#,
        )
        .unwrap();
        let defs = RuleSet::built_in().unwrap().browsers;
        let plan = || {
            let browsers = browser::detect(&defs, &f.folders, &[]);
            select_all(scan_browsers(&browsers, &f.protection, &f.control))
        };
        let open = FakeHost {
            running: vec!["VIVALDI.exe".into()],
            ..Default::default()
        };
        let report = f.execute(plan(), &open);
        assert_eq!(
            report.areas[0].skipped,
            BTreeMap::from([(SkipReason::InUse, 1)])
        );
        assert_eq!(report.areas[0].files, 0);

        let report = f.execute(plan(), &FakeHost::default());
        assert_eq!(
            (report.areas[0].id.as_str(), report.areas[0].files),
            ("vivaldi", 1)
        );
        let profile = f.local(data).join("Default");
        assert_eq!(fs::read_dir(profile.join("Cache")).unwrap().count(), 0);
        assert!(profile.join("Login Data").exists());
    }

    #[test]
    fn groups_in_use_or_without_rights_never_enter_a_plan() {
        let f = Fixture::new();
        f.file(r"CrashDumps\a.dmp", 0, 0);
        for status in [
            Status::InUse,
            Status::NeedsAdmin,
            Status::Failed,
            Status::Missing,
        ] {
            let mut groups = f.groups("windows.crash-dumps");
            groups[0].status = status;
            assert!(select_all(groups).areas().is_empty(), "{status:?}");
        }
    }

    #[test]
    fn recycle_bin_is_emptied_only_if_it_is_as_confirmed() {
        let f = Fixture::new();
        // The group comes from a template, because searching would query the real recycle bin.
        let plan = || {
            f.file(r"CrashDumps\a.dmp", 0, 0);
            let mut groups = f.groups("windows.crash-dumps");
            let item = &mut groups[0].items[0];
            (item.files, item.bytes, item.content) =
                (3, 300, Content::Native(NativeAction::RecycleBin));
            select_all(groups)
        };
        let host = FakeHost::default();
        host.bin.set((4, 400));
        let report = f.execute(plan(), &host);
        assert_eq!(
            report.areas[0].skipped,
            BTreeMap::from([(SkipReason::Changed, 1)])
        );
        assert!(!host.emptied.get());

        host.bin.set((3, 300));
        rehearse(&plan(), &f.folders, &host, &f.control);
        assert!(!host.emptied.get());
        let report = f.execute(plan(), &host);
        assert_eq!((report.areas[0].files, host.emptied.get()), (3, true));

        // Only what is really gone is reported.
        let host = FakeHost {
            bin: Cell::new((3, 300)),
            stuck: (1, 100),
            ..Default::default()
        };
        let area = &f.execute(plan(), &host).areas[0];
        assert_eq!((area.items, area.files, area.bytes), (0, 2, 200));
        assert_eq!(area.skipped, BTreeMap::from([(SkipReason::InUse, 1)]));
    }

    #[test]
    fn thumbnail_cache_reports_what_is_really_gone() {
        let f = Fixture::new();
        f.file(r"CrashDumps\a.dmp", 0, 0);
        let plan = || {
            let mut groups = f.groups("windows.crash-dumps");
            groups[0].items[0].content = Content::Native(NativeAction::ThumbnailCache);
            select_all(groups)
        };
        let host = FakeHost::default();
        host.thumbnails.set((1000, 24));
        let dry = rehearse(&plan(), &f.folders, &host, &f.control);
        assert_eq!((dry.areas[0].bytes, host.thumbnails.get().0), (1000, 1000));
        let report = f.execute(plan(), &host);
        assert_eq!((report.areas[0].items, report.areas[0].bytes), (1, 976));

        // Explorer keeps everything open.
        let report = f.execute(plan(), &host);
        assert_eq!((report.areas[0].items, report.areas[0].bytes), (0, 0));
        assert_eq!(
            report.areas[0].skipped,
            BTreeMap::from([(SkipReason::InUse, 1)])
        );
        assert!(f.local(r"CrashDumps\a.dmp").exists());
    }

    #[test]
    fn cancelling_leaves_the_rest_alone() {
        let f = Fixture::new();
        f.file(r"CrashDumps\a.dmp", 0, 0);
        let plan = select_all(f.groups("windows.crash-dumps"));
        f.control.cancel();
        let report = f.execute(plan, &FakeHost::default());
        assert!(report.cancelled);
        assert!(f.local(r"CrashDumps\a.dmp").exists());
    }

    /// Run with `cargo test --release -- --ignored --nocapture clean_speed`.
    #[test]
    #[ignore = "creates and deletes 100,000 files"]
    fn clean_speed() {
        let f = Fixture::new();
        f.many_files();
        let mut rules = RuleSet::built_in().unwrap().rules;
        rules.truncate(1);
        rules[0].conditions.min_age_days = 0;
        let groups = scan_rules(&rules, &f.folders, &f.protection, &f.control);
        let plan = select_all(groups);
        let host = FakeHost::default();
        let start = std::time::Instant::now();
        assert_eq!(
            rehearse(&plan, &f.folders, &host, &f.control).areas[0].files,
            100_000
        );
        println!("checked in {:?}", start.elapsed());
        let start = std::time::Instant::now();
        let report = execute(
            plan.confirm(),
            &f.folders,
            &host,
            &Arc::new(ScanControl::default()),
        );
        println!("checked and deleted in {:?}", start.elapsed());
        assert_eq!(report.areas[0].files, 100_000);
        assert_eq!(fs::read_dir(f.local("Temp")).unwrap().count(), 0);
    }
}
