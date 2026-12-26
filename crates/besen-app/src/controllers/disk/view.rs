//! What the page "Speicheranalyse" shows. Works on a finished analysis only.

use super::{files_text, letter, model};
use crate::ui::{DiskFilter, DiskInnerTile, DiskRow, DiskState, DiskTile, DiskView};
use besen_core::lang::t;
use besen_core::tr;
use besen_core::{
    disk::{FileType, Filter, FolderId, Gap, Kind, Part, Sum, Tree, treemap::squarify},
    format,
    win::{self, drives::Drive},
};
use std::path::PathBuf;

/// More rows help nobody and would slow down the list.
const MAX_ROWS: usize = 500;
/// In the order of the buttons on the page.
const FILE_TYPES: [Option<FileType>; 7] = [
    None,
    Some(FileType::Video),
    Some(FileType::Picture),
    Some(FileType::Music),
    Some(FileType::Archive),
    Some(FileType::Program),
    Some(FileType::Document),
];
/// At least 3, 6 and 12 months, whichever months they are.
const AGES: [Option<u16>; 4] = [None, Some(92), Some(184), Some(366)];
const MB: u64 = 1024 * 1024;
const SIZES: [u64; 4] = [MB, 100 * MB, 1024 * MB, 10 * 1024 * MB];
/// More rectangles would be too small to read.
const MAX_TILES: usize = 20;
/// Size of the treemap in a window of the usual size. Others only stretch it.
const MAP_WIDTH: f64 = 880.0;
const MAP_HEIGHT: f64 = 220.0;
/// Tiles inside of another one. The page leaves this much room for the name above them.
const MAX_INNER_TILES: usize = 12;
const INNER_TOP: f64 = 28.0;
const INNER_EDGE: f64 = 4.0;
/// Smaller tiles do not show their content.
const MIN_OUTER: (f64, f64) = (90.0, 64.0);

pub struct Analysis {
    pub tree: Tree,
    /// As reported by Windows before the analysis.
    pub drive: Drive,
}

pub struct Found {
    /// At least one.
    pub drives: Vec<Analysis>,
    /// Roots of the drives that could not be read.
    pub failed: Vec<String>,
    /// All drives were asked for, not a certain one.
    pub all: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Drives,
    /// The drive is a position in [`Found::drives`].
    Folder(usize, FolderId),
}

/// What a row or tile stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Nothing,
    Place(Place),
    File(PathBuf),
}

impl Found {
    pub fn start(&self) -> Place {
        if self.all {
            Place::Drives
        } else {
            Place::Folder(0, Tree::ROOT)
        }
    }

    pub fn parent(&self, place: Place) -> Place {
        match place {
            Place::Drives => Place::Drives,
            Place::Folder(drive, id) => match self.drives[drive].tree.parent(id) {
                Some(parent) => Place::Folder(drive, parent),
                None => self.start(),
            },
        }
    }

    pub fn path(&self, target: &Target) -> Option<PathBuf> {
        match target {
            Target::Place(Place::Folder(drive, id)) => Some(self.drives[*drive].tree.path(*id)),
            Target::File(path) => Some(path.clone()),
            Target::Nothing | Target::Place(Place::Drives) => None,
        }
    }

    /// The drive to analyze again, empty for all.
    fn drive(&self) -> &str {
        if self.all {
            ""
        } else {
            &self.drives[0].drive.root
        }
    }
}

pub fn place_view(found: &Found, place: Place) -> (DiskView, Vec<Target>) {
    match place {
        Place::Drives => drives_view(found),
        Place::Folder(drive, id) => folder_view(found, drive, id),
    }
}

