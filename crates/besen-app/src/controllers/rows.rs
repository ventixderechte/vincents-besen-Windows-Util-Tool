//! Turns results of the core into texts and rows for the UI.

use crate::ui::{AreaRow, GroupRow, ItemRow, Page, ScanState, ScanView};
use besen_core::lang::t;
use besen_core::tr;
use besen_core::{
    clean::{CleanPlan, CleanReport, Group, Item, Status, WorkerState},
    elevation::ElevationError,
    format,
    fsops::walk::SkipReason,
    history::Cleanup,
};
use slint::{Model, ModelRc, VecModel};
use std::collections::BTreeMap;

pub fn progress(state: ScanState, files: u64) -> String {
    let files = count(files, t("Datei", "file"), t("Dateien", "files"));
    if state == ScanState::Cleaning {
        tr!(
            "Löschen läuft … {files} gelöscht",
            "Deleting … {files} deleted"
        )
    } else {
        tr!("Suche läuft … {files}", "Searching … {files}")
    }
}

pub fn waiting_for_consent() -> &'static str {
    t(
        "Windows fragt nach deiner Erlaubnis …",
        "Windows is asking for your permission …",
    )
}

/// Why the elevated search has no result. The search can be started again.
pub fn admin_problem(error: &ElevationError) -> String {
    match error {
        ElevationError::Declined => t(
            "Du hast die Rechte nicht erteilt. Die Bereiche wurden nicht durchsucht.",
            "You did not grant the rights. The areas were not searched.",
        ),
        ElevationError::Cancelled => t(
            "Die Suche mit Administratorrechten wurde abgebrochen.",
            "The search with administrator rights was cancelled.",
        ),
        _ => t(
            "Die Suche mit Administratorrechten hat nicht geklappt. Details stehen im Protokoll.",
            "The search with administrator rights did not work. See the log for details.",
        ),
    }
    .into()
}

/// The recycle bin does not tell whether an element is a file or a folder.
fn amount(number: u64, with_recycle_bin: bool) -> String {
    if with_recycle_bin {
        count(number, t("Element", "item"), t("Elemente", "items"))
    } else {
        count(number, t("Datei", "file"), t("Dateien", "files"))
    }
}

/// Windows does not tell the number of thumbnails, and empty folders have no files.
fn amount_and_size(files: u64, bytes: u64, with_recycle_bin: bool) -> String {
    if files == 0 {
        format::bytes(bytes)
    } else {
        format!(
            "{}, {}",
            amount(files, with_recycle_bin),
            format::bytes(bytes)
        )
    }
}

fn count(number: u64, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        format::number(number),
        if number == 1 { one } else { many }
    )
}

/// `items` holds the rows of each group. `missing` names groups that do not exist here.
pub fn result_view(
    page: Page,
    groups: &[Group],
    items: Vec<Vec<ItemRow>>,
    missing: &[String],
) -> ScanView {
    let summary = if groups.is_empty() && page == Page::Browser {
        t(
            "Es wurde kein unterstützter Browser mit Cache gefunden.",
            "No supported browser with a cache was found.",
        )
        .to_owned()
    } else {
        summary(groups)
    };
    let missing = if missing.is_empty() {
        String::new()
    } else {
        tr!(
            "Auf diesem Computer nicht vorhanden: {}",
            "Not present on this computer: {}",
            missing.join(", ")
        )
    };
    let rows: Vec<_> = groups
        .iter()
        .zip(items)
        .map(|(g, i)| group_row(g, i))
        .collect();
    ScanView {
        state: ScanState::Done,
        total: total(groups).into(),
        summary: summary.into(),
        missing: missing.into(),
        groups: ModelRc::new(VecModel::from(rows)),
        ..Default::default()
    }
}

fn total(groups: &[Group]) -> String {
    format::bytes(groups.iter().map(|group| group.bytes).sum())
}

fn summary(groups: &[Group]) -> String {
    let files = groups.iter().map(|group| group.files).sum();
    tr!(
        "gefunden in {}. Es wurde nichts verändert.",
        "found in {}. Nothing was changed.",
        amount(files, groups.iter().any(Group::is_recycle_bin))
    )
}

/// Replaces the rows of groups that the elevated worker has searched. The selection in all other
/// rows stays. `found` holds the position of each group and its new items.
pub fn add_elevated(view: &mut ScanView, groups: &[Group], found: Vec<(usize, Vec<ItemRow>)>) {
    for (index, items) in found {
        if let Some(group) = groups.get(index) {
            view.groups.set_row_data(index, group_row(group, items));
        }
    }
    view.total = total(groups).into();
    view.summary = summary(groups).into();
}

