//! Finds large files by type, age and size in a finished analysis.

use super::{FolderId, LARGE_FILE, Sum, Tree};
use crate::clean::filetime_now;
use std::{ffi::OsStr, path::Path};

const DAY: i64 = 24 * 60 * 60 * 10_000_000;

/// Recognized by the extension only, because files are never opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileType {
    Video,
    Picture,
    Music,
    Archive,
    Program,
    Document,
}

impl FileType {
    const ALL: [Self; 6] = [
        Self::Video,
        Self::Picture,
        Self::Music,
        Self::Archive,
        Self::Program,
        Self::Document,
    ];

    /// `None` for extensions that belong to no type.
    pub fn of(name: &OsStr) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.includes(name))
    }

    fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Video => &[
                "3gp", "avi", "flv", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "mts",
                "vob", "webm", "wmv",
            ],
            Self::Picture => &[
                "arw", "avif", "bmp", "cr2", "cr3", "dng", "gif", "heic", "heif", "jpeg", "jpg",
                "nef", "orf", "png", "psd", "raf", "raw", "rw2", "svg", "tif", "tiff", "webp",
            ],
            Self::Music => &[
                "aac", "aif", "aiff", "flac", "m4a", "mid", "mp3", "ogg", "opus", "wav", "wma",
            ],
            Self::Archive => &[
                "7z", "bz2", "cab", "gz", "img", "iso", "rar", "tar", "tgz", "xz", "zip", "zst",
            ],
            Self::Program => &[
                "appx",
                "appxbundle",
                "dll",
                "exe",
                "msi",
                "msix",
                "msixbundle",
                "msp",
                "sys",
            ],
            Self::Document => &[
                "csv", "doc", "docm", "docx", "epub", "md", "odp", "ods", "odt", "pdf", "ppt",
                "pptm", "pptx", "rtf", "txt", "xls", "xlsm", "xlsx",
            ],
        }
    }

    fn includes(self, name: &OsStr) -> bool {
        // An extension with characters outside of Unicode is in no list.
        let extension = Path::new(name).extension().and_then(OsStr::to_str);
        extension.is_some_and(|found| {
            let mut known = self.extensions().iter();
            known.any(|known| found.eq_ignore_ascii_case(known))
        })
    }
}

/// All conditions apply together. The default matches every file from [`LARGE_FILE`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Filter {
    pub file_type: Option<FileType>,
    /// The content was last changed more than this many days ago. Files without a plausible date
    /// do not match.
    pub unchanged_days: Option<u16>,
    /// Space occupied on disk. Files below [`LARGE_FILE`] are never listed.
    pub min_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoundFile<'a> {
    pub folder: FolderId,
    pub name: &'a OsStr,
    pub bytes: u64,
    /// Windows FILETIME value (100 ns since 1601), zero if unknown.
    pub modified: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matches<'a> {
    /// The largest ones first.
    pub files: Vec<FoundFile<'a>>,
    /// Of all matches, also those beyond the limit.
    pub total: Sum,
}

