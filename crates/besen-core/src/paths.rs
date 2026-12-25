//! Folders used by the application.

use crate::{Result, win::shell};
use std::path::{Path, PathBuf};

/// Known folders as a plain value, so tests can point them at a temporary directory.
#[derive(Debug, Clone)]
pub struct KnownFolders {
    pub local_app_data: PathBuf,
    pub local_app_data_low: PathBuf,
    pub roaming_app_data: PathBuf,
    pub profile: PathBuf,
    pub windows: PathBuf,
    pub program_data: PathBuf,
    pub program_files: Vec<PathBuf>,
    /// Documents, desktop, downloads, pictures, music, videos and OneDrive, as far as they exist.
    pub personal: Vec<PathBuf>,
}

impl KnownFolders {
    /// # Errors
    /// Fails if Windows cannot resolve one of the folders every installation has.
    pub fn from_system() -> Result<Self> {
        let existing = |ids: &[&_]| {
            ids.iter()
                .filter_map(|id| shell::known_folder(id).ok())
                .collect()
        };
        Ok(Self {
            local_app_data: shell::known_folder(&shell::FOLDERID_LocalAppData)?,
            local_app_data_low: shell::known_folder(&shell::FOLDERID_LocalAppDataLow)?,
            roaming_app_data: shell::known_folder(&shell::FOLDERID_RoamingAppData)?,
            profile: shell::known_folder(&shell::FOLDERID_Profile)?,
            windows: shell::known_folder(&shell::FOLDERID_Windows)?,
            program_data: shell::known_folder(&shell::FOLDERID_ProgramData)?,
            program_files: existing(&[
                &shell::FOLDERID_ProgramFiles,
                &shell::FOLDERID_ProgramFilesX86,
            ]),
            personal: existing(&[
                &shell::FOLDERID_Documents,
                &shell::FOLDERID_Desktop,
                &shell::FOLDERID_Downloads,
                &shell::FOLDERID_Pictures,
                &shell::FOLDERID_Music,
                &shell::FOLDERID_Videos,
                &shell::FOLDERID_OneDrive,
            ]),
        })
    }

    /// Only what lies outside all user profiles. In place of personal folders it contains those of
    /// the system account, which are below the protected Windows folder and never change.
    ///
    /// # Errors
    /// Fails if Windows cannot resolve one of the folders every installation has.
    pub fn machine_only() -> Result<Self> {
        let windows = shell::known_folder(&shell::FOLDERID_Windows)?;
        let profile = windows.join(r"System32\config\systemprofile");
        Ok(Self {
            local_app_data: profile.join(r"AppData\Local"),
            local_app_data_low: profile.join(r"AppData\LocalLow"),
            roaming_app_data: profile.join(r"AppData\Roaming"),
            profile,
            windows,
            program_data: shell::known_folder(&shell::FOLDERID_ProgramData)?,
            program_files: vec![
                shell::known_folder(&shell::FOLDERID_ProgramFiles)?,
                shell::known_folder(&shell::FOLDERID_ProgramFilesX86)?,
            ],
            personal: vec![],
        })
    }

    /// The usual layout of a system drive below `drive`. Used by tests; creates nothing.
    pub fn below(drive: &Path) -> Self {
        let profile = drive.join(r"Users\Test");
        Self {
            local_app_data: profile.join(r"AppData\Local"),
            local_app_data_low: profile.join(r"AppData\LocalLow"),
            roaming_app_data: profile.join(r"AppData\Roaming"),
            windows: drive.join("Windows"),
            program_data: drive.join("ProgramData"),
            program_files: vec![
                drive.join("Program Files"),
                drive.join("Program Files (x86)"),
            ],
            personal: ["Documents", "Desktop", "Downloads", "Pictures"]
                .map(|name| profile.join(name))
                .to_vec(),
            profile,
        }
    }
}

/// Location of the application's own files.
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub root: PathBuf,
    pub settings: PathBuf,
    pub history: PathBuf,
    pub logs: PathBuf,
}

impl AppPaths {
    pub fn new(folders: &KnownFolders) -> Self {
        let root = folders.local_app_data.join(crate::DATA_FOLDER);
        Self {
            settings: root.join("settings.toml"),
            history: root.join("history.jsonl"),
            logs: root.join("logs"),
            root,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsops::protect::Protection;

    #[test]
    fn machine_folders_allow_the_machine_rules_and_nothing_of_a_user() {
        let folders = KnownFolders::machine_only().unwrap();
        let protection = Protection::new(&folders);
        assert!(protection.allows_root(&folders.windows.join("Temp")));
        let reports = folders
            .program_data
            .join(r"Microsoft\Windows\WER\ReportQueue");
        assert!(protection.allows_root(&reports));
        assert!(protection.covers(&folders.windows.join("System32")));
        assert!(protection.covers(&folders.local_app_data));
    }
}
