//! The page "Duplikate".
//!
//! Nothing is preselected. The rows on screen hold the selection, the plan is made from exactly
//! these rows when the confirmation opens, and only that plan is executed.

use super::{
    disk::{files_text, model, show_in_explorer},
    scan::is_cleaning,
};
use crate::{
    jobs,
    ui::{AppState, AppWindow, AreaRow, DuplicateRow, DuplicateState, DuplicateView, FolderRow},
};
use besen_core::lang::t;
use besen_core::tr;
use besen_core::{
    duplicates::{self, ConfirmedRemoval, Copy, Found, Group, Progress, RemovalPlan, Report},
    format,
    fsops::{is_same, protect::Protection, walk::SkipReason},
    win::{self, shell::Owner},
};
use slint::{ComponentHandle, Model};
use std::{
    cell::RefCell,
    collections::BTreeSet,
    error::Error,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

/// Nobody goes through more, and the largest come first.
const MAX_GROUPS: usize = 500;
/// The confirmation and the report name this many files.
const MAX_NAMES: usize = 20;

type Groups = Arc<Mutex<Arc<[Group]>>>;
type JobResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

struct Data {
    progress: Arc<Progress>,
    /// Filled by the job when a search ends.
    groups: Groups,
    /// Waits for the answer of the user.
    pending: Option<RemovalPlan>,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            progress: Arc::default(),
            groups: Arc::new(Mutex::new(Arc::from([]))),
            pending: None,
        }
    }
}

