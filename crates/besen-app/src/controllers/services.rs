//! The search for busy services on the page "Tweaks". Only shows. Turning a service off happens
//! like every other tweak, with the same confirmation.

use super::{disk::model, tweaks::row as tweak_row};
use crate::{
    jobs,
    ui::{AppState, AppWindow, ServiceFilter, ServiceRow, ServiceState, ServiceView},
};
use besen_core::{
    format,
    lang::{self, Language, t},
    services::{self, Load, Maker, Service},
    tr, win,
};
use slint::{ComponentHandle, Model};

const FILTERS: [ServiceFilter; 4] = [
    ServiceFilter::Busy,
    ServiceFilter::Dispensable,
    ServiceFilter::Programs,
    ServiceFilter::All,
];

pub fn connect(ui: &AppWindow) {
    let state = ui.global::<AppState>();
    let weak = ui.as_weak();
    state.on_scan_services(move || {
        if let Some(ui) = weak.upgrade() {
            scan(&ui);
        }
    });
    let weak = ui.as_weak();
    state.on_filter_services(move |filter| {
        if let Some(ui) = weak.upgrade() {
            let state = ui.global::<AppState>();
            let view = state.get_services();
            state.set_services(filtered(view, filter));
        }
    });
    let weak = ui.as_weak();
    state.on_open_service_manager(move || {
        if let Some(ui) = weak.upgrade() {
            open_manager(&ui);
        }
    });
}

fn scan(ui: &AppWindow) {
    let state = ui.global::<AppState>();
    if state.get_services().state == ServiceState::Scanning {
        return;
    }
    state.set_services(ServiceView {
        state: ServiceState::Scanning,
        ..Default::default()
    });
    let started = jobs::spawn("services", ui.as_weak(), services::scan, |ui, result| {
        let view = match result {
            Ok(Ok(found)) => {
                tracing::info!(services = found.len(), "services measured");
                view(&found)
            }
            other => {
                if let Ok(Err(error)) = other {
                    tracing::error!(%error, "services could not be measured");
                }
                failed()
            }
        };
        ui.global::<AppState>().set_services(view);
        sync(&ui);
    });
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
        state.set_services(failed());
    }
}

fn failed() -> ServiceView {
    ServiceView {
        state: ServiceState::Ready,
        problem: t(
            "Die Dienste konnten nicht gemessen werden. Details stehen im Protokoll.",
            "The services could not be measured. See the log for details.",
        )
        .into(),
        ..Default::default()
    }
}

fn open_manager(ui: &AppWindow) {
    let started = jobs::spawn(
        "service-manager",
        ui.as_weak(),
        win::shell::open_service_manager,
        |ui, result| {
            let problem = if matches!(result, Ok(Ok(()))) {
                ""
            } else {
                if let Ok(Err(error)) = result {
                    tracing::warn!(%error, "service manager could not be opened");
                }
                t(
                    "Die Dienste-Verwaltung von Windows wurde nicht geöffnet. Du findest sie im Startmenü unter „Dienste“.",
                    "The service manager of Windows was not opened. You find it in the start menu under \"Services\".",
                )
            };
            ui.global::<AppState>().set_notice(problem.into());
        },
    );
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
    }
}

fn passes(filter: ServiceFilter, row: &ServiceRow) -> bool {
    match filter {
        ServiceFilter::Busy => row.busy,
        ServiceFilter::Dispensable => !row.tweak.is_empty(),
        ServiceFilter::Programs => row.program,
        ServiceFilter::All => true,
    }
}

fn filtered(view: ServiceView, filter: ServiceFilter) -> ServiceView {
    let rows = view.found.iter().filter(|row| passes(filter, row));
    ServiceView {
        filter,
        rows: model(rows.collect()),
        ..view
    }
}

