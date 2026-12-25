//! Looks for folders that removed programs may have left behind. Only reads.
//!
//! Windows does not record which program a folder belongs to, so this is a guess and nothing here
//! can delete anything. A folder is only listed if everything speaks for it: no installed program
//! has a similar name, nothing in it has changed for months, and it contains no program files.

mod names;

use crate::{
    DATA_FOLDER, Result,
    clean::filetime_now,
    fsops::walk::ScanControl,
    paths::KnownFolders,
    win::{
        self,
        fs::{
            ATTRIBUTE_HIDDEN, ATTRIBUTE_OFFLINE, ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            ATTRIBUTE_RECALL_ON_OPEN, ATTRIBUTE_REPARSE_POINT, ATTRIBUTE_SYSTEM, Dir, Entry,
        },
    },
};
use names::Names;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

/// Younger folders are probably in use.
pub const MIN_AGE_DAYS: u32 = 180;
const TICKS_PER_DAY: i64 = 24 * 60 * 60 * 10_000_000;

const NOT_ENTERED: u32 = ATTRIBUTE_REPARSE_POINT
    | ATTRIBUTE_OFFLINE
    | ATTRIBUTE_RECALL_ON_OPEN
    | ATTRIBUTE_RECALL_ON_DATA_ACCESS;

/// Belong to Windows or are shared by many programs. Compared in lower case.
const SHARED: [&str; 26] = [
    "comms",
    "connecteddevicesplatform",
    "crashdumps",
    "d3dscache",
    "diagnostics",
    "elevateddiagnostics",
    "identities",
    "package cache",
    "packages",
    "peerdistrepub",
    "placeholdertilelogofolder",
    "programs",
    "publishers",
    "regid.1991-06.com.microsoft",
    "softwaredistribution",
    "squirreltemp",
    "ssh",
    "start menu",
    "temp",
    "templates",
    "tiledatalayer",
    "usoprivate",
    "usoshared",
    "virtualstore",
    "whesvc",
    "desktop",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    pub path: PathBuf,
    pub files: u64,
    /// Occupied on disk.
    pub bytes: u64,
    /// Days since the last change of any file in it.
    pub age_days: u32,
}

#[derive(Debug, Default)]
pub struct Found {
    /// Largest first.
    pub folders: Vec<Leftover>,
    /// Folders that could not be read completely. They are not listed.
    pub unreadable: u64,
}

/// Searches the folders where programs keep their data. Takes a while.
/// Returns `None` if the search was cancelled.
///
/// # Errors
/// Fails if the installed programs cannot be determined: everything would look left over then.
pub fn find(folders: &KnownFolders, control: &ScanControl) -> Result<Option<Found>> {
    let names = installed(folders)?;
    Ok(search(folders, &names, filetime_now(), control))
}

fn installed(folders: &KnownFolders) -> Result<Names> {
    let mut names = Names::default();
    for name in win::installed::names()? {
        names.add(&name);
    }
    if names.is_empty() {
        let source = std::io::Error::other("no installed programs found");
        return Err(crate::Error::io(PathBuf::new(), source));
    }
    let own = folders.local_app_data.join("Programs");
    let packages = folders.local_app_data.join("Packages");
    let places = folders.program_files.iter().chain([&own, &packages]);
    for place in places {
        add_folder_names(&mut names, place);
    }
    // Portable programs often have at least a shortcut.
    for id in [
        &win::shell::FOLDERID_Programs,
        &win::shell::FOLDERID_CommonPrograms,
    ] {
        if let Ok(menu) = win::shell::known_folder(id) {
            add_folder_names(&mut names, &menu);
        }
    }
    Ok(names)
}

/// Many programs do not register, but their folder tells the name, often below the publisher.
fn add_folder_names(names: &mut Names, place: &Path) {
    let list = |path: &Path| Dir::open(path).and_then(|dir| dir.entries());
    for entry in list(place).unwrap_or_default() {
        names.add(&entry.name.to_string_lossy());
        if entry.is_dir() && entry.attributes & NOT_ENTERED == 0 {
            for inner in list(&place.join(&entry.name)).unwrap_or_default() {
                let shortcut = Path::new(&inner.name).extension() == Some(OsStr::new("lnk"));
                if inner.is_dir() || shortcut {
                    names.add(&inner.name.to_string_lossy());
                }
            }
        }
    }
}