fn drives_view(found: &Found) -> (DiskView, Vec<Target>) {
    let mut total = Sum::default();
    for analysis in &found.drives {
        let sum = analysis.tree.total(Tree::ROOT);
        total.files += sum.files;
        total.bytes = total.bytes.saturating_add(sum.bytes);
    }
    let mut order: Vec<_> = (0..found.drives.len()).collect();
    let bytes = |i: &usize| found.drives[*i].tree.total(Tree::ROOT).bytes;
    order.sort_by_key(|i| std::cmp::Reverse(bytes(i)));
    let mut targets = vec![];
    let mut blocks = vec![];
    let mut rows = vec![];
    for i in order {
        let Analysis { tree, drive } = &found.drives[i];
        let name = if drive.label.is_empty() {
            letter(&drive.root).to_owned()
        } else {
            format!("{} ({})", drive.label, letter(&drive.root))
        };
        let sum = tree.total(Tree::ROOT);
        rows.push(DiskRow {
            name: name.as_str().into(),
            detail: files_detail(sum.files, tree.unread(Tree::ROOT)).into(),
            size: format::bytes(sum.bytes).into(),
            share: format::ratio(sum.bytes, total.bytes),
            folder: true,
            action: t("Öffnen", "Open").into(),
        });
        targets.push(Target::Place(Place::Folder(i, Tree::ROOT)));
        blocks.push(Block {
            name,
            bytes: sum.bytes,
            folder: Some((i, Tree::ROOT)),
            clickable: true,
        });
    }
    let tiles = tiles(found, &blocks, total.bytes, &mut targets);
    let view = DiskView {
        state: DiskState::Done,
        drive: found.drive().into(),
        path: t("Alle Laufwerke", "All drives").into(),
        total: format::bytes(total.bytes).into(),
        summary: drives_summary(total.files, &found.failed).into(),
        overview: true,
        tiles: model(tiles),
        rows: model(rows),
        ..Default::default()
    };
    (view, targets)
}

fn drives_summary(files: u64, failed: &[String]) -> String {
    let files = files_text(files);
    let letters: Vec<_> = failed.iter().map(|root| letter(root)).collect();
    let letters = letters.join(", ");
    match failed.len() {
        0 => tr!("{files} auf diesen Laufwerken.", "{files} on these drives."),
        1 => tr!(
            "{files} auf diesen Laufwerken. {letters} konnte nicht gelesen werden und fehlt hier. Details stehen im Protokoll.",
            "{files} on these drives. {letters} could not be read and is missing here. See the log for details."
        ),
        _ => tr!(
            "{files} auf diesen Laufwerken. {letters} konnten nicht gelesen werden und fehlen hier. Details stehen im Protokoll.",
            "{files} on these drives. {letters} could not be read and are missing here. See the log for details."
        ),
    }
}

fn folder_view(found: &Found, drive: usize, id: FolderId) -> (DiskView, Vec<Target>) {
    let Analysis { tree, drive: disk } = &found.drives[drive];
    let parts = tree.parts(id, MAX_ROWS);
    let total = tree.total(id);
    let nested = id != Tree::ROOT;
    let mut targets = parts
        .iter()
        .map(|part| target(found, drive, id, part))
        .collect();
    let mut blocks: Vec<_> = parts.iter().map(|part| Block::new(drive, part)).collect();
    for block in blocks.iter_mut().take(MAX_TILES) {
        block.skip_single_folders(found);
    }
    let tiles = tiles(found, &blocks, total.bytes, &mut targets);
    let view = DiskView {
        state: DiskState::Done,
        drive: found.drive().into(),
        path: tree.path(id).to_string_lossy().as_ref().into(),
        total: format::bytes(total.bytes).into(),
        summary: if nested {
            folder_summary(total.files, tree.unread(id))
        } else {
            drive_summary(total.files, total.bytes, disk.used())
        }
        .into(),
        nested: nested || found.all,
        tiles: model(tiles),
        rows: model(parts.iter().map(|p| part_row(p, total.bytes)).collect()),
        ..Default::default()
    };
    (view, targets)
}

fn target(found: &Found, drive: usize, folder: FolderId, part: &Part<'_>) -> Target {
    match part.kind {
        Kind::Folder(id) if part.gap.is_none() => Target::Place(Place::Folder(drive, id)),
        Kind::File => Target::File(found.drives[drive].tree.path(folder).join(part.name)),
        _ => Target::Nothing,
    }
}

