use super::{Content, Group, Item, Status};
use crate::{
    browser::Browser,
    fsops::{
        delete::PlannedEntry,
        is_same,
        protect::{Protection, is_browser_secret, is_personal},
        strip_verbatim,
        walk::{Event, RootError, ScanControl, ScanRoot, SkipReason},
    },
    lang::t,
    paths::KnownFolders,
    rules::{Category, NativeAction, Risk, Rule, Scope, Target, Unit, matches},
    win::{fs::Entry, shell, thumbnails},
};
use std::{path::Path, time::SystemTime};

const TICKS_PER_DAY: i64 = 24 * 60 * 60 * 10_000_000;
/// Seconds between 1601 (FILETIME) and 1970 (Unix time).
const EPOCH_OFFSET_SECONDS: i64 = 11_644_473_600;

/// Searches all rules one after the other. Groups found before a cancellation are returned.
/// Rules that need administrator rights are listed, but not searched.
pub fn scan_rules(
    rules: &[Rule],
    folders: &KnownFolders,
    protection: &Protection,
    control: &ScanControl,
) -> Vec<Group> {
    scan(rules, Scope::User, folders, protection, control)
}

/// Searches rules for the whole computer. Only for the elevated worker.
pub(crate) fn scan_machine_rules(
    rules: &[Rule],
    folders: &KnownFolders,
    protection: &Protection,
    control: &ScanControl,
) -> Vec<Group> {
    scan(rules, Scope::Machine, folders, protection, control)
}

fn scan(
    rules: &[Rule],
    scope: Scope,
    folders: &KnownFolders,
    protection: &Protection,
    control: &ScanControl,
) -> Vec<Group> {
    let now = filetime_now();
    rules
        .iter()
        .map_while(|rule| {
            if control.is_cancelled() {
                return None;
            }
            let mut group = Group::empty(rule);
            match &rule.target {
                _ if rule.scope != scope => group.status = Status::NeedsAdmin,
                Target::Native { action } => query_native(&mut group, *action),
                Target::Files {
                    base,
                    paths,
                    include,
                    exclude,
                    unit,
                } => {
                    let search = Search {
                        include,
                        exclude,
                        unit: *unit,
                        min_age: i64::from(rule.conditions.min_age_days) * TICKS_PER_DAY,
                        mark_personal: rule.category == Category::Temp,
                        now,
                    };
                    // An elevated search must not follow links between the base folder and the root.
                    let base = base.resolve(folders);
                    let expected = (scope == Scope::Machine)
                        .then(|| base.canonicalize().unwrap_or_else(|_| base.to_owned()));
                    for path in paths {
                        let expected = expected.as_ref().map(|base| base.join(path));
                        group.open(&base.join(path), protection, control, |group, root| {
                            if expected.is_some_and(|path| !is_same(&path, root.path())) {
                                return group.skip(SkipReason::Link);
                            }
                            search.run(root, group);
                        });
                    }
                }
            }
            group.finish();
            Some(group)
        })
        .collect()
}

/// Measures the cache folders of each browser profile.
pub fn scan_browsers(
    browsers: &[Browser],
    protection: &Protection,
    control: &ScanControl,
) -> Vec<Group> {
    let now = filetime_now();
    browsers
        .iter()
        .flat_map(|browser| browser.profiles.iter().map(move |profile| (browser, profile)))
        .map_while(|(browser, profile)| {
            if control.is_cancelled() {
                return None;
            }
            let mut group = Group {
                id: format!("{}/{}", browser.id, profile.key),
                name: format!("{} – {}", browser.name, profile.name),
                description: t("Zwischengespeicherte Bilder, Skripte und Seitenteile.", "Stored images, scripts and parts of pages.").into(),
                effect: t("Websites laden beim nächsten Besuch einmalig langsamer. Anmeldungen, Verlauf und Passwörter bleiben erhalten.", "Websites load more slowly once at the next visit. Sign-ins, history and passwords are kept.").into(),
                risk: Risk::Low,
                enabled_by_default: false,
                status: Status::Missing,
                process: Some(browser.process.clone()),
                items: vec![],
                files: 0,
                bytes: 0,
                skipped: Default::default(),
            };
            for path in &profile.caches {
                group.open(path, protection, control, |group, root| {
                    let mut total = Total::default();
                    walk_into(root, root.path(), &mut total, group);
                    if total.secret {
                        group.skip(SkipReason::Protected);
                    } else if total.files > 0 {
                        group.items.push(total.into_item(root, root.path(), true, now));
                    }
                });
            }
            group.finish();
            if browser.running && group.status == Status::Searched {
                group.status = Status::InUse;
            }
            Some(group)
        })
        .collect()
}

