//! User settings, stored as TOML.

use crate::{Error, Result, lang::Choice};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub schema_version: u32,
    /// Allows full file paths and debug events in the log.
    pub verbose_logging: bool,
    pub language: Choice,
    pub appearance: Appearance,
    /// Areas of the application that somebody has locked, by their internal names.
    pub locked: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            verbose_logging: false,
            language: Choice::System,
            appearance: Appearance::System,
            locked: BTreeSet::new(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Loaded {
    pub settings: Settings,
    /// Set when the existing file was unusable: where it was moved to.
    pub backup: Option<PathBuf>,
}

impl Settings {
    /// Loads the settings. A missing file yields the defaults. An unreadable, invalid or newer file
    /// is kept as `settings.toml.bak` and replaced by the defaults.
    ///
    /// # Errors
    /// Fails if the file exists but cannot be opened, or if the backup cannot be written.
    pub fn load(path: &Path) -> Result<Loaded> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Loaded {
                    settings: Self::default(),
                    backup: None,
                });
            }
            Err(e) => return Err(Error::io(path, e)),
        };
        let parsed = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|text| toml::from_str::<Self>(text).ok())
            .filter(|s| s.schema_version == SCHEMA_VERSION);
        if let Some(settings) = parsed {
            return Ok(Loaded {
                settings,
                backup: None,
            });
        }
        let backup = path.with_extension("toml.bak");
        fs::rename(path, &backup).map_err(|e| Error::io(path, e))?;
        Ok(Loaded {
            settings: Self::default(),
            backup: Some(backup),
        })
    }

    /// Writes to a temporary file first and then renames it, so a crash never leaves half a file.
    ///
    /// # Errors
    /// Fails if the folder or file cannot be written. The previous file then stays intact.
    pub fn save(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self)?;
        crate::store::replace(path, text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn dir() -> (TempDir, PathBuf) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("sub").join("settings.toml");
        (dir, path)
    }

    fn write(path: &Path, content: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    #[test]
    fn missing_file_yields_defaults_and_creates_nothing() {
        let (_dir, path) = dir();
        let loaded = Settings::load(&path).unwrap();
        assert_eq!(loaded.settings, Settings::default());
        assert_eq!(loaded.backup, None);
        assert!(!path.exists());
    }

    #[test]
    fn saved_settings_are_loaded_again_and_overwritten() {
        let (_dir, path) = dir();
        for verbose_logging in [true, false] {
            let settings = Settings {
                verbose_logging,
                ..Settings::default()
            };
            settings.save(&path).unwrap();
            assert_eq!(Settings::load(&path).unwrap().settings, settings);
        }
        assert!(!path.with_extension("toml.tmp").exists());
    }

    #[test]
    fn missing_fields_use_defaults() {
        let (_dir, path) = dir();
        // Written by a version without the language setting.
        write(&path, b"verbose_logging = true\n");
        let loaded = Settings::load(&path).unwrap();
        assert!(loaded.settings.verbose_logging);
        assert_eq!(loaded.backup, None);
    }

    #[test]
    fn unusable_files_are_backed_up() {
        let cases: [&[u8]; 3] = [
            b"verbose_logging = ",
            b"\xff\xfe",
            b"schema_version = 999\n",
        ];
        for content in cases {
            let (_dir, path) = dir();
            write(&path, content);
            let loaded = Settings::load(&path).unwrap();
            assert_eq!(loaded.settings, Settings::default());
            assert_eq!(fs::read(loaded.backup.unwrap()).unwrap(), content);
            assert!(!path.exists());
        }
    }

    #[test]
    fn failed_save_keeps_the_previous_file() {
        let (_dir, path) = dir();
        Settings::default().save(&path).unwrap();
        // A directory in place of the temporary file makes the write fail.
        fs::create_dir(path.with_extension("toml.tmp")).unwrap();
        let changed = Settings {
            verbose_logging: true,
            ..Settings::default()
        };
        assert!(changed.save(&path).is_err());
        assert_eq!(Settings::load(&path).unwrap().settings, Settings::default());
    }
}
