use super::{Copy, Group, MIN_SIZE, is_skipped_folder, is_wanted};
use crate::{
    fsops::{
        delete::PlannedEntry,
        is_plain, is_within,
        protect::{Protection, is_browser_secret},
        recycle::{SAFETY_SUFFIX, open_unchanged},
        strip_verbatim,
        walk::{Event, ScanControl, ScanRoot, SkipReason},
    },
    win::{
        fs::Sharing,
        hash::{Digest, Sha256},
    },
};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap, HashSet},
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

const MAX_DEPTH: usize = 64;
/// Read from both ends of a file to tell most different files apart quickly.
const SAMPLE: u64 = 64 * 1024;
const BLOCK: usize = 1024 * 1024;

/// Shared between the searching thread and the UI.
#[derive(Debug, Default)]
pub struct Progress {
    pub control: ScanControl,
    to_read: AtomicU64,
    read: AtomicU64,
}

impl Progress {
    /// Bytes compared so far and in total. The total is zero until all files are listed.
    pub fn compared(&self) -> (u64, u64) {
        let total = self.to_read.load(Ordering::Relaxed);
        (self.read.load(Ordering::Relaxed).min(total), total)
    }
}

#[derive(Debug, Default)]
pub struct Found {
    /// Those with the most redundant space first.
    pub groups: Vec<Group>,
    /// Files and folders that were not looked at.
    pub skipped: BTreeMap<SkipReason, u64>,
    /// Chosen folders that could not be searched.
    pub refused: Vec<PathBuf>,
    /// Second names from a removal that was interrupted.
    pub leftovers: Vec<PathBuf>,
}

struct Candidate {
    copy: Copy,
    volume: u32,
    changed: Cell<Option<i64>>,
}

/// Compares all files of the user below `folders`. Returns `None` if the search was cancelled.
pub fn find(folders: &[PathBuf], protection: &Protection, progress: &Progress) -> Option<Found> {
    let mut found = Found::default();
    let mut roots: Vec<ScanRoot<'_>> = vec![];
    for folder in folders {
        match ScanRoot::open(folder, protection, &progress.control) {
            Ok(root) => roots.push(root),
            Err(error) => {
                tracing::warn!(%error, "folder not searched for duplicates");
                found.refused.push(folder.clone());
            }
        }
    }
    let mut candidates = vec![];
    let paths: Vec<_> = roots.iter().map(|root| root.path().to_owned()).collect();
    for (i, root) in roots.iter().enumerate() {
        // Chosen folders may contain each other.
        let nested = paths.iter().enumerate().any(|(j, other)| {
            let same = is_within(other, root.path());
            j != i && is_within(root.path(), other) && (!same || j < i)
        });
        if !nested {
            collect(root, &mut candidates, &mut found);
        }
    }
    let mut groups = split(vec![candidates], |c| Some(c.copy.entry.size));
    for group in &mut groups {
        // Several names of the same file are no duplicates.
        let mut seen = HashSet::new();
        group.retain(|c| c.copy.entry.id == 0 || seen.insert((c.volume, c.copy.entry.id)));
    }
    let to_read = |groups: &[Vec<Candidate>], part| -> u64 {
        let all = groups.iter().filter(|g| g.len() > 1).flatten();
        all.map(|c| amount(c.copy.entry.size, part)).sum()
    };
    for part in [Part::Ends, Part::Everything] {
        let bytes = to_read(&groups, part);
        progress.to_read.fetch_add(bytes, Ordering::Relaxed);
        groups = split(groups, |c| {
            if part == Part::Everything && c.copy.entry.size <= 2 * SAMPLE {
                // Already compared completely.
                return Some(Digest::default());
            }
            let result = digest(c, part, protection, progress);
            if let Err(reason) = result {
                *found.skipped.entry(reason).or_default() += 1;
            }
            result.ok()
        });
        if progress.control.is_cancelled() {
            return None;
        }
    }
    found.groups = groups
        .into_iter()
        .map(|group| {
            let size = group[0].copy.entry.size;
            let mut copies: Vec<_> = group
                .into_iter()
                .map(|c| Copy {
                    changed: c.changed.get().unwrap_or_default(),
                    ..c.copy
                })
                .collect();
            copies.sort_by(|a, b| {
                let age = a.created.cmp(&b.created);
                age.then_with(|| a.entry.path().cmp(b.entry.path()))
            });
            Group { size, copies }
        })
        .collect();
    found.groups.sort_by(|a, b| {
        let space = b.redundant().cmp(&a.redundant());
        space.then_with(|| a.copies[0].entry.path().cmp(b.copies[0].entry.path()))
    });
    Some(found)
}