/// What the card about administrator rights says. Empty if there is no such area.
pub fn admin_hint(groups: &[Group], available: bool) -> String {
    let areas = groups
        .iter()
        .filter(|group| group.status == Status::NeedsAdmin)
        .count() as u64;
    let areas = match areas {
        0 => return String::new(),
        _ => count(
            areas,
            t("Bereich braucht", "area needs"),
            t("Bereiche brauchen", "areas need"),
        ),
    };
    if available {
        tr!(
            "{areas} Administratorrechte. Windows fragt dich vorher um Erlaubnis. Danach siehst du erst das Ergebnis, gelöscht wird noch nichts.",
            "{areas} administrator rights. Windows asks for your permission first. You will then see the result, nothing is deleted yet."
        )
    } else {
        tr!(
            "{areas} Administratorrechte. Das geht nur, wenn Vincents Besen unter „Programme“ installiert ist. An anderen Orten könnte ein fremdes Programm die App austauschen und diese Rechte missbrauchen.",
            "{areas} administrator rights. This only works if Vincents Besen is installed in “Program Files”. Anywhere else, another program could replace the app and misuse these rights."
        )
    }
}

/// Everything the user has to know before agreeing.
pub fn confirmation(plan: &CleanPlan, view: &mut ScanView) {
    let areas = plan.areas();
    let items = areas.iter().map(|area| area.items.len() as u64).sum();
    let files = areas.iter().map(|area| area.files()).sum();
    let bytes = areas.iter().map(|area| area.bytes()).sum();
    view.question = tr!(
        "{} mit {}, zusammen {}",
        "{} with {}, {} in total",
        count(items, t("Eintrag", "entry"), t("Einträge", "entries")),
        amount(files, areas.iter().any(|area| area.group.is_recycle_bin())),
        format::bytes(bytes)
    )
    .into();
    let rows: Vec<_> = areas
        .iter()
        .map(|area| {
            let personal = area.items.iter().filter(|item| item.personal).count() as u64;
            let mut note = area.group.effect.clone();
            if personal > 0 {
                note = tr!(
                    "Achtung: {} vielleicht eigene Dateien. {note}",
                    "Attention: {} files of your own. {note}",
                    count(
                        personal,
                        t("Eintrag enthält", "entry may contain"),
                        t("Einträge enthalten", "entries may contain")
                    )
                );
            }
            AreaRow {
                name: area.group.name.as_str().into(),
                amount: amount_and_size(area.files(), area.bytes(), area.group.is_recycle_bin())
                    .into(),
                note: note.into(),
            }
        })
        .collect();
    view.areas = ModelRc::new(VecModel::from(rows));
    view.state = ScanState::Confirming;
}

pub fn report_view(report: &CleanReport) -> ScanView {
    let files: u64 = report.areas.iter().map(|area| area.files).sum();
    let bytes = report.areas.iter().map(|area| area.bytes).sum();
    let skipped: u64 = report
        .areas
        .iter()
        .flat_map(|area| area.skipped.values())
        .sum();
    let items = report.areas.iter().map(|area| area.items).sum();
    let mut summary = tr!(
        "{} gelöscht, insgesamt {}.",
        "{} deleted, {} in total.",
        count(items, t("Eintrag", "entry"), t("Einträge", "entries")),
        amount(files, report.areas.iter().any(|area| area.is_recycle_bin))
    );
    if skipped > 0 {
        summary += &tr!(
            " {} ganz oder teilweise stehen.",
            " {} left in place completely or partly.",
            count(
                skipped,
                t("Eintrag blieb", "entry was"),
                t("Einträge blieben", "entries were")
            )
        );
    }
    if report.cancelled {
        summary += t(
            " Du hast abgebrochen, der Rest ist unverändert.",
            " You cancelled, the rest is unchanged.",
        );
    }
    if report.worker == WorkerState::Gone {
        summary += t(
            " Der Helfer mit Administratorrechten war schon beendet, in seinen Bereichen wurde nichts gelöscht. Suche erneut, um es noch einmal zu versuchen.",
            " The helper with administrator rights had already ended, nothing was deleted in its areas. Search again to retry.",
        );
    }
    if report.worker == WorkerState::Lost {
        summary += t(
            " Die Verbindung zum Helfer mit Administratorrechten ist abgebrochen. Was er noch gelöscht hat, ist unbekannt. Suche erneut, um den Stand zu sehen.",
            " The connection to the helper with administrator rights was lost. What it still deleted is unknown. Search again to see the current state.",
        );
    }
    let rows: Vec<_> = report
        .areas
        .iter()
        .map(|area| AreaRow {
            name: area.name.as_str().into(),
            amount: amount_and_size(area.files, area.bytes, area.is_recycle_bin).into(),
            note: skipped_text(&area.skipped).into(),
        })
        .collect();
    ScanView {
        state: ScanState::Cleaned,
        total: tr!("{} freigegeben", "{} freed", format::bytes(bytes)).into(),
        summary: summary.into(),
        areas: ModelRc::new(VecModel::from(rows)),
        ..Default::default()
    }
}

