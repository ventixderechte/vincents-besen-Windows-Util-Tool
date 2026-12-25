//! The page "Speicheranalyse". It only reads.

use crate::{
    jobs,
    ui::{AppState, AppWindow, DiskRow, DiskState, DiskTile, DiskView},
};
use besen_core::lang::t;
use besen_core::tr;
use besen_core::{
    disk::{self, FolderId, Gap, Kind, Part, Tree, treemap::squarify},
    format,
    fsops::walk::ScanControl,
    win::{self, drives::Drive},
};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{
    cell::RefCell,
    error::Error,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

/// More rows help nobody and would slow down the list.
const MAX_ROWS: usize = 500;
const LARGEST_FILES: usize = 100;
/// More rectangles would be too small to read.
const MAX_TILES: usize = 20;
/// Width by height of the treemap in a window of the usual size. Others only stretch it.
const TILE_ASPECT: f64 = 4.4;

struct Analysis {
    tree: Tree,
    /// As reported by Windows before the analysis.
    drive: Drive,
}

#[derive(Default)]
struct Shown {
    control: Arc<ScanControl>,
    /// Filled by the job, read on the UI thread only.
    analysis: Arc<Mutex<Option<Arc<Analysis>>>>,
    /// `None` is the root.
    folder: Option<FolderId>,
    largest: bool,
    /// What a click on each row leads to.
    targets: Vec<Target>,
}

#[derive(Clone)]
enum Target {
    Nothing,
    Folder(FolderId),
    File(PathBuf),
}

impl Shown {
    fn analysis(&self) -> Option<Arc<Analysis>> {
        self.analysis
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

struct Controller {
    ui: slint::Weak<AppWindow>,
    shown: RefCell<Shown>,
}

pub fn connect(ui: &AppWindow) {
    let controller = Rc::new(Controller {
        ui: ui.as_weak(),
        shown: RefCell::default(),
    });
    let state = ui.global::<AppState>();
    let c = controller.clone();
    state.on_analyze_disk(move |root| c.with_ui(|ui| c.start(ui, root.into())));
    let c = controller.clone();
    state.on_cancel_disk(move || c.shown.borrow().control.cancel());
    let c = controller.clone();
    state.on_poll_disk(move || {
        c.with_ui(|ui| {
            let state = ui.global::<AppState>();
            let mut view = state.get_disk();
            if view.state == DiskState::Searching {
                view.progress = progress(&view.drive, c.shown.borrow().control.files()).into();
                state.set_disk(view);
            }
        });
    });
    let c = controller.clone();
    state.on_close_disk(move || {
        c.with_ui(|ui| {
            *c.shown.borrow_mut() = Shown::default();
            ui.global::<AppState>().set_disk(DiskView::default());
        });
    });
    let c = controller.clone();
    state.on_open_disk_row(move |row| c.with_ui(|ui| c.open(ui, row)));
    let c = controller.clone();
    state.on_leave_disk_folder(move || {
        c.with_ui(|ui| {
            {
                let mut shown = c.shown.borrow_mut();
                if let Some(analysis) = shown.analysis() {
                    shown.folder = shown.folder.and_then(|id| analysis.tree.parent(id));
                }
            }
            c.show(ui);
        });
    });
    let c = controller.clone();
    state.on_show_largest_files(move |largest| {
        c.with_ui(|ui| {
            c.shown.borrow_mut().largest = largest;
            c.show(ui);
        });
    });
    let c = controller.clone();
    state.on_disk_finished(move || c.with_ui(|ui| c.show(ui)));
    state.on_show_disk_folder(move || {
        controller.with_ui(|ui| {
            let shown = controller.shown.borrow();
            if let Some(analysis) = shown.analysis() {
                show_in_explorer(ui, analysis.tree.path(shown.folder.unwrap_or(Tree::ROOT)));
            }
        });
    });
}

impl Controller {
    fn with_ui(&self, action: impl FnOnce(&AppWindow)) {
        if let Some(ui) = self.ui.upgrade() {
            action(&ui);
        }
    }

    fn start(&self, ui: &AppWindow, root: String) {
        let state = ui.global::<AppState>();
        if state.get_disk().state == DiskState::Searching {
            return;
        }
        *self.shown.borrow_mut() = Shown::default();
        let (control, analysis) = {
            let shown = self.shown.borrow();
            (shown.control.clone(), shown.analysis.clone())
        };
        state.set_notice("".into());
        let view = |state| DiskView {
            state,
            drive: root.as_str().into(),
            progress: progress(&root, 0).into(),
            ..Default::default()
        };
        let failed = view(DiskState::Failed);
        state.set_disk(view(DiskState::Searching));
        let (job_root, job_control) = (root.clone(), control.clone());
        let started = jobs::spawn(
            "disk",
            ui.as_weak(),
            move || analyze(&job_root, &job_control),
            {
                let failed = root.clone();
                move |ui, result| {
                    let state = ui.global::<AppState>();
                    let next = match result {
                        Ok(Ok(Some(found))) => {
                            *analysis.lock().unwrap_or_else(PoisonError::into_inner) =
                                Some(Arc::new(found));
                            state.invoke_disk_finished();
                            return;
                        }
                        Ok(Ok(None)) => DiskView::default(),
                        Ok(Err(error)) => {
                            tracing::error!(%error, "disk analysis failed");
                            failed_view(&failed)
                        }
                        Err(jobs::Crashed) => failed_view(&failed),
                    };
                    state.set_disk(next);
                }
            },
        );
        if let Err(error) = started {
            tracing::error!(%error, "thread could not be started");
            state.set_disk(failed);
        }
    }

    fn open(&self, ui: &AppWindow, row: i32) {
        let target = {
            let shown = self.shown.borrow();
            let row = usize::try_from(row).ok();
            row.and_then(|row| shown.targets.get(row).cloned())
        };
        match target {
            Some(Target::Folder(id)) => {
                self.shown.borrow_mut().folder = Some(id);
                self.show(ui);
            }
            Some(Target::File(path)) => show_in_explorer(ui, path),
            Some(Target::Nothing) | None => {}
        }
    }

    fn show(&self, ui: &AppWindow) {
        let mut shown = self.shown.borrow_mut();
        let Some(analysis) = shown.analysis() else {
            return;
        };
        let folder = shown.folder.unwrap_or(Tree::ROOT);
        let (view, targets) = if shown.largest {
            largest_view(&analysis)
        } else {
            folder_view(&analysis, folder)
        };
        shown.targets = targets;
        let state = ui.global::<AppState>();
        state.set_notice("".into());
        state.set_disk(view);
    }
}

fn failed_view(root: &str) -> DiskView {
    DiskView {
        state: DiskState::Failed,
        drive: root.into(),
        ..Default::default()
    }
}

fn analyze(
    root: &str,
    control: &ScanControl,
) -> Result<Option<Analysis>, Box<dyn Error + Send + Sync>> {
    let drives = win::drives::list()?;
    let drive = drives.into_iter().find(|drive| drive.root == root);
    let drive = drive.ok_or("drive is gone")?;
    let start = std::time::Instant::now();
    let tree = disk::analyze(
        root.as_ref(),
        drive.file_system == "NTFS",
        disk::default_threads(),
        control,
    )?;
    if let Some(tree) = &tree {
        let total = tree.total(Tree::ROOT);
        let (seconds, unread) = (start.elapsed().as_secs_f32(), tree.unread(Tree::ROOT));
        tracing::info!(seconds, total.files, total.bytes, unread, "disk analyzed");
    }
    Ok(tree.map(|tree| Analysis { tree, drive }))
}

pub(super) fn show_in_explorer(ui: &AppWindow, path: PathBuf) {
    let failed = t(
        "Der Explorer konnte das nicht zeigen. Vielleicht wurde es inzwischen verschoben oder gelöscht.",
        "Explorer could not show this. It may have been moved or deleted meanwhile.",
    );
    let started = jobs::spawn(
        "show-in-explorer",
        ui.as_weak(),
        move || win::shell::show_in_explorer(&path),
        move |ui, result| {
            let problem = match result {
                Ok(Ok(())) => "",
                Ok(Err(error)) => {
                    tracing::warn!(%error, "explorer could not show the object");
                    failed
                }
                Err(jobs::Crashed) => failed,
            };
            ui.global::<AppState>().set_notice(problem.into());
        },
    );
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
    }
}

fn letter(root: &str) -> &str {
    root.trim_end_matches('\\')
}

fn progress(root: &str, files: u64) -> String {
    let drive = letter(root);
    let files = files_text(files);
    tr!(
        "Laufwerk {drive} wird gelesen, bisher {files}. Bei einer herkömmlichen Festplatte kann das mehrere Minuten dauern.",
        "Reading drive {drive}, {files} so far. On a conventional hard disk this can take several minutes."
    )
}

pub(super) fn files_text(files: u64) -> String {
    match files {
        1 => t("1 Datei", "1 file").into(),
        n => tr!("{} Dateien", "{} files", format::number(n)),
    }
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

pub(super) fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn folder_view(analysis: &Analysis, id: FolderId) -> (DiskView, Vec<Target>) {
    let tree = &analysis.tree;
    let parts = tree.parts(id, MAX_ROWS);
    let total = tree.total(id);
    let nested = id != Tree::ROOT;
    let targets = parts
        .iter()
        .map(|part| match part.kind {
            Kind::Folder(id) if part.gap.is_none() => Target::Folder(id),
            Kind::File => Target::File(tree.path(id).join(part.name)),
            _ => Target::Nothing,
        })
        .collect();
    let view = DiskView {
        state: DiskState::Done,
        drive: analysis.drive.root.as_str().into(),
        path: tree.path(id).to_string_lossy().as_ref().into(),
        total: format::bytes(total.bytes).into(),
        summary: if nested {
            folder_summary(total.files, tree.unread(id))
        } else {
            drive_summary(total.files, total.bytes, analysis.drive.used())
        }
        .into(),
        nested,
        tiles: model(tiles(&parts)),
        rows: model(parts.iter().map(|p| part_row(p, total.bytes)).collect()),
        ..Default::default()
    };
    (view, targets)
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

fn largest_view(analysis: &Analysis) -> (DiskView, Vec<Target>) {
    let tree = &analysis.tree;
    let files = tree.largest_files(LARGEST_FILES);
    let largest = files.first().map_or(0, |file| file.2);
    let sum = files.iter().map(|file| file.2).sum();
    let (rows, targets): (Vec<_>, Vec<_>) = files
        .into_iter()
        .map(|(folder, name, bytes)| {
            let folder = tree.path(folder);
            let row = DiskRow {
                name: name.to_string_lossy().as_ref().into(),
                detail: folder.to_string_lossy().as_ref().into(),
                size: format::bytes(bytes).into(),
                share: format::ratio(bytes, largest),
                folder: false,
                action: show().into(),
            };
            (row, Target::File(folder.join(name)))
        })
        .unzip();
    let view = DiskView {
        state: DiskState::Done,
        drive: analysis.drive.root.as_str().into(),
        path: tr!("Größte Dateien auf {}", "Largest files on {}", letter(&analysis.drive.root)).into(),
        total: format::bytes(sum).into(),
        summary: t("Groß heißt nicht überflüssig: Dateien in Windows- und Programmordnern werden gebraucht und dürfen nicht von Hand gelöscht werden.", "Large does not mean unnecessary: files in Windows and program folders are needed and must not be deleted by hand.").into(),
        largest: true,
        rows: model(rows),
        ..Default::default()
    };
    (view, targets)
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
        (None, _) if part.unread > 0 => format!("{files}, {}", unread_text(part.unread)),
        (None, _) => files,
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

/// The largest parts and one tile for the rest.
fn tiles(parts: &[Part<'_>]) -> Vec<DiskTile> {
    let count = if parts.len() > MAX_TILES {
        MAX_TILES - 1
    } else {
        parts.len()
    };
    let (large, rest) = parts.split_at(count);
    let mut values: Vec<_> = large.iter().map(|part| part.sum.bytes).collect();
    values.push(rest.iter().map(|part| part.sum.bytes).sum());
    let rest = (-1, t("Alles Übrige", "Everything else").to_owned(), false);
    let labels = (0i32..)
        .zip(large)
        .map(|(row, part)| {
            let folder = matches!(part.kind, Kind::Folder(_));
            let clickable = folder || part.kind == Kind::File;
            (if clickable { row } else { -1 }, part_name(part), folder)
        })
        .chain([rest]);
    let areas = squarify(&values, TILE_ASPECT);
    areas
        .into_iter()
        .zip(&values)
        .zip(labels)
        .filter(|((_, bytes), _)| **bytes > 0)
        .map(|((area, &bytes), (row, name, folder))| DiskTile {
            x: area.x as f32,
            y: area.y as f32,
            width: area.width as f32,
            height: area.height as f32,
            name: name.into(),
            size: format::bytes(bytes).into(),
            folder,
            row,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use besen_core::disk::Sum;
    use slint::Model;
    use std::{ffi::OsStr, fs};

    const MB: usize = 1024 * 1024;

    fn part(kind: Kind, name: &str, bytes: u64) -> Part<'_> {
        Part {
            kind,
            name: OsStr::new(name),
            sum: Sum { files: 1, bytes },
            gap: None,
            unread: 0,
        }
    }

    fn analysis(dir: &tempfile::TempDir) -> Analysis {
        let control = ScanControl::default();
        let tree = disk::analyze(dir.path(), true, 2, &control);
        Analysis {
            tree: tree.unwrap().unwrap(),
            drive: Drive {
                root: "X:\\".into(),
                label: String::new(),
                file_system: "NTFS".into(),
                total: 100 * MB as u64,
                free: 50 * MB as u64,
            },
        }
    }

    #[test]
    fn rows_lead_into_folders_and_to_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("videos")).unwrap();
        fs::write(dir.path().join("videos/film.mp4"), vec![1; 3 * MB]).unwrap();
        fs::write(dir.path().join("notiz.txt"), vec![1; 9000]).unwrap();
        let analysis = analysis(&dir);
        let (view, targets) = folder_view(&analysis, Tree::ROOT);
        assert!(!view.nested);
        assert_eq!(view.rows.row_count(), 2);
        assert_eq!(view.tiles.row_count(), 2);
        let small = view.rows.row_data(1).unwrap();
        assert_eq!(small.name, "Kleinere Dateien");
        assert!(small.action.is_empty() && matches!(targets[1], Target::Nothing));
        let Target::Folder(videos) = targets[0] else {
            panic!("no folder");
        };
        let (view, targets) = folder_view(&analysis, videos);
        assert!(view.nested);
        assert_eq!(view.rows.row_data(0).unwrap().size, "3,0 MB");
        let film = dir.path().join("videos").join("film.mp4");
        assert!(matches!(&targets[0], Target::File(path) if *path == film));
        let (view, targets) = largest_view(&analysis);
        assert_eq!(view.rows.row_count(), 1);
        assert!(matches!(&targets[0], Target::File(path) if *path == film));
    }

    #[test]
    fn unknown_sizes_are_never_shown_as_zero() {
        let mut denied = part(Kind::Folder(Tree::ROOT), "geheim", 0);
        denied.gap = Some(Gap::AccessDenied);
        let row = part_row(&denied, 100);
        assert_eq!((row.size.as_str(), row.action.as_str()), ("–", ""));
        assert_eq!(row.detail, "Kein Zugriff, Größe unbekannt");
        assert!(tiles(&[denied]).is_empty());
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
        let parts: Vec<_> = (0..50).map(|_| part(Kind::File, "f", 10)).collect();
        let tiles = tiles(&parts);
        assert_eq!(tiles.len(), MAX_TILES);
        let last = tiles.last().unwrap();
        assert_eq!((last.row, last.size.as_str()), (-1, "310 Byte"));
        assert_eq!(tiles[3].row, 3);
    }
}
