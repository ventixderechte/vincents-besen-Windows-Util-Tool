//! The page "Speicheranalyse". It only reads.

mod view;

use crate::{
    jobs,
    ui::{AppState, AppWindow, DiskFilter, DiskState, DiskView},
};
use besen_core::lang::t;
use besen_core::tr;
use besen_core::{
    disk::{self, Tree},
    format,
    fsops::walk::ScanControl,
    win,
};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{
    cell::RefCell,
    error::Error,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};
use view::{Analysis, Found, Place, Target, files_view, place_view};

/// The drive that is being read.
#[derive(Clone, Default)]
struct Step {
    root: String,
    number: usize,
    count: usize,
}

#[derive(Default)]
struct Shown {
    control: Arc<ScanControl>,
    step: Arc<Mutex<Step>>,
    /// Filled by the job, read on the UI thread only.
    found: Arc<Mutex<Option<Arc<Found>>>>,
    /// `None` is where the result starts.
    place: Option<Place>,
    finding: bool,
    choice: DiskFilter,
    /// What each row and then each inner tile stands for.
    targets: Vec<Target>,
}

impl Shown {
    fn found(&self) -> Option<Arc<Found>> {
        self.found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn progress(&self) -> String {
        let step = self.step.lock().unwrap_or_else(PoisonError::into_inner);
        progress(&step, self.control.files())
    }

    fn target(&self, row: i32) -> Option<Target> {
        let row = usize::try_from(row).ok()?;
        self.targets.get(row).cloned()
    }

    fn path(&self, row: i32) -> Option<PathBuf> {
        self.found()?.path(&self.target(row)?)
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
                view.progress = c.shown.borrow().progress().into();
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
                if let Some(found) = shown.found() {
                    shown.place = shown.place.map(|place| found.parent(place));
                }
            }
            c.show(ui);
        });
    });
    let c = controller.clone();
    state.on_find_files(move |finding| {
        c.with_ui(|ui| {
            c.shown.borrow_mut().finding = finding;
            c.show(ui);
        });
    });
    let c = controller.clone();
    state.on_filter_files(move |choice| {
        c.with_ui(|ui| {
            c.shown.borrow_mut().choice = choice;
            c.show(ui);
        });
    });
    let c = controller.clone();
    state.on_disk_finished(move || c.with_ui(|ui| c.show(ui)));
    let c = controller.clone();
    state.on_show_disk_folder(move || {
        c.with_ui(|ui| {
            let shown = c.shown.borrow();
            let Some(found) = shown.found() else {
                return;
            };
            let place = shown.place.unwrap_or_else(|| found.start());
            if let Some(path) = found.path(&Target::Place(place)) {
                show_in_explorer(ui, path);
            }
        });
    });
    let c = controller.clone();
    state.on_show_disk_item(move |row| {
        c.with_ui(|ui| {
            if let Some(path) = c.shown.borrow().path(row) {
                show_in_explorer(ui, path);
            }
        });
    });
    state.on_disk_item_path(move |row| {
        let path = controller.shown.borrow().path(row);
        path.map_or_else(Default::default, |path| {
            path.to_string_lossy().as_ref().into()
        })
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
        let (control, step, slot) = {
            let shown = self.shown.borrow();
            (
                shown.control.clone(),
                shown.step.clone(),
                shown.found.clone(),
            )
        };
        *step.lock().unwrap_or_else(PoisonError::into_inner) = Step {
            root: root.clone(),
            number: 1,
            count: 1,
        };
        state.set_notice("".into());
        let view = |state| DiskView {
            state,
            drive: root.as_str().into(),
            progress: self.shown.borrow().progress().into(),
            ..Default::default()
        };
        let failed = view(DiskState::Failed);
        state.set_disk(view(DiskState::Searching));
        let (job_root, job_control) = (root.clone(), control.clone());
        let started = jobs::spawn(
            "disk",
            ui.as_weak(),
            move || analyze(&job_root, &job_control, &step),
            {
                let failed = root.clone();
                move |ui, result| {
                    let state = ui.global::<AppState>();
                    let next = match result {
                        Ok(Ok(Some(found))) => {
                            *slot.lock().unwrap_or_else(PoisonError::into_inner) =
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
        let target = self.shown.borrow().target(row);
        match target {
            Some(Target::Place(place)) => {
                self.shown.borrow_mut().place = Some(place);
                self.show(ui);
            }
            Some(Target::File(path)) => show_in_explorer(ui, path),
            Some(Target::Nothing) | None => {}
        }
    }

    fn show(&self, ui: &AppWindow) {
        let mut shown = self.shown.borrow_mut();
        let Some(found) = shown.found() else {
            return;
        };
        let (view, targets) = if shown.finding {
            files_view(&found, shown.choice.clone())
        } else {
            place_view(&found, shown.place.unwrap_or_else(|| found.start()))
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

/// Reads one drive, or all of them if `root` is empty. One after the other: several at once would
/// keep the computer too busy, and two partitions of a hard disk would slow each other down.
fn analyze(
    root: &str,
    control: &ScanControl,
    step: &Mutex<Step>,
) -> Result<Option<Found>, Box<dyn Error + Send + Sync>> {
    let mut drives = win::drives::list()?;
    drives.retain(|drive| root.is_empty() || drive.root == root);
    let count = drives.len();
    let mut found = Found {
        drives: vec![],
        failed: vec![],
        all: root.is_empty(),
    };
    for (number, drive) in (1..).zip(drives) {
        *step.lock().unwrap_or_else(PoisonError::into_inner) = Step {
            root: drive.root.clone(),
            number,
            count,
        };
        let start = std::time::Instant::now();
        let threads = disk::default_threads();
        let ntfs = drive.file_system == "NTFS";
        match disk::analyze(drive.root.as_ref(), ntfs, threads, control) {
            Ok(Some(tree)) => {
                let total = tree.total(Tree::ROOT);
                let (seconds, unread) = (start.elapsed().as_secs_f32(), tree.unread(Tree::ROOT));
                tracing::info!(seconds, total.files, total.bytes, unread, "disk analyzed");
                found.drives.push(Analysis { tree, drive });
            }
            Ok(None) => return Ok(None),
            Err(error) => {
                tracing::error!(drive = drive.root, %error, "drive not analyzed");
                found.failed.push(drive.root);
            }
        }
    }
    if found.drives.is_empty() {
        return Err("no drive could be read".into());
    }
    Ok(Some(found))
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

fn progress(step: &Step, files: u64) -> String {
    let files = files_text(files);
    let Step {
        root,
        number,
        count,
    } = step;
    let hint = t(
        "Bei einer herkömmlichen Festplatte kann das mehrere Minuten dauern.",
        "On a conventional hard disk this can take several minutes.",
    );
    let drive = letter(root);
    if drive.is_empty() {
        return tr!("Laufwerke werden gelesen. {hint}", "Reading drives. {hint}");
    }
    if *count > 1 {
        return tr!(
            "Laufwerk {drive} wird gelesen ({number} von {count}), bisher {files}. {hint}",
            "Reading drive {drive} ({number} of {count}), {files} so far. {hint}"
        );
    }
    tr!(
        "Laufwerk {drive} wird gelesen, bisher {files}. {hint}",
        "Reading drive {drive}, {files} so far. {hint}"
    )
}

pub(super) fn files_text(files: u64) -> String {
    match files {
        1 => t("1 Datei", "1 file").into(),
        n => tr!("{} Dateien", "{} files", format::number(n)),
    }
}

pub(super) fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_progress_names_the_current_drive() {
        let step = |root: &str, number, count| Step {
            root: root.into(),
            number,
            count,
        };
        let text = progress(&step("D:\\", 2, 3), 1500);
        assert!(text.starts_with("Laufwerk D: wird gelesen (2 von 3), bisher 1.500 Dateien."));
        let text = progress(&step("C:\\", 1, 1), 1);
        assert!(text.starts_with("Laufwerk C: wird gelesen, bisher 1 Datei."));
        assert!(progress(&step("", 1, 1), 0).starts_with("Laufwerke werden gelesen."));
    }
}