pub fn last_cleanup(entry: Option<&Cleanup>) -> String {
    match entry {
        Some(entry) => tr!(
            "{}: {} gelöscht, {} freigegeben",
            "{}: {} deleted, {} freed",
            entry.time,
            amount(
                entry.files,
                entry.areas.iter().any(|id| id == "windows.recycle-bin")
            ),
            format::bytes(entry.bytes)
        ),
        None => t(
            "Bisher wurde nichts gereinigt.",
            "Nothing has been cleaned yet.",
        )
        .into(),
    }
}

fn group_row(group: &Group, items: Vec<ItemRow>) -> GroupRow {
    let files = if group.files == 0 {
        count(
            items.len() as u64,
            t("Eintrag", "entry"),
            t("Einträge", "entries"),
        )
    } else {
        amount(group.files, group.is_recycle_bin())
    };
    let (size, note, attention) = match group.status {
        Status::NeedsAdmin => (
            "–".to_owned(),
            t(
                "Braucht Administratorrechte, noch nicht durchsucht.",
                "Needs administrator rights, not searched yet.",
            )
            .into(),
            false,
        ),
        Status::Failed => (
            "–".to_owned(),
            t(
                "Konnte nicht durchsucht werden. Details stehen im Protokoll.",
                "Could not be searched. See the log for details.",
            )
            .into(),
            true,
        ),
        Status::InUse => (
            format::bytes(group.bytes),
            tr!(
                "{files}. Der Browser läuft gerade.",
                "{files}. The browser is running."
            ),
            true,
        ),
        Status::Searched | Status::Missing if group.files == 0 && items.is_empty() => (
            format::bytes(0),
            t("Nichts gefunden.", "Nothing found.").into(),
            false,
        ),
        Status::Searched | Status::Missing => {
            let personal = items.iter().filter(|item| item.personal).count() as u64;
            let mut note = files;
            if personal > 0 {
                note += &tr!(
                    ". {} vielleicht eigene Dateien, Auswahl nur in den Details.",
                    ". {} files of your own, select them in the details only.",
                    count(
                        personal,
                        t("Eintrag enthält", "entry may contain"),
                        t("Einträge enthalten", "entries may contain")
                    )
                );
            }
            (format::bytes(group.bytes), note, false)
        }
    };
    let skipped = skipped_text(&group.skipped);
    let (checked, partial) = selection_state(items.iter());
    GroupRow {
        name: group.name.as_str().into(),
        description: group.description.as_str().into(),
        effect: group.effect.as_str().into(),
        size: size.into(),
        note: note.into(),
        attention,
        // The recycle bin is one item without details.
        openable: items.iter().any(|item| !item.detail.is_empty()) || !skipped.is_empty(),
        selectable: group.is_cleanable(),
        checked,
        partial,
        skipped: skipped.into(),
        items: ModelRc::new(VecModel::from(items)),
    }
}

/// Whether all or at least one of the items are selected.
pub fn selection_state<'a>(items: impl Iterator<Item = &'a ItemRow>) -> (bool, bool) {
    let (mut all, mut any) = (true, false);
    for item in items {
        all &= item.checked;
        any |= item.checked;
    }
    (all && any, any)
}

/// Selects everything except possibly personal items, or nothing if that is already the case.
pub fn toggle_all(items: &ModelRc<ItemRow>) {
    let select = items.iter().any(|item| !item.checked && !item.personal);
    for (i, mut item) in items.iter().enumerate() {
        let checked = if select {
            item.checked || !item.personal
        } else {
            false
        };
        if item.checked != checked {
            item.checked = checked;
            items.set_row_data(i, item);
        }
    }
}

