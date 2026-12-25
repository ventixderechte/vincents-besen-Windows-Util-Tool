//! Places and files that no rule may touch. Hard-coded on purpose; it overrides every rule.

use super::{is_within, strip_verbatim};
use crate::{DATA_FOLDER, paths::KnownFolders, win::text::eq_ignore_case};
use std::{
    ffi::OsStr,
    path::{Component, Path, PathBuf},
};

/// The only folders below `%SystemRoot%` that rules may use.
const ALLOWED_BELOW_WINDOWS: [&str; 3] = ["Temp", "Minidump", "LiveKernelReports"];

const DRIVE_FOLDERS: [&str; 8] = [
    "$Recycle.Bin",
    "$WinREAgent",
    "Boot",
    "Config.Msi",
    "EFI",
    "MSOCache",
    "Recovery",
    "System Volume Information",
];

const SECRET_FOLDERS: [&str; 5] = [
    "Protect",
    "Credentials",
    "Vault",
    "Crypto",
    "SystemCertificates",
];

/// Browser files with passwords, bookmarks or settings. A trailing `*` matches any suffix.
const BROWSER_FILES: [&str; 13] = [
    "Login Data*",
    "Web Data*",
    "Local State",
    "Bookmarks*",
    "Preferences",
    "Secure Preferences",
    "key4.db",
    "logins.json",
    "logins-backup.json",
    "cert9.db",
    "places.sqlite*",
    "prefs.js",
    "favicons.sqlite*",
];

/// Types that are likely to be somebody's own work or secrets. Rather too many than too few:
/// such files are still offered, only never preselected.
const PERSONAL_TYPES: [&str; 92] = [
    "7z", "accdb", "ai", "asc", "aup", "aup3", "avi", "bmp", "cdr", "cr2", "csv", "dbx", "doc",
    "docm", "docx", "dwg", "dxf", "eml", "epub", "flac", "gif", "gpg", "heic", "htm", "html",
    "ics", "indd", "jpeg", "jpg", "kdb", "kdbx", "key", "kra", "m4a", "markdown", "md", "mdb",
    "mkv", "mov", "mp3", "mp4", "msg", "nef", "numbers", "odg", "odp", "ods", "odt", "ogg", "one",
    "opus", "ost", "p12", "pages", "pdf", "pem", "pfx", "png", "ppk", "ppsx", "ppt", "pptm",
    "pptx", "psd", "pst", "pub", "rar", "raw", "rtf", "sql", "sqlite", "sqlite3", "srt", "svg",
    "tar", "tex", "tif", "tiff", "txt", "vcf", "vsdx", "wav", "webm", "webp", "wma", "wmv", "xcf",
    "xls", "xlsb", "xlsm", "xlsx", "zip",
];

/// Usual places of programs and games on every drive, not only on the one with Windows.
const PROGRAM_FOLDERS: [&str; 9] = [
    "Epic Games",
    "GOG Games",
    "Program Files",
    "Program Files (x86)",
    "ProgramData",
    "SteamLibrary",
    "Windows",
    "Windows.old",
    "XboxGames",
];

#[derive(Debug, Clone)]
pub struct Protection {
    /// Nothing in here may be touched.
    trees: Vec<PathBuf>,
    /// Exceptions inside `trees`.
    allowed: Vec<PathBuf>,
    /// Must never be the root of a scan themselves; folders below are fine.
    roots: Vec<PathBuf>,
    /// Scans may start above protected places, which are then skipped.
    any_root: bool,
}

impl Protection {
    pub fn new(folders: &KnownFolders) -> Self {
        let mut trees = vec![
            folders.windows.clone(),
            folders.program_data.join("Package Cache"),
            folders.local_app_data.join(DATA_FOLDER),
            folders.profile.join(".ssh"),
            folders.profile.join(".gnupg"),
        ];
        trees.extend(folders.program_files.iter().cloned());
        trees.extend(folders.personal.iter().cloned());
        for base in [&folders.local_app_data, &folders.roaming_app_data] {
            trees.extend(SECRET_FOLDERS.map(|name| base.join("Microsoft").join(name)));
        }
        let allowed = ALLOWED_BELOW_WINDOWS.map(|name| folders.windows.join(name));
        let mut roots = vec![
            folders.profile.clone(),
            folders.program_data.clone(),
            folders.local_app_data.clone(),
            folders.local_app_data_low.clone(),
            folders.roaming_app_data.clone(),
        ];
        roots.extend(folders.local_app_data.parent().map(Path::to_owned));
        Self {
            trees: with_real_paths(trees),
            allowed: with_real_paths(allowed.to_vec()),
            roots: with_real_paths(roots),
            any_root: false,
        }
    }

