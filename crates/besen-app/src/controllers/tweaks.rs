//! The page "Tweaks". The rows of the user interface hold the state, so nothing is kept twice.

use crate::{
    jobs,
    ui::{
        AppState, AppWindow, AreaRow, TweakIcon, TweakKind, TweakRow, TweakSection, TweakState,
        TweakView,
    },
};
use besen_core::{
    elevation::{self, ElevationError},
    lang::t,
    tr,
    tweaks::{self, Change, ConfirmedChanges, Host, Section, Tweak},
};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

pub fn connect(ui: &AppWindow) {
    let state = ui.global::<AppState>();
    let on = |action: fn(&AppWindow)| {
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                action(&ui);
            }
        }
    };
    state.on_load_tweaks(on(|ui| {
        // Coming back must neither disturb a running change nor lose a selection.
        let view = ui.global::<AppState>().get_tweaks();
        if view.sections.row_count() == 0 && view.state != TweakState::Working {
            load(ui, String::new());
        }
    }));
    state.on_select_recommended(on(|ui| select(ui, |tweak| tweak.recommended)));
    state.on_select_gaming(on(|ui| {
        select(ui, |tweak| tweak.section == Section::Gaming);
    }));
    state.on_reset_tweaks(on(|ui| {
        edit(ui, |row| row.checked = row.on);
    }));
    state.on_request_tweaks(on(request));
    state.on_back_to_tweaks(on(|ui| {
        change_view(ui, |view| {
            if view.state == TweakState::Confirming {
                view.state = TweakState::Ready;
            }
        });
    }));
    state.on_confirm_tweaks(on(run));
    let weak = ui.as_weak();
    state.on_toggle_tweak(move |id| {
        if let Some(ui) = weak.upgrade() {
            toggle(&ui, &id);
        }
    });
}

fn toggle(ui: &AppWindow, id: &str) {
    for section in ui.global::<AppState>().get_tweaks().sections.iter() {
        let wanted = |row: &TweakRow| row.id == id && row.enabled;
        let position = section.rows.iter().position(|row| wanted(&row));
        if let Some((index, mut row)) = position.and_then(|i| Some((i, section.rows.row_data(i)?)))
        {
            row.checked = !row.checked;
            // Replaces a single row, so the focus stays where it is.
            section.rows.set_row_data(index, row);
        }
    }
    count(ui);
}

/// The row of a tweak as the user has left it.
pub(super) fn row(ui: &AppWindow, id: &str) -> Option<TweakRow> {
    let sections = ui.global::<AppState>().get_tweaks().sections;
    sections
        .iter()
        .find_map(|section| section.rows.iter().find(|row| row.id == id))
}

fn change_view(ui: &AppWindow, action: impl FnOnce(&mut TweakView)) {
    let state = ui.global::<AppState>();
    let mut view = state.get_tweaks();
    action(&mut view);
    state.set_tweaks(view);
}

fn edit(ui: &AppWindow, action: impl Fn(&mut TweakRow)) {
    for section in ui.global::<AppState>().get_tweaks().sections.iter() {
        for index in 0..section.rows.row_count() {
            if let Some(mut row) = section.rows.row_data(index).filter(|row| row.enabled) {
                action(&mut row);
                section.rows.set_row_data(index, row);
            }
        }
    }
    count(ui);
}

/// Only adds check marks, so nothing the user has set gets lost.
fn select(ui: &AppWindow, wanted: fn(&Tweak) -> bool) {
    edit(ui, |row| {
        if tweaks::find(&row.id).is_some_and(wanted) {
            row.checked = true;
        }
    });
}

fn changed(ui: &AppWindow) -> Vec<TweakRow> {
    let sections = ui.global::<AppState>().get_tweaks().sections;
    let rows = sections
        .iter()
        .flat_map(|s| s.rows.iter().collect::<Vec<_>>());
    rows.filter(|row| row.enabled && row.checked != row.on)
        .collect()
}

fn changes_text(number: usize) -> String {
    if number == 1 {
        t("1 Änderung ausgewählt", "1 change selected").to_owned()
    } else {
        tr!("{} Änderungen ausgewählt", "{} changes selected", number)
    }
}