impl Group {
    /// Before the search.
    pub(crate) fn empty(rule: &Rule) -> Self {
        Self {
            id: rule.id.clone(),
            name: rule.name.get().to_owned(),
            description: rule.description.get().to_owned(),
            effect: rule.effect.get().to_owned(),
            risk: rule.risk,
            enabled_by_default: rule.enabled_by_default,
            status: Status::Missing,
            process: None,
            items: vec![],
            files: 0,
            bytes: 0,
            skipped: Default::default(),
        }
    }

    /// The id without the browser profile, whose name may be personal.
    pub(super) fn log_id(&self) -> &str {
        self.id.split('/').next().unwrap_or_default()
    }

    fn skip(&mut self, reason: SkipReason) {
        *self.skipped.entry(reason).or_default() += 1;
    }

    fn open(
        &mut self,
        path: &Path,
        protection: &Protection,
        control: &ScanControl,
        run: impl FnOnce(&mut Self, &ScanRoot<'_>),
    ) {
        match ScanRoot::open(path, protection, control) {
            Ok(root) => {
                self.status = Status::Searched;
                run(self, &root);
            }
            Err(RootError::Missing) => {}
            Err(error) => {
                tracing::warn!(rule = self.log_id(), %error, "folder not searched");
                self.skip(match &error {
                    RootError::Link => SkipReason::Link,
                    RootError::Io(e) => e.into(),
                    _ => SkipReason::Protected,
                });
                // One unreadable folder must not hide the results of the others.
                if self.status == Status::Missing {
                    self.status = Status::Failed;
                }
            }
        }
    }

    /// Largest items first, and their sum.
    fn finish(&mut self) {
        self.items
            .sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
        self.files = self.items.iter().map(|item| item.files).sum();
        self.bytes = self.items.iter().map(|item| item.bytes).sum();
        tracing::info!(
            rule = self.log_id(),
            files = self.files,
            bytes = self.bytes,
            skipped = self.skipped.values().sum::<u64>(),
            "searched"
        );
    }
}

fn query_native(group: &mut Group, action: NativeAction) {
    let result = match action {
        NativeAction::RecycleBin => shell::recycle_bin(),
        // Windows tells only the size.
        NativeAction::ThumbnailCache => thumbnails::size().map(|bytes| (0, bytes)),
    };
    match result {
        Ok((files, bytes)) => {
            group.status = Status::Searched;
            if files > 0 || bytes > 0 {
                group.items.push(Item {
                    path: group.name.clone().into(),
                    is_dir: false,
                    files,
                    bytes,
                    age_days: 0,
                    personal: false,
                    content: Content::Native(action),
                });
            }
        }
        Err(error) => {
            tracing::warn!(rule = group.log_id(), %error, "Windows could not be queried");
            group.status = Status::Failed;
        }
    }
}

/// What is known about an item so far.
struct Total {
    files: u64,
    bytes: u64,
    newest: i64,
    personal: bool,
    secret: bool,
    /// Something inside was skipped, so the item could not be removed as a whole.
    incomplete: bool,
    entries: Vec<PlannedEntry>,
}

impl Default for Total {
    fn default() -> Self {
        Self {
            files: 0,
            bytes: 0,
            newest: i64::MIN,
            personal: false,
            secret: false,
            incomplete: false,
            entries: vec![],
        }
    }
}

impl Total {
    /// Files unpacked by an installer keep their old modification date, so creation counts as well.
    /// Moving a file changes neither of them, but the change time.
    fn add(&mut self, folder: &Path, entry: &Entry) {
        let newest = entry.created.max(entry.modified).max(entry.changed);
        self.newest = self.newest.max(newest);
        if !entry.is_dir() {
            self.files += 1;
            self.bytes += entry.allocated;
            self.personal |= is_personal(&entry.name);
            self.secret |= is_browser_secret(&entry.name);
        }
        self.entries.push(PlannedEntry::new(folder, entry));
    }