impl Data {
    fn groups(&self) -> Arc<[Group]> {
        self.groups
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

struct Controller {
    ui: slint::Weak<AppWindow>,
    data: RefCell<Data>,
}

pub fn connect(ui: &AppWindow) {
    let controller = Rc::new(Controller {
        ui: ui.as_weak(),
        data: RefCell::default(),
    });
    let state = ui.global::<AppState>();
    let c = controller.clone();
    state.on_prepare_duplicates(move || c.with_ui(prepare));
    let c = controller.clone();
    state.on_toggle_duplicate_folder(move |i| c.with_ui(|ui| toggle_folder(ui, i)));
    let c = controller.clone();
    state.on_add_duplicate_folder(move || c.with_ui(add_folder));
    let c = controller.clone();
    state.on_find_duplicates(move || c.with_ui(|ui| c.search(ui)));
    let c = controller.clone();
    state.on_cancel_duplicates(move || c.data.borrow().progress.control.cancel());
    let c = controller.clone();
    state.on_poll_duplicates(move || c.with_ui(|ui| c.poll(ui)));
    let c = controller.clone();
    state.on_close_duplicates(move || {
        c.with_ui(|ui| {
            *c.data.borrow_mut() = Data::default();
            set_view(ui, DuplicateView::default());
        });
    });
    let c = controller.clone();
    state.on_toggle_duplicate(move |row| c.with_ui(|ui| c.toggle(ui, row)));
    let c = controller.clone();
    state.on_show_duplicate(move |row| {
        c.with_ui(|ui| {
            let groups = c.data.borrow().groups();
            if let Some((group, copy)) = position(&groups, row) {
                show_in_explorer(ui, groups[group].copies[copy].path());
            }
        });
    });
    let c = controller.clone();
    state.on_move_duplicate(move |from, by| neighbor(&c.data.borrow().groups(), from, by));
    let c = controller.clone();
    state.on_request_duplicates(move || c.with_ui(|ui| c.request(ui)));
    let c = controller.clone();
    state.on_back_to_duplicates(move || {
        c.with_ui(|ui| {
            c.data.borrow_mut().pending = None;
            let mut current = view(ui);
            if current.state == DuplicateState::Confirming {
                current.state = DuplicateState::Done;
                set_view(ui, current);
            }
        });
    });
    state.on_confirm_duplicates(move || controller.with_ui(|ui| controller.confirm(ui)));
}

impl Controller {
    fn with_ui(&self, action: impl FnOnce(&AppWindow)) {
        if let Some(ui) = self.ui.upgrade() {
            action(&ui);
        }
    }

    fn search(&self, ui: &AppWindow) {
        let busy = [DuplicateState::Searching, DuplicateState::Removing];
        let folders: Vec<PathBuf> = ui
            .global::<AppState>()
            .get_duplicate_folders()
            .iter()
            .filter(|folder| folder.checked)
            .map(|folder| folder.path.as_str().into())
            .collect();
        if busy.contains(&view(ui).state) || folders.is_empty() {
            return;
        }
        *self.data.borrow_mut() = Data::default();
        let (progress, groups) = {
            let data = self.data.borrow();
            (data.progress.clone(), data.groups.clone())
        };
        ui.global::<AppState>().set_notice("".into());
        set_view(
            ui,
            working(DuplicateState::Searching, &search_text(&progress)),
        );
        let started = jobs::spawn(
            "duplicates",
            ui.as_weak(),
            move || find(&folders, &progress),
            move |ui, result| {
                let next = match result {
                    Ok(Ok(Some(found))) => {
                        let (next, shown) = result_view(found);
                        *groups.lock().unwrap_or_else(PoisonError::into_inner) = shown;
                        next
                    }
                    // Cancelled. An incomplete result would look like a complete one.
                    Ok(Ok(None)) => DuplicateView::default(),
                    Ok(Err(error)) => {
                        tracing::error!(%error, "search for duplicates failed");
                        failed()
                    }
                    Err(jobs::Crashed) => failed(),
                };
                set_view(&ui, next);
            },
        );
        report_start(ui, started);
    }

    fn poll(&self, ui: &AppWindow) {
        let mut current = view(ui);
        let progress = &self.data.borrow().progress;
        current.progress = match current.state {
            DuplicateState::Searching => search_text(progress),
            DuplicateState::Removing if ui.global::<AppState>().get_closing() => t(
                "Die aktuelle Datei wird noch fertig verschoben, danach schließt sich das Fenster.",
                "The current file is still being moved, then the window closes.",
            )
            .into(),
            DuplicateState::Removing => removing_text(progress.control.files()),
            _ => return,
        }
        .into();
        set_view(ui, current);
    }

    fn toggle(&self, ui: &AppWindow, row: i32) {
        let groups = self.data.borrow().groups();
        let mut current = view(ui);
        let (Some((group, _)), Ok(index)) = (position(&groups, row), usize::try_from(row)) else {
            return;
        };
        let Some(mut entry) = current.rows.row_data(index) else {
            return;
        };
        if current.state != DuplicateState::Done {
            return;
        }
        let selected = selection(&groups, &current)[group].len();
        if !entry.checked && selected + 1 == groups[group].copies.len() {
            current.hint = t(
                "Eine Kopie bleibt immer erhalten. Nimm zuerst bei einer anderen den Haken weg.",
                "One copy always stays. Clear the check mark of another one first.",
            )
            .into();
            set_view(ui, current);
            return;
        }
        entry.checked = !entry.checked;
        current.rows.set_row_data(index, entry);
        current.hint = "".into();
        let plan = self.plan(&current);
        let files = plan.copies().len() as u64;
        current.any_selected = files > 0;
        current.selected = selected_text(files, plan.bytes()).into();
        set_view(ui, current);
    }

    /// The plan for what is selected on screen right now.
    fn plan(&self, current: &DuplicateView) -> RemovalPlan {
        let groups = self.data.borrow().groups();
        let selection = selection(&groups, current);
        RemovalPlan::new(groups, selection)
    }

    fn request(&self, ui: &AppWindow) {
        let mut current = view(ui);
        let plan = self.plan(&current);
        let copies = plan.copies();
        if current.state != DuplicateState::Done || copies.is_empty() {
            return;
        }
        let files = copies.len() as u64;
        current.question = tr!(
            "{}, {}. Von jeder Datei bleibt mindestens eine Kopie, wo sie ist.",
            "{}, {}. At least one copy of every file stays where it is.",
            files_text(files),
            format::bytes(plan.bytes())
        )
        .into();
        current.files = model(names(
            copies.iter().map(|copy| copy_row(copy)),
            copies.len(),
        ));
        current.hint = "".into();
        current.state = DuplicateState::Confirming;
        self.data.borrow_mut().pending = Some(plan);
        set_view(ui, current);
    }

    fn confirm(&self, ui: &AppWindow) {
        let Some(plan) = self.data.borrow_mut().pending.take() else {
            return;
        };
        if is_cleaning(ui) {
            // The recycle bin might be emptied at this very moment.
            let mut current = view(ui);
            current.state = DuplicateState::Done;
            current.hint = t(
                "Gerade läuft eine Reinigung. Versuche es noch einmal, sobald sie fertig ist.",
                "A cleanup is running. Try again once it is finished.",
            )
            .into();
            set_view(ui, current);
            return;
        }
        let plan = plan.confirm();
        let progress = Arc::new(Progress::default());
        self.data.borrow_mut().progress = progress.clone();
        set_view(ui, working(DuplicateState::Removing, &removing_text(0)));
        let started = jobs::spawn(
            "recycle",
            ui.as_weak(),
            move || remove(plan, &progress),
            |ui, result| {
                let next = match result {
                    Ok(Ok(report)) => report_view(&report),
                    Ok(Err(error)) => {
                        tracing::error!(%error, "duplicates could not be moved");
                        failed()
                    }
                    Err(jobs::Crashed) => failed(),
                };
                if next.state == DuplicateState::Failed || next.files.row_count() > 0 {
                    // The user should see what went wrong before the window closes.
                    ui.global::<AppState>().set_closing(false);
                }
                set_view(&ui, next);
                if ui.global::<AppState>().get_closing()
                    && !is_cleaning(&ui)
                    && let Err(error) = ui.hide()
                {
                    tracing::error!(%error, "window could not be closed");
                }
            },
        );
        report_start(ui, started);
    }
}

fn find(folders: &[PathBuf], progress: &Progress) -> JobResult<Option<Found>> {
    let protection = Protection::for_personal_files(&crate::known_folders()?);
    let start = std::time::Instant::now();
    let found = duplicates::find(folders, &protection, progress);
    if let Some(found) = &found {
        let (files, groups) = (progress.control.files(), found.groups.len());
        let seconds = start.elapsed().as_secs_f32();
        tracing::info!(seconds, files, groups, "searched for duplicates");
    }
    Ok(found)
}

fn remove(plan: ConfirmedRemoval, progress: &Progress) -> JobResult<Report> {
    let protection = Protection::for_personal_files(&crate::known_folders()?);
    Ok(duplicates::execute(plan, &protection, &progress.control))
}

fn view(ui: &AppWindow) -> DuplicateView {
    ui.global::<AppState>().get_duplicates()
}

fn set_view(ui: &AppWindow, view: DuplicateView) {
    ui.global::<AppState>().set_duplicates(view);
}

fn working(state: DuplicateState, progress: &str) -> DuplicateView {
    DuplicateView {
        state,
        progress: progress.into(),
        ..Default::default()
    }
}

fn failed() -> DuplicateView {
    working(DuplicateState::Failed, "")
}

fn report_start(ui: &AppWindow, started: std::io::Result<()>) {
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
        set_view(ui, failed());
    }
}

/// Offers the personal folders of the user, all of them chosen.
fn prepare(ui: &AppWindow) {
    if ui.global::<AppState>().get_duplicate_folders().row_count() > 0 {
        return;
    }
    let started = jobs::spawn(
        "folders",
        ui.as_weak(),
        crate::known_folders,
        |ui, result| match result {
            Ok(Ok(folders)) => {
                let mut rows: Vec<FolderRow> = vec![];
                for path in folders.personal {
                    if !rows
                        .iter()
                        .any(|row| is_same(Path::new(row.path.as_str()), &path))
                    {
                        rows.push(folder_row(&path));
                    }
                }
                set_folders(&ui, rows);
            }
            Ok(Err(error)) => tracing::error!(%error, "personal folders unknown"),
            Err(jobs::Crashed) => {}
        },
    );
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
    }
}