fn search(folders: &KnownFolders, names: &Names, now: i64, control: &ScanControl) -> Option<Found> {
    let mut found = Found::default();
    for place in [
        &folders.local_app_data,
        &folders.roaming_app_data,
        &folders.program_data,
    ] {
        let Ok(entries) = Dir::open(place).and_then(|dir| dir.entries()) else {
            found.unreadable += 1;
            continue;
        };
        for entry in entries {
            if control.is_cancelled() {
                return None;
            }
            if !is_candidate(&entry, names) {
                continue;
            }
            match examine(&place.join(&entry.name), names, now, control) {
                Verdict::LeftOver(folder) => found.folders.push(folder),
                Verdict::Unreadable => found.unreadable += 1,
                Verdict::InUse => {}
            }
        }
    }
    found.folders.sort_by_key(|f| std::cmp::Reverse(f.bytes));
    (!control.is_cancelled()).then_some(found)
}

fn is_candidate(entry: &Entry, names: &Names) -> bool {
    let special = NOT_ENTERED | ATTRIBUTE_HIDDEN | ATTRIBUTE_SYSTEM;
    // A name that is not valid Unicode cannot be compared.
    let Some(name) = entry.name.to_str() else {
        return false;
    };
    let lower = name.to_lowercase();
    entry.is_dir()
        && entry.attributes & special == 0
        && !SHARED.contains(&lower.as_str())
        && !lower.starts_with("microsoft")
        && !lower.starts_with("windows")
        && !name.eq_ignore_ascii_case(DATA_FOLDER)
        && !names.may_include(name)
}

enum Verdict {
    LeftOver(Leftover),
    /// Changed recently, contains a program, belongs to one or is empty.
    InUse,
    Unreadable,
}

fn examine(path: &Path, names: &Names, now: i64, control: &ScanControl) -> Verdict {
    let (mut files, mut bytes, mut newest) = (0, 0, i64::MIN);
    let mut pending = vec![path.to_owned()];
    while let Some(folder) = pending.pop() {
        if control.is_cancelled() {
            return Verdict::InUse;
        }
        let Ok(entries) = Dir::open(&folder).and_then(|dir| dir.entries()) else {
            return Verdict::Unreadable;
        };
        for entry in entries {
            if entry.is_dir() {
                // A publisher may still have another program here.
                if folder == path && names.may_include(&entry.name.to_string_lossy()) {
                    return Verdict::InUse;
                }
                if entry.attributes & NOT_ENTERED == 0 {
                    pending.push(folder.join(&entry.name));
                }
                continue;
            }
            newest = newest.max(entry.modified).max(entry.created);
            if is_program(&entry.name) || age_days(now, newest) < MIN_AGE_DAYS {
                return Verdict::InUse;
            }
            files += 1;
            bytes += entry.allocated;
            control.count_file();
        }
    }
    if files == 0 {
        return Verdict::InUse;
    }
    Verdict::LeftOver(Leftover {
        path: path.to_owned(),
        files,
        bytes,
        age_days: age_days(now, newest),
    })
}

fn age_days(now: i64, time: i64) -> u32 {
    let days = now.saturating_sub(time) / TICKS_PER_DAY;
    u32::try_from(days.max(0)).unwrap_or(u32::MAX)
}

