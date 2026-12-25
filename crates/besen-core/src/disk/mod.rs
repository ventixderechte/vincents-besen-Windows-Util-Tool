//! Shows what occupies a drive. Only reads folder listings: no file is ever opened or changed.
//!
//! Sizes are the space occupied on disk. A file with several names (hard links) counts once.

mod scan;
pub mod treemap;

pub use scan::{analyze, default_threads};

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

/// Smaller files are only counted per folder, which keeps the result small.
pub const LARGE_FILE: u64 = 1024 * 1024;

/// Position of a folder within its [`Tree`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderId(u32);

/// Why the content of a folder is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    AccessDenied,
    /// A link to another place or a folder managed by a cloud service. Never entered.
    Link,
    Failed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sum {
    pub files: u64,
    pub bytes: u64,
}

impl Sum {
    fn add(&mut self, other: Self) {
        self.files += other.files;
        self.bytes = self.bytes.saturating_add(other.bytes);
    }
}

#[derive(Debug)]
struct LargeFile {
    name: Box<OsStr>,
    bytes: u64,
}

#[derive(Debug)]
struct Folder {
    name: Box<OsStr>,
    /// Always smaller than the own position. The root is its own parent.
    parent: u32,
    depth: u16,
    folders: Vec<u32>,
    files: Vec<LargeFile>,
    small: Sum,
    /// Including everything below.
    total: Sum,
    gap: Option<Gap>,
    /// Folders below, or the folder itself, that could not be read. Links do not count.
    unread: u32,
}

impl Folder {
    fn new(name: Box<OsStr>, parent: u32, depth: u16, gap: Option<Gap>) -> Self {
        Self {
            name,
            parent,
            depth,
            folders: vec![],
            files: vec![],
            small: Sum::default(),
            total: Sum::default(),
            unread: u32::from(matches!(gap, Some(Gap::AccessDenied | Gap::Failed))),
            gap,
        }
    }
}

/// The result of an analysis. It is a snapshot and never updated.
#[derive(Debug)]
pub struct Tree {
    /// The first one is the root.
    folders: Vec<Folder>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder(FolderId),
    File,
    /// All files of the folder below [`LARGE_FILE`].
    SmallFiles,
    /// What exceeds the requested number of entries.
    Others,
}

/// One part of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part<'a> {
    pub kind: Kind,
    /// Empty for [`Kind::SmallFiles`] and [`Kind::Others`].
    pub name: &'a OsStr,
    pub sum: Sum,
    pub gap: Option<Gap>,
    pub unread: u32,
}

impl Tree {
    pub const ROOT: FolderId = FolderId(0);

    fn folder(&self, id: FolderId) -> &Folder {
        // Ids only come from this module, but one of another tree must not cause a panic.
        self.folders.get(id.0 as usize).unwrap_or(&self.folders[0])
    }

    pub fn total(&self, id: FolderId) -> Sum {
        self.folder(id).total
    }

    /// Number of folders at or below `id` whose size is unknown. Links do not count.
    pub fn unread(&self, id: FolderId) -> u32 {
        self.folder(id).unread
    }

    /// `None` for the root.
    pub fn parent(&self, id: FolderId) -> Option<FolderId> {
        (id != Self::ROOT).then(|| FolderId(self.folder(id).parent))
    }

    pub fn path(&self, id: FolderId) -> PathBuf {
        let mut names = vec![];
        let mut current = id;
        while let Some(parent) = self.parent(current) {
            names.push(&self.folder(current).name);
            current = parent;
        }
        let mut path = PathBuf::from(&*self.folders[0].name);
        path.extend(names.iter().rev().map(|name| Path::new(&***name)));
        path
    }

    /// What is directly inside a folder, largest first. At most `limit` entries, the last of which
    /// then sums up the rest.
    pub fn parts(&self, id: FolderId, limit: usize) -> Vec<Part<'_>> {
        let folder = self.folder(id);
        let plain = |kind, name, sum| Part {
            kind,
            name,
            sum,
            gap: None,
            unread: 0,
        };
        let folders = folder.folders.iter().map(|&i| {
            let folder = &self.folders[i as usize];
            Part {
                kind: Kind::Folder(FolderId(i)),
                name: &folder.name,
                sum: folder.total,
                gap: folder.gap,
                unread: folder.unread,
            }
        });
        let files = folder.files.iter().map(|file| {
            let sum = Sum {
                files: 1,
                bytes: file.bytes,
            };
            plain(Kind::File, &*file.name, sum)
        });
        let mut parts: Vec<_> = folders.chain(files).collect();
        if folder.small.files > 0 {
            parts.push(plain(Kind::SmallFiles, OsStr::new(""), folder.small));
        }
        parts.sort_by(|a, b| {
            let unknown = a.gap.is_some().cmp(&b.gap.is_some());
            let size = b.sum.bytes.cmp(&a.sum.bytes);
            unknown.then(size).then_with(|| a.name.cmp(b.name))
        });
        if parts.len() > limit {
            let mut rest = plain(Kind::Others, OsStr::new(""), Sum::default());
            for part in parts.drain(limit.saturating_sub(1)..) {
                rest.sum.add(part.sum);
                rest.unread += part.unread;
            }
            parts.push(rest);
        }
        parts
    }

    /// The largest files of the whole drive with the folder they are in.
    pub fn largest_files(&self, limit: usize) -> Vec<(FolderId, &OsStr, u64)> {
        let mut files: Vec<_> = (0u32..)
            .zip(&self.folders)
            .flat_map(|(i, folder)| {
                let files = folder.files.iter();
                files.map(move |file| (FolderId(i), &*file.name, file.bytes))
            })
            .collect();
        files.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(b.1)));
        files.truncate(limit);
        files
    }
}