pub fn files_view(found: &Found, choice: DiskFilter) -> (DiskView, Vec<Target>) {
    let filter = Filter {
        file_type: chosen(&FILE_TYPES, choice.file_type),
        unchanged_days: chosen(&AGES, choice.age),
        min_bytes: chosen(&SIZES, choice.size),
    };
    let mut total = Sum::default();
    let mut files = vec![];
    for Analysis { tree, .. } in &found.drives {
        let matches = tree.find(&filter, MAX_ROWS);
        total.files += matches.total.files;
        total.bytes = total.bytes.saturating_add(matches.total.bytes);
        files.extend(matches.files.into_iter().map(|file| (tree, file)));
    }
    // Stable, so files of the same size stay in the order of the drives.
    files.sort_by_key(|(_, file)| std::cmp::Reverse(file.bytes));
    files.truncate(MAX_ROWS);
    let largest = files.first().map_or(0, |(_, file)| file.bytes);
    let listed = files.len() as u64;
    let (rows, targets): (Vec<_>, Vec<_>) = files
        .into_iter()
        .map(|(tree, file)| {
            let folder = tree.path(file.folder);
            let place = folder.to_string_lossy();
            let row = DiskRow {
                name: file.name.to_string_lossy().as_ref().into(),
                detail: match win::sysinfo::local_date(file.modified) {
                    Some(date) if file.modified > 0 => {
                        tr!("Geändert {date} · {place}", "Changed {date} · {place}").into()
                    }
                    _ => place.as_ref().into(),
                },
                size: format::bytes(file.bytes).into(),
                share: format::ratio(file.bytes, largest),
                folder: false,
                action: show().into(),
            };
            (row, Target::File(folder.join(file.name)))
        })
        .unzip();
    let drives = found.drives.iter().map(|one| letter(&one.drive.root));
    let drives = drives.collect::<Vec<_>>().join(", ");
    let view = DiskView {
        state: DiskState::Done,
        drive: found.drive().into(),
        path: tr!("Dateien auf {drives}", "Files on {drives}").into(),
        total: format::bytes(total.bytes).into(),
        summary: files_summary(total.files, listed, filter.unchanged_days.is_some()).into(),
        finding: true,
        filter: choice,
        rows: model(rows),
        ..Default::default()
    };
    (view, targets)
}

fn unread_text(unread: u32) -> String {
    match unread {
        1 => t("1 Ordner war nicht lesbar", "1 folder was unreadable").into(),
        n => tr!(
            "{} Ordner waren nicht lesbar",
            "{} folders were unreadable",
            format::number(n.into())
        ),
    }
}

fn files_detail(files: u64, unread: u32) -> String {
    let files = files_text(files);
    if unread == 0 {
        return files;
    }
    format!("{files}, {}", unread_text(unread))
}

fn folder_summary(files: u64, unread: u32) -> String {
    let files = files_text(files);
    if unread == 0 {
        tr!(
            "{files}, Unterordner eingeschlossen.",
            "{files}, including subfolders."
        )
    } else {
        let unread = unread_text(unread);
        tr!(
            "{files}, Unterordner eingeschlossen. {unread}, der Ordner ist also größer.",
            "{files}, including subfolders. {unread}, so the folder is larger."
        )
    }
}

fn drive_summary(files: u64, bytes: u64, used: u64) -> String {
    let files = files_text(files);
    let used_text = format::bytes(used);
    let missing = used.saturating_sub(bytes);
    // Files change while they are counted, so a small difference means nothing.
    if missing <= used / 100 {
        return tr!(
            "{files}. Laut Windows sind {used_text} belegt.",
            "{files}. According to Windows, {used_text} are used."
        );
    }
    let missing = format::bytes(missing);
    tr!(
        "{files}. Laut Windows sind {used_text} belegt. Die übrigen {missing} sind nicht zuzuordnen: Bereiche, die nur Windows oder Administratoren lesen dürfen, etwa Wiederherstellungspunkte, und die Verwaltung des Laufwerks.",
        "{files}. According to Windows, {used_text} are used. The remaining {missing} cannot be assigned: areas that only Windows or administrators may read, such as restore points, and the management data of the drive."
    )
}

fn chosen<T: Copy + Default>(options: &[T], index: i32) -> T {
    let index = usize::try_from(index).unwrap_or(0);
    options.get(index).copied().unwrap_or_default()
}

