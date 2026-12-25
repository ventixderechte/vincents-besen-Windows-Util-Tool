//! The page "Programmreste". Only shows, changes nothing.

use super::disk::{files_text, model, show_in_explorer};
use crate::{
    jobs,
    ui::{AppState, AppWindow, LeftoverRow, LeftoverView, LoadState},
};
use besen_core::{
    format,
    fsops::walk::ScanControl,
    lang::t,
    leftovers::{self, Found, Leftover},
    tr,
};
use slint::{ComponentHandle, Model};
use std::path::Path;

/// Nobody goes through more, and the largest come first.
const MAX_ROWS: usize = 100;

pub fn connect(ui: &AppWindow) {
    let state = ui.global::<AppState>();
    let weak = ui.as_weak();
    state.on_find_leftovers(move || {
        if let Some(ui) = weak.upgrade() {
            find(&ui);
        }
    });
    let weak = ui.as_weak();
    state.on_show_leftover(move |index| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let rows = ui.global::<AppState>().get_leftovers().rows;
        if let Some(row) = usize::try_from(index).ok().and_then(|i| rows.row_data(i)) {
            show_in_explorer(&ui, Path::new(row.path.as_str()).to_owned());
        }
    });
}

fn find(ui: &AppWindow) {
    let state = ui.global::<AppState>();
    if state.get_leftovers().state == LoadState::Loading {
        return;
    }
    state.set_leftovers(LeftoverView {
        state: LoadState::Loading,
        ..Default::default()
    });
    let started = jobs::spawn(
        "leftovers",
        ui.as_weak(),
        || {
            let folders = crate::known_folders()?;
            leftovers::find(&folders, &ScanControl::default())
        },
        |ui, result| {
            let view = match result {
                Ok(Ok(found)) => {
                    let found = found.unwrap_or_default();
                    tracing::info!(
                        folders = found.folders.len(),
                        unreadable = found.unreadable,
                        "search for leftovers finished"
                    );
                    view(&found)
                }
                Ok(Err(error)) => {
                    tracing::error!(%error, "search for leftovers failed");
                    failed()
                }
                Err(jobs::Crashed) => failed(),
            };
            ui.global::<AppState>().set_leftovers(view);
        },
    );
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
        state.set_leftovers(failed());
    }
}

fn failed() -> LeftoverView {
    LeftoverView {
        state: LoadState::Ready,
        problem: t(
            "Die Suche hat nicht geklappt. Details stehen im Protokoll.",
            "The search did not work. See the log for details.",
        )
        .into(),
        ..Default::default()
    }
}

fn view(found: &Found) -> LeftoverView {
    let bytes = format::bytes(found.folders.iter().map(|f| f.bytes).sum());
    let summary = match found.folders.len() {
        0 => t("Nichts Auffälliges gefunden", "Nothing noticeable found").into(),
        1 => tr!("1 Ordner, {}", "1 folder, {}", bytes),
        n if n > MAX_ROWS => tr!(
            "{} Ordner, zusammen {}. Gezeigt werden die {MAX_ROWS} größten.",
            "{} folders, {} in total. Showing the {MAX_ROWS} largest.",
            format::number(n as u64),
            bytes
        ),
        n => tr!(
            "{} Ordner, zusammen {}",
            "{} folders, {} in total",
            n,
            bytes
        ),
    };
    let problem = match found.unreadable {
        0 => String::new(),
        1 => t(
            "1 Ordner war nicht vollständig lesbar und fehlt in der Liste.",
            "1 folder could not be read completely and is not listed.",
        )
        .into(),
        n => tr!(
            "{} Ordner waren nicht vollständig lesbar und fehlen in der Liste.",
            "{} folders could not be read completely and are not listed.",
            format::number(n)
        ),
    };
    LeftoverView {
        state: LoadState::Ready,
        summary: summary.into(),
        problem: problem.into(),
        rows: model(found.folders.iter().take(MAX_ROWS).map(row).collect()),
    }
}

fn row(folder: &Leftover) -> LeftoverRow {
    let name = folder.path.file_name().unwrap_or_default();
    LeftoverRow {
        name: name.to_string_lossy().as_ref().into(),
        detail: tr!(
            "{}, seit {} Tagen unverändert",
            "{}, unchanged for {} days",
            files_text(folder.files),
            format::number(folder.age_days.into())
        )
        .into(),
        path: folder.path.to_string_lossy().as_ref().into(),
        size: format::bytes(folder.bytes).into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_counted_and_described() {
        let folder = Leftover {
            path: r"C:\Data\OldGame".into(),
            files: 2,
            bytes: 2048,
            age_days: 1200,
        };
        let mut found = Found {
            folders: vec![folder.clone()],
            unreadable: 0,
        };
        let shown = view(&found);
        assert_eq!(shown.summary, "1 Ordner, 2,0 KB");
        assert_eq!(shown.problem, "");
        let first = shown.rows.row_data(0).unwrap();
        assert_eq!(first.name, "OldGame");
        assert_eq!(first.detail, "2 Dateien, seit 1.200 Tagen unverändert");
        found.folders = vec![folder; 150];
        found.unreadable = 2;
        let shown = view(&found);
        assert_eq!(shown.rows.row_count(), MAX_ROWS);
        assert!(shown.summary.contains("150 Ordner") && !shown.problem.is_empty());
        assert_eq!(
            view(&Found::default()).summary,
            "Nichts Auffälliges gefunden"
        );
    }
}