fn set_folders(ui: &AppWindow, rows: Vec<FolderRow>) {
    let state = ui.global::<AppState>();
    state.set_duplicate_folders_chosen(rows.iter().any(|row| row.checked));
    state.set_duplicate_folders(model(rows));
}

fn toggle_folder(ui: &AppWindow, index: i32) {
    let state = ui.global::<AppState>();
    let folders = state.get_duplicate_folders();
    let Ok(index) = usize::try_from(index) else {
        return;
    };
    if let Some(mut row) = folders.row_data(index) {
        row.checked = !row.checked;
        folders.set_row_data(index, row);
    }
    state.set_duplicate_folders_chosen(folders.iter().any(|row| row.checked));
}

fn add_folder(ui: &AppWindow) {
    let owner = Owner::active();
    let started = jobs::spawn(
        "pick-folder",
        ui.as_weak(),
        move || {
            let title = t(
                "Ordner für die Duplikatsuche wählen",
                "Choose a folder to search for duplicates",
            );
            let Some(path) = win::shell::pick_folder(owner, title)? else {
                return Ok(None);
            };
            let protection = Protection::for_personal_files(&crate::known_folders()?);
            Ok::<_, besen_core::Error>(Some((protection.allows_root(&path), path)))
        },
        |ui, result| {
            let state = ui.global::<AppState>();
            let problem = match result {
                Ok(Ok(None)) => return,
                Ok(Ok(Some((true, path)))) if path.to_str().is_some() => {
                    let mut rows: Vec<_> = state.get_duplicate_folders().iter().collect();
                    let known = rows
                        .iter_mut()
                        .find(|row| is_same(Path::new(row.path.as_str()), &path));
                    match known {
                        Some(row) => row.checked = true,
                        None => rows.push(folder_row(&path)),
                    }
                    set_folders(&ui, rows);
                    ""
                }
                Ok(Ok(Some(_))) => t(
                    "Dieser Ordner gehört zu Windows oder zu Programmen und wird nicht durchsucht.",
                    "This folder belongs to Windows or to programs and is not searched.",
                ),
                Ok(Err(error)) => {
                    tracing::warn!(%error, "folder could not be chosen");
                    t(
                        "Der Ordner konnte nicht ausgewählt werden.",
                        "The folder could not be selected.",
                    )
                }
                Err(jobs::Crashed) => t(
                    "Der Ordner konnte nicht ausgewählt werden.",
                    "The folder could not be selected.",
                ),
            };
            state.set_notice(problem.into());
        },
    );
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
    }
}