    /// For the search for duplicates, which is about the files of the user. Everything that
    /// belongs to Windows or to programs stays protected, including all of `AppData`.
    pub fn for_personal_files(folders: &KnownFolders) -> Self {
        let mut trees = vec![
            folders.windows.clone(),
            folders.program_data.clone(),
            folders.local_app_data.clone(),
            folders.local_app_data_low.clone(),
            folders.roaming_app_data.clone(),
            folders.profile.join("AppData"),
            folders.profile.join(".ssh"),
            folders.profile.join(".gnupg"),
        ];
        trees.extend(folders.program_files.iter().cloned());
        Self {
            trees: with_real_paths(trees),
            allowed: vec![],
            roots: vec![],
            any_root: true,
        }
    }

    /// Whether `path` lies in a protected place. Expects a resolved, absolute path.
    pub fn covers(&self, path: &Path) -> bool {
        let path = strip_verbatim(path);
        if in_drive_folder(&path, &DRIVE_FOLDERS)
            || (self.any_root && in_drive_folder(&path, &PROGRAM_FOLDERS))
        {
            return true;
        }
        let inside = |list: &[PathBuf]| list.iter().any(|base| is_within(&path, base));
        // An exception only lifts the protection of trees around it, not of trees inside it.
        self.trees.iter().any(|tree| {
            is_within(&path, tree)
                && !self
                    .allowed
                    .iter()
                    .any(|a| is_within(a, tree) && is_within(&path, a))
        }) || self
            .roots
            .iter()
            .any(|root| is_within(&path, root) && is_within(root, &path) && !inside(&self.allowed))
    }

    /// Whether `path` may be the root of a scan: neither protected nor above something protected.
    pub fn allows_root(&self, path: &Path) -> bool {
        let path = strip_verbatim(path);
        if self.any_root {
            return path.is_absolute() && !self.covers(&path);
        }
        path.is_absolute()
            && path.parent().is_some()
            && !self.covers(&path)
            && !self
                .trees
                .iter()
                .chain(&self.roots)
                .any(|protected| is_within(protected, &path))
    }
}

/// Adds the resolved form of every path, in case a known folder is a link or has a short name.
fn with_real_paths(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let real: Vec<_> = paths
        .iter()
        .filter_map(|path| real_path(path))
        .filter(|path| !paths.contains(path))
        .collect();
    paths.extend(real);
    paths
}

/// Resolves as much of the path as exists. The rest may be created at any time.
fn real_path(path: &Path) -> Option<PathBuf> {
    path.ancestors().find_map(|existing| {
        let mut real = strip_verbatim(&existing.canonicalize().ok()?);
        real.extend(path.strip_prefix(existing).ok()?.components());
        Some(real)
    })
}

fn in_drive_folder(path: &Path, names: &[&str]) -> bool {
    path.components()
        .find(|c| matches!(c, Component::Normal(_)))
        .is_some_and(|first| {
            names
                .iter()
                .any(|name| eq_ignore_case(first.as_os_str(), OsStr::new(name)))
        })
}

/// Whether the name belongs to a browser file that must never be touched.
pub fn is_browser_secret(name: &OsStr) -> bool {
    let name = name.to_string_lossy().to_lowercase();
    BROWSER_FILES.iter().any(|pattern| {
        let pattern = pattern.to_lowercase();
        match pattern.strip_suffix('*') {
            Some(prefix) => name.starts_with(prefix),
            None => name == pattern,
        }
    })
}

