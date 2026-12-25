//! Finds installed browsers, their profiles and their cache folders. Only reads.

use crate::{
    paths::KnownFolders,
    rules::{Base, Evidence, check_relative_path},
    win::text::eq_ignore_case,
};
use serde::Deserialize;
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

/// Profile lists are small. Anything larger is not what we expect.
const MAX_PROFILE_LIST: u64 = 32 * 1024 * 1024;

const CHROMIUM_PROFILE_CACHES: [&str; 5] = [
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
];
const CHROMIUM_SHARED_CACHES: [&str; 2] = ["ShaderCache", "GrShaderCache"];
const FIREFOX_CACHES: [&str; 1] = ["cache2"];

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserDef {
    pub id: String,
    pub name: String,
    pub family: Family,
    pub base: Base,
    /// Set when the cache lies below another base folder than the profile.
    pub cache_base: Option<Base>,
    pub user_data: String,
    pub process: String,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    Chromium,
    Firefox,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browser {
    pub id: String,
    pub name: String,
    pub running: bool,
    /// File name of the program.
    pub process: String,
    pub profiles: Vec<Profile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Folder name, unique within the browser.
    pub key: String,
    pub name: String,
    /// Existing cache folders.
    pub caches: Vec<PathBuf>,
}

/// Returns every browser with at least one profile.
pub fn detect(defs: &[BrowserDef], folders: &KnownFolders, processes: &[String]) -> Vec<Browser> {
    defs.iter()
        .filter_map(|def| {
            let profiles = match def.family {
                Family::Chromium => chromium_profiles(def, folders),
                Family::Firefox => firefox_profiles(def, folders),
            };
            let profiles = profiles
                .inspect_err(|error| {
                    if error.kind() != io::ErrorKind::NotFound {
                        tracing::warn!(browser = def.id, %error, "profiles could not be read");
                    }
                })
                .ok()?;
            (!profiles.is_empty()).then(|| Browser {
                id: def.id.clone(),
                name: def.name.clone(),
                process: def.process.clone(),
                running: processes
                    .iter()
                    .any(|name| eq_ignore_case(name.as_ref(), def.process.as_ref())),
                profiles,
            })
        })
        .collect()
}

fn chromium_profiles(def: &BrowserDef, folders: &KnownFolders) -> io::Result<Vec<Profile>> {
    let data = def.base.resolve(folders).join(&def.user_data);
    let state: serde_json::Value =
        serde_json::from_slice(&read_limited(&data.join("Local State"))?)?;
    // The list comes from a file that any program can change: accept existing folder names only.
    let mut profiles: Vec<Profile> = state
        .pointer("/profile/info_cache")
        .and_then(serde_json::Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(key, _)| !key.contains('\\') && is_folder_below(&data, key))
        .map(|(key, info)| Profile {
            key: key.clone(),
            name: info
                .get("name")
                .and_then(serde_json::Value::as_str)
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(key)
                .to_owned(),
            caches: vec![],
        })
        .collect();
    // Opera does not always list its single profile.
    if profiles.is_empty() && is_folder_below(&data, "Default") {
        profiles.push(Profile {
            key: "Default".into(),
            name: "Default".into(),
            caches: vec![],
        });
    }
    let mut roots = vec![data];
    roots.extend(
        def.cache_base
            .map(|base| base.resolve(folders).join(&def.user_data)),
    );
    for profile in &mut profiles {
        for root in &roots {
            let folder = root.join(&profile.key);
            profile
                .caches
                .extend(existing(&folder, &CHROMIUM_PROFILE_CACHES));
        }
    }
    let shared: Vec<_> = roots
        .iter()
        .flat_map(|root| existing(root, &CHROMIUM_SHARED_CACHES))
        .collect();
    if !profiles.is_empty() && !shared.is_empty() {
        profiles.push(Profile {
            key: String::new(),
            name: "Alle Profile gemeinsam".into(),
            caches: shared,
        });
    }
    Ok(profiles)
}

fn firefox_profiles(def: &BrowserDef, folders: &KnownFolders) -> io::Result<Vec<Profile>> {
    let data = def.base.resolve(folders).join(&def.user_data);
    let cache = def
        .cache_base
        .unwrap_or(def.base)
        .resolve(folders)
        .join(&def.user_data);
    let list = read_limited(&data.join("profiles.ini"))?;
    Ok(parse_profiles_ini(&String::from_utf8_lossy(&list))
        .into_iter()
        .filter(|(_, path)| is_folder_below(&data, path))
        .map(|(name, path)| Profile {
            caches: existing(&cache.join(&path), &FIREFOX_CACHES),
            name,
            key: path,
        })
        .collect())
}

/// Returns name and relative path of each profile. Profiles at absolute paths are left out.
fn parse_profiles_ini(text: &str) -> Vec<(String, String)> {
    let mut profiles = Vec::new();
    for section in text
        .trim_start_matches('\u{feff}')
        .split("\n[")
        .map(|s| s.trim_start_matches('['))
    {
        if !section.starts_with("Profile") {
            continue;
        }
        let value = |key: &str| {
            section.lines().find_map(|line| {
                let (k, v) = line.split_once('=')?;
                (k.trim() == key).then(|| v.trim().to_owned())
            })
        };
        if value("IsRelative").as_deref() == Some("1")
            && let Some(path) = value("Path")
        {
            let path = path.replace('/', "\\");
            profiles.push((value("Name").unwrap_or_else(|| path.clone()), path));
        }
    }
    profiles
}

fn is_folder_below(base: &Path, relative: &str) -> bool {
    check_relative_path("profile", relative).is_ok()
        && base
            .join(relative)
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_dir())
}

