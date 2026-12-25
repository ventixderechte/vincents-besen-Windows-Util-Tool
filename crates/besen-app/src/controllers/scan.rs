//! Search, selection, confirmation and cleanup for the pages "Datenmüll" and "Browser".
//!
//! The rows shown on screen hold the selection. The plan is made from exactly these rows when the
//! confirmation opens, and only that plan is executed.

use super::rows;
use crate::{
    jobs,
    ui::{AppState, AppWindow, DuplicateState, ItemRow, Page, ScanState, ScanView},
};
use besen_core::lang::t;
use besen_core::tr;
use besen_core::{
    browser,
    clean::{
        self, AreaReport, CleanPlan, CleanReport, ConfirmedPlan, Group, Host, Status, WindowsHost,
    },
    elevation::{self, ElevationError, WorkerSession},
    format,
    fsops::{protect::Protection, walk::ScanControl},
    history::{self, Cleanup},
    rules::RuleSet,
    win,
};
use slint::{CloseRequestResponse, ComponentHandle, Model};
use std::{
    cell::RefCell,
    error::Error,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

struct Found {
    /// Without the missing ones, in the order of the rows.
    groups: Vec<Group>,
    /// Built on the worker thread, because there can be thousands of them.
    items: Vec<Vec<ItemRow>>,
    missing: Vec<String>,
    /// Whether the elevated worker may be used.
    admin_available: bool,
}

/// Result of the elevated search.
struct Elevated {
    /// All groups of the page, in the same order as before.
    groups: Vec<Group>,
    /// Position and rows of the groups that are new.
    found: Vec<(usize, Vec<ItemRow>)>,
    session: WorkerSession,
}

type SearchResult = Result<Found, Box<dyn Error + Send + Sync>>;
/// Filled by the job when a search ends.
type Groups = Arc<Mutex<Arc<[Group]>>>;
/// The elevated worker, while it waits for the decision of the user.
type Worker = Arc<Mutex<Option<WorkerSession>>>;

struct PageData {
    control: Arc<ScanControl>,
    groups: Groups,
    /// Waits for the answer of the user.
    pending: Option<CleanPlan>,
    worker: Worker,
    /// The running search is the elevated one.
    elevated: bool,
}

impl Default for PageData {
    fn default() -> Self {
        Self {
            control: Arc::default(),
            groups: Arc::new(Mutex::new(Arc::from([]))),
            pending: None,
            worker: Arc::default(),
            elevated: false,
        }
    }
}

struct Controller {
    ui: slint::Weak<AppWindow>,
    /// Locked while writing, because both pages may finish a cleanup at the same time.
    history: Arc<Mutex<PathBuf>>,
    junk: RefCell<PageData>,
    browsers: RefCell<PageData>,
}

pub fn connect(ui: &AppWindow, history: PathBuf) {
    show_last_cleanup(ui, &history);
    let controller = Rc::new(Controller {
        ui: ui.as_weak(),
        history: Arc::new(Mutex::new(history)),
        junk: RefCell::default(),
        browsers: RefCell::default(),
    });
    let state = ui.global::<AppState>();
    let c = controller.clone();
    state.on_start_scan(move |page| c.with_ui(|ui| c.start_scan(ui, page)));
    let c = controller.clone();
    state.on_cancel_scan(move |page| c.data(page).borrow().control.cancel());
    let c = controller.clone();
    state.on_start_admin_scan(move || c.with_ui(|ui| c.start_admin_scan(ui)));
    let c = controller.clone();
    state.on_poll_scan(move || c.with_ui(|ui| c.poll(ui)));
    let c = controller.clone();
    state.on_toggle_group(move |page, group| c.with_ui(|ui| c.toggle(ui, page, group, None)));
    let c = controller.clone();
    state.on_toggle_item(move |page, group, item| {
        c.with_ui(|ui| c.toggle(ui, page, group, Some(item)));
    });
    let c = controller.clone();
    state.on_request_clean(move |page| c.with_ui(|ui| c.request_clean(ui, page)));
    let c = controller.clone();
    state.on_cancel_clean(move |page| c.with_ui(|ui| c.cancel_clean(ui, page)));
    let c = controller.clone();
    state.on_selection_changed(move |page| {
        c.with_ui(|ui| {
            if view(ui, page).state == ScanState::Done {
                c.show_selection(ui, page);
            }
        });
    });
    let c = controller.clone();
    ui.window().on_close_requested(move || {
        let Some(ui) = c.ui.upgrade().filter(is_cleaning) else {
            return CloseRequestResponse::HideWindow;
        };
        // Finish the current item, so that none is left half deleted. The job then closes the window.
        ui.global::<AppState>().set_closing(true);
        c.junk.borrow().control.cancel();
        c.browsers.borrow().control.cancel();
        ui.global::<AppState>().invoke_cancel_duplicates();
        CloseRequestResponse::KeepWindowShown
    });
    state.on_confirm_clean(move |page| {
        controller.with_ui(|ui| controller.confirm_clean(ui, page));
    });
}

impl Controller {
    fn with_ui(&self, action: impl FnOnce(&AppWindow)) {
        if let Some(ui) = self.ui.upgrade() {
            action(&ui);
        }
    }

    fn data(&self, page: Page) -> &RefCell<PageData> {
        if page == Page::Browser {
            &self.browsers
        } else {
            &self.junk
        }
    }

    fn groups(&self, page: Page) -> Arc<[Group]> {
        let data = self.data(page).borrow();
        // The lock only ever replaces the whole value, so a panic cannot leave it half written.
        data.groups
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn start_scan(&self, ui: &AppWindow, page: Page) {
        if !matches!(
            view(ui, page).state,
            ScanState::Idle | ScanState::Done | ScanState::Cleaned | ScanState::Failed
        ) {
            return;
        }
        // Every job gets its own control, so a late cancellation cannot hit the next one.
        let control = Arc::new(ScanControl::default());
        let groups = Groups::clone(&self.data(page).borrow().groups);
        *self.data(page).borrow_mut() = PageData {
            control: control.clone(),
            groups: groups.clone(),
            // Dropping the previous worker ends it.
            ..Default::default()
        };
        set_view(ui, page, working(ScanState::Searching));
        let worker = control.clone();
        let started = jobs::spawn(
            "scan",
            ui.as_weak(),
            move || search(page, &worker),
            move |ui, result| {
                let result = match result {
                    // An incomplete result would look like a complete one.
                    _ if control.is_cancelled() => ScanView::default(),
                    Ok(Ok(found)) => {
                        let mut view =
                            rows::result_view(page, &found.groups, found.items, &found.missing);
                        view.admin_hint =
                            rows::admin_hint(&found.groups, found.admin_available).into();
                        view.admin_available = found.admin_available;
                        *groups.lock().unwrap_or_else(PoisonError::into_inner) =
                            found.groups.into();
                        view
                    }
                    Ok(Err(error)) => {
                        tracing::error!(%error, "search failed");
                        failed()
                    }
                    Err(jobs::Crashed) => failed(),
                };
                set_view(&ui, page, result);
                ui.global::<AppState>().invoke_selection_changed(page);
            },
        );
        report_start(ui, page, started);
    }

    /// Searches the areas that need administrator rights and adds them to the result on screen.
    fn start_admin_scan(&self, ui: &AppWindow) {
        let page = Page::Junk;
        let mut current = view(ui, page);
        if current.state != ScanState::Done || !current.admin_available {
            return;
        }
        let control = Arc::new(ScanControl::default());
        let groups = self.groups(page);
        let (shared, worker) = {
            let mut data = self.data(page).borrow_mut();
            data.control = control.clone();
            data.elevated = true;
            data.worker = Worker::default();
            (data.groups.clone(), data.worker.clone())
        };
        // The rows with their selection stay in the view, they are only hidden.
        current.state = ScanState::Searching;
        current.progress = rows::waiting_for_consent().into();
        set_view(ui, page, current);
        let started = jobs::spawn(
            "admin-scan",
            ui.as_weak(),
            move || search_elevated(&groups, &control),
            move |ui, result| {
                let mut current = view(&ui, page);
                current.state = ScanState::Done;
                match result {
                    Ok(Ok(elevated)) => {
                        rows::add_elevated(&mut current, &elevated.groups, elevated.found);
                        current.admin_hint = rows::admin_hint(&elevated.groups, true).into();
                        *shared.lock().unwrap_or_else(PoisonError::into_inner) =
                            elevated.groups.into();
                        *worker.lock().unwrap_or_else(PoisonError::into_inner) =
                            Some(elevated.session);
                    }
                    Ok(Err(error)) => {
                        tracing::warn!(%error, "elevated search ended");
                        current.admin_hint = rows::admin_problem(&error).into();
                    }
                    Err(jobs::Crashed) => {
                        current.admin_hint = rows::admin_problem(&ElevationError::Protocol).into();
                    }
                }
                set_view(&ui, page, current);
                ui.global::<AppState>().invoke_selection_changed(page);
            },
        );
        if let Err(error) = started {
            tracing::error!(%error, "thread could not be started");
            let mut current = view(ui, page);
            current.state = ScanState::Done;
            current.admin_hint = rows::admin_problem(&ElevationError::Connection(error)).into();
            set_view(ui, page, current);
        }
    }

    fn poll(&self, ui: &AppWindow) {
        for page in [Page::Junk, Page::Browser] {
            let mut current = view(ui, page);
            if matches!(current.state, ScanState::Searching | ScanState::Cleaning) {
                let (files, elevated) = {
                    let data = self.data(page).borrow();
                    (data.control.files(), data.elevated)
                };
                current.progress = if ui.global::<AppState>().get_closing() {
                    t("Der aktuelle Eintrag wird noch fertig gelöscht, danach schließt sich das Fenster.", "The current entry is still being deleted, then the window closes.").into()
                } else if elevated && files == 0 && current.state == ScanState::Searching {
                    rows::waiting_for_consent().into()
                } else {
                    rows::progress(current.state, files).into()
                };
                set_view(ui, page, current);
            }
        }
    }

    /// Toggles one item, or all items of a group.
    fn toggle(&self, ui: &AppWindow, page: Page, group: i32, item: Option<i32>) {
        let groups = view(ui, page).groups;
        let Ok(index) = usize::try_from(group) else {
            return;
        };
        let Some(mut group) = groups.row_data(index).filter(|group| group.selectable) else {
            return;
        };
        match item.map(usize::try_from) {
            None => rows::toggle_all(&group.items),
            Some(Ok(i)) => {
                if let Some(mut row) = group.items.row_data(i) {
                    row.checked = !row.checked;
                    group.items.set_row_data(i, row);
                }
            }
            Some(Err(_)) => return,
        }
        let items: Vec<_> = group.items.iter().collect();
        (group.checked, group.partial) = rows::selection_state(items.iter());
        groups.set_row_data(index, group);
        self.show_selection(ui, page);
    }

    /// The plan for what is selected on screen right now.
    fn plan(&self, ui: &AppWindow, page: Page) -> CleanPlan {
        let selection = view(ui, page)
            .groups
            .iter()
            .map(|group| {
                let items = group.items.iter().enumerate();
                items
                    .filter(|(_, item)| item.checked)
                    .map(|(i, _)| i)
                    .collect()
            })
            .collect();
        CleanPlan::new(self.groups(page), selection)
    }

    fn show_selection(&self, ui: &AppWindow, page: Page) {
        let plan = self.plan(ui, page);
        let areas = plan.areas();
        let bytes = areas.iter().map(|area| area.bytes()).sum();
        let mut current = view(ui, page);
        current.any_selected = !areas.is_empty();
        current.selected = if areas.is_empty() {
            t("Nichts ausgewählt", "Nothing selected").into()
        } else {
            tr!("{} ausgewählt", "{} selected", format::bytes(bytes)).into()
        };
        set_view(ui, page, current);
    }

    fn request_clean(&self, ui: &AppWindow, page: Page) {
        let mut current = view(ui, page);
        let plan = self.plan(ui, page);
        if current.state != ScanState::Done || plan.areas().is_empty() {
            return;
        }
        rows::confirmation(&plan, &mut current);
        self.data(page).borrow_mut().pending = Some(plan);
        set_view(ui, page, current);
    }

    fn cancel_clean(&self, ui: &AppWindow, page: Page) {
        self.data(page).borrow_mut().pending = None;
        let mut current = view(ui, page);
        if current.state == ScanState::Confirming {
            current.state = ScanState::Done;
            set_view(ui, page, current);
        }
    }

    fn confirm_clean(&self, ui: &AppWindow, page: Page) {
        let state = ui.global::<AppState>();
        if is_cleaning(ui) {
            state.set_notice(t("Auf einer anderen Seite wird noch aufgeräumt. Versuche es noch einmal, sobald das fertig ist.", "Another page is still cleaning up. Try again once that is finished.").into());
            return;
        }
        state.set_notice("".into());
        let Some(plan) = self.data(page).borrow_mut().pending.take() else {
            return;
        };
        let plan = plan.confirm();
        let control = Arc::new(ScanControl::default());
        let worker = {
            let mut data = self.data(page).borrow_mut();
            data.control = control.clone();
            data.worker.clone()
        };
        set_view(ui, page, working(ScanState::Cleaning));
        let history = self.history.clone();
        let started = jobs::spawn(
            "clean",
            ui.as_weak(),
            move || {
                let session = worker.lock().unwrap_or_else(PoisonError::into_inner).take();
                clean(plan, session, &history, &control)
            },
            move |ui, result| {
                let (report, last) = match result {
                    Ok(Ok((report, last))) => (rows::report_view(&report), last),
                    Ok(Err(error)) => {
                        tracing::error!(%error, "cleanup could not start");
                        (failed(), None)
                    }
                    Err(jobs::Crashed) => (failed(), None),
                };
                set_view(&ui, page, report);
                let state = ui.global::<AppState>();
                if let Some(last) = last {
                    state.set_last_cleanup(rows::last_cleanup(Some(&last)).into());
                }
                if state.get_closing() && !is_cleaning(&ui) {
                    if let Err(error) = ui.hide() {
                        tracing::error!(%error, "window could not be closed");
                    }
                    return;
                }
                // The free space has changed.
                state.invoke_refresh_system();
            },
        );
        report_start(ui, page, started);
    }
}

/// Whether files are being removed on any page.
pub(super) fn is_cleaning(ui: &AppWindow) -> bool {
    let duplicates = ui.global::<AppState>().get_duplicates().state;
    duplicates == DuplicateState::Removing
        || [Page::Junk, Page::Browser]
            .iter()
            .any(|&page| view(ui, page).state == ScanState::Cleaning)
}

fn view(ui: &AppWindow, page: Page) -> ScanView {
    let state = ui.global::<AppState>();
    if page == Page::Browser {
        state.get_browsers()
    } else {
        state.get_junk()
    }
}

fn set_view(ui: &AppWindow, page: Page, view: ScanView) {
    let state = ui.global::<AppState>();
    if page == Page::Browser {
        state.set_browsers(view);
    } else {
        state.set_junk(view);
    }
}

fn working(state: ScanState) -> ScanView {
    ScanView {
        state,
        progress: rows::progress(state, 0).into(),
        ..Default::default()
    }
}

fn failed() -> ScanView {
    ScanView {
        state: ScanState::Failed,
        ..Default::default()
    }
}

fn report_start(ui: &AppWindow, page: Page, started: std::io::Result<()>) {
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
        set_view(ui, page, failed());
    }
}

fn show_last_cleanup(ui: &AppWindow, history: &Path) {
    let history = history.to_owned();
    let started = jobs::spawn(
        "history",
        ui.as_weak(),
        move || history::load(&history),
        |ui, result| {
            let text = match result {
                Ok(Ok(entries)) => rows::last_cleanup(entries.last()),
                Ok(Err(error)) => {
                    tracing::warn!(%error, "history could not be read");
                    t(
                        "Der Verlauf konnte nicht gelesen werden.",
                        "The history could not be read.",
                    )
                    .into()
                }
                Err(jobs::Crashed) => t(
                    "Der Verlauf konnte nicht gelesen werden.",
                    "The history could not be read.",
                )
                .into(),
            };
            ui.global::<AppState>().set_last_cleanup(text.into());
        },
    );
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
    }
}

