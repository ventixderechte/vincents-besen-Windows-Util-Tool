//! The page "Autostart". Only shows, changes nothing.

use super::disk::{model, show_in_explorer};
use crate::{
    jobs,
    ui::{AppState, AppWindow, LoadState, StartupRow, StartupView},
};
use besen_core::lang::t;
use besen_core::tr;
use besen_core::{
    format,
    startup::{self, Entry, Found, Source, State},
    win::{self, signature::Signature},
};
use slint::{ComponentHandle, Model};
use std::path::Path;

pub fn connect(ui: &AppWindow) {
    let state = ui.global::<AppState>();
    let weak = ui.as_weak();
    state.on_load_startup(move || {
        if let Some(ui) = weak.upgrade() {
            load(&ui);
        }
    });
    let weak = ui.as_weak();
    state.on_show_startup(move |index| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let rows = ui.global::<AppState>().get_startup().rows;
        let row = usize::try_from(index).ok().and_then(|i| rows.row_data(i));
        if let Some(row) = row.filter(|row| row.can_show) {
            show_in_explorer(&ui, Path::new(row.program.as_str()).to_owned());
        }
    });
    let weak = ui.as_weak();
    state.on_open_startup_settings(move || {
        if let Some(ui) = weak.upgrade() {
            open_settings(&ui);
        }
    });
}

fn load(ui: &AppWindow) {
    let state = ui.global::<AppState>();
    if state.get_startup().state == LoadState::Loading {
        return;
    }
    state.set_startup(StartupView {
        state: LoadState::Loading,
        ..Default::default()
    });
    let started = jobs::spawn("startup", ui.as_weak(), startup::collect, |ui, result| {
        let view = match result {
            Ok(found) => {
                let (entries, unreadable) = (found.entries.len(), found.unreadable);
                tracing::info!(entries, unreadable, "startup entries read");
                view(&found)
            }
            Err(jobs::Crashed) => failed(),
        };
        ui.global::<AppState>().set_startup(view);
    });
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
        state.set_startup(failed());
    }
}

fn open_settings(ui: &AppWindow) {
    let started = jobs::spawn(
        "startup-settings",
        ui.as_weak(),
        win::shell::open_startup_settings,
        |ui, result| {
            let problem = match result {
                Ok(Ok(())) => "",
                Ok(Err(error)) => {
                    tracing::warn!(%error, "windows settings could not be opened");
                    t(
                        "Die Windows-Einstellungen konnten nicht geöffnet werden. Du findest sie unter Einstellungen, Apps, Autostart.",
                        "The Windows settings could not be opened. You find them under Settings, Apps, Startup.",
                    )
                }
                Err(jobs::Crashed) => t(
                    "Die Windows-Einstellungen konnten nicht geöffnet werden.",
                    "The Windows settings could not be opened.",
                ),
            };
            ui.global::<AppState>().set_notice(problem.into());
        },
    );
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
    }
}

fn failed() -> StartupView {
    StartupView {
        state: LoadState::Ready,
        problem: t(
            "Der Autostart konnte nicht gelesen werden. Details stehen im Protokoll.",
            "The startup entries could not be read. See the log for details.",
        )
        .into(),
        ..Default::default()
    }
}

fn view(found: &Found) -> StartupView {
    let count = |state| found.entries.iter().filter(|e| e.state == state).count() as u64;
    let summary = match found.entries.len() {
        0 => t("Keine Einträge gefunden", "No entries found").to_owned(),
        _ => tr!(
            "{} eingeschaltet, {} ausgeschaltet",
            "{} turned on, {} turned off",
            format::number(count(State::On)),
            format::number(count(State::Off))
        ),
    };
    let summary = match count(State::Unknown) {
        0 => summary,
        n => tr!(
            "{summary}, {} mit unbekanntem Status",
            "{summary}, {} with unknown state",
            format::number(n)
        ),
    };
    let problem = match found.unreadable {
        0 => String::new(),
        1 => t(
            "Eine Stelle war nicht lesbar. Einträge können fehlen.",
            "One place was unreadable. Entries may be missing.",
        )
        .into(),
        n => tr!(
            "{} Stellen waren nicht lesbar. Einträge können fehlen.",
            "{} places were unreadable. Entries may be missing.",
            format::number(n)
        ),
    };
    StartupView {
        state: LoadState::Ready,
        summary: summary.into(),
        problem: problem.into(),
        windows_tasks: match found.windows_tasks {
            0 => "".into(),
            1 => t(
                "1 Aufgabe aus dem Windows-Ordner der Aufgabenplanung.",
                "1 task from the Windows folder of the Task Scheduler.",
            )
            .into(),
            n => tr!(
                "{} Aufgaben aus dem Windows-Ordner der Aufgabenplanung.",
                "{} tasks from the Windows folder of the Task Scheduler.",
                format::number(n)
            )
            .into(),
        },
        rows: model(found.entries.iter().map(row).collect()),
    }
}