fn folder_row(path: &Path) -> FolderRow {
    let full = path.to_string_lossy();
    let name = path.file_name().map(|name| name.to_string_lossy());
    let name = match name.as_deref() {
        // Explorer translates these names, the file system does not.
        Some("Documents") => t("Dokumente", "Documents"),
        Some("Pictures") => t("Bilder", "Pictures"),
        Some("Music") => t("Musik", "Music"),
        Some(name) => name,
        None => &full,
    };
    FolderRow {
        name: name.into(),
        path: full.as_ref().into(),
        checked: true,
    }
}

/// Group and copy that a row stands for. `None` for headings.
fn position(groups: &[Group], row: i32) -> Option<(usize, usize)> {
    let mut row = usize::try_from(row).ok()?;
    for (i, group) in groups.iter().enumerate() {
        let length = group.copies.len() + 1;
        if row < length {
            return row.checked_sub(1).map(|copy| (i, copy));
        }
        row -= length;
    }
    None
}

fn neighbor(groups: &[Group], from: i32, by: i32) -> i32 {
    let rows: usize = groups.iter().map(|group| group.copies.len() + 1).sum();
    let last = i32::try_from(rows).unwrap_or(i32::MAX) - 1;
    let target = from.saturating_add(by).clamp(1, last.max(1));
    if position(groups, target).is_some() {
        target
    } else {
        // A heading. The rows on both sides of it are files, except above the first one.
        target + if by < 0 && target > 1 { -1 } else { 1 }
    }
}