fn admin_available() -> bool {
    #[cfg(debug_assertions)]
    if crate::sandbox().is_some() {
        return true;
    }
    elevation::is_available().unwrap_or_else(|error| {
        tracing::warn!(%error, "location of the program unknown");
        false
    })
}

/// Blocks while Windows asks the user.
fn search_elevated(groups: &[Group], control: &ScanControl) -> Result<Elevated, ElevationError> {
    let rules = RuleSet::built_in()
        .map_err(|_| ElevationError::Protocol)?
        .rules;
    #[cfg(debug_assertions)]
    let start = if crate::sandbox().is_some() {
        WorkerSession::start_in_sandbox
    } else {
        WorkerSession::start
    };
    #[cfg(not(debug_assertions))]
    let start = WorkerSession::start;
    let (session, new) = start(&rules, control)?;
    let mut groups = groups.to_vec();
    let mut found = vec![];
    for group in new {
        if let Some(index) = groups.iter().position(|old| old.id == group.id) {
            found.push((index, item_rows(&group)));
            groups[index] = group;
        }
    }
    Ok(Elevated {
        groups,
        found,
        session,
    })
}

fn item_rows(group: &Group) -> Vec<ItemRow> {
    let items = group.items.iter();
    items.map(|item| rows::item_row(group, item)).collect()
}