fn skipped_text(skipped: &BTreeMap<SkipReason, u64>) -> String {
    let reasons: Vec<_> = skipped
        .iter()
        .map(|(reason, number)| format!("{} {}", format::number(*number), reason_text(*reason)))
        .collect();
    if reasons.is_empty() {
        String::new()
    } else {
        tr!("Übersprungen: {}", "Skipped: {}", reasons.join(", "))
    }
}

fn reason_text(reason: SkipReason) -> &'static str {
    match reason {
        SkipReason::AccessDenied => t("ohne Zugriff", "without access"),
        SkipReason::TooRecent => t("zu neu", "too recent"),
        SkipReason::Protected => t("geschützt", "protected"),
        SkipReason::Link => t("als Verknüpfung", "as links"),
        SkipReason::CloudFile => t("nur in der Cloud", "only in the cloud"),
        SkipReason::SystemFile => t("als Systemdatei", "as system files"),
        SkipReason::TooDeep => t("zu tief verschachtelt", "nested too deeply"),
        SkipReason::Changed => t("inzwischen verändert", "changed meanwhile"),
        SkipReason::InUse => t("in Benutzung", "in use"),
        SkipReason::ReadOnly => t("schreibgeschützt", "read-only"),
        SkipReason::NoRecycleBin => t("ohne Papierkorb", "without recycle bin"),
        SkipReason::BinFull => t("wegen vollem Papierkorb", "because the recycle bin is full"),
        SkipReason::LastCopy => t("als letzte Kopie", "as the last copy"),
        SkipReason::Renamed => t("umbenannt", "renamed"),
        SkipReason::Io => t("nicht lesbar", "unreadable"),
    }
}