fn files_summary(files: u64, listed: u64, by_age: bool) -> String {
    if files == 0 {
        return files_text(files) + ".";
    }
    let mut text = files_text(files) + ". ";
    if listed < files {
        text += &tr!(
            "Die Liste zeigt die {} größten. ",
            "The list shows the largest {}. ",
            format::number(listed)
        );
    }
    if by_age {
        text += t(
            "Lange nicht geändert heißt nicht unbenutzt: Ein Film ändert sich beim Ansehen nicht. ",
            "Not changed for long does not mean unused: watching a film does not change it. ",
        );
    }
    text += t(
        "Dateien in Windows- und Programmordnern werden gebraucht, lösche sie nicht von Hand.",
        "Files in Windows and program folders are needed, do not delete them by hand.",
    );
    text
}

fn show() -> &'static str {
    t("Im Explorer zeigen", "Show in Explorer")
}

fn part_name(part: &Part<'_>) -> String {
    match part.kind {
        Kind::Folder(_) | Kind::File => part.name.to_string_lossy().into_owned(),
        Kind::SmallFiles => t("Kleinere Dateien", "Smaller files").into(),
        Kind::Others => t("Alles Übrige", "Everything else").into(),
    }
}

fn part_row(part: &Part<'_>, total: u64) -> DiskRow {
    let folder = matches!(part.kind, Kind::Folder(_));
    let files = files_text(part.sum.files);
    let detail = match (part.gap, part.kind) {
        (Some(Gap::AccessDenied), _) => {
            t("Kein Zugriff, Größe unbekannt", "No access, size unknown").into()
        }
        (Some(Gap::Link), _) => t(
            "Verknüpfung oder Cloud-Ordner, nicht mitgezählt",
            "Link or cloud folder, not counted",
        )
        .into(),
        (Some(Gap::Failed), _) => {
            t("Nicht lesbar, Größe unbekannt", "Unreadable, size unknown").into()
        }
        (None, Kind::File) => t("Datei", "file").into(),
        (None, Kind::SmallFiles) => tr!(
            "{files} unter 1 MB, direkt in diesem Ordner",
            "{files} below 1 MB, directly in this folder"
        ),
        (None, _) => files_detail(part.sum.files, part.unread),
    };
    DiskRow {
        name: part_name(part).into(),
        detail: detail.into(),
        size: match part.gap {
            Some(_) => "–".into(),
            None => format::bytes(part.sum.bytes).into(),
        },
        share: format::ratio(part.sum.bytes, total),
        folder: folder && part.gap.is_none(),
        action: match part.kind {
            Kind::Folder(_) if part.gap.is_none() => t("Öffnen", "Open"),
            Kind::File => show(),
            _ => "",
        }
        .into(),
    }
}

/// One rectangle of the treemap before it is arranged.
struct Block {
    name: String,
    bytes: u64,
    /// Drive and folder whose content can be shown inside.
    folder: Option<(usize, FolderId)>,
    clickable: bool,
}

impl Block {
    fn new(drive: usize, part: &Part<'_>) -> Self {
        let folder = match part.kind {
            Kind::Folder(id) if part.gap.is_none() => Some((drive, id)),
            _ => None,
        };
        Self {
            name: part_name(part),
            bytes: part.sum.bytes,
            folder,
            clickable: folder.is_some() || part.kind == Kind::File,
        }
    }

    /// Skips folders that hold little more than one other folder, such as `Users` on a computer
    /// with one user. Their single large tile would say nothing.
    fn skip_single_folders(&mut self, found: &Found) {
        while let Some((drive, id)) = self.folder {
            let tree = &found.drives[drive].tree;
            let parts = tree.parts(id, 2);
            let Some(Kind::Folder(only)) = parts.first().map(|part| part.kind) else {
                return;
            };
            if parts[0].gap.is_some() || parts[0].sum.bytes < self.bytes / 100 * 99 {
                return;
            }
            self.name = format!("{} › {}", self.name, part_name(&parts[0]));
            self.folder = Some((drive, only));
        }
    }

    fn info(&self, total: u64) -> String {
        let (size, share) = (format::bytes(self.bytes), percent(self.bytes, total));
        format!("{} · {size} · {share}", self.name)
    }
}

