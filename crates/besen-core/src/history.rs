//! Past cleanups, one JSON object per line. Contains no paths and no profile names.

use crate::{Error, Result, store};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

const MAX_ENTRIES: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cleanup {
    /// Local time, only for display.
    pub time: String,
    pub files: u64,
    pub bytes: u64,
    /// Ids of rules and browsers.
    pub areas: Vec<String>,
}

/// Reads all entries, oldest first. Damaged lines are left out.
///
/// # Errors
/// Fails if the file exists but cannot be read.
pub fn load(path: &Path) -> Result<Vec<Cleanup>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(Error::io(path, e)),
    };
    Ok(String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect())
}

/// Adds an entry and drops the oldest ones beyond 100.
///
/// # Errors
/// Fails if the file cannot be read or written.
pub fn append(path: &Path, entry: Cleanup) -> Result<()> {
    let mut entries = load(path)?;
    entries.push(entry);
    let excess = entries.len().saturating_sub(MAX_ENTRIES);
    let mut text = String::new();
    for entry in &entries[excess..] {
        text += &serde_json::to_string(entry)?;
        text.push('\n');
    }
    store::replace(path, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn entry(files: u64) -> Cleanup {
        Cleanup {
            time: "25.12.2026, 01:05".into(),
            files,
            bytes: 1,
            areas: vec!["windows.user-temp".into()],
        }
    }

    #[test]
    fn keeps_the_newest_entries_and_survives_damaged_lines() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("sub").join("history.jsonl");
        assert_eq!(load(&path).unwrap(), []);
        append(&path, entry(0)).unwrap();
        fs::write(
            &path,
            [fs::read(&path).unwrap(), b"{kaputt\n\xff\n".to_vec()].concat(),
        )
        .unwrap();
        for files in 1..=100 {
            append(&path, entry(files)).unwrap();
        }
        let entries = load(&path).unwrap();
        assert_eq!(
            (entries.len(), entries[0].files, entries[99].files),
            (100, 1, 100)
        );
    }
}