fn row(entry: &Entry) -> StartupRow {
    let (publisher, suspicious) = publisher(entry);
    let program = entry.program.as_deref();
    let program = program.map(|p| p.to_string_lossy().into_owned());
    let known = |s: &Signature| !matches!(s, Signature::Missing | Signature::NotChecked);
    StartupRow {
        name: name(entry).into(),
        state: match entry.state {
            State::On => t("Eingeschaltet", "On"),
            State::Off => t("Ausgeschaltet", "Off"),
            State::Unknown => t("Status unbekannt", "State unknown"),
        }
        .into(),
        on: entry.state != State::Off,
        origin: origin(entry).into(),
        publisher: publisher.into(),
        suspicious,
        can_show: entry.signature.as_ref().is_some_and(known),
        program: program
            .unwrap_or_else(|| t("Programm nicht erkennbar", "Program not recognizable").into())
            .into(),
    }
}

/// Some tasks carry the identifier of the user account in their name, which helps nobody.
fn name(entry: &Entry) -> &str {
    if entry.name.is_empty() {
        return t("Ohne Namen", "Without a name");
    }
    match entry.name.find("-S-1-5-21-") {
        Some(end) if entry.source == Source::Task && end > 0 => &entry.name[..end],
        _ => &entry.name,
    }
}

fn origin(entry: &Entry) -> &'static str {
    match (entry.source, entry.all_users) {
        (Source::Registry, false) => t("Startet mit deinem Konto", "Starts with your account"),
        (Source::Registry, true) => t("Startet für alle Konten", "Starts for all accounts"),
        (Source::Once, _) => t(
            "Startet nur ein einziges Mal, beim nächsten Anmelden",
            "Starts only once, at the next sign-in",
        ),
        (Source::Folder, false) => t(
            "Autostart-Ordner deines Kontos",
            "Startup folder of your account",
        ),
        (Source::Folder, true) => t(
            "Autostart-Ordner für alle Konten",
            "Startup folder for all accounts",
        ),
        (Source::Task, _) => t("Aufgabenplanung", "Task Scheduler"),
    }
}

/// Who made the program, and whether the user should take a closer look.
fn publisher(entry: &Entry) -> (String, bool) {
    match &entry.signature {
        Some(Signature::Valid(name)) if entry.runs_another => {
            let name = or_unnamed(name);
            (
                tr!(
                    "Hilfsprogramm von {name}. Es startet etwas anderes, das hier nicht geprüft wird.",
                    "Helper program by {name}. It starts something else that is not checked here."
                ),
                true,
            )
        }
        Some(Signature::Valid(name)) => (
            tr!("Signiert von {}", "Signed by {}", or_unnamed(name)),
            false,
        ),
        Some(Signature::Unsigned) => (
            t(
                "Nicht signiert, Herausgeber unbekannt",
                "Not signed, publisher unknown",
            )
            .into(),
            true,
        ),
        Some(Signature::Untrusted) => (
            t(
                "Signatur ungültig oder nicht vertrauenswürdig",
                "Signature invalid or not trusted",
            )
            .into(),
            true,
        ),
        Some(Signature::Missing) => (
            t("Programm nicht mehr vorhanden", "Program no longer exists").into(),
            false,
        ),
        Some(Signature::NotChecked) => (
            t("Signatur nicht geprüft", "Signature not checked").into(),
            false,
        ),
        None => (
            t(
                "Herausgeber nicht feststellbar",
                "Publisher cannot be determined",
            )
            .into(),
            false,
        ),
    }
}

fn or_unnamed(name: &str) -> &str {
    if name.is_empty() {
        t("unbenannt", "unnamed")
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(signature: Option<Signature>) -> Entry {
        Entry {
            name: "App".into(),
            source: Source::Registry,
            all_users: false,
            state: State::On,
            program: Some(r"C:\a.exe".into()),
            signature,
            runs_another: false,
        }
    }

    #[test]
    fn a_helper_of_windows_does_not_look_harmless() {
        let mut helper = entry(Some(Signature::Valid("Microsoft Windows".into())));
        assert!(!row(&helper).suspicious);
        helper.runs_another = true;
        let row = row(&helper);
        assert!(row.suspicious && row.publisher.contains("etwas anderes"));
    }

    #[test]
    fn only_existing_programs_can_be_shown() {
        let can_show = |signature| row(&entry(signature)).can_show;
        assert!(can_show(Some(Signature::Unsigned)));
        assert!(can_show(Some(Signature::Untrusted)));
        assert!(!can_show(Some(Signature::Missing)));
        assert!(!can_show(Some(Signature::NotChecked)));
        assert!(!can_show(None));
    }

    #[test]
    fn names_and_counts() {
        let mut task = entry(None);
        task.source = Source::Task;
        task.name = "OneDrive Task-S-1-5-21-1-2-3-1001".into();
        task.state = State::Off;
        assert_eq!(name(&task), "OneDrive Task");
        let found = Found {
            entries: vec![entry(None), task],
            windows_tasks: 33,
            unreadable: 1,
        };
        let view = view(&found);
        assert_eq!(view.summary, "1 eingeschaltet, 1 ausgeschaltet");
        assert!(!view.problem.is_empty());
        assert_eq!(
            super::view(&Found::default()).summary,
            "Keine Einträge gefunden"
        );
    }
}
