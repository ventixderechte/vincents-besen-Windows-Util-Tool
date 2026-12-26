//! The page "Autostart". Only shows, changes nothing.

use super::disk::{model, show_in_explorer};
use crate::{
    jobs,
    ui::{AppState, AppWindow, LoadState, StartupGroup, StartupRow, StartupView},
};
use besen_core::lang::t;
use besen_core::tr;
use besen_core::{
    format,
    startup::{self, Concern, Entry, Found, Source, State},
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
    state.on_show_startup(move |group, index| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let groups = ui.global::<AppState>().get_startup().groups;
        let group = usize::try_from(group).ok().and_then(|i| groups.row_data(i));
        let row = usize::try_from(index)
            .ok()
            .and_then(|i| group?.rows.row_data(i));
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
    let weak = ui.as_weak();
    state.on_open_task_scheduler(move || {
        if let Some(ui) = weak.upgrade() {
            open_task_scheduler(&ui);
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

fn open_task_scheduler(ui: &AppWindow) {
    let started = jobs::spawn(
        "task-scheduler",
        ui.as_weak(),
        win::shell::open_task_scheduler,
        |ui, result| {
            let problem = if matches!(result, Ok(Ok(()))) {
                ""
            } else {
                if let Ok(Err(error)) = result {
                    tracing::warn!(%error, "task scheduler could not be opened");
                }
                t(
                    "Die Aufgabenplanung von Windows wurde nicht geöffnet. Du findest sie im Startmenü unter „Aufgabenplanung“.",
                    "The Task Scheduler of Windows was not opened. You find it in the start menu under \"Task Scheduler\".",
                )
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
        groups: model(groups(&found.entries)),
    }
}

/// One group for each place that has entries, in which the order stays.
fn groups(entries: &[Entry]) -> Vec<StartupGroup> {
    let places = [
        (Source::Registry, t("Registry", "Registry")),
        (Source::Folder, t("Autostart-Ordner", "Startup folders")),
        (Source::Task, t("Geplante Aufgaben", "Scheduled tasks")),
        (Source::Once, t("Startet nur einmal", "Starts only once")),
    ];
    let group = |(source, title): (Source, &str)| {
        let rows: Vec<_> = entries
            .iter()
            .filter(|entry| entry.source == source)
            .map(row)
            .collect();
        (!rows.is_empty()).then(|| StartupGroup {
            title: format!("{title} ({})", rows.len()).into(),
            tasks: source == Source::Task,
            rows: model(rows),
        })
    };
    places.into_iter().filter_map(group).collect()
}

fn row(entry: &Entry) -> StartupRow {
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
        publisher: publisher(entry).into(),
        concern: concern_text(&entry.concerns).into(),
        command: entry.commands.join("\n").into(),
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

fn origin(entry: &Entry) -> String {
    if let Some(folder) = &entry.folder {
        if folder == "\\" {
            return t(
                "Aufgabenplanung, oberster Ordner",
                "Task Scheduler, top folder",
            )
            .into();
        }
        return tr!(
            "Aufgabenplanung, Ordner {folder}",
            "Task Scheduler, folder {folder}"
        );
    }
    let text = match (entry.source, entry.all_users) {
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
    };
    text.into()
}

/// Empty if there is no reason to look closer.
fn concern_text(concerns: &[Concern]) -> String {
    let reason = |concern: &Concern| match concern {
        Concern::BrokenSignature => t(
            "Windows vertraut der Signatur nicht, vielleicht wurde die Datei verändert.",
            "Windows does not trust the signature, the file may have been changed.",
        ),
        Concern::Temporary => t(
            "Das Programm ist nicht signiert und liegt in einem Ordner für kurzlebige Dateien.",
            "The program is not signed and lies in a folder for temporary files.",
        ),
        Concern::Disguised => t(
            "Der Name sieht aus wie ein Dokument, ist aber ein Programm.",
            "The name looks like a document, but it is a program.",
        ),
        Concern::HiddenCommand => t(
            "PowerShell bekommt einen Befehl in einer Form, die niemand lesen kann.",
            "PowerShell gets an encoded command that nobody can read.",
        ),
    };
    if concerns.is_empty() {
        return String::new();
    }
    let reasons: Vec<_> = concerns.iter().map(reason).collect();
    tr!("Genauer ansehen: {}", "Look closer: {}", reasons.join(" "))
}

/// Who made the program.
fn publisher(entry: &Entry) -> String {
    let text = match &entry.signature {
        Some(Signature::Valid(name)) => {
            tr!("Signiert von {}", "Signed by {}", or_unnamed(name))
        }
        Some(Signature::Unsigned) => t(
            "Nicht signiert, Herausgeber unbekannt. Das allein ist kein Risiko.",
            "Not signed, publisher unknown. That alone is no risk.",
        )
        .into(),
        Some(Signature::Untrusted) => t(
            "Signatur ungültig oder nicht vertrauenswürdig",
            "Signature invalid or not trusted",
        )
        .into(),
        Some(Signature::Missing) => {
            t("Programm nicht mehr vorhanden", "Program no longer exists").into()
        }
        Some(Signature::NotChecked) => t("Signatur nicht geprüft", "Signature not checked").into(),
        None => t(
            "Herausgeber nicht feststellbar",
            "Publisher cannot be determined",
        )
        .into(),
    };
    if !entry.runs_another {
        return text;
    }
    tr!(
        "{text}. Startet etwas anderes, das hier nicht geprüft wird. Unter „Details“ steht der Befehl.",
        "{text}. Starts something else that is not checked here. \"Details\" shows the command."
    )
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
            commands: vec![r"C:\a.exe --x".into()],
            folder: None,
            concerns: vec![],
        }
    }

    #[test]
    fn a_helper_of_windows_does_not_look_harmless() {
        let mut helper = entry(Some(Signature::Valid("Microsoft Windows".into())));
        assert!(!row(&helper).publisher.contains("etwas anderes"));
        helper.runs_another = true;
        let row = row(&helper);
        assert!(row.publisher.contains("etwas anderes"));
        assert_eq!(
            (row.concern.as_str(), row.command.as_str()),
            ("", r"C:\a.exe --x")
        );
    }

    #[test]
    fn only_real_reasons_ask_to_look_closer() {
        let mut unsigned = entry(Some(Signature::Unsigned));
        assert_eq!(row(&unsigned).concern, "");
        assert!(row(&unsigned).publisher.contains("kein Risiko"));
        unsigned.concerns = vec![Concern::Temporary, Concern::Disguised];
        let text = row(&unsigned).concern;
        assert!(text.starts_with("Genauer ansehen: ") && text.contains("Dokument"));
    }

    #[test]
    fn entries_are_grouped_by_place() {
        let mut task = entry(None);
        task.source = Source::Task;
        task.folder = Some(r"\Maker".into());
        let groups = groups(&[task, entry(None), entry(None)]);
        let titles: Vec<_> = groups.iter().map(|group| group.title.as_str()).collect();
        assert_eq!(titles, ["Registry (2)", "Geplante Aufgaben (1)"]);
        assert!(!groups[0].tasks && groups[1].tasks);
        let row = groups[1].rows.row_data(0).unwrap();
        assert_eq!(row.origin, r"Aufgabenplanung, Ordner \Maker");
        let mut top = entry(None);
        top.folder = Some(r"\".into());
        assert_eq!(origin(&top), "Aufgabenplanung, oberster Ordner");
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