/// The checked copies of each group.
fn selection(groups: &[Group], current: &DuplicateView) -> Vec<BTreeSet<usize>> {
    let mut rows = current.rows.iter();
    groups
        .iter()
        .map(|group| {
            rows.next();
            let copies = rows.by_ref().take(group.copies.len());
            let checked = copies.enumerate().filter(|(_, row)| row.checked);
            checked.map(|(i, _)| i).collect()
        })
        .collect()
}

fn search_text(progress: &Progress) -> String {
    let files = files_text(progress.control.files());
    match progress.compared() {
        (_, 0) => tr!(
            "Ordner werden gelesen, bisher {files}.",
            "Reading folders, {files} so far."
        ),
        (read, total) => tr!(
            "Gleich große Dateien werden verglichen: {} von {}.",
            "Comparing files of equal size: {} of {}.",
            format::bytes(read),
            format::bytes(total)
        ),
    }
}

fn removing_text(files: u64) -> String {
    tr!(
        "Dateien werden in den Papierkorb verschoben, bisher {}.",
        "Moving files to the recycle bin, {} so far.",
        files_text(files)
    )
}

fn selected_text(files: u64, bytes: u64) -> String {
    match files {
        0 => t("Nichts ausgewählt", "Nothing selected").into(),
        n => tr!(
            "{}, {} ausgewählt",
            "{}, {} selected",
            files_text(n),
            format::bytes(bytes)
        ),
    }
}

fn result_view(found: Found) -> (DuplicateView, Arc<[Group]>) {
    let redundant = found.groups.iter().map(Group::redundant).sum();
    let count = found.groups.len();
    let total = if count == 0 {
        t("Keine Duplikate gefunden", "No duplicates found").into()
    } else {
        tr!(
            "{} liegen mehrfach vor",
            "{} are stored more than once",
            format::bytes(redundant)
        )
    };
    let mut summary = vec![];
    if count > 0 {
        summary.push(t("Setze den Haken bei Kopien, die weg können. Prüfe vorher den Ordner: Manche Kopien sind Absicht, etwa Sicherungen.", "Check the copies you do not need. Look at the folder first: some copies are intentional, such as backups.").to_owned());
    }
    if count > MAX_GROUPS {
        summary.push(tr!(
            "Gezeigt werden die {MAX_GROUPS} größten von {} Gruppen.",
            "Showing the {MAX_GROUPS} largest of {} groups.",
            format::number(count as u64)
        ));
    }
    if !found.refused.is_empty() {
        let folders: Vec<_> = found.refused.iter().map(|p| p.to_string_lossy()).collect();
        summary.push(tr!(
            "Nicht durchsucht: {}.",
            "Not searched: {}.",
            folders.join(", ")
        ));
    }
    if !found.leftovers.is_empty() {
        let list: Vec<_> = found
            .leftovers
            .iter()
            .take(3)
            .map(|p| p.to_string_lossy())
            .collect();
        summary.push(tr!("{} mit der Endung .besen-sicherung stammen von einem unterbrochenen Vorgang: {}. Ohne diese Endung im Namen sind sie wieder normale Dateien.", "{} ending in .besen-sicherung come from an interrupted operation: {}. Remove this ending from the name and they are normal files again.",
            files_text(found.leftovers.len() as u64),
            list.join(", ")
        ));
    }
    if let Some(cloud) = found.skipped.get(&SkipReason::CloudFile) {
        summary.push(tr!(
            "{} nur in der Cloud, nicht verglichen.",
            "{} only in the cloud, not compared.",
            files_text(*cloud)
        ));
    }
    let others = |(reason, _): &(&SkipReason, &u64)| **reason != SkipReason::CloudFile;
    let skipped: u64 = found.skipped.iter().filter(others).map(|(_, n)| n).sum();
    if skipped > 0 {
        summary.push(tr!(
            "Übersprungen, weil verknüpft, geschützt oder nicht lesbar: {}.",
            "Skipped because linked, protected or unreadable: {}.",
            format::number(skipped)
        ));
    }
    let mut groups = found.groups;
    groups.truncate(MAX_GROUPS);
    let view = DuplicateView {
        state: DuplicateState::Done,
        total: total.into(),
        summary: summary.join(" ").into(),
        rows: model(groups.iter().flat_map(group_rows).collect()),
        selected: if count == 0 {
            "".into()
        } else {
            selected_text(0, 0).into()
        },
        ..Default::default()
    };
    (view, groups.into())
}