fn search(page: Page, control: &ScanControl) -> SearchResult {
    // Resolved anew each time: folders can be moved while the application is open.
    let folders = &crate::known_folders()?;
    #[allow(unused_mut, reason = "changed in development builds only")]
    let mut rules = RuleSet::built_in()?;
    // The recycle bin is the real one even if the folders are artificial.
    #[cfg(debug_assertions)]
    if crate::sandbox().is_some() {
        use besen_core::rules::Target;
        rules
            .rules
            .retain(|rule| matches!(rule.target, Target::Files { .. }));
    }
    let protection = Protection::new(folders);
    let groups = if page == Page::Browser {
        let browsers = browser::detect(&rules.browsers, folders, &WindowsHost.running()?);
        clean::scan_browsers(&browsers, &protection, control)
    } else {
        clean::scan_rules(&rules.rules, folders, &protection, control)
    };
    let (missing, groups): (Vec<_>, Vec<_>) = groups
        .into_iter()
        .partition(|group| group.status == Status::Missing);
    Ok(Found {
        items: groups.iter().map(item_rows).collect(),
        groups,
        admin_available: admin_available(),
        missing: missing.into_iter().map(|group| group.name).collect(),
    })
}

/// Runs the cleanup and records it. A history that cannot be written does not undo the result.
fn clean(
    plan: ConfirmedPlan,
    session: Option<WorkerSession>,
    history: &Mutex<PathBuf>,
    control: &ScanControl,
) -> besen_core::Result<(CleanReport, Option<Cleanup>)> {
    let folders = crate::known_folders()?;
    let elevated = elevation::clean(session, &plan, control);
    let mut report = clean::execute(plan, &folders, &WindowsHost, control);
    report.areas.extend(elevated.areas);
    report.cancelled |= elevated.cancelled;
    report.worker = elevated.worker;
    let touched = |area: &&AreaReport| area.items > 0 || area.files > 0;
    let areas: Vec<_> = report
        .areas
        .iter()
        .filter(touched)
        .map(|a| a.id.clone())
        .collect();
    if areas.is_empty() {
        return Ok((report, None));
    }
    let entry = Cleanup {
        time: win::sysinfo::local_time(),
        files: report.areas.iter().map(|area| area.files).sum(),
        bytes: report.areas.iter().map(|area| area.bytes).sum(),
        areas,
    };
    let path = history.lock().unwrap_or_else(PoisonError::into_inner);
    if let Err(error) = history::append(&path, entry.clone()) {
        tracing::warn!(%error, "history could not be written");
    }
    Ok((report, Some(entry)))
}
