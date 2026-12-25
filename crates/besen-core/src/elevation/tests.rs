use super::{
    protocol::{REQUEST_LIMIT, RESPONSE_LIMIT, Request, Response, receive, send},
    watchdog::{LIMITS, Limits, Watchdog},
    *,
};
use crate::{
    clean::{CleanPlan, Group, Status, WorkerState},
    fsops::walk::{ScanControl, SkipReason},
    rules::{Rule, RuleSet},
    tweaks::{Change, ConfirmedChanges, Host, Sandbox, Start},
    win::{
        elevate::Process,
        pipe::{Clients, PipeName, connect},
    },
};
use std::{
    fs,
    io::{Read, Write},
    time::Duration,
};
use tempfile::TempDir;

struct Fixture {
    dir: TempDir,
    folders: KnownFolders,
    rules: Vec<Rule>,
    limits: Limits,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let folders = KnownFolders::below(dir.path());
        for path in [
            r"Windows\Minidump\a.dmp",
            r"Windows\Minidump\b.dmp",
            r"Windows\Minidump\keep.txt",
            r"Windows\System32\kernel.dmp",
            r"ProgramData\Microsoft\Windows\WER\ReportQueue\x\Report.wer",
        ] {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, vec![1u8; 5000]).unwrap();
        }
        Self {
            dir,
            folders,
            rules: RuleSet::built_in().unwrap().rules,
            limits: LIMITS,
        }
    }

    fn host(&self) -> Sandbox {
        Sandbox(self.dir.path().join("tweaks.json"))
    }

    fn exists(&self, path: &str) -> bool {
        self.dir.path().join(path).exists()
    }

    /// Runs the worker in a thread, connected through a real pipe.
    fn with_worker<T>(
        &self,
        action: impl FnOnce(Server) -> T,
    ) -> (T, std::result::Result<(), ElevationError>) {
        let name = PipeName::random().unwrap();
        let mut server = Server::create(&name, Clients::SameUser, Duration::from_secs(20)).unwrap();
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let mut stream = connect(&name).unwrap();
                let watchdog = Watchdog::start(self.limits, || {}).unwrap();
                worker::serve(
                    &mut stream,
                    &self.rules,
                    &self.folders,
                    &self.host(),
                    &watchdog,
                )
            });
            server.accept(Process::current().unwrap()).unwrap();
            let result = action(server);
            (result, worker.join().unwrap())
        })
    }

    /// Sends requests as a hostile application could.
    fn refuses(&self, requests: &[Request]) {
        let ((), result) = self.with_worker(|mut server| {
            for request in requests {
                send(&mut server, request).unwrap();
            }
            // Whatever comes, it must not be a cleanup.
            while let Ok(response) = receive::<Response>(&mut server, RESPONSE_LIMIT) {
                assert!(
                    matches!(response, Response::Progress { .. } | Response::Found(_)),
                    "{response:?}"
                );
            }
        });
        assert!(result.is_err(), "{requests:?}");
        assert!(self.exists(r"Windows\Minidump\a.dmp"));
    }
}

