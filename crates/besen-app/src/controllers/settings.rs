use crate::{
    jobs,
    logging::LogHandle,
    ui::{AppState, AppWindow},
};
use besen_core::lang::{Choice, t};
use besen_core::{paths::AppPaths, settings::Settings, win};
use slint::{ComponentHandle, Weak};
use std::{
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
        save(&weak, &settings, &file, change, move |ui| {
            ui.global::<AppState>().set_verbose_logging(verbose);
            ui.global::<AppState>().invoke_logging_changed(verbose);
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
        save(&weak, &saved, &paths.settings, change, move |ui| {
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

fn save(
    ui: &Weak<AppWindow>,
    saved: &Arc<Mutex<Settings>>,
    path: &Path,
    change: impl FnOnce(&mut Settings) + Send + 'static,
    done: impl FnOnce(&AppWindow) + Send + 'static,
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
            *saved = next;
            Ok::<_, besen_core::Error>(())
        },
        move |ui, result| {
            if let Ok(Ok(())) = result {
                done(&ui);
                notify(&ui, "");
                return;
            }
            if let Ok(Err(error)) = result {
                tracing::error!(%error, "settings could not be saved");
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