fn group_rows(group: &Group) -> Vec<DuplicateRow> {
    let heading = DuplicateRow {
        heading: true,
        name: tr!(
            "{} gleiche Dateien",
            "{} identical files",
            group.copies.len()
        )
        .into(),
        detail: tr!("je {}", "{} each", format::bytes(group.size)).into(),
        checked: false,
    };
    let copies = group.copies.iter().map(|copy| {
        let path = copy.path();
        let folder = path.parent().unwrap_or(Path::new("")).to_string_lossy();
        DuplicateRow {
            heading: false,
            name: path_row(&path).name,
            detail: with_date(copy, &shortened(&folder)).into(),
            checked: false,
        }
    });
    [heading].into_iter().chain(copies).collect()
}

fn copy_row(copy: &Copy) -> AreaRow {
    let mut row = path_row(&copy.path());
    row.note = with_date(copy, &row.note).into();
    row
}

fn with_date(copy: &Copy, folder: &str) -> String {
    match win::sysinfo::local_date(copy.modified()) {
        Some(date) => tr!("{folder} · geändert {date}", "{folder} · changed {date}"),
        None => folder.to_owned(),
    }
}

/// Leaves out the middle of a long path. The end tells the copies apart.
fn shortened(path: &str) -> String {
    const LONGEST: usize = 64;
    let excess = path.chars().count().saturating_sub(LONGEST);
    let mut parts = path.split('\\');
    let (Some(drive), true) = (parts.next(), excess > 0) else {
        return path.to_owned();
    };
    let rest: Vec<_> = parts.collect();
    let mut dropped = 0;
    let mut first = 0;
    while first + 1 < rest.len() && dropped < excess {
        dropped += rest[first].chars().count() + 1;
        first += 1;
    }
    format!("{drive}\\…\\{}", rest[first..].join("\\"))
}

fn path_row(path: &Path) -> AreaRow {
    let text = |part: Option<&std::ffi::OsStr>| {
        part.map(|part| part.to_string_lossy().as_ref().into())
            .unwrap_or_default()
    };
    AreaRow {
        name: text(path.file_name()),
        amount: "".into(),
        note: text(path.parent().map(Path::as_os_str)),
    }
}

/// The first rows and a line that says how many more there are.
fn names(rows: impl Iterator<Item = AreaRow>, count: usize) -> Vec<AreaRow> {
    let mut rows: Vec<_> = rows.take(MAX_NAMES).collect();
    if count > MAX_NAMES {
        let more = files_text((count - MAX_NAMES) as u64);
        rows.push(AreaRow {
            name: tr!("und {more} mehr", "and {more} more").into(),
            ..Default::default()
        });
    }
    rows
}