    fn into_item(self, root: &ScanRoot<'_>, path: &Path, is_dir: bool, now: i64) -> Item {
        let age = now.saturating_sub(self.newest).max(0) / TICKS_PER_DAY;
        Item {
            path: strip_verbatim(path),
            is_dir,
            files: self.files,
            bytes: self.bytes,
            age_days: age.try_into().unwrap_or(u32::MAX),
            personal: self.personal,
            content: Content::Files {
                root: root.path().to_owned(),
                entries: self.entries,
            },
        }
    }
}

fn walk_into(root: &ScanRoot<'_>, start: &Path, total: &mut Total, group: &mut Group) {
    root.walk(start, &mut |event| match event {
        Event::Dir(folder, entry) | Event::File(folder, entry) => total.add(folder, entry),
        Event::Skipped(reason) => {
            total.incomplete = true;
            group.skip(reason);
        }
    });
}

struct Search<'a> {
    include: &'a [String],
    exclude: &'a [String],
    unit: Unit,
    min_age: i64,
    mark_personal: bool,
    now: i64,
}

impl Search<'_> {
    fn run(&self, root: &ScanRoot<'_>, group: &mut Group) {
        let entries = match root.list(root.path(), &mut |event| {
            if let Event::Skipped(reason) = event {
                group.skip(reason);
            }
        }) {
            Ok(entries) => entries,
            Err(reason) => return group.skip(reason),
        };
        for entry in &entries {
            if root.is_cancelled() {
                return;
            }
            let wanted = |list: &[String]| list.iter().any(|p| matches(p, &entry.name));
            if !wanted(self.include) || wanted(self.exclude) {
                continue;
            }
            let path = root.path().join(&entry.name);
            let mut total = Total::default();
            if !entry.is_dir() {
                root.count_file();
                total.add(root.path(), entry);
            } else if self.unit == Unit::TopLevelEntry {
                total.add(root.path(), entry);
                walk_into(root, &path, &mut total, group);
            } else {
                continue;
            }
            // A cancelled walk has seen only a part of the folder.
            if root.is_cancelled() {
                return;
            }
            if total.incomplete {
                continue;
            }
            if total.secret {
                group.skip(SkipReason::Protected);
            } else if total.newest > self.now.saturating_sub(self.min_age) && self.min_age > 0 {
                group.skip(SkipReason::TooRecent);
            } else {
                total.personal &= self.mark_personal;
                group
                    .items
                    .push(total.into_item(root, &path, entry.is_dir(), self.now));
            }
        }
    }
}