/// Items with possibly personal content are never preselected.
pub fn item_row(group: &Group, item: &Item) -> ItemRow {
    let checked = group.enabled_by_default && group.is_cleanable() && !item.personal;
    if !item.path.is_absolute() {
        return ItemRow {
            name: item.path.to_string_lossy().as_ref().into(),
            size: format::bytes(item.bytes).into(),
            checked,
            ..Default::default()
        };
    }
    let name = item.path.file_name().unwrap_or(item.path.as_os_str());
    let folder = item.path.parent().unwrap_or(&item.path);
    let age = match item.age_days {
        0 => t("heute geändert", "changed today").to_owned(),
        days => tr!(
            "seit {} unverändert",
            "unchanged for {}",
            count(days.into(), t("Tag", "day"), t("Tagen", "days"))
        ),
    };
    let mut detail = String::new();
    if item.personal {
        detail += t(
            "Enthält vielleicht eigene Dateien, ",
            "May contain files of your own, ",
        );
    }
    if item.is_dir {
        detail += &tr!(
            "Ordner mit {}, ",
            "Folder with {}, ",
            count(item.files, t("Datei", "file"), t("Dateien", "files"))
        );
    }
    detail += &tr!("{age}, in {}", "{age}, in {}", folder.display());
    ItemRow {
        name: name.to_string_lossy().as_ref().into(),
        detail: detail.into(),
        size: format::bytes(item.bytes).into(),
        personal: item.personal,
        checked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use besen_core::{
        clean::{AreaReport, scan_rules},
        fsops::{protect::Protection, walk::ScanControl},
        paths::KnownFolders,
        rules::{RuleSet, Scope},
    };

    fn row(personal: bool, checked: bool) -> ItemRow {
        ItemRow {
            detail: "d".into(),
            personal,
            checked,
            ..Default::default()
        }
    }

    fn report(skipped: &[(SkipReason, u64)], cancelled: bool) -> CleanReport {
        CleanReport {
            areas: vec![AreaReport {
                id: "a".into(),
                name: "A".into(),
                is_recycle_bin: false,
                items: 7,
                files: 1200,
                bytes: 2048,
                skipped: skipped.iter().copied().collect(),
            }],
            cancelled,
            worker: WorkerState::Fine,
        }
    }

    #[test]
    fn no_browser_is_said_plainly() {
        let view = result_view(Page::Browser, &[], vec![], &[]);
        assert!(view.summary.contains("kein unterstützter Browser"));
    }

    #[test]
    fn missing_groups_are_named() {
        let view = result_view(Page::Junk, &[], vec![], &["A".into(), "B".into()]);
        assert_eq!(view.missing, "Auf diesem Computer nicht vorhanden: A, B");
    }

    #[test]
    fn report_names_what_was_left() {
        let view = report_view(&report(
            &[(SkipReason::InUse, 1), (SkipReason::ReadOnly, 2)],
            true,
        ));
        assert_eq!(view.total, "2,0 KB freigegeben");
        assert_eq!(
            view.summary,
            "7 Einträge gelöscht, insgesamt 1.200 Dateien. 3 Einträge blieben ganz oder teilweise stehen. Du hast abgebrochen, der Rest ist unverändert."
        );
        let area = view.areas.row_data(0).unwrap();
        assert_eq!(
            area.note,
            "Übersprungen: 2 schreibgeschützt, 1 in Benutzung"
        );
        assert_eq!(
            report_view(&report(&[], false)).summary,
            "7 Einträge gelöscht, insgesamt 1.200 Dateien."
        );
    }

    #[test]
    fn a_lost_worker_is_not_reported_as_success() {
        let mut report = report(&[], false);
        report.worker = WorkerState::Lost;
        assert!(report_view(&report).summary.contains("ist unbekannt"));
        report.worker = WorkerState::Gone;
        assert!(report_view(&report).summary.contains("nichts gelöscht"));
    }

    #[test]
    fn administrator_rights_are_explained_only_when_needed() {
        let mut rules = RuleSet::built_in().unwrap().rules;
        rules.retain(|rule| rule.scope == Scope::Machine);
        let folders = KnownFolders::below(std::path::Path::new(r"Q:\"));
        let protection = Protection::new(&folders);
        let groups = scan_rules(&rules, &folders, &protection, &ScanControl::default());
        assert!(
            admin_hint(&groups, true)
                .starts_with("3 Bereiche brauchen Administratorrechte. Windows fragt")
        );
        assert!(admin_hint(&groups, false).contains("unter „Programme“ installiert"));
        assert_eq!(admin_hint(&[], true), "");
    }

    #[test]
    fn elevated_results_keep_the_other_rows() {
        let mut rules = RuleSet::built_in().unwrap().rules;
        rules.retain(|rule| rule.scope == Scope::Machine);
        let folders = KnownFolders::below(std::path::Path::new(r"Q:\"));
        let protection = Protection::new(&folders);
        let mut groups = scan_rules(&rules, &folders, &protection, &ScanControl::default());
        let mut view = result_view(Page::Junk, &groups, vec![vec![]; 3], &[]);
        let mut first = view.groups.row_data(0).unwrap();
        first.checked = true;
        view.groups.set_row_data(0, first);
        groups[2].status = Status::Searched;
        groups[2].bytes = 2048;
        add_elevated(&mut view, &groups, vec![(2, vec![row(false, false)])]);
        assert!(view.groups.row_data(0).unwrap().checked);
        assert_eq!(view.groups.row_data(2).unwrap().size, "2,0 KB");
        assert_eq!(view.total, "2,0 KB");
    }

    #[test]
    fn selecting_a_group_leaves_personal_items_out() {
        let rows = vec![row(false, false), row(true, false), row(false, true)];
        let items = ModelRc::new(VecModel::from(rows));
        let checked =
            |items: &ModelRc<ItemRow>| items.iter().map(|i| i.checked).collect::<Vec<_>>();
        toggle_all(&items);
        assert_eq!(checked(&items), [true, false, true]);
        toggle_all(&items);
        assert_eq!(checked(&items), [false, false, false]);
        // A personal item that the user selected stays selected.
        items.set_row_data(1, row(true, true));
        toggle_all(&items);
        assert_eq!(checked(&items), [true, true, true]);
    }

    #[test]
    fn selection_state_tells_all_some_and_none_apart() {
        let state = |rows: &[ItemRow]| selection_state(rows.iter());
        assert_eq!(state(&[row(false, true)]), (true, true));
        assert_eq!(state(&[row(false, true), row(true, false)]), (false, true));
        assert_eq!(state(&[row(false, false)]), (false, false));
        assert_eq!(state(&[]), (false, false));
    }

    #[test]
    fn last_cleanup_is_described() {
        let entry = Cleanup {
            time: "25.12.2026, 01:05".into(),
            files: 1,
            bytes: 1024,
            areas: vec![],
        };
        assert_eq!(
            last_cleanup(Some(&entry)),
            "25.12.2026, 01:05: 1 Datei gelöscht, 1,0 KB freigegeben"
        );
        assert_eq!(last_cleanup(None), "Bisher wurde nichts gereinigt.");
    }
}