fn existing(folder: &Path, names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|name| folder.join(name))
        .filter(|path| path.symlink_metadata().is_ok_and(|m| m.is_dir()))
        .collect()
}

fn read_limited(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_PROFILE_LIST + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_PROFILE_LIST {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::RuleSet;
    use std::fs;
    use tempfile::TempDir;

    struct Fixture {
        _dir: TempDir,
        folders: KnownFolders,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = TempDir::new().unwrap();
            let folders = KnownFolders::below(dir.path());
            Self { _dir: dir, folders }
        }

        fn local(&self, path: &str) {
            fs::create_dir_all(self.folders.local_app_data.join(path)).unwrap();
        }

        fn roaming(&self, path: &str) {
            fs::create_dir_all(self.folders.roaming_app_data.join(path)).unwrap();
        }

        fn detect(&self, processes: &[&str]) -> Vec<Browser> {
            let processes: Vec<_> = processes.iter().map(ToString::to_string).collect();
            detect(
                &RuleSet::built_in().unwrap().browsers,
                &self.folders,
                &processes,
            )
        }
    }

    #[test]
    fn nothing_installed_means_no_browsers() {
        assert_eq!(Fixture::new().detect(&[]), []);
    }

    #[test]
    fn chromium_profiles_are_separate_and_running_state_is_known() {
        let f = Fixture::new();
        f.local(r"Google\Chrome\User Data\Default\Cache");
        f.local(r"Google\Chrome\User Data\Default\Code Cache");
        f.local(r"Google\Chrome\User Data\Profile 1\Cache");
        f.local(r"Google\Chrome\User Data\ShaderCache");
        f.local(r"Google\Chrome\User Data\Default\Network");
        let state = r#"{"profile":{"info_cache":{"Default":{"name":"Privat"},"Profile 1":{"name":" "},"Profile 9":{"name":"gelöscht"}}}}"#;
        fs::write(
            f.folders
                .local_app_data
                .join(r"Google\Chrome\User Data\Local State"),
            state,
        )
        .unwrap();
        let browsers = f.detect(&["CHROME.EXE"]);
        assert_eq!(browsers.len(), 1);
        assert!(browsers[0].running);
        let summary: Vec<_> = browsers[0]
            .profiles
            .iter()
            .map(|p| (p.name.as_str(), p.caches.len()))
            .collect();
        assert_eq!(
            summary,
            [
                ("Privat", 2),
                ("Profile 1", 1),
                ("Alle Profile gemeinsam", 1)
            ]
        );
        assert!(!f.detect(&["other.exe"])[0].running);
    }

    #[test]
    fn manipulated_profile_names_cannot_leave_the_browser_folder() {
        let f = Fixture::new();
        f.local(r"Vivaldi\User Data\Default");
        f.local(r"Vivaldi\Other\Cache");
        f.local(r"Cache");
        let state = r#"{"profile":{"info_cache":{"..\\Other":{},"..\\..":{},"C:\\Windows":{},"":{},"Default\\Cache":{}}}}"#;
        fs::write(
            f.folders
                .local_app_data
                .join(r"Vivaldi\User Data\Local State"),
            state,
        )
        .unwrap();
        let profiles = &f.detect(&[])[0].profiles;
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].key, "Default");
    }

    #[test]
    fn opera_keeps_its_cache_apart_from_the_profile() {
        let f = Fixture::new();
        f.roaming(r"Opera Software\Opera GX Stable\Default\GPUCache");
        f.local(r"Opera Software\Opera GX Stable\Default\Cache");
        fs::write(
            f.folders
                .roaming_app_data
                .join(r"Opera Software\Opera GX Stable\Local State"),
            "{}",
        )
        .unwrap();
        let browsers = f.detect(&[]);
        assert_eq!(browsers[0].id, "opera-gx");
        assert_eq!(browsers[0].profiles[0].caches.len(), 2);
    }

    #[test]
    fn firefox_profiles_come_from_profiles_ini() {
        let f = Fixture::new();
        f.roaming(r"Mozilla\Firefox\Profiles\abc.default-release");
        f.local(r"Mozilla\Firefox\Profiles\abc.default-release\cache2");
        f.local(r"Mozilla\Firefox\Profiles\abc.default-release\startupCache");
        let ini = "[Install1]\r\nDefault=Profiles/abc.default-release\r\n\r\n[Profile1]\r\nName=alt\r\nIsRelative=0\r\nPath=D:\\Firefox\r\n\r\n[Profile0]\r\nName=Vincent\r\nIsRelative=1\r\nPath=Profiles/abc.default-release\r\n\r\n[Profile2]\r\nName=böse\r\nIsRelative=1\r\nPath=../../x\r\n\r\n[General]\r\nVersion=2\r\n";
        fs::write(
            f.folders
                .roaming_app_data
                .join(r"Mozilla\Firefox\profiles.ini"),
            ini,
        )
        .unwrap();
        let profiles = &f.detect(&[])[0].profiles;
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "Vincent");
        assert_eq!(profiles[0].caches.len(), 1);
        assert!(profiles[0].caches[0].ends_with("cache2"));
    }

    #[test]
    fn a_broken_profile_list_hides_only_that_browser() {
        let f = Fixture::new();
        f.local(r"Vivaldi\User Data\Default");
        fs::write(
            f.folders
                .local_app_data
                .join(r"Vivaldi\User Data\Local State"),
            "{kaputt",
        )
        .unwrap();
        assert_eq!(f.detect(&[]), []);
    }
}
