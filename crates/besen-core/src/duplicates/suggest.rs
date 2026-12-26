//! Suggests which copies could go and arranges the groups. Changes no file.

use super::{Copy, Group};
use std::{
    collections::{BTreeSet, HashMap},
    ffi::OsStr,
    path::{Component, Path, PathBuf},
};

/// Copies in folders with such a name are probably there on purpose.
const BACKUP_NAMES: [&str; 5] = ["archiv", "backup", "back-up", "back up", "sicherung"];

/// Which copy of each group stays, by the date of the last change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    Oldest,
    Newest,
}

impl Group {
    /// All copies but one. `None` if one of them looks like a backup, which only the user can
    /// decide about.
    pub fn suggestion(&self, keep: Keep) -> Option<BTreeSet<usize>> {
        if self.copies.iter().any(|copy| is_backup(&copy.path())) {
            return None;
        }
        // Copying a file keeps the date of its last change, so that is often the same everywhere.
        let age = |&i: &usize| {
            let copy: &Copy = &self.copies[i];
            (copy.modified(), copy.created)
        };
        let all = 0..self.copies.len();
        let stays = match keep {
            // Of equals, both take the one that is listed first.
            Keep::Oldest => all.clone().min_by_key(age),
            Keep::Newest => all.clone().rev().max_by_key(age),
        }?;
        Some(all.filter(|&i| i != stays).collect())
    }
}

fn is_backup(path: &Path) -> bool {
    let folder = path.parent().unwrap_or(Path::new(""));
    folder.components().any(|part| match part {
        Component::Normal(name) => {
            // Only a guess about the meaning, so a lossy name is good enough.
            let name = name.to_string_lossy().to_lowercase();
            name == "bak" || BACKUP_NAMES.iter().any(|known| name.contains(known))
        }
        _ => false,
    })
}

/// Those with the most redundant space first.
pub fn by_space(groups: &[Group]) -> Vec<usize> {
    let mut order: Vec<_> = (0..groups.len()).collect();
    order.sort_by(|&a, &b| compare(&groups[a], &groups[b]));
    order
}

pub(super) fn compare(a: &Group, b: &Group) -> std::cmp::Ordering {
    let space = b.redundant().cmp(&a.redundant());
    space.then_with(|| a.copies[0].entry.path().cmp(b.copies[0].entry.path()))
}

/// Groups whose copies are in the same folders stand together. The folders with the most redundant
/// space come first.
pub fn by_folder(groups: &[Group]) -> Vec<usize> {
    let folders: Vec<Vec<PathBuf>> = groups.iter().map(folders).collect();
    let mut space: HashMap<&[PathBuf], u64> = HashMap::new();
    for (group, folders) in groups.iter().zip(&folders) {
        let sum = space.entry(folders).or_default();
        *sum = sum.saturating_add(group.redundant());
    }
    let mut order = by_space(groups);
    // Stable, so the largest groups stay first within the same folders.
    order.sort_by(|&a, &b| {
        let (a, b) = (&folders[a], &folders[b]);
        let sum = |folders: &Vec<PathBuf>| space[folders.as_slice()];
        sum(b).cmp(&sum(a)).then_with(|| a.cmp(b))
    });
    order
}

fn folders(group: &Group) -> Vec<PathBuf> {
    let parents = group.copies.iter().filter_map(|copy| {
        let path = copy.path();
        path.parent().map(Path::to_owned)
    });
    parents.collect::<BTreeSet<_>>().into_iter().collect()
}

/// The extension in capital letters, empty if there is none.
pub fn type_name(name: &OsStr) -> String {
    let extension = Path::new(name).extension().unwrap_or_default();
    extension.to_string_lossy().to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        duplicates::{Progress, find},
        fsops::protect::Protection,
        paths::KnownFolders,
    };
    use std::{
        fs,
        time::{Duration, SystemTime},
    };
    use tempfile::TempDir;

    /// Content, path and age in days of each file.
    fn groups(files: &[(u8, &str, u64)]) -> (TempDir, Vec<Group>) {
        let dir = TempDir::new().unwrap();
        for &(content, path, age) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let size = (100 + 100 * usize::from(content)) * 1024;
            fs::write(&path, vec![content; size]).unwrap();
            let file = fs::File::options().write(true).open(&path).unwrap();
            let time = SystemTime::now() - Duration::from_secs(age * 86_400);
            file.set_modified(time).unwrap();
        }
        let protection =
            Protection::for_personal_files(&KnownFolders::below(&dir.path().join("drive")));
        let found = find(&[dir.path().to_owned()], &protection, &Progress::default());
        (dir, found.unwrap().groups)
    }

    fn stays(group: &Group, keep: Keep) -> String {
        let selected = group.suggestion(keep).unwrap();
        assert_eq!(selected.len() + 1, group.copies.len());
        let mut kept = (0..group.copies.len()).filter(|i| !selected.contains(i));
        let path = group.copies[kept.next().unwrap()].path();
        path.file_name().unwrap().to_str().unwrap().to_owned()
    }

    #[test]
    fn the_oldest_or_the_newest_copy_stays() {
        let (_dir, groups) = groups(&[
            (1, "middle.jpg", 20),
            (1, "newest.jpg", 1),
            (1, "oldest.jpg", 300),
        ]);
        assert_eq!(stays(&groups[0], Keep::Oldest), "oldest.jpg");
        assert_eq!(stays(&groups[0], Keep::Newest), "newest.jpg");
    }

    #[test]
    fn one_copy_stays_even_if_all_dates_are_the_same() {
        let (_dir, mut groups) = groups(&[(1, "a.jpg", 5), (1, "b.jpg", 5), (1, "c.jpg", 5)]);
        for copy in &mut groups[0].copies {
            copy.entry.modified = 7;
            copy.created = 7;
        }
        assert_eq!(stays(&groups[0], Keep::Oldest), "a.jpg");
        assert_eq!(stays(&groups[0], Keep::Newest), "a.jpg");
        for copy in &mut groups[0].copies {
            copy.entry.modified = 0;
        }
        assert_eq!(groups[0].suggestion(Keep::Oldest).unwrap().len(), 2);
    }

    #[test]
    fn backups_are_left_to_the_user() {
        for folder in ["Backup 2024", "SICHERUNG", "Bilder/Archiv", "bak"] {
            let copy = format!("{folder}/a.jpg");
            let (_dir, groups) = groups(&[(1, "a.jpg", 1), (1, &copy, 5)]);
            assert_eq!(groups[0].suggestion(Keep::Oldest), None, "{folder}");
        }
        // The name of the file itself says nothing about its place.
        assert!(!is_backup(Path::new(r"C:\Bilder\Backup.jpg")));
        assert!(!is_backup(Path::new(r"C:\Bakery\a.jpg")));
    }

    #[test]
    fn groups_of_the_same_folders_stand_together() {
        let (_dir, groups) = groups(&[
            (4, "x/large.jpg", 1),
            (4, "y/large.jpg", 1),
            (3, "a/one.jpg", 1),
            (3, "b/one.jpg", 1),
            (2, "a/two.jpg", 1),
            (2, "b/two.jpg", 1),
        ]);
        let name = |i: usize| groups[i].copies[0].path();
        let names = |order: Vec<usize>| {
            let name = |i| name(i).file_stem().unwrap().to_str().unwrap().to_owned();
            order.into_iter().map(name).collect::<Vec<_>>()
        };
        assert_eq!(names(by_space(&groups)), ["large", "one", "two"]);
        assert_eq!(names(by_folder(&groups)), ["one", "two", "large"]);
    }
}