fn view(found: &[Service]) -> ServiceView {
    let rows: Vec<_> = found.iter().map(row).collect();
    let count = |filter| rows.iter().filter(|row| passes(filter, row)).count() as i32;
    let counts = FILTERS.map(count);
    let view = ServiceView {
        state: ServiceState::Ready,
        summary: match counts[0] {
            0 => tr!(
                "{} Dienste laufen, keiner fällt auf",
                "{} services are running, none stands out",
                rows.len()
            ),
            1 => tr!(
                "{} Dienste laufen, einer fällt auf",
                "{} services are running, one stands out",
                rows.len()
            ),
            busy => tr!(
                "{} Dienste laufen, {} fallen auf",
                "{} services are running, {} stand out",
                rows.len(),
                busy
            ),
        }
        .into(),
        counts: model(counts.to_vec()),
        found: model(rows),
        ..Default::default()
    };
    // An empty list would look like a failure.
    let first = FILTERS
        .into_iter()
        .zip(counts)
        .find(|(_, count)| *count > 0);
    filtered(view, first.map_or(ServiceFilter::All, |(filter, _)| filter))
}

fn row(service: &Service) -> ServiceRow {
    let load = service.load.unwrap_or_default();
    let unknown = || t("nicht messbar", "not measurable").to_owned();
    let shown = |text: String| service.load.map_or_else(unknown, |_| text).into();
    ServiceRow {
        id: service.name.as_str().into(),
        name: service.display.as_str().into(),
        maker: match &service.maker {
            Maker::Windows => t("Gehört zu Windows", "Part of Windows").to_owned(),
            Maker::Device => t("Treiber eines Geräts", "Driver of a device").to_owned(),
            Maker::Program(name) => tr!("Von {name}", "By {name}"),
            Maker::Unsigned => t(
                "Hersteller unbekannt, nicht signiert",
                "Unknown maker, not signed",
            )
            .to_owned(),
            Maker::Unknown => t("Hersteller nicht lesbar", "Maker not readable").to_owned(),
        }
        .into(),
        suspicious: service.maker == Maker::Unsigned,
        busy: load.is_busy(),
        reason: reason(&load).into(),
        program: matches!(
            service.maker,
            Maker::Program(_) | Maker::Device | Maker::Unsigned
        ),
        cpu: shown(percent(load.cpu)),
        cpu_share: load.cpu / 100.0,
        memory: shown(format::bytes(load.memory)),
        transfer: shown(tr!("{}/s", "{}/s", format::bytes(load.transfer))),
        description: service.description.as_str().into(),
        advice: advice(service).into(),
        tweak: service.tweak.map_or("", |tweak| tweak.id).into(),
        ..Default::default()
    }
}

fn reason(load: &Load) -> String {
    let [cpu, memory, transfer] = load.stands_out();
    let reasons: Vec<_> = [
        (cpu, t("rechnet viel", "computes a lot")),
        (memory, t("belegt viel Speicher", "takes a lot of memory")),
        (transfer, t("bewegt viele Daten", "moves a lot of data")),
    ]
    .into_iter()
    .filter_map(|(stands_out, text)| stands_out.then_some(text))
    .collect();
    if reasons.is_empty() {
        return String::new();
    }
    tr!("Fällt auf: {}", "Stands out: {}", reasons.join(", "))
}

fn percent(value: f32) -> String {
    let text = format!("{value:.1} %");
    match lang::current() {
        Language::German => text.replace('.', ","),
        Language::English => text,
    }
}