fn collect(root: &ScanRoot<'_>, candidates: &mut Vec<Candidate>, found: &mut Found) {
    let mut skip = |reason| *found.skipped.entry(reason).or_default() += 1;
    let mut pending = vec![(root.path().to_owned(), 0)];
    while let Some((folder, depth)) = pending.pop() {
        if root.is_cancelled() {
            return;
        }
        let listed = root.list(&folder, &mut |event| {
            if let Event::Skipped(reason) = event {
                skip(reason);
            }
        });
        let entries = match listed {
            Ok(entries) => entries,
            Err(reason) => {
                skip(reason);
                continue;
            }
        };
        for entry in entries {
            if entry.is_dir() {
                if is_skipped_folder(&entry.name) {
                } else if !is_plain(&folder.join(&entry.name)) {
                    skip(SkipReason::Protected);
                } else if depth == MAX_DEPTH {
                    skip(SkipReason::TooDeep);
                } else {
                    pending.push((folder.join(&entry.name), depth + 1));
                }
                continue;
            }
            root.count_file();
            let name = entry.name.as_encoded_bytes();
            if name.ends_with(SAFETY_SUFFIX.as_bytes()) {
                found
                    .leftovers
                    .push(strip_verbatim(&folder.join(&entry.name)));
            }
            if entry.size >= MIN_SIZE && is_wanted(&entry.name) && !is_browser_secret(&entry.name) {
                candidates.push(Candidate {
                    copy: Copy {
                        entry: PlannedEntry::new(&folder, &entry),
                        created: entry.created,
                        changed: 0,
                    },
                    volume: root.volume(),
                    changed: Cell::new(None),
                });
            }
        }
    }
}

/// Divides every group by a key and keeps the parts with at least two members.
fn split<K: std::hash::Hash + Eq>(
    groups: Vec<Vec<Candidate>>,
    mut key: impl FnMut(&Candidate) -> Option<K>,
) -> Vec<Vec<Candidate>> {
    let mut result = vec![];
    for group in groups.into_iter().filter(|group| group.len() > 1) {
        let mut parts: HashMap<K, Vec<Candidate>> = HashMap::new();
        for candidate in group {
            if let Some(key) = key(&candidate) {
                parts.entry(key).or_default().push(candidate);
            }
        }
        result.extend(parts.into_values().filter(|part| part.len() > 1));
    }
    result
}

#[derive(Clone, std::marker::Copy, PartialEq)]
enum Part {
    Ends,
    Everything,
}

fn amount(size: u64, part: Part) -> u64 {
    match part {
        Part::Ends => size.min(2 * SAMPLE),
        Part::Everything if size <= 2 * SAMPLE => 0,
        Part::Everything => size,
    }
}

fn digest(
    candidate: &Candidate,
    part: Part,
    protection: &Protection,
    progress: &Progress,
) -> Result<Digest, SkipReason> {
    let entry = &candidate.copy.entry;
    if progress.control.is_cancelled() {
        return Err(SkipReason::Io);
    }
    let failed = |error: std::io::Error| SkipReason::from(&error);
    let mut file = open_unchanged(entry, protection, Sharing::All)?;
    if file.facts().map_err(failed)?.links != 1 {
        // Removing one of several names would free nothing.
        return Err(SkipReason::Link);
    }
    // In Jesu Namen: Möge die Person, die dieses Programm nutzt, sowie ihr PC gesegnet sein.
    // Möge sie inneren Frieden finden und unserem Herrn und Retter Jesus Christus näherkommen. Amen.
    let changed = file.changed().map_err(failed)?;
    // The second comparison has to see what the first one saw.
    if candidate
        .changed
        .replace(Some(changed))
        .is_some_and(|before| before != changed)
    {
        return Err(SkipReason::Changed);
    }
    let mut hash = Sha256::new().map_err(|_| SkipReason::Io)?;
    let mut buffer = vec![0; BLOCK];
    let mut read = |file: &mut dyn Read, mut left: u64| {
        while left > 0 {
            if progress.control.is_cancelled() {
                return Err(SkipReason::Io);
            }
            let wanted = buffer.len().min(usize::try_from(left).unwrap_or(BLOCK));
            let count = file.read(&mut buffer[..wanted]).map_err(failed)?;
            if count == 0 {
                return Err(SkipReason::Changed);
            }
            hash.update(&buffer[..count]).map_err(|_| SkipReason::Io)?;
            progress.read.fetch_add(count as u64, Ordering::Relaxed);
            left -= count as u64;
        }
        Ok(())
    };
    if part == Part::Ends && entry.size > 2 * SAMPLE {
        read(&mut file, SAMPLE)?;
        file.seek(SeekFrom::End(-(SAMPLE as i64))).map_err(failed)?;
        read(&mut file, SAMPLE)?;
    } else {
        read(&mut file, entry.size)?;
    }
    // Others may have written to it meanwhile.
    if !entry.matches(&file.facts().map_err(failed)?) || file.changed().map_err(failed)? != changed
    {
        return Err(SkipReason::Changed);
    }
    hash.finish().map_err(|_| SkipReason::Io)
}