fn report_view(report: &Report) -> DuplicateView {
    let mut summary = vec![];
    if report.files > 0 {
        summary.push(tr!(
            "{} werden frei, sobald du den Papierkorb leerst.",
            "{} will be freed once you empty the recycle bin.",
            format::bytes(report.bytes)
        ));
    }
    if report.cancelled {
        summary.push(
            t(
                "Abgebrochen, der Rest liegt noch an seinem Platz.",
                "Cancelled, the rest is still in its place.",
            )
            .into(),
        );
    }
    if report.bin_full {
        summary.push(t("Angehalten: Der Papierkorb ist voll, der Rest liegt noch an seinem Platz. Leere ihn, bevor du weitermachst.", "Stopped: the recycle bin is full, the rest is still in its place. Empty it before you continue.").into());
    }
    if !report.kept.is_empty() {
        summary.push(
            t(
                "Einige Dateien wurden nicht verschoben, siehe unten.",
                "Some files were not moved, see below.",
            )
            .into(),
        );
    }
    let kept = report.kept.iter().map(|(path, reason)| {
        let mut row = path_row(path);
        row.note = format!("{} · {}", reason_text(*reason), row.note).into();
        row
    });
    let leftovers = report.leftovers.iter().map(|path| {
        let mut row = path_row(path);
        row.note = tr!(
            "Sicherungskopie blieb zurück, bitte von Hand prüfen und löschen · {}",
            "A backup copy was left behind, please check and delete it by hand · {}",
            row.note
        )
        .into();
        row
    });
    DuplicateView {
        state: DuplicateState::Finished,
        total: match report.files {
            0 => t("Es wurde nichts verschoben", "Nothing was moved").into(),
            1 => t(
                "1 Datei liegt jetzt im Papierkorb",
                "1 file is now in the recycle bin",
            )
            .into(),
            n => tr!(
                "{} liegen jetzt im Papierkorb",
                "{} are now in the recycle bin",
                files_text(n)
            )
            .into(),
        },
        summary: summary.join(" ").into(),
        files: model(names(
            leftovers.chain(kept),
            report.leftovers.len() + report.kept.len(),
        )),
        ..Default::default()
    }
}

