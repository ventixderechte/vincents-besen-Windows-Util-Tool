use super::*;
use tempfile::TempDir;

fn sandbox() -> (TempDir, Sandbox) {
    let dir = TempDir::new().unwrap();
    let host = Sandbox(dir.path().join("windows.json"));
    (dir, host)
}

fn change(id: &str, on: bool) -> Change {
    Change {
        id: id.to_owned(),
        on,
    }
}

fn is_on(host: &Sandbox, id: &str) -> Option<bool> {
    let list = list(host);
    list.iter().find(|(t, _)| t.id == id).map(|(_, on)| *on)
}

#[test]
fn catalog_is_sound() {
    for (index, tweak) in CATALOG.iter().enumerate() {
        assert!(CATALOG[..index].iter().all(|other| other.id != tweak.id));
        for text in [tweak.name.0, tweak.name.1, tweak.effect.0, tweak.effect.1] {
            assert!(!text.trim().is_empty(), "{}", tweak.id);
        }
        if let Action::Policy(values) = tweak.action {
            assert!(!values.is_empty());
            for (key, _, _) in values {
                assert!(key.starts_with(r"SOFTWARE\Policies\Microsoft\"), "{key}");
            }
        }
    }
}

/// Microsoft advises against it, or games, printers, updates and protection depend on it.
#[test]
fn important_parts_of_windows_are_never_offered() {
    let services = [
        "SysMain",
        "WerSvc",
        "DPS",
        "Spooler",
        "WSearch",
        "wuauserv",
        "WinDefend",
        "mpssvc",
        "BITS",
        "XblAuthManager",
        "XblGameSave",
        "XboxNetApiSvc",
        "XboxGipSvc",
        "RemoteRegistry",
    ];
    let apps = [
        "Store",
        "Xbox",
        "Gaming",
        "Sticky",
        "Photos",
        "Calculator",
        "Notepad",
    ];
    for tweak in CATALOG {
        match tweak.action {
            Action::Service(name, _) => {
                assert!(
                    !services.iter().any(|s| s.eq_ignore_ascii_case(name)),
                    "{name}"
                );
            }
            Action::RemoveApp(name) => {
                assert!(!apps.iter().any(|app| name.contains(app)), "{name}");
            }
            _ => {}
        }
    }
}

#[test]
fn every_change_can_be_undone() {
    let (_dir, host) = sandbox();
    let before = list(&host);
    for (tweak, on) in before.iter().filter(|(tweak, _)| tweak.is_reversible()) {
        assert!(!on, "{}", tweak.id);
        assert!(apply(&host, &[(tweak, true)]).is_empty());
        assert_eq!(is_on(&host, tweak.id), Some(true));
        assert!(apply(&host, &[(tweak, false)]).is_empty());
        assert_eq!(is_on(&host, tweak.id), Some(false));
    }
    assert_eq!(host.service("DiagTrack").unwrap(), Some(Start::Automatic));
    assert_eq!(host.service("Fax").unwrap(), Some(Start::Manual));
}

#[test]
fn only_what_exists_is_offered() {
    let (_dir, host) = sandbox();
    assert_eq!(is_on(&host, "service-fax"), Some(false));
    assert_eq!(is_on(&host, "service-maps"), None);
    assert_eq!(is_on(&host, "app-news"), Some(false));
    assert_eq!(is_on(&host, "app-teams"), None);
}

#[test]
fn removed_app_is_gone_and_others_stay() {
    let (_dir, host) = sandbox();
    let changes = ConfirmedChanges::new(vec![change("app-news", true), change("highlights", true)]);
    assert!(apply_own(&host, &changes).is_empty());
    assert_eq!(host.apps().unwrap(), ["Clipchamp.Clipchamp", "Other.App"]);
    // Needs administrator rights and is left to the worker.
    assert_eq!(is_on(&host, "highlights"), Some(false));
}

#[test]
fn partly_set_policy_counts_as_off() {
    let (_dir, host) = sandbox();
    let key = r"SOFTWARE\Policies\Microsoft\Windows\System";
    host.set_policy(key, "EnableActivityFeed", Some(0)).unwrap();
    assert_eq!(is_on(&host, "activity"), Some(false));
}

#[test]
fn unknown_repeated_and_foreign_ids_are_refused() {
    assert!(resolve(&[change("highlights", true)], true).is_some());
    assert!(resolve(&[change("nope", true)], true).is_none());
    assert!(resolve(&[change("pointer", true)], true).is_none());
    assert!(
        resolve(
            &[change("highlights", true), change("highlights", false)],
            true
        )
        .is_none()
    );
}

/// Accepts everything and changes nothing.
struct Stubborn;

impl Host for Stubborn {
    fn policy(&self, _: &str, _: &str) -> Result<Option<u32>> {
        Ok(None)
    }
    fn set_policy(&self, _: &str, _: &str, _: Option<u32>) -> Result<()> {
        Ok(())
    }
    fn service(&self, _: &str) -> Result<Option<Start>> {
        Ok(Some(Start::Manual))
    }
    fn set_service(&self, _: &str, _: Start) -> Result<()> {
        Ok(())
    }
    fn pointer_precision(&self) -> Result<bool> {
        Ok(true)
    }
    fn set_pointer_precision(&self, _: bool) -> Result<()> {
        Ok(())
    }
    fn high_performance(&self) -> Result<Option<bool>> {
        Ok(None)
    }
    fn set_high_performance(&self, _: bool) -> Result<()> {
        Ok(())
    }
    fn apps(&self) -> Result<Vec<String>> {
        Ok(vec!["Microsoft.BingNews".to_owned()])
    }
    fn remove_app(&self, _: &str) -> Result<()> {
        Ok(())
    }
}

#[test]
fn success_is_only_reported_if_windows_really_changed() {
    let all: Vec<_> = CATALOG.iter().map(|tweak| (tweak, true)).collect();
    let failed = apply(&Stubborn, &all);
    assert!(failed.contains(&"highlights".to_owned()));
    assert!(failed.contains(&"service-fax".to_owned()));
    assert!(failed.contains(&"app-news".to_owned()));
}

/// Only reads. Run it by hand: `cargo test -p besen-core -- --ignored real_state --nocapture`.
#[test]
#[ignore = "reads the real computer"]
fn real_state() {
    let service = Windows.service("DiagTrack");
    assert!(matches!(service, Ok(Some(_))), "{service:?}");
    for (tweak, on) in list(&Windows) {
        println!("{} {}", if on { "x" } else { "-" }, tweak.id);
    }
}
