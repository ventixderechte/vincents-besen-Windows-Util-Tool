#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod controllers;
mod jobs;
mod logging;
mod ui;

use besen_core::lang::t;
use besen_core::tr;
use besen_core::{
    elevation,
    lang::{self, Choice, Language},
    paths::{AppPaths, KnownFolders},
    settings::Settings,
    win,
};
use slint::ComponentHandle;
use std::{error::Error, ffi::OsString, process::ExitCode};
use ui::{AppState, AppWindow};

fn main() -> ExitCode {
    let mut arguments = std::env::args_os().skip(1);
    if arguments
        .next()
        .is_some_and(|a| a == elevation::WORKER_ARGUMENT)
    {
        return worker(arguments.next());
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // Has no effect if the language was already decided.
            lang::init(Choice::System);
            tracing::error!(%error, "application could not start");
            win::shell::show_error(&tr!(
                "Vincents Besen konnte nicht gestartet werden.\n\n{error}",
                "Vincents Besen could not be started.\n\n{error}"
            ));
            ExitCode::FAILURE
        }
    }
}

/// Runs elevated: no window, no log, no settings. The application notices the end by itself.
fn worker(pipe: Option<OsString>) -> ExitCode {
    let Some(pipe) = pipe.and_then(|pipe| pipe.into_string().ok()) else {
        return ExitCode::FAILURE;
    };
    #[cfg(debug_assertions)]
    if sandbox().is_some() {
        let result = known_folders()
            .map_err(Into::into)
            .and_then(|folders| elevation::run_in_sandbox(&pipe, &folders));
        return exit_code(&result);
    }
    exit_code(&elevation::run(&pipe))
}

fn exit_code<T, E>(result: &Result<T, E>) -> ExitCode {
    if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let folders = known_folders()?;
    let paths = AppPaths::new(&folders);
    let mut notices = Vec::new();

    // Unreadable settings must not keep the application from starting.
    let loaded = Settings::load(&paths.settings);
    let settings = match &loaded {
        Ok(loaded) => loaded.settings.clone(),
        Err(_) => Settings::default(),
    };
    lang::init(settings.language);
    let log = match logging::init(&paths.logs, settings.verbose_logging) {
        Ok(handle) => Some(handle),
        Err(_) => {
            notices.push(t(
                "Das Protokoll kann nicht geschrieben werden.",
                "The log cannot be written.",
            ));
            None
        }
    };
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "started");
    match loaded {
        Ok(loaded) if loaded.backup.is_some() => {
            tracing::warn!("settings were unusable, defaults restored");
            notices.push(
                t("Die Einstellungen waren unlesbar und wurden zurückgesetzt. Die alte Datei liegt als settings.toml.bak im Datenordner.", "The settings were unreadable and have been reset. The old file is in the data folder as settings.toml.bak."),
            );
        }
        Ok(_) => {}
        Err(error) => {
            tracing::error!(%error, "settings could not be loaded");
            notices.push(t(
                "Die Einstellungen konnten nicht gelesen werden. Es gelten die Standardwerte.",
                "The settings could not be read. The defaults apply.",
            ));
        }
    }

    let ui = AppWindow::new()?;
    // Only possible once the window exists. The texts in the source are English.
    slint::select_bundled_translation(match lang::current() {
        Language::German => "de",
        Language::English => "en",
    })?;
    let state = ui.global::<AppState>();
    state.set_app_version(env!("CARGO_PKG_VERSION").into());
    state.set_notice(notices.join(" ").into());
    controllers::system::connect(&ui);
    controllers::scan::connect(&ui, paths.history.clone());
    controllers::disk::connect(&ui);
    controllers::duplicates::connect(&ui);
    controllers::privacy::connect(&ui);
    controllers::startup::connect(&ui);
    controllers::leftovers::connect(&ui);
    controllers::tweaks::connect(&ui);
    controllers::services::connect(&ui);
    controllers::settings::connect(&ui, paths, settings, log);
    center(&ui);
    ui.run()?;
    tracing::info!("stopped");
    Ok(())
}

/// Development builds can work on an artificial drive instead of the real folders.
/// Release builds do not contain this switch.
fn known_folders() -> besen_core::Result<KnownFolders> {
    #[cfg(debug_assertions)]
    if let Some(drive) = sandbox() {
        return Ok(KnownFolders::below(std::path::Path::new(&drive)));
    }
    KnownFolders::from_system()
}

#[cfg(debug_assertions)]
fn sandbox() -> Option<std::ffi::OsString> {
    std::env::var_os("BESEN_SANDBOX")
}

/// Windows cascades new windows and may place them partly behind the taskbar.
/// Slint does not know the final window size before the window exists, so it is calculated here.
fn center(ui: &AppWindow) {
    const TITLE_BAR: f32 = 32.0;
    let scale = win::shell::system_scale();
    let size = (
        (ui.get_start_width() * scale) as u32,
        ((ui.get_start_height() + TITLE_BAR) * scale) as u32,
    );
    match win::shell::work_area() {
        Ok(area) => {
            let (x, y) = centered(area, size);
            ui.window().set_position(slint::PhysicalPosition::new(x, y));
        }
        Err(error) => tracing::warn!(%error, "window could not be centered"),
    }
}

/// A window larger than the area starts at its top left corner, so the title bar stays reachable.
fn centered((left, top, width, height): (i32, i32, i32, i32), size: (u32, u32)) -> (i32, i32) {
    let offset = |space: i32, needed: u32| {
        i32::try_from(needed).map_or(0, |needed| (space.saturating_sub(needed) / 2).max(0))
    };
    (left + offset(width, size.0), top + offset(height, size.1))
}

#[cfg(test)]
mod tests {
    use super::centered;

    #[test]
    fn window_is_centered_and_never_starts_outside() {
        let area = (0, 40, 1920, 1040);
        assert_eq!(centered(area, (1000, 640)), (460, 240));
        assert_eq!(centered(area, (3000, 2000)), (0, 40));
        assert_eq!(centered(area, (u32::MAX, u32::MAX)), (0, 40));
    }

    /// Slint shows the English text if a German one is missing, which nobody would notice.
    #[test]
    fn every_text_of_the_interface_has_a_german_version() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let po = std::fs::read_to_string(root.join("lang/de/LC_MESSAGES/besen-app.po")).unwrap();
        let mut texts = std::collections::BTreeMap::new();
        for entry in po.replace("\r\n", "\n").split("\n\n").skip(1) {
            let (id, text) = entry.split_once("\nmsgstr ").unwrap();
            let id = id.trim().strip_prefix("msgid ").unwrap();
            assert_ne!(text.trim(), "\"\"", "{id}");
            let places = |text: &str| text.matches("{}").count();
            assert_eq!(places(id), places(text), "{id}");
            texts.insert(id.to_owned(), false);
        }
        let mut folders = vec![root.join("ui")];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|e| e == "slint") {
                    let source = std::fs::read_to_string(&path).unwrap();
                    for part in source.split("@tr(").skip(1) {
                        let id = part[..=part[1..].find('"').unwrap() + 1].to_owned();
                        let known = texts.get_mut(&id);
                        *known.unwrap_or_else(|| panic!("no German text for {id}")) = true;
                    }
                }
            }
        }
        let unused: Vec<_> = texts.iter().filter(|(_, used)| !**used).collect();
        assert!(unused.is_empty(), "{unused:?}");
    }
}