pub(crate) fn filetime_now() -> i64 {
    let unix = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    (unix.as_secs() as i64 + EPOCH_OFFSET_SECONDS) * 10_000_000
        + i64::from(unix.subsec_nanos() / 100)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{browser, rules::RuleSet};
    use std::{fs, path::PathBuf};
    use tempfile::TempDir;

    pub(in crate::clean) struct Fixture {
        _dir: TempDir,
        pub folders: KnownFolders,
        pub protection: Protection,
        pub control: ScanControl,
    }

    impl Fixture {
        pub fn new() -> Self {
            let dir = TempDir::new().unwrap();
            let folders = KnownFolders::below(dir.path());
            Self {
                protection: Protection::new(&folders),
                _dir: dir,
                folders,
                control: ScanControl::default(),
            }
        }

        pub fn local(&self, path: &str) -> PathBuf {
            self.folders.local_app_data.join(path)
        }

        pub fn file(&self, path: &str, created_days: u32, modified_days: u32) {
            let path = self.local(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, vec![1u8; 5000]).unwrap();
            age(&path, created_days, modified_days);
        }

        /// 100,000 files in 1,000 folders.
        pub fn many_files(&self) {
            std::thread::scope(|scope| {
                for thread in 0..8 {
                    let temp = self.local("Temp");
                    scope.spawn(move || {
                        for folder in 0..125 {
                            let folder = temp.join(format!("{thread}-{folder}"));
                            fs::create_dir_all(&folder).unwrap();
                            for file in 0..100 {
                                fs::write(folder.join(format!("{file}.tmp")), "x").unwrap();
                            }
                        }
                    });
                }
            });
        }

        pub fn scan(&self, id: &str) -> Group {
            let mut rules = RuleSet::built_in().unwrap().rules;
            rules.retain(|rule| rule.id == id);
            assert_eq!(rules.len(), 1);
            scan_rules(&rules, &self.folders, &self.protection, &self.control).remove(0)
        }
    }

    pub(in crate::clean) fn age(path: &Path, created_days: u32, modified_days: u32) {
        let days = |days: u32| filetime_now() - i64::from(days) * TICKS_PER_DAY;
        let (created, modified) = (days(created_days), days(modified_days));
        crate::win::fs::set_times(path, created, modified, created.max(modified));
    }

    fn names(group: &Group) -> Vec<String> {
        let mut names: Vec<_> = group
            .items
            .iter()
            .map(|item| {
                item.path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn temp_files_need_a_minimum_age() {
        let f = Fixture::new();
        f.file(r"Temp\old.tmp", 10, 5);
        f.file(r"Temp\new.tmp", 0, 0);
        f.file(r"Temp\almost.tmp", 1, 1);
        let group = f.scan("windows.user-temp");
        assert_eq!(group.status, Status::Searched);
        assert_eq!(names(&group), ["old.tmp"]);
        assert_eq!(group.items[0].age_days, 5);
        assert_eq!(group.skipped[&SkipReason::TooRecent], 2);
        assert_eq!(group.files, 1);
        assert!(group.bytes >= 5000);
    }

    #[test]
    fn files_moved_here_recently_are_too_recent() {
        let f = Fixture::new();
        f.file(r"Other\old.tmp", 9, 9);
        f.file(r"Temp\old2.tmp", 9, 9);
        fs::rename(f.local(r"Other\old.tmp"), f.local(r"Temp\old.tmp")).unwrap();
        let group = f.scan("windows.user-temp");
        assert_eq!(names(&group), ["old2.tmp"]);
        assert_eq!(group.skipped[&SkipReason::TooRecent], 1);
    }

    #[test]
    fn a_folder_counts_only_as_a_whole() {
        let f = Fixture::new();
        // A running installer: old dates inside, but unpacked just now.
        f.file(r"Temp\installer\setup.dll", 0, 400);
        // Mostly old, but one file deep inside is recent.
        f.file(r"Temp\active\old.tmp", 9, 9);
        f.file(r"Temp\active\deep\new.tmp", 9, 0);
        f.file(r"Temp\done\a.tmp", 9, 9);
        f.file(r"Temp\done\sub\b.tmp", 9, 8);
        for folder in [
            r"Temp\active\deep",
            r"Temp\active",
            r"Temp\done\sub",
            r"Temp\done",
        ] {
            age(&f.local(folder), 9, 9);
        }
        let group = f.scan("windows.user-temp");
        assert_eq!(names(&group), ["done"]);
        assert_eq!((group.items[0].files, group.items[0].age_days), (2, 8));
        assert_eq!(group.skipped[&SkipReason::TooRecent], 2);
    }

    #[test]
    fn personal_files_are_marked_and_secrets_left_out() {
        let f = Fixture::new();
        f.file(r"Temp\Brief.docx", 9, 9);
        f.file(r"Temp\a.tmp", 9, 9);
        f.file(r"Temp\Login Data", 9, 9);
        let group = f.scan("windows.user-temp");
        assert_eq!(names(&group), ["Brief.docx", "a.tmp"]);
        let marked: Vec<_> = group.items.iter().filter(|item| item.personal).collect();
        assert_eq!(marked.len(), 1);
        assert_eq!(group.skipped[&SkipReason::Protected], 1);
    }

    #[test]
    fn crash_dumps_ignore_other_files_and_subfolders() {
        let f = Fixture::new();
        f.file(r"CrashDumps\app.exe.1.dmp", 0, 0);
        f.file(r"CrashDumps\notes.txt", 0, 0);
        f.file(r"CrashDumps\sub\b.dmp", 0, 0);
        assert_eq!(names(&f.scan("windows.crash-dumps")), ["app.exe.1.dmp"]);
    }

    #[test]
    fn shader_caches_are_found_in_all_paths() {
        let f = Fixture::new();
        f.file(r"NVIDIA\GLCache\x\a.bin", 0, 0);
        assert_eq!(names(&f.scan("nvidia.shader-cache")), ["x"]);
        f.file(r"NVIDIA\DXCache\b.bin", 0, 0);
        assert_eq!(names(&f.scan("nvidia.shader-cache")), ["b.bin", "x"]);
        f.file(r"D3DSCache\y\c.bin", 0, 0);
        assert_eq!(names(&f.scan("windows.d3d-shader-cache")), ["y"]);
    }

    #[test]
    fn missing_folders_and_machine_rules_are_reported() {
        let f = Fixture::new();
        assert_eq!(f.scan("windows.user-temp").status, Status::Missing);
        for id in [
            "windows.system-temp",
            "windows.error-reports",
            "windows.kernel-dumps",
        ] {
            assert_eq!(f.scan(id).status, Status::NeedsAdmin);
        }
    }

    #[test]
    fn cancelled_scan_returns_nothing_partial() {
        let f = Fixture::new();
        f.file(r"Temp\old.tmp", 9, 9);
        f.control.cancel();
        let rules = RuleSet::built_in().unwrap().rules;
        assert!(scan_rules(&rules, &f.folders, &f.protection, &f.control).is_empty());
    }

    #[test]
    fn browser_caches_are_measured_per_profile() {
        let f = Fixture::new();
        let data = r"Vivaldi\User Data";
        f.file(&format!(r"{data}\Default\Cache\Cache_Data\data_1"), 0, 0);
        f.file(&format!(r"{data}\Default\Code Cache\js\x"), 0, 0);
        f.file(&format!(r"{data}\Default\Login Data"), 0, 0);
        fs::write(
            f.local(data).join("Local State"),
            r#"{"profile":{"info_cache":{"Default":{"name":"Ich"}}}}"#,
        )
        .unwrap();
        let defs = RuleSet::built_in().unwrap().browsers;
        let scan = |processes: &[String]| {
            let browsers = browser::detect(&defs, &f.folders, processes);
            scan_browsers(&browsers, &f.protection, &f.control).remove(0)
        };
        let group = scan(&[]);
        assert_eq!(
            (group.name.as_str(), group.files, group.status),
            ("Vivaldi – Ich", 2, Status::Searched)
        );
        assert_eq!(names(&group), ["Cache", "Code Cache"]);
        assert_eq!(scan(&["vivaldi.exe".into()]).status, Status::InUse);
    }

    /// Run with `cargo test --release -- --ignored --nocapture scan_speed`.
    #[test]
    #[ignore = "creates 100,000 files"]
    fn scan_speed() {
        let f = Fixture::new();
        f.many_files();
        let mut rules = RuleSet::built_in().unwrap().rules;
        rules.truncate(1);
        rules[0].conditions.min_age_days = 0;
        for _ in 0..5 {
            let start = std::time::Instant::now();
            let groups = scan_rules(&rules, &f.folders, &f.protection, &f.control);
            println!("{} files in {:?}", groups[0].files, start.elapsed());
            assert_eq!((groups[0].files, groups[0].items.len()), (100_000, 1000));
        }
    }

    /// The whole search must leave the tree exactly as it was.
    #[test]
    fn scanning_changes_nothing() {
        fn snapshot(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
            let mut all = vec![];
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                // Not DirEntry::metadata: NTFS updates the times in its directory index lazily.
                let meta = fs::metadata(&path).unwrap();
                if meta.is_dir() {
                    all.extend(snapshot(&path));
                }
                all.push((path, meta.len(), meta.modified().unwrap()));
            }
            all
        }
        let f = Fixture::new();
        f.file(r"Temp\dir\old.tmp", 9, 9);
        f.file(r"CrashDumps\a.dmp", 9, 9);
        let before = snapshot(f._dir.path());
        let rules = RuleSet::built_in().unwrap().rules;
        scan_rules(&rules, &f.folders, &f.protection, &f.control);
        assert_eq!(snapshot(f._dir.path()), before);
    }
}