/// Only says what is known. Sources: for the first group the service list for Windows IoT
/// Enterprise, for the search the page about its performance problems, both by Microsoft.
fn advice(service: &Service) -> String {
    let mut text = match (service.name.as_str(), service.tweak, &service.maker) {
        (_, Some(tweak), _) if tweak.recommended => tr!(
            "Verzichtbar. {}",
            "Dispensable. {}",
            tweak.effect()
        ),
        (_, Some(tweak), _) => tr!(
            "Für viele verzichtbar, aber beachte: {}",
            "Dispensable for many, but note: {}",
            tweak.effect()
        ),
        ("SysMain" | "WerSvc" | "DPS", ..) => t(
            "Anlassen: Microsoft rät davon ab, diesen Dienst abzuschalten.",
            "Leave it on: Microsoft advises against turning off this service.",
        )
        .to_owned(),
        ("WSearch", ..) => t(
            "Anlassen, wenn du die Windows-Suche benutzt. Zieht er dauerhaft viel, empfiehlt Microsoft, den Index neu aufzubauen oder Ordner auszuschließen.",
            "Leave it on if you use the search of Windows. If it is busy all the time, Microsoft recommends rebuilding the index or excluding folders.",
        )
        .to_owned(),
        (_, _, Maker::Windows) => t(
            "Lieber anlassen. Uns ist keine Angabe von Microsoft bekannt, dass er verzichtbar ist.",
            "Better leave it on. We know of no statement by Microsoft that it is dispensable.",
        )
        .to_owned(),
        (_, _, Maker::Device) => t(
            "Gehört zu einem Gerät. Abgeschaltet funktioniert es vielleicht nicht mehr richtig.",
            "Belongs to a device, which may no longer work properly without it.",
        )
        .to_owned(),
        (_, _, Maker::Program(_)) => t(
            "Gehört zu einem Programm, das jemand installiert hat. Brauchst du es nicht mehr, deinstalliere das Programm, dann verschwindet meist auch der Dienst.",
            "Belongs to a program that somebody has installed. If you no longer need it, uninstall the program. The service usually disappears with it.",
        )
        .to_owned(),
        (_, _, Maker::Unsigned | Maker::Unknown) => t(
            "Wir können nicht sagen, von wem er stammt. Im Zweifel anlassen und nachfragen.",
            "We cannot tell who made it. If in doubt, leave it on and ask somebody.",
        )
        .to_owned(),
    };
    if !service.shares_with.is_empty() {
        text += &tr!(
            " Die Werte gelten zusammen mit: {}.",
            " The values include: {}.",
            service.shares_with.join(", ")
        );
    }
    text
}

/// Shows on each service whether its tweak is selected.
pub(super) fn sync(ui: &AppWindow) {
    let view = ui.global::<AppState>().get_services();
    for rows in [&view.found, &view.rows] {
        for index in 0..rows.row_count() {
            let Some(mut row) = rows.row_data(index).filter(|row| !row.tweak.is_empty()) else {
                continue;
            };
            let tweak = tweak_row(ui, &row.tweak).unwrap_or_default();
            let new = (
                tweak.enabled && !tweak.on,
                tweak.checked && !tweak.on,
                tweak.on,
            );
            if new != (row.can_switch, row.chosen, row.off) {
                (row.can_switch, row.chosen, row.off) = new;
                // Replaces a single row, so opened details stay open.
                rows.set_row_data(index, row);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use besen_core::tweaks;

    fn service(name: &str, maker: Maker, cpu: f32) -> Service {
        Service {
            name: name.into(),
            display: name.into(),
            description: String::new(),
            maker,
            load: Some(Load {
                cpu,
                ..Default::default()
            }),
            shares_with: vec![],
            tweak: None,
        }
    }

    #[test]
    fn filters_show_what_they_promise() {
        let mut fax = service("Fax", Maker::Windows, 0.0);
        fax.tweak = tweaks::find("service-fax");
        let found = [
            service("Updater", Maker::Program("Somebody".into()), 0.0),
            service("SysMain", Maker::Windows, 99.0),
            fax,
        ];
        let view = view(&found);
        assert_eq!(view.counts.iter().collect::<Vec<_>>(), [1, 1, 1, 3]);
        for (filter, name) in [
            (ServiceFilter::Busy, "SysMain"),
            (ServiceFilter::Dispensable, "Fax"),
            (ServiceFilter::Programs, "Updater"),
        ] {
            let rows = filtered(view.clone(), filter).rows;
            assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), [name]);
        }
    }

    #[test]
    fn without_a_noticeable_service_the_list_is_not_empty() {
        let view = view(&[service("Quiet", Maker::Windows, 0.0)]);
        assert_eq!(
            (view.filter, view.rows.row_count()),
            (ServiceFilter::All, 1)
        );
    }

    #[test]
    fn what_could_not_be_measured_is_not_shown_as_zero() {
        let mut unknown = service("New", Maker::Windows, 0.0);
        unknown.load = None;
        assert_eq!(row(&unknown).cpu, "nicht messbar");
        assert_eq!(row(&service("Old", Maker::Windows, 3.25)).cpu, "3,2 %");
    }

    #[test]
    fn shared_values_are_marked() {
        let mut shared = service("A", Maker::Windows, 0.0);
        assert!(!advice(&shared).contains("zusammen"));
        shared.shares_with = vec!["B".into()];
        assert!(advice(&shared).ends_with("zusammen mit: B."));
    }
}