fn link_folder(link: &Path, target: &Path) {
    let status = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([link, target])
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

fn names(group: &Group) -> Vec<String> {
    let name = |path: &PathBuf| path.file_name().unwrap().to_string_lossy().into_owned();
    group.items.iter().map(|item| name(&item.path)).collect()
}

fn dumps() -> String {
    "windows.kernel-dumps".to_owned()
}

#[test]
fn worker_searches_and_deletes_only_the_selected_items() {
    let f = Fixture::new();
    let (report, result) = f.with_worker(|server| {
        let control = ScanControl::default();
        let (session, groups) = Session::search(server, &f.rules, &control).unwrap();
        let ids: Vec<_> = groups.iter().map(|group| group.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "windows.system-temp",
                "windows.error-reports",
                "windows.kernel-dumps"
            ]
        );
        assert_eq!(groups[0].status, Status::Missing);
        assert_eq!(names(&groups[1]), ["x"]);
        assert_eq!(names(&groups[2]), ["a.dmp", "b.dmp"]);
        assert!(groups[2].is_elevated() && groups[2].is_cleanable());
        assert!(f.exists(r"Windows\Minidump\a.dmp"));

        let selection = vec![[].into(), [].into(), [1].into()];
        let plan = CleanPlan::new(groups.into(), selection).confirm();
        assert!(plan.needs_elevation());
        clean(Some(session), &plan, &control)
    });
    result.unwrap();
    assert!(!report.cancelled && report.worker == WorkerState::Fine);
    assert_eq!(report.areas.len(), 1);
    assert_eq!((report.areas[0].items, report.areas[0].files), (1, 1));
    assert_eq!(report.areas[0].name, "Windows-Absturzabbilder");
    assert!(!f.exists(r"Windows\Minidump\b.dmp"));
    for kept in [
        r"Windows\Minidump\a.dmp",
        r"Windows\Minidump\keep.txt",
        r"Windows\System32\kernel.dmp",
        r"ProgramData\Microsoft\Windows\WER\ReportQueue\x\Report.wer",
    ] {
        assert!(f.exists(kept), "{kept}");
    }
}

#[test]
fn worker_accepts_only_machine_rules() {
    let f = Fixture::new();
    for id in [
        "windows.user-temp",
        "windows.recycle-bin",
        "unknown",
        r"C:\Windows",
        "",
    ] {
        f.refuses(&[Request::Search {
            rules: vec![dumps(), id.to_owned()],
        }]);
    }
    f.refuses(&[Request::Search {
        rules: vec![dumps(), dumps()],
    }]);
}

#[test]
fn worker_keeps_the_order_search_then_clean() {
    let f = Fixture::new();
    let clean = || Request::Clean {
        selection: vec![vec![0]],
    };
    let search = || Request::Search {
        rules: vec![dumps()],
    };
    f.refuses(&[clean()]);
    f.refuses(&[Request::Continue]);
    f.refuses(&[search(), search()]);
}

#[test]
fn unknown_numbers_delete_nothing() {
    let f = Fixture::new();
    let control = ScanControl::default();
    let (response, result) = f.with_worker(|mut server| {
        let rules = vec![dumps()];
        send(&mut server, &Request::Search { rules }).unwrap();
        session::wait(&mut server, &control).unwrap();
        // The second list belongs to no rule.
        let selection = vec![vec![2, 99, usize::MAX], vec![0]];
        send(&mut server, &Request::Clean { selection }).unwrap();
        session::wait(&mut server, &control).unwrap()
    });
    result.unwrap();
    assert!(matches!(response, Response::Cleaned(areas) if areas.is_empty()));
    assert!(f.exists(r"Windows\Minidump\a.dmp"));
}

