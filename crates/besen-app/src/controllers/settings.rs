use crate::{
    jobs,
    logging::LogHandle,
    ui::{AppState, AppWindow, Page, Theme},
};
use besen_core::lang::{Choice, t};
use besen_core::{
    paths::AppPaths,
    settings::{Appearance, Settings},
    win,
};
use slint::{ComponentHandle, ModelRc, VecModel, Weak};
use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

pub fn connect(ui: &AppWindow, paths: AppPaths, initial: Settings, log: Option<LogHandle>) {
    let state = ui.global::<AppState>();
    state.set_language(match initial.language {
        Choice::System => 0,
        Choice::German => 1,
        Choice::English => 2,
    });
    let system_dark = win::sysinfo::prefers_dark();
    let is_dark = move |appearance| match appearance {
        Appearance::System => system_dark,
        Appearance::Light => false,
        Appearance::Dark => true,
    };
    state.set_appearance(match initial.appearance {
        Appearance::System => 0,
        Appearance::Light => 1,
        Appearance::Dark => 2,
    });
    ui.global::<Theme>().set_dark(is_dark(initial.appearance));
    show_locks(ui, &initial.locked);
    state.set_verbose_logging(initial.verbose_logging);
    state.set_data_folder(paths.root.to_string_lossy().as_ref().into());

    let weak = ui.as_weak();
    let logs = paths.logs.clone();
    state.on_open_log_folder(move || {
        let logs = logs.clone();
        let started = jobs::spawn(
            "open-folder",
            weak.clone(),
            move || win::shell::open_folder(&logs),
            |ui, result| match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::warn!(%error, "log folder could not be opened");
                    notify(
                        &ui,
                        t(
                            "Der Protokollordner konnte nicht geöffnet werden.",
                            "The log folder could not be opened.",
                        ),
                    );
                }
                Err(jobs::Crashed) => {
                    notify(
                        &ui,
                        t(
                            "Der Protokollordner konnte nicht geöffnet werden.",
                            "The log folder could not be opened.",
                        ),
                    );
                }
            },
        );
        if let Err(error) = started {
            tracing::error!(%error, "thread could not be started");
        }
    });

    // What the file contains.
    let saved = Arc::new(Mutex::new(initial));
    let weak = ui.as_weak();
    let (file, settings) = (paths.settings.clone(), saved.clone());
    state.on_set_verbose_logging(move |verbose| {
        // The switch shows the new state only after it has been saved.
        let change = move |settings: &mut Settings| settings.verbose_logging = verbose;
        save(&weak, &settings, &file, change, move |ui, _| {
            ui.global::<AppState>().set_verbose_logging(verbose);
            ui.global::<AppState>().invoke_logging_changed(verbose);
        });
    });

    let weak = ui.as_weak();
    let (file, settings) = (paths.settings.clone(), saved.clone());
    state.on_set_appearance(move |index| {
        let appearance = match index {
            1 => Appearance::Light,
            2 => Appearance::Dark,
            _ => Appearance::System,
        };
        let change = move |settings: &mut Settings| settings.appearance = appearance;
        save(&weak, &settings, &file, change, move |ui, _| {
            ui.global::<AppState>().set_appearance(index);
            ui.global::<Theme>().set_dark(is_dark(appearance));
        });
    });

    let weak = ui.as_weak();
    let (file, settings) = (paths.settings.clone(), saved.clone());
    state.on_toggle_lock(move |index| {
        let Some(name) = lock_name(index) else {
            return;
        };
        let change = move |settings: &mut Settings| {
            if !settings.locked.remove(name) {
                settings.locked.insert(name.to_owned());
            }
        };
        save(&weak, &settings, &file, change, |ui, settings| {
            show_locks(ui, &settings.locked);
        });
    });

    let weak = ui.as_weak();
    state.on_set_language(move |index| {
        let language = match index {
            1 => Choice::German,
            2 => Choice::English,
            _ => Choice::System,
        };
        let change = move |settings: &mut Settings| settings.language = language;
        save(&weak, &saved, &paths.settings, change, move |ui, _| {
            ui.global::<AppState>().set_language(index);
        });
    });

    state.on_logging_changed(move |verbose| {
        if let Some(log) = &log {
            log.set_verbose(verbose);
        }
        tracing::info!(verbose, "log level changed");
    });
}

/// The areas in the order of the navigation, see `Categories` in the user interface. The names are
/// part of the settings file.
const AREAS: [(&str, Page); 11] = [
    ("overview", Page::Overview),
    ("junk", Page::Junk),
    ("browser", Page::Browser),
    ("disk", Page::Disk),
    ("duplicates", Page::Duplicates),
    ("applications", Page::Applications),
    ("startup", Page::Startup),
    ("privacy", Page::Privacy),
    ("tweaks", Page::Tweaks),
    ("system", Page::System),
    ("settings", Page::Settings),
];

/// The overview always stays open, because something has to be shown.
fn lock_name(index: i32) -> Option<&'static str> {
    let index = usize::try_from(index).ok().filter(|index| *index > 0)?;
    AREAS.get(index).map(|(name, _)| *name)
}

fn show_locks(ui: &AppWindow, locked: &BTreeSet<String>) {
    let is_locked = |name: &str| name != "overview" && locked.contains(name);
    let locks: Vec<_> = AREAS.iter().map(|(name, _)| is_locked(name)).collect();
    let state = ui.global::<AppState>();
    let page = state.get_page();
    if AREAS.iter().any(|(name, p)| *p == page && is_locked(name)) {
        state.set_page(Page::Overview);
    }
    state.set_locked(ModelRc::new(VecModel::from(locks)));
}

fn save(
    ui: &Weak<AppWindow>,
    saved: &Arc<Mutex<Settings>>,
    path: &Path,
    change: impl FnOnce(&mut Settings) + Send + 'static,
    done: impl FnOnce(&AppWindow, &Settings) + Send + 'static,
) {
    let (path, saved) = (path.to_owned(), saved.clone());
    let started = jobs::spawn(
        "save-settings",
        ui.clone(),
        move || {
            // Held until the file is written, so two changes cannot undo each other.
            let mut saved = saved.lock().unwrap_or_else(PoisonError::into_inner);
            let mut next = saved.clone();
            change(&mut next);
            next.save(&path)?;
            *saved = next.clone();
            Ok::<_, besen_core::Error>(next)
        },
        move |ui, result| {
            match result {
                Ok(Ok(settings)) => {
                    done(&ui, &settings);
                    notify(&ui, "");
                    return;
                }
                Ok(Err(error)) => tracing::error!(%error, "settings could not be saved"),
                Err(jobs::Crashed) => {}
            }
            let problem = t(
                "Die Einstellung konnte nicht gespeichert werden.",
                "The setting could not be saved.",
            );
            notify(&ui, problem);
        },
    );
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
    }
}

fn notify(ui: &AppWindow, message: &str) {
    ui.global::<AppState>().set_notice(message.into());
}