fn percent(part: u64, total: u64) -> String {
    let value = (format::ratio(part, total) * 100.0).round() as u32;
    match value {
        0 => t("unter 1 %", "below 1%").into(),
        _ => tr!("{value} %", "{value}%"),
    }
}

/// The largest blocks and one tile for the rest. `blocks` belong to the first of the `targets`,
/// those of the inner tiles are added.
fn tiles(found: &Found, blocks: &[Block], total: u64, targets: &mut Vec<Target>) -> Vec<DiskTile> {
    let count = if blocks.len() > MAX_TILES {
        MAX_TILES - 1
    } else {
        blocks.len()
    };
    let (large, rest) = blocks.split_at(count);
    let rest = Block {
        name: t("Alles Übrige", "Everything else").into(),
        bytes: rest.iter().map(|block| block.bytes).sum(),
        folder: None,
        clickable: false,
    };
    let blocks: Vec<_> = large.iter().chain([&rest]).collect();
    let values: Vec<_> = blocks.iter().map(|block| block.bytes).collect();
    let areas = squarify(&values, MAP_WIDTH / MAP_HEIGHT);
    (0i32..)
        .zip(blocks)
        .zip(areas)
        .filter(|((_, block), _)| block.bytes > 0)
        .map(|((row, block), area)| {
            let size = (area.width * MAP_WIDTH, area.height * MAP_HEIGHT);
            let inner = match block.folder {
                Some(folder) if size.0 >= MIN_OUTER.0 && size.1 >= MIN_OUTER.1 => {
                    let width = size.0 - 2.0 * INNER_EDGE;
                    let height = size.1 - INNER_TOP - INNER_EDGE;
                    inner_tiles(found, folder, width / height, targets)
                }
                _ => vec![],
            };
            DiskTile {
                x: area.x as f32,
                y: area.y as f32,
                width: area.width as f32,
                height: area.height as f32,
                name: block.name.as_str().into(),
                size: format::bytes(block.bytes).into(),
                info: block.info(total).into(),
                folder: block.folder.is_some(),
                row: if block.clickable { row } else { -1 },
                inner: model(inner),
            }
        })
        .collect()
}

fn inner_tiles(
    found: &Found,
    (drive, id): (usize, FolderId),
    aspect: f64,
    targets: &mut Vec<Target>,
) -> Vec<DiskInnerTile> {
    let tree = &found.drives[drive].tree;
    let total = tree.total(id).bytes;
    let parts = tree.parts(id, MAX_INNER_TILES);
    let values: Vec<_> = parts.iter().map(|part| part.sum.bytes).collect();
    let areas = squarify(&values, aspect);
    let mut tiles = vec![];
    for (part, area) in parts.iter().zip(areas) {
        if part.sum.bytes == 0 {
            continue;
        }
        let block = Block::new(drive, part);
        let row = if block.clickable {
            targets.push(target(found, drive, id, part));
            i32::try_from(targets.len() - 1).unwrap_or(-1)
        } else {
            -1
        };
        tiles.push(DiskInnerTile {
            x: area.x as f32,
            y: area.y as f32,
            width: area.width as f32,
            height: area.height as f32,
            name: block.name.as_str().into(),
            info: block.info(total).into(),
            folder: block.folder.is_some(),
            row,
        });
    }
    tiles
}

#[cfg(test)]
mod tests {
    use super::*;
    use besen_core::{disk, fsops::walk::ScanControl};
    use slint::Model;
    use std::{ffi::OsStr, fs};

    const MB: usize = super::MB as usize;

