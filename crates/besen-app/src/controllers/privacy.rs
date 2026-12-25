//! The page "Privatsphäre".

use crate::{
    jobs,
    ui::{AppState, AppWindow, PrivacyState, PrivacyView},
};
use besen_core::lang::t;
use besen_core::tr;
use besen_core::{
    format,
    privacy::{self, Cleared, Confirmed, Host},
};
use slint::ComponentHandle;

fn failed() -> &'static str {
    t(
        "Das hat nicht geklappt. Details stehen im Protokoll.",
        "That did not work. See the log for details.",
    )
}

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
    state.on_prepare_privacy(on(|ui| {
        change(ui, |view| view.returned = false);
        count(ui);
    }));
    state.on_back_to_privacy(on(|ui| {
        change(ui, |view| {
            if view.state == PrivacyState::Confirming {
                view.returned = true;
                view.state = PrivacyState::Idle;
            }
        });
    }));
    state.on_confirm_privacy(on(run));
    state.on_request_privacy(on(|ui| {
        change(ui, |view| {
            if view.state == PrivacyState::Idle {
                view.state = PrivacyState::Confirming;
            }
        });
    }));
}

fn change(ui: &AppWindow, action: impl FnOnce(&mut PrivacyView)) {
    let state = ui.global::<AppState>();
    let mut view = state.get_privacy();
    action(&mut view);
    state.set_privacy(view);
}

/// Shows how long the list is right now.
fn count(ui: &AppWindow) {
    let started = jobs::spawn(
        "recent-items",
        ui.as_weak(),
        || host().recent_items(),
        |ui, result| {
            let text = match result {
                Ok(Ok(count)) => count_text(count),
                Ok(Err(error)) => {
                    tracing::warn!(%error, "recent items could not be counted");
                    t("Anzahl nicht ermittelbar", "Number unknown").into()
                }
                Err(jobs::Crashed) => t("Anzahl nicht ermittelbar", "Number unknown").into(),
            };
            change(&ui, |view| view.recent = text.into());
        },
    );
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
    }
}

fn run(ui: &AppWindow) {
    if ui.global::<AppState>().get_privacy().state != PrivacyState::Confirming {
        return;
    }
    let confirmed = Confirmed::by_user();
    change(ui, |view| {
        view.returned = true;
        view.state = PrivacyState::Working;
        view.result = "".into();
    });
    let started = jobs::spawn(
        "privacy",
        ui.as_weak(),
        move || privacy::clear_recent(confirmed, host().as_ref()),
        move |ui, result| {
            let text = match result {
                Ok(Ok(cleared)) => cleared_text(cleared),
                Ok(Err(error)) => {
                    tracing::error!(%error, "recent items could not be cleared");
                    failed().into()
                }
                Err(jobs::Crashed) => failed().into(),
            };
            finish(&ui, &text);
            count(&ui);
        },
    );
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
        finish(ui, failed());
    }
}

fn finish(ui: &AppWindow, text: &str) {
    change(ui, |view| {
        view.state = PrivacyState::Idle;
        view.result = text.into();
    });
}

fn count_text(count: u64) -> String {
    match count {
        0 => t("Zurzeit leer", "Currently empty").into(),
        1 => t("Zurzeit 1 Eintrag", "Currently 1 entry").into(),
        n => tr!(
            "Zurzeit {} Einträge",
            "Currently {} entries",
            format::number(n)
        ),
    }
}

fn cleared_text(cleared: Cleared) -> String {
    match cleared {
        Cleared {
            before: 0,
            after: 0,
        } => t("Die Liste war schon leer.", "The list was already empty.").into(),
        Cleared { after: 0, .. } => {
            t("Die Liste ist geleert.", "The list has been cleared.").into()
        }
        Cleared { before, after } if after < before => tr!(
            "Windows hat {} Einträge entfernt, {} sind noch da.",
            "Windows removed {} entries, {} are still there.",
            format::number(before - after),
            format::number(after)
        ),
        Cleared { .. } => t(
            "Windows hat die Liste nicht geleert.",
            "Windows did not clear the list.",
        )
        .into(),
    }
}

/// On the artificial drive of development builds, the real lists stay untouched.
fn host() -> Box<dyn Host> {
    #[cfg(debug_assertions)]
    if crate::sandbox().is_some() {
        return Box::new(rehearsal::Rehearsal);
    }
    Box::new(privacy::WindowsHost)
}

#[cfg(debug_assertions)]
mod rehearsal {
    use super::Host;
    use besen_core::Result;
    use std::sync::atomic::{AtomicU64, Ordering};

    static ITEMS: AtomicU64 = AtomicU64::new(12);

    pub struct Rehearsal;

    impl Host for Rehearsal {
        fn recent_items(&self) -> Result<u64> {
            Ok(ITEMS.load(Ordering::Relaxed))
        }

        fn clear_recent_items(&self) {
            ITEMS.store(0, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn success_is_only_claimed_if_the_list_is_empty() {
        let text = |before, after| cleared_text(Cleared { before, after });
        assert_eq!(text(5, 0), "Die Liste ist geleert.");
        assert_eq!(text(0, 0), "Die Liste war schon leer.");
        assert_eq!(text(5, 5), "Windows hat die Liste nicht geleert.");
        // Something new was opened meanwhile.
        assert_eq!(text(5, 6), "Windows hat die Liste nicht geleert.");
        assert_eq!(
            text(1200, 100),
            "Windows hat 1.100 Einträge entfernt, 100 sind noch da."
        );
    }
}