fn count(ui: &AppWindow) {
    let number = changed(ui).len();
    change_view(ui, |view| {
        view.changes = number as i32;
        view.summary = changes_text(number).into();
    });
    super::services::sync(ui);
}

fn request(ui: &AppWindow) {
    let rows = changed(ui);
    if rows.is_empty() || ui.global::<AppState>().get_tweaks().state != TweakState::Ready {
        return;
    }
    let is_service =
        |row: &TweakRow| tweaks::find(&row.id).is_some_and(|t| t.section == Section::Services);
    let area = |row: &TweakRow| AreaRow {
        name: row.name.clone(),
        amount: if row.removes {
            t("Wird entfernt", "Will be removed")
        } else if row.checked && is_service(row) {
            t("Wird abgeschaltet", "Will be turned off")
        } else if row.checked {
            t("Wird umgestellt", "Will be changed")
        } else {
            t("Zurück zum Standard", "Back to the default")
        }
        .into(),
        note: if row.checked {
            row.effect.clone()
        } else {
            Default::default()
        },
    };
    let areas: Vec<_> = rows.iter().map(area).collect();
    let admin = rows
        .iter()
        .any(|row| tweaks::find(&row.id).is_some_and(Tweak::needs_admin));
    let mut question = changes_text(rows.len()) + ".";
    if admin {
        question += t(
            " Windows fragt danach noch einmal um Erlaubnis.",
            " Windows will then ask for permission once more.",
        );
    }
    let removes = rows.iter().any(|row| row.removes);
    change_view(ui, |view| {
        view.areas = ModelRc::new(VecModel::from(areas));
        view.question = question.into();
        view.removes = removes;
        view.result = Default::default();
        view.state = TweakState::Confirming;
    });
}

#[cfg(debug_assertions)]
fn with_host<T>(action: impl FnOnce(&dyn Host) -> T) -> T {
    match crate::sandbox() {
        Some(drive) => action(&tweaks::Sandbox(
            std::path::Path::new(&drive).join(r"ProgramData\tweaks.json"),
        )),
        None => action(&tweaks::Windows),
    }
}

#[cfg(not(debug_assertions))]
fn with_host<T>(action: impl FnOnce(&dyn Host) -> T) -> T {
    action(&tweaks::Windows)
}

fn admin_available() -> bool {
    #[cfg(debug_assertions)]
    if crate::sandbox().is_some() {
        return true;
    }
    elevation::is_available().unwrap_or(false)
}

fn load(ui: &AppWindow, result: String) {
    change_view(ui, |view| view.state = TweakState::Loading);
    let work = || (with_host(tweaks::list), admin_available());
    let started = jobs::spawn("tweaks", ui.as_weak(), work, move |ui, found| {
        let (list, admin) = found.unwrap_or_default();
        show(&ui, &list, admin, &result);
    });
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
        show(ui, &[], false, "");
    }
}