fn is_program(name: &OsStr) -> bool {
    let extension = Path::new(name).extension().unwrap_or_default();
    ["exe", "dll", "sys", "msi"]
        .iter()
        .any(|program| extension.eq_ignore_ascii_case(program))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::{self, File},
        time::{Duration, SystemTime},
    };
    use tempfile::TempDir;

    struct Drive {
        _dir: TempDir,
        folders: KnownFolders,
    }

    impl Drive {
        fn new() -> Self {
            let dir = TempDir::new().unwrap();
            let folders = KnownFolders::below(dir.path());
            for place in [
                &folders.local_app_data,
                &folders.roaming_app_data,
                &folders.program_data,
            ] {
                fs::create_dir_all(place).unwrap();
            }
            Self { _dir: dir, folders }
        }

        fn file(&self, path: &str) {
            let path = self.folders.local_app_data.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, [1; 5000]).unwrap();
        }

        /// Searches as if `days` had passed since the files were made.
        fn names_after(&self, days: i64, installed: &[&str]) -> Vec<String> {
            let mut names = Names::default();
            installed.iter().for_each(|name| names.add(name));
            let now = filetime_now() + days * TICKS_PER_DAY;
            let place = &self.folders.local_app_data;
            let entries = Dir::open(place).unwrap().entries().unwrap();
            let mut found: Vec<_> = entries
                .into_iter()
                .filter(|entry| is_candidate(entry, &names))
                .filter_map(|entry| {
                    let path = place.join(&entry.name);
                    match examine(&path, &names, now, &ScanControl::default()) {
                        Verdict::LeftOver(_) => Some(entry.name.into_string().unwrap()),
                        _ => None,
                    }
                })
                .collect();
            found.sort();
            found
        }
    }

    #[test]
    fn only_folders_without_any_sign_of_use_are_listed() {
        let drive = Drive::new();
        for path in [
            "OldGame/saves/a.dat",
            "Spotify/cache.bin",
            "Portable/tool.EXE",
            "Vendor/Spotify/a.dat",
            "Microsoft_Something/a.dat",
            "Temp/a.dat",
            "VincentsBesen/settings.toml",
        ] {
            drive.file(path);
        }
        fs::create_dir(drive.folders.local_app_data.join("Empty")).unwrap();
        assert_eq!(drive.names_after(200, &["Spotify"]), ["OldGame"]);
        assert_eq!(
            drive.names_after(200, &["Other"]),
            ["OldGame", "Spotify", "Vendor"]
        );
        // Everything has just been written.
        assert!(drive.names_after(0, &["Spotify"]).is_empty());
    }

    #[test]
    fn one_recent_file_is_enough_to_keep_a_folder_off_the_list() {
        let drive = Drive::new();
        drive.file("OldGame/a.dat");
        drive.file("OldGame/deep/er/b.dat");
        let path = drive.folders.local_app_data.join("OldGame/deep/er/b.dat");
        let later = SystemTime::now() + Duration::from_secs(100 * 24 * 60 * 60);
        let file = File::options().write(true).open(path).unwrap();
        file.set_modified(later).unwrap();
        drop(file);
        assert!(drive.names_after(200, &["Other"]).is_empty());
        assert_eq!(drive.names_after(300, &["Other"]), ["OldGame"]);
    }

    #[test]
    fn search_covers_all_places_and_can_be_cancelled() {
        let drive = Drive::new();
        drive.file("OldGame/a.dat");
        let control = ScanControl::default();
        let later = filetime_now() + 200 * TICKS_PER_DAY;
        let found = search(&drive.folders, &Names::default(), later, &control).unwrap();
        assert_eq!(found.folders.len(), 1);
        assert_eq!(
            (found.folders[0].files, found.folders[0].age_days),
            (1, 200)
        );
        assert_eq!(found.unreadable, 0);
        control.cancel();
        assert!(search(&drive.folders, &Names::default(), later, &control).is_none());
    }

    /// Reads the folders of this computer without changing anything.
    #[test]
    #[ignore = "shows the folders of this computer"]
    fn leftovers_of_this_computer() {
        let start = std::time::Instant::now();
        let folders = KnownFolders::from_system().unwrap();
        let names = installed(&folders).unwrap();
        println!("names after {:?}", start.elapsed());
        // The second search shows what a young installation would list later.
        for days in [0, 60] {
            let now = filetime_now() + days * TICKS_PER_DAY;
            let found = search(&folders, &names, now, &ScanControl::default()).unwrap();
            println!("in {days} days: {} unreadable", found.unreadable);
            for f in found.folders {
                println!("{f:?}");
            }
        }
    }
}