    fn part(kind: Kind, name: &str, bytes: u64) -> Part<'_> {
        Part {
            kind,
            name: OsStr::new(name),
            sum: Sum { files: 1, bytes },
            gap: None,
            unread: 0,
        }
    }

    fn found(dirs: &[&tempfile::TempDir], all: bool) -> Found {
        let control = ScanControl::default();
        let analyze = |(letter, dir): (char, &&tempfile::TempDir)| Analysis {
            tree: disk::analyze(dir.path(), true, 2, &control)
                .unwrap()
                .unwrap(),
            drive: Drive {
                root: format!("{letter}:\\"),
                label: String::new(),
                file_system: "NTFS".into(),
                total: 100 * MB as u64,
                free: 50 * MB as u64,
            },
        };
        Found {
            drives: ('X'..='Z').zip(dirs).map(analyze).collect(),
            failed: vec![],
            all,
        }
    }

    fn file(dir: &tempfile::TempDir, path: &str, size: usize) -> PathBuf {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![1; size]).unwrap();
        path
    }

    #[test]
    fn rows_lead_into_folders_and_to_files() {
        let dir = tempfile::tempdir().unwrap();
        let film = file(&dir, r"videos\film.mp4", 3 * MB);
        file(&dir, "notiz.txt", 9000);
        let found = found(&[&dir], false);
        assert_eq!(found.start(), Place::Folder(0, Tree::ROOT));
        let (view, targets) = place_view(&found, found.start());
        assert!(!view.nested && !view.overview);
        assert_eq!((view.drive.as_str(), view.rows.row_count()), ("X:\\", 2));
        assert_eq!(view.tiles.row_count(), 2);
        let small = view.rows.row_data(1).unwrap();
        assert_eq!(small.name, "Kleinere Dateien");
        assert!(small.action.is_empty() && targets[1] == Target::Nothing);
        let Target::Place(videos) = targets[0] else {
            panic!("no folder");
        };
        assert_eq!(found.parent(videos), found.start());
        assert_eq!(found.path(&targets[0]).unwrap(), dir.path().join("videos"));
        let (view, targets) = place_view(&found, videos);
        assert!(view.nested);
        assert_eq!(view.rows.row_data(0).unwrap().size, "3,0 MB");
        assert_eq!(targets[0], Target::File(film.clone()));
        let find = |file_type, age, size| {
            let choice = DiskFilter {
                file_type,
                age,
                size,
            };
            files_view(&found, choice)
        };
        let (view, targets) = find(1, 0, 0);
        assert_eq!((view.rows.row_count(), view.filter.file_type), (1, 1));
        let row = view.rows.row_data(0).unwrap();
        assert!(row.detail.starts_with("Geändert ") && row.detail.ends_with("videos"));
        assert_eq!(targets, [Target::File(film)]);
        for (file_type, age, size) in [(2, 0, 0), (0, 1, 0), (0, 0, 1)] {
            let (view, targets) = find(file_type, age, size);
            assert!(view.rows.row_count() == 0 && targets.is_empty());
            assert_eq!(view.summary, "0 Dateien.");
        }
    }

    #[test]
    fn a_shortened_list_and_the_meaning_of_age_are_explained() {
        assert!(!files_summary(3, 3, false).contains("Die Liste"));
        assert!(!files_summary(3, 3, false).contains("unbenutzt"));
        let text = files_summary(1200, 500, true);
        assert!(text.starts_with("1.200 Dateien. Die Liste zeigt die 500 größten."));
        assert!(text.contains("unbenutzt"));
    }

    #[test]
    fn unknown_sizes_are_never_shown_as_zero() {
        let mut denied = part(Kind::Folder(Tree::ROOT), "geheim", 0);
        denied.gap = Some(Gap::AccessDenied);
        let row = part_row(&denied, 100);
        assert_eq!((row.size.as_str(), row.action.as_str()), ("–", ""));
        assert_eq!(row.detail, "Kein Zugriff, Größe unbekannt");
        let dir = tempfile::tempdir().unwrap();
        let found = found(&[&dir], false);
        assert!(tiles(&found, &[Block::new(0, &denied)], 100, &mut vec![]).is_empty());
    }

    #[test]
    fn a_noticeable_difference_to_windows_is_explained() {
        assert!(!drive_summary(5, 995, 1000).contains("übrigen"));
        assert!(!drive_summary(5, 2000, 1000).contains("übrigen"));
        let gb = 1024 * 1024 * 1024;
        assert!(drive_summary(5, 80 * gb, 100 * gb).contains("Die übrigen 20,0 GB"));
        assert!(folder_summary(1, 2).contains("2 Ordner waren nicht lesbar"));
    }

    #[test]
    fn many_parts_end_in_one_tile_for_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let found = found(&[&dir], false);
        let block = |_| Block::new(0, &part(Kind::File, "f", 10));
        let blocks: Vec<_> = (0..50).map(block).collect();
        let tiles = tiles(&found, &blocks, 500, &mut vec![]);
        assert_eq!(tiles.len(), MAX_TILES);
        let last = tiles.last().unwrap();
        assert_eq!((last.row, last.size.as_str()), (-1, "310 Byte"));
        assert_eq!(last.info, "Alles Übrige · 310 Byte · 62 %");
        assert_eq!(tiles[3].row, 3);
    }

    #[test]
    fn a_large_folder_shows_its_content_and_every_tile_leads_to_its_own_target() {
        let dir = tempfile::tempdir().unwrap();
        file(&dir, r"a\deep\x.bin", 4 * MB);
        let near = file(&dir, r"a\near.bin", 2 * MB);
        file(&dir, r"a\note.txt", 9000);
        file(&dir, "b.bin", MB);
        let found = found(&[&dir], false);
        let (view, targets) = place_view(&found, found.start());
        let outer = view.tiles.row_data(0).unwrap();
        assert_eq!((outer.name.as_str(), outer.row), ("a", 0));
        let inner: Vec<_> = outer.inner.iter().collect();
        let names: Vec<_> = inner.iter().map(|tile| tile.name.as_str()).collect();
        assert_eq!(names, ["deep", "near.bin", "Kleinere Dateien"]);
        let target = |row: i32| &targets[usize::try_from(row).unwrap()];
        let deep = found.path(target(inner[0].row)).unwrap();
        assert_eq!(deep, dir.path().join("a").join("deep"));
        assert_eq!(*target(inner[1].row), Target::File(near));
        assert_eq!(inner[2].row, -1);
        assert!(inner[0].row >= view.rows.row_count() as i32);
        // A file has nothing inside.
        assert_eq!(view.tiles.row_data(1).unwrap().inner.row_count(), 0);
    }

    #[test]
    fn a_folder_with_only_one_other_folder_shows_what_is_in_there() {
        let dir = tempfile::tempdir().unwrap();
        file(&dir, r"Users\eva\Videos\x.mp4", 3 * MB);
        file(&dir, r"Users\eva\Music\x.mp3", 2 * MB);
        file(&dir, r"Users\Public\note.txt", 5000);
        let found = found(&[&dir], false);
        let (view, targets) = place_view(&found, found.start());
        let users = view.tiles.row_data(0).unwrap();
        assert_eq!(users.name, "Users › eva");
        let names: Vec<_> = users.inner.iter().map(|tile| tile.name).collect();
        assert_eq!(names, ["Videos", "Music"]);
        // The tile itself still opens the same as its row.
        let path = found.path(&targets[users.row as usize]).unwrap();
        assert_eq!(path, dir.path().join("Users"));
        assert_eq!(view.rows.row_data(0).unwrap().name, "Users");
    }

    #[test]
    fn several_drives_are_one_result() {
        let (small, large) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let first = file(&small, "one.zip", 2 * MB);
        let second = file(&large, r"d\two.zip", 5 * MB);
        let mut found = found(&[&small, &large], true);
        let (view, targets) = place_view(&found, found.start());
        assert!(view.overview && !view.nested && view.drive.is_empty());
        let names: Vec<_> = view.rows.iter().map(|row| row.name).collect();
        assert_eq!(names, ["Y:", "X:"]);
        let Target::Place(place) = targets[0] else {
            panic!("no drive");
        };
        assert_eq!(place, Place::Folder(1, Tree::ROOT));
        assert!(place_view(&found, place).0.nested);
        assert_eq!(found.parent(place), Place::Drives);

        let (view, targets) = files_view(&found, DiskFilter::default());
        assert_eq!(view.path, "Dateien auf X:, Y:");
        assert!(view.summary.starts_with("2 Dateien."));
        assert_eq!(targets, [Target::File(second), Target::File(first)]);

        found.failed.push("E:\\".into());
        let summary = place_view(&found, Place::Drives).0.summary;
        assert!(summary.contains("E: konnte nicht gelesen werden"));
    }

    #[test]
    fn small_shares_are_not_shown_as_nothing() {
        assert_eq!(percent(1, 3), "33 %");
        assert_eq!(percent(1, 1000), "unter 1 %");
    }
}