fn show(ui: &AppWindow, list: &[(&'static Tweak, bool)], admin: bool, result: &str) {
    let problem = if list.is_empty() {
        t(
            "Die Einstellungen konnten nicht gelesen werden. Details stehen im Protokoll.",
            "The settings could not be read. See the log for details.",
        )
    } else if admin {
        ""
    } else {
        t(
            "Die grauen Punkte brauchen Administratorrechte. Dafür muss Vincents Besen unter „Programme“ installiert sein.",
            "The grey entries need administrator rights. For that, Vincents Besen must be installed in \"Program Files\".",
        )
    };
    let recommended: Vec<_> = list.iter().filter(|(tweak, _)| tweak.recommended).collect();
    let active = recommended.iter().filter(|(_, on)| *on).count();
    let sections = sections(list, admin);
    // The last app may just have been removed, together with its section.
    let state = ui.global::<AppState>();
    if state.get_tweak_tab() > sections.len() as i32 {
        state.set_tweak_tab(0);
    }
    change_view(ui, |view| {
        view.sections = ModelRc::new(VecModel::from(sections));
        view.progress = active as f32 / recommended.len().max(1) as f32;
        view.progress_text = tr!(
            "{} von {} Empfehlungen sind umgesetzt",
            "{} of {} recommendations are in place",
            active,
            recommended.len()
        )
        .into();
        view.problem = problem.into();
        view.result = result.into();
        view.state = TweakState::Ready;
    });
    count(ui);
}

fn sections(list: &[(&'static Tweak, bool)], admin: bool) -> Vec<TweakSection> {
    let kinds = [
        (
            Section::Distractions,
            TweakKind::Screen,
            t("Ruhe", "Peace"),
            t(
                "Microsoft beschreibt diese Schalter für Windows Pro. Auf Windows Home bewirken einzelne vielleicht nichts.",
                "Microsoft describes these settings for Windows Pro. On Windows Home, some may have no effect.",
            ),
        ),
        (
            Section::Privacy,
            TweakKind::Privacy,
            t("Privatsphäre", "Privacy"),
            t(
                "Windows verrät weniger über dich.",
                "Windows reveals less about you.",
            ),
        ),
        (
            Section::Gaming,
            TweakKind::Gaming,
            "Gaming",
            t(
                "Wunder gibt es keine: Am meisten bringen ein aktueller Grafiktreiber und wenige Programme im Hintergrund. Die Xbox-Dienste bleiben an, weil Spiele sie brauchen.",
                "There are no miracles: a current graphics driver and few programs in the background help the most. The Xbox services stay on, because games need them.",
            ),
        ),
        (
            Section::Services,
            TweakKind::Services,
            t("Dienste", "Services"),
            t(
                "Hier stehen nur Dienste, die laut Microsoft verzichtbar sind. Was gerade wirklich Leistung zieht, zeigt der Dienste-Scanner.",
                "Only services that Microsoft considers dispensable are listed here. The service scanner shows what really uses power right now.",
            ),
        ),
        (
            Section::Apps,
            TweakKind::Apps,
            "Apps",
            t(
                "Entfernt sie nur für dein Benutzerkonto. Hier stehen nur Apps, die auch installiert sind.",
                "Removes them for your user account only. Only apps that are installed are listed here.",
            ),
        ),
    ];
    let section = |(section, kind, title, note): (Section, TweakKind, &str, &str)| {
        let rows: Vec<_> = list
            .iter()
            .filter(|(tweak, _)| tweak.section == section)
            .map(|(tweak, on)| TweakRow {
                id: tweak.id.into(),
                name: tweak.name().into(),
                effect: tweak.effect().into(),
                icon: icon(tweak),
                on: *on,
                checked: *on,
                removes: !tweak.is_reversible(),
                enabled: admin || !tweak.needs_admin(),
            })
            .collect();
        let active = rows.iter().filter(|row| row.on).count();
        let active = if kind == TweakKind::Apps {
            tr!("{} installiert", "{} installed", rows.len())
        } else {
            tr!("{} von {} aktiv", "{} of {} active", active, rows.len())
        };
        (!rows.is_empty()).then(|| TweakSection {
            kind,
            active: active.into(),
            title: title.into(),
            note: note.into(),
            rows: ModelRc::new(VecModel::from(rows)),
        })
    };
    kinds.into_iter().filter_map(section).collect()
}

fn icon(tweak: &Tweak) -> TweakIcon {
    match tweak.id {
        "widgets" | "app-news" => TweakIcon::News,
        "highlights" => TweakIcon::Picture,
        "start-sites" | "app-bing" => TweakIcon::Globe,
        "start-recommended" | "app-todo" => TweakIcon::List,
        "feedback" | "app-feedback-hub" | "app-teams" => TweakIcon::Chat,
        "advertising" | "service-demo" => TweakIcon::Tag,
        "activity" => TweakIcon::Clock,
        "delivery" => TweakIcon::Download,
        "recall" => TweakIcon::Camera,
        "pointer" => TweakIcon::Mouse,
        "performance" => TweakIcon::Gauge,
        "recording" | "app-clipchamp" => TweakIcon::Record,
        "service-telemetry" => TweakIcon::Eye,
        "service-maps" | "service-location" => TweakIcon::Map,
        "service-fax" => TweakIcon::Printer,
        "service-media" => TweakIcon::Music,
        "service-wallet" | "service-nfc" => TweakIcon::Wallet,
        "service-links" => TweakIcon::Link,
        "app-solitaire" => TweakIcon::Gamepad,
        _ if tweak.section == Section::Apps => TweakIcon::Box,
        _ => TweakIcon::Gear,
    }
}

/// The settings that need administrator rights come first: if the user declines there, nothing at
/// all has been changed.
fn apply(changes: &ConfirmedChanges) -> Result<Vec<String>, ElevationError> {
    let mut failed = vec![];
    if !changes.part(true).is_empty() {
        #[cfg(debug_assertions)]
        let change = if crate::sandbox().is_some() {
            elevation::change_in_sandbox
        } else {
            elevation::change
        };
        #[cfg(not(debug_assertions))]
        let change = elevation::change;
        failed = change(changes)?;
    }
    failed.extend(with_host(|host| tweaks::apply_own(host, changes)));
    Ok(failed)
}

fn run(ui: &AppWindow) {
    // The confirmation has shown exactly these rows.
    if ui.global::<AppState>().get_tweaks().state != TweakState::Confirming {
        return;
    }
    let changes: Vec<_> = changed(ui)
        .iter()
        .map(|row| Change {
            id: row.id.to_string(),
            on: row.checked,
        })
        .collect();
    let number = changes.len();
    let changes = ConfirmedChanges::new(changes);
    change_view(ui, |view| view.state = TweakState::Working);
    let work = move || apply(&changes);
    let started = jobs::spawn("apply-tweaks", ui.as_weak(), work, move |ui, result| {
        match result {
            Ok(Ok(failed)) => load(&ui, report(number, &failed)),
            // Keeps the selection for another try.
            Ok(Err(ElevationError::Declined)) => change_view(&ui, |view| {
                view.state = TweakState::Ready;
                view.result = t(
                    "Es wurde nichts geändert, weil die Erlaubnis fehlt.",
                    "Nothing was changed, because the permission is missing.",
                )
                .into();
            }),
            other => {
                if let Ok(Err(error)) = other {
                    tracing::error!(%error, "settings could not be changed");
                }
                load(&ui, interrupted());
            }
        }
    });
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
        load(ui, interrupted());
    }
}

fn interrupted() -> String {
    t(
        "Das hat nicht geklappt. Die Liste zeigt, was jetzt gilt. Details stehen im Protokoll.",
        "That did not work. The list shows what applies now. See the log for details.",
    )
    .to_owned()
}

fn report(number: usize, failed: &[String]) -> String {
    if failed.is_empty() {
        return t(
            "Erledigt. Starte den Computer neu, damit alles wirkt.",
            "Done. Restart the computer so that everything takes effect.",
        )
        .to_owned();
    }
    let names: Vec<_> = failed
        .iter()
        .filter_map(|id| tweaks::find(id).map(Tweak::name))
        .collect();
    if failed.len() >= number {
        return tr!(
            "Es wurde nichts geändert. Windows hat abgelehnt: {}.",
            "Nothing was changed. Windows refused: {}.",
            names.join(", ")
        );
    }
    tr!(
        "{} von {} Änderungen erledigt. Nicht geklappt hat: {}. Starte den Computer neu, damit alles wirkt.",
        "{} of {} changes done. This did not work: {}. Restart the computer so that everything takes effect.",
        number.saturating_sub(failed.len()),
        number,
        names.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tweak_has_a_place() {
        let all: Vec<_> = tweaks::CATALOG.iter().map(|tweak| (tweak, false)).collect();
        let shown = |admin| -> Vec<TweakRow> {
            let sections = sections(&all, admin);
            let rows = sections
                .iter()
                .flat_map(|s| s.rows.iter().collect::<Vec<_>>());
            rows.collect()
        };
        assert_eq!(shown(true).len(), all.len());
        assert!(shown(true).iter().all(|row| row.enabled));
        for row in shown(false) {
            assert_eq!(row.enabled, !tweaks::find(&row.id).unwrap().needs_admin());
        }
    }

    #[test]
    fn report_names_what_did_not_work() {
        assert!(report(3, &[]).starts_with("Erledigt"));
        let text = report(3, &["service-fax".to_owned()]);
        assert!(text.starts_with("2 von 3") && text.contains("Fax"));
        assert!(report(1, &["service-fax".to_owned()]).starts_with("Es wurde nichts"));
    }
}