impl Tree {
    /// Files of the whole drive that match, at most `limit` of them.
    pub fn find(&self, filter: &Filter, limit: usize) -> Matches<'_> {
        self.find_at(filter, filetime_now(), limit)
    }

    fn find_at(&self, filter: &Filter, now: i64, limit: usize) -> Matches<'_> {
        let min_bytes = filter.min_bytes.max(LARGE_FILE);
        let newest = filter
            .unchanged_days
            .map(|days| now.saturating_sub(i64::from(days) * DAY));
        let mut total = Sum::default();
        let mut files: Vec<_> = (0u32..)
            .zip(&self.folders)
            .flat_map(|(i, folder)| folder.files.iter().map(move |file| (FolderId(i), file)))
            .filter(|(_, file)| {
                file.bytes >= min_bytes
                    && newest.is_none_or(|newest| file.modified > 0 && file.modified < newest)
                    && filter
                        .file_type
                        .is_none_or(|kind| kind.includes(&file.name))
            })
            .map(|(folder, file)| {
                total.add(Sum {
                    files: 1,
                    bytes: file.bytes,
                });
                FoundFile {
                    folder,
                    name: &file.name,
                    bytes: file.bytes,
                    modified: file.modified,
                }
            })
            .collect();
        files.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(b.name)));
        files.truncate(limit);
        Matches { files, total }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Folder, LargeFile};
    use super::*;

    const MB: u64 = 1024 * 1024;
    const NOW: i64 = 134_000_000_000_000_000;

    /// Name, megabytes and age in days.
    fn tree(files: &[(&str, u64, i64)]) -> Tree {
        let mut root = Folder::new(OsStr::new("X:\\").into(), 0, 0, None);
        root.files = files
            .iter()
            .map(|&(name, size, age)| LargeFile {
                name: OsStr::new(name).into(),
                bytes: size * MB,
                modified: NOW - age * DAY,
            })
            .collect();
        Tree {
            folders: vec![root],
        }
    }

    fn names<'a>(tree: &'a Tree, filter: &Filter) -> Vec<&'a str> {
        let found = tree.find_at(filter, NOW, 100).files;
        found.iter().map(|f| f.name.to_str().unwrap()).collect()
    }

    #[test]
    fn conditions_apply_together() {
        let tree = tree(&[
            ("old.mp4", 2000, 400),
            ("new.mp4", 3000, 10),
            ("old small.mp4", 5, 400),
            ("old.zip", 2500, 400),
        ]);
        let mut filter = Filter::default();
        assert_eq!(names(&tree, &filter).len(), 4);
        filter.file_type = Some(FileType::Video);
        assert_eq!(
            names(&tree, &filter),
            ["new.mp4", "old.mp4", "old small.mp4"]
        );
        filter.unchanged_days = Some(184);
        assert_eq!(names(&tree, &filter), ["old.mp4", "old small.mp4"]);
        filter.min_bytes = 1024 * MB;
        assert_eq!(names(&tree, &filter), ["old.mp4"]);
    }

    #[test]
    fn a_file_without_a_plausible_date_is_never_called_old() {
        let mut tree = tree(&[("future.iso", 5, -30), ("today.iso", 5, 0)]);
        tree.folders[0].files.push(LargeFile {
            name: OsStr::new("unknown.iso").into(),
            bytes: 5 * MB,
            modified: 0,
        });
        let mut filter = Filter::default();
        assert_eq!(names(&tree, &filter).len(), 3);
        filter.unchanged_days = Some(92);
        assert!(names(&tree, &filter).is_empty());
    }

    #[test]
    fn the_total_includes_what_exceeds_the_limit() {
        let tree = tree(&[("a", 1, 0), ("b", 3, 0), ("c", 2, 0)]);
        let found = tree.find_at(&Filter::default(), NOW, 2);
        let sizes: Vec<_> = found.files.iter().map(|file| file.bytes / MB).collect();
        assert_eq!(sizes, [3, 2]);
        assert_eq!((found.total.files, found.total.bytes), (3, 6 * MB));
    }

    #[test]
    fn types_are_recognized_by_the_last_extension() {
        let is = |kind: FileType, name: &str| kind.includes(OsStr::new(name));
        assert!(is(FileType::Video, "Urlaub.MP4"));
        assert!(is(FileType::Archive, "backup.tar.gz"));
        assert!(!is(FileType::Document, "rechnung.pdf.exe"));
        assert!(is(FileType::Program, "rechnung.pdf.exe"));
        assert_eq!(FileType::of(OsStr::new("a.JPG")), Some(FileType::Picture));
        assert_eq!(FileType::of(OsStr::new("a.xyz")), None);
        for name in ["mp4", ".mp4", "film", "film.", "film.mp4x"] {
            assert!(!is(FileType::Video, name), "{name}");
        }
    }

    #[test]
    fn no_extension_belongs_to_two_types() {
        let all: Vec<_> = FileType::ALL
            .iter()
            .flat_map(|kind| kind.extensions())
            .collect();
        let unique: std::collections::BTreeSet<_> = all.iter().collect();
        assert_eq!(all.len(), unique.len());
    }
}