fn reason_text(reason: SkipReason) -> &'static str {
    match reason {
        SkipReason::InUse => t(
            "Gerade in einem anderen Programm geöffnet",
            "Open in another program",
        ),
        SkipReason::Changed => t(
            "Seit der Suche verändert oder verschoben",
            "Changed or moved since the search",
        ),
        SkipReason::ReadOnly => t("Schreibgeschützt", "Read-only"),
        SkipReason::AccessDenied => t("Kein Zugriff", "No access"),
        SkipReason::NoRecycleBin => t(
            "Passt nicht in den Papierkorb, oder das Laufwerk (etwa ein USB-Stick) unterstützt ihn nicht sicher",
            "Does not fit into the recycle bin, or the drive (such as a USB stick) does not support it safely",
        ),
        SkipReason::LastCopy => t(
            "Die andere Kopie ist verändert, in Benutzung oder nicht mehr da",
            "The other copy has changed, is in use or is gone",
        ),
        SkipReason::Renamed => t(
            "Liegt am selben Ort, jetzt mit der Endung .besen-sicherung",
            "In the same place, now ending in .besen-sicherung",
        ),
        _ => t("Geschützt oder nicht lesbar", "Protected or unreadable"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn found(copies: &[usize]) -> (tempfile::TempDir, Found) {
        let dir = tempfile::tempdir().unwrap();
        for (i, &count) in copies.iter().enumerate() {
            for copy in 0..count {
                let content = vec![i as u8; (400 - 100 * i) * 1024];
                fs::write(dir.path().join(format!("{i}-{copy}.jpg")), content).unwrap();
            }
        }
        let folders = besen_core::paths::KnownFolders::below(&dir.path().join("drive"));
        let protection = Protection::for_personal_files(&folders);
        let folders = [dir.path().to_owned()];
        let found = duplicates::find(&folders, &protection, &Progress::default());
        (dir, found.unwrap())
    }

    #[test]
    fn rows_and_copies_belong_together() {
        let (_dir, found) = found(&[3, 2]);
        let (mut view, groups) = result_view(found);
        assert_eq!(view.rows.row_count(), 7);
        assert!(
            view.rows.iter().all(|row| !row.checked),
            "nothing preselected"
        );
        let expected = [
            None,
            Some((0, 0)),
            Some((0, 1)),
            Some((0, 2)),
            None,
            Some((1, 0)),
        ];
        for (row, expected) in (0..).zip(expected) {
            assert_eq!(position(&groups, row), expected);
            let heading = view.rows.row_data(row as usize).unwrap().heading;
            assert_eq!(heading, expected.is_none());
        }
        assert_eq!((position(&groups, 7), position(&groups, -1)), (None, None));
        for i in [2, 6] {
            let mut row = view.rows.row_data(i).unwrap();
            let (group, copy) = position(&groups, i as i32).unwrap();
            let name = groups[group].copies[copy].path();
            assert_eq!(row.name, name.file_name().unwrap().to_str().unwrap());
            row.checked = true;
            view.rows.set_row_data(i, row);
        }
        let selection = selection(&groups, &view);
        assert_eq!(selection, [BTreeSet::from([1]), BTreeSet::from([1])]);
        view.rows = Default::default();
    }

    #[test]
    fn long_paths_keep_their_end() {
        assert_eq!(shortened(r"C:\Users\Test\Bilder"), r"C:\Users\Test\Bilder");
        let long = format!(
            r"C:\{}\{}\Bilder\Urlaub 2024",
            "a".repeat(40),
            "ü".repeat(60)
        );
        assert_eq!(shortened(&long), r"C:\…\Bilder\Urlaub 2024");
        let last = format!(r"C:\x\{}", "b".repeat(90));
        assert_eq!(shortened(&last), format!(r"C:\…\{}", "b".repeat(90)));
        assert_eq!(shortened(""), "");
    }

    #[test]
    fn arrow_keys_skip_headings() {
        let (_dir, found) = found(&[2, 2]);
        let groups = found.groups;
        // Rows: heading, file, file, heading, file, file.
        assert_eq!(neighbor(&groups, 1, 1), 2);
        assert_eq!(neighbor(&groups, 2, 1), 4);
        assert_eq!(neighbor(&groups, 4, -1), 2);
        assert_eq!(neighbor(&groups, 1, -1), 1);
        assert_eq!(neighbor(&groups, 1, 100), 5);
        assert_eq!(neighbor(&groups, 5, -100), 1);
    }

    #[test]
    fn the_report_names_what_stayed() {
        let report = Report {
            files: 2,
            bytes: 2048,
            kept: vec![(r"C:\a\b.jpg".into(), SkipReason::NoRecycleBin); 25],
            ..Default::default()
        };
        let view = report_view(&report);
        assert_eq!(view.total, "2 Dateien liegen jetzt im Papierkorb");
        assert_eq!(view.files.row_count(), MAX_NAMES + 1);
        let row = view.files.row_data(0).unwrap();
        assert_eq!(row.name, "b.jpg");
        assert!(row.note.contains("Passt nicht in den Papierkorb"));
        assert_eq!(
            report_view(&Report::default()).total,
            "Es wurde nichts verschoben"
        );
    }

    #[test]
    fn no_duplicates_is_a_clear_result() {
        let (_dir, found) = found(&[1, 1]);
        let (view, groups) = result_view(found);
        assert_eq!(view.total, "Keine Duplikate gefunden");
        assert!(groups.is_empty() && view.selected.is_empty());
    }
}