#[test]
fn malformed_messages_end_the_worker() {
    let f = Fixture::new();
    let oversized = (REQUEST_LIMIT + 1).to_le_bytes().to_vec();
    let text = |json: &str| [&(json.len() as u32).to_le_bytes()[..], json.as_bytes()].concat();
    for data in [
        oversized,
        text("{}"),
        text(r#"{"Search":{"rules":["windows.kernel-dumps"],"path":"C:\\"}}"#),
        text(r#"{"Delete":"C:\\Windows"}"#),
        vec![9, 0, 0, 0, b'x'],
    ] {
        let ((), result) = f.with_worker(|mut server| server.write_all(&data).unwrap());
        assert!(result.is_err(), "{data:?}");
    }
}

#[test]
fn worker_ends_when_the_application_is_gone() {
    let f = Fixture::new();
    let ((), result) = f.with_worker(|server| {
        let found = Session::search(server, &f.rules, &ScanControl::default()).unwrap();
        drop(found);
    });
    assert!(result.is_err());
    assert!(f.exists(r"Windows\Minidump\a.dmp"));
}

#[test]
fn a_missing_worker_is_reported() {
    let f = Fixture::new();
    let control = ScanControl::default();
    let (plan, _) = f.with_worker(|server| {
        let (_, groups) = Session::search(server, &f.rules, &control).unwrap();
        CleanPlan::new(groups.into(), vec![[].into(), [].into(), [0].into()]).confirm()
    });
    let report = clean(None::<Session<Server>>, &plan, &control);
    assert_eq!(report.worker, WorkerState::Gone);
    // The part of the worker is never deleted by the application itself.
    let report = crate::clean::execute(plan, &f.folders, &crate::clean::WindowsHost, &control);
    assert!(report.areas.is_empty());
    assert!(f.exists(r"Windows\Minidump\a.dmp"));
}

/// Answers every progress report itself and stops the cleanup at the first one.
#[test]
fn stopping_ends_between_two_items() {
    let f = Fixture::new();
    let queue = f
        .folders
        .program_data
        .join(r"Microsoft\Windows\WER\ReportQueue");
    for folder in 0..300 {
        let folder = queue.join(folder.to_string());
        fs::create_dir(&folder).unwrap();
        for file in 0..10 {
            fs::write(folder.join(file.to_string()), "x").unwrap();
        }
    }
    let (report, result) = f.with_worker(|server| {
        let control = ScanControl::default();
        let (session, groups) = Session::search(server, &f.rules, &control).unwrap();
        let all = (0..groups[1].items.len()).collect();
        let plan = CleanPlan::new(groups.into(), vec![[].into(), all, [].into()]).confirm();
        let control = ScanControl::default();
        control.cancel();
        clean(Some(session), &plan, &control)
    });
    result.unwrap();
    assert!(report.cancelled);
    let left = fs::read_dir(&queue).unwrap().count() as u64;
    assert_eq!(left + report.areas[0].items, 301);
    assert!(left > 0);
    for folder in fs::read_dir(&queue).unwrap() {
        let files = fs::read_dir(folder.unwrap().path()).unwrap().count();
        assert!(files == 10 || files == 1, "half deleted");
    }
}

#[test]
fn only_protected_folders_count_as_installed() {
    let dir = TempDir::new().unwrap();
    let (safe, other) = (dir.path().join("Program Files"), dir.path().join("Desktop"));
    for folder in [&safe, &other] {
        fs::create_dir(folder).unwrap();
        fs::write(folder.join("a.exe"), "").unwrap();
    }
    let real = strip_verbatim(&safe.join("a.exe").canonicalize().unwrap());
    assert_eq!(real_path_in(&safe.join("a.exe"), &safe), Some(real.clone()));
    assert_eq!(real_path_in(&other.join("a.exe"), &safe), None);
    assert_eq!(real_path_in(&safe.join("missing.exe"), &safe), None);
    // A link inside the protected folder that leads out of it.
    let link = safe.join("link");
    link_folder(&link, &other);
    assert_eq!(real_path_in(&link.join("a.exe"), &safe), None);
    // A link outside that leads into it: the program is started without the link.
    let link = other.join("link");
    link_folder(&link, &safe);
    assert_eq!(real_path_in(&link.join("a.exe"), &safe), Some(real));
    // The test program itself lies in the build folder.
    assert!(!is_available().unwrap());
}

#[test]
fn messages_survive_the_round_trip() {
    let mut data = vec![];
    send(&mut data, &Request::Stop).unwrap();
    let mut reader = data.as_slice();
    assert!(matches!(
        receive::<Request>(&mut reader, REQUEST_LIMIT).unwrap(),
        Request::Stop
    ));
    assert_eq!(reader.read(&mut [0]).unwrap(), 0);
}

/// Without a countermeasure, a program without rights could stop the elevated worker forever.
#[test]
fn a_file_that_makes_others_wait_does_not_block_the_cleanup() {
    let f = Fixture::new();
    let control = ScanControl::default();
    let (report, result) = f.with_worker(|server| {
        let (session, groups) = Session::search(server, &f.rules, &control).unwrap();
        let held = crate::win::fs::hold_oplock(&f.dir.path().join(r"Windows\Minidump\a.dmp"));
        let plan = CleanPlan::new(groups.into(), vec![[].into(), [].into(), [0, 1].into()]);
        let (done, finished) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                // Lets the test fail instead of hanging.
                let _ = finished.recv_timeout(Duration::from_secs(5));
                drop(held);
            });
            let start = std::time::Instant::now();
            let report = clean(Some(session), &plan.confirm(), &control);
            assert!(start.elapsed() < Duration::from_secs(4), "it had to wait");
            drop(done);
            report
        })
    });
    result.unwrap();
    assert_eq!(report.areas[0].items, 1);
    assert_eq!(report.areas[0].skipped[&SkipReason::InUse], 1);
    assert!(f.exists(r"Windows\Minidump\a.dmp"));
}