/// Whether the file extension suggests personal content.
pub fn is_personal(name: &OsStr) -> bool {
    Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| PERSONAL_TYPES.contains(&ext.to_ascii_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn protection() -> Protection {
        Protection::new(&KnownFolders::below(Path::new(r"Q:\")))
    }

    #[test]
    fn critical_places_are_covered() {
        for path in [
            r"Q:\Windows",
            r"Q:\Windows\System32\config",
            r"\\?\Q:\windows\WINSXS\x",
            r"Q:\Windows\Installer\a.msi",
            r"Q:\Windows\SoftwareDistribution\Download",
            r"Q:\Windows\Temporary",
            r"Q:\Program Files\App\a.dll",
            r"Q:\Program Files (x86)\App",
            r"Q:\ProgramData\Package Cache\x",
            r"Q:\Users\Test\Documents\Brief.docx",
            r"Q:\Users\Test\Downloads",
            r"Q:\Users\Test\.ssh\id_ed25519",
            r"Q:\Users\Test\AppData\Roaming\Microsoft\Protect\x",
            r"Q:\Users\Test\AppData\Local\Microsoft\Credentials\x",
            r"Q:\Users\Test\AppData\Local\VincentsBesen\settings.toml",
            r"Q:\Config.Msi",
            r"Q:\System Volume Information\x",
            r"D:\$RECYCLE.BIN\x",
        ] {
            assert!(protection().covers(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn cleanable_places_are_not_covered() {
        for path in [
            r"Q:\Windows\Temp\a.tmp",
            r"Q:\Windows\LiveKernelReports\a.dmp",
            r"Q:\Users\Test\AppData\Local\Temp\a.tmp",
            r"Q:\Users\Test\AppData\Local\D3DSCache\x",
        ] {
            assert!(!protection().covers(Path::new(path)), "{path}");
        }
        assert!(protection().allows_root(Path::new(r"Q:\Windows\Temp")));
        assert!(protection().allows_root(Path::new(r"Q:\Users\Test\AppData\Local\Temp")));
    }

    #[test]
    fn roots_above_protected_places_are_rejected() {
        for path in [
            r"Q:\",
            r"Q:\Users",
            r"Q:\Users\Test",
            r"Q:\Users\Test\AppData",
            r"Q:\Users\Test\AppData\Local",
            r"Q:\Users\Test\AppData\Roaming",
            r"Q:\Users\Test\AppData\Local\Microsoft",
            r"Q:\ProgramData",
            r"Temp",
            r"",
        ] {
            assert!(!protection().allows_root(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn duplicates_are_searched_in_personal_places_only() {
        let folders = KnownFolders::below(Path::new(r"Q:\"));
        let protection = Protection::for_personal_files(&folders);
        for path in [r"Q:\", r"D:\", r"Q:\Users\Test", r"Q:\Users\Test\Documents"] {
            assert!(protection.allows_root(Path::new(path)), "{path}");
        }
        for path in [
            r"Q:\Windows\Temp",
            r"Q:\Program Files\App",
            r"Q:\ProgramData",
            r"Q:\Users\Test\AppData",
            r"Q:\Users\Test\AppData\Local\Temp",
            r"Q:\Users\Test\.ssh",
            r"D:\$Recycle.Bin\x",
            "Documents",
        ] {
            assert!(!protection.allows_root(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn a_folder_created_later_is_protected_under_its_real_name() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().canonicalize().unwrap().join("real");
        std::fs::create_dir(&real).unwrap();
        let alias = dir.path().join("alias");
        let output = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&alias, &strip_verbatim(&real)])
            .output()
            .unwrap();
        assert!(output.status.success());
        let mut folders = KnownFolders::below(Path::new(r"Q:\"));
        folders.personal.push(alias.join(r"later\Documents"));
        let protection = Protection::new(&folders);
        assert!(protection.covers(&real.join(r"later\Documents\a.txt")));
        assert!(!protection.covers(&real.join(r"later\other\a.txt")));
    }

    #[test]
    fn personal_folder_redirected_into_a_cleanable_place_stays_protected() {
        let mut folders = KnownFolders::below(Path::new(r"Q:\"));
        folders.personal.push(r"Q:\Windows\Temp\Dokumente".into());
        let protection = Protection::new(&folders);
        assert!(protection.covers(Path::new(r"Q:\Windows\Temp\Dokumente\a.txt")));
        assert!(!protection.allows_root(Path::new(r"Q:\Windows\Temp")));
    }

    #[test]
    fn secrets_and_personal_files_are_recognized() {
        for name in [
            "Login Data",
            "login data-journal",
            "PLACES.sqlite-wal",
            "key4.db",
        ] {
            assert!(is_browser_secret(name.as_ref()), "{name}");
        }
        assert!(!is_browser_secret("data_0".as_ref()));
        assert!(is_personal("Steuer.PDF".as_ref()));
        for name in ["Notizen.txt", "Budget.xlsm", "foto.WEBP", "schluessel.p12"] {
            assert!(is_personal(name.as_ref()), "{name}");
        }
        assert!(!is_personal("a.tmp".as_ref()));
        assert!(!is_personal("pdf".as_ref()));
    }
}