#[test]
fn a_silent_application_stops_the_worker() {
    let mut f = Fixture::new();
    f.limits.answer = Duration::from_millis(200);
    f.limits.grace = Duration::from_millis(200);
    let queue = f
        .folders
        .program_data
        .join(r"Microsoft\Windows\WER\ReportQueue");
    for folder in 0..300 {
        let folder = queue.join(folder.to_string());
        fs::create_dir(&folder).unwrap();
        for file in 0..10 {
            fs::write(folder.join(file.to_string()), "x").unwrap();
        }
    }
    let ((), result) = f.with_worker(|mut server| {
        let rules = vec!["windows.error-reports".to_owned()];
        send(&mut server, &Request::Search { rules }).unwrap();
        session::wait(&mut server, &ScanControl::default()).unwrap();
        let selection = vec![(0..301).collect()];
        send(&mut server, &Request::Clean { selection }).unwrap();
        // Never answers the first progress report. The real worker would have ended by now; here
        // the end is only pretended, so the connection has to be closed.
        std::thread::sleep(Duration::from_secs(1));
    });
    assert!(result.is_err());
    assert!(fs::read_dir(&queue).unwrap().count() > 0);
}

#[test]
fn a_redirected_parent_folder_is_not_searched() {
    let f = Fixture::new();
    let microsoft = f.folders.program_data.join("Microsoft");
    let elsewhere = f.dir.path().join("Elsewhere");
    fs::rename(&microsoft, &elsewhere).unwrap();
    link_folder(&microsoft, &elsewhere);
    let (groups, _) = f.with_worker(|server| {
        Session::search(server, &f.rules, &ScanControl::default())
            .unwrap()
            .1
    });
    assert!(groups[1].items.is_empty());
    assert_eq!(groups[1].skipped[&SkipReason::Link], 1);
}

fn switch(id: &str) -> Change {
    Change {
        id: id.to_owned(),
        on: true,
    }
}

#[test]
fn worker_switches_only_what_needs_its_rights() {
    let fixture = Fixture::new();
    let changes = ConfirmedChanges::new(vec![switch("service-fax"), switch("app-news")]);
    let (failed, result) =
        fixture.with_worker(|server| session::request_change(server, &changes).unwrap());
    result.unwrap();
    assert!(failed.is_empty());
    let host = fixture.host();
    assert_eq!(host.service("Fax").unwrap(), Some(Start::Disabled));
    assert!(host.apps().unwrap().contains(&"Microsoft.BingNews".into()));
}

#[test]
fn worker_refuses_foreign_changes() {
    let fixture = Fixture::new();
    for changes in [
        vec![switch("service-fax"), switch("nope")],
        vec![switch("service-fax"), switch("app-news")],
        vec![switch("service-fax"), switch("service-fax")],
    ] {
        fixture.refuses(&[Request::Change(changes)]);
        assert_eq!(fixture.host().service("Fax").unwrap(), Some(Start::Manual));
    }
}
