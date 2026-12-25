//! The elevated side. It writes no files, not even a log: a folder of the user could lead
//! somewhere else, and the worker would write there with administrator rights.

use super::{
    ElevationError, folders, installed_program,
    protocol::{
        CleanedArea, FoundGroup, FoundItem, REQUEST_LIMIT, Request, Response, receive, send,
    },
    watchdog::{LIMITS, Watchdog},
};
use crate::{
    clean::{self, CleanPlan, CleanReport, Group, WindowsHost},
    fsops::{is_same, protect::Protection, walk::ScanControl},
    paths::KnownFolders,
    rules::{Rule, RuleSet, Scope},
    tweaks::{self, Host},
    win::{
        elevate,
        pipe::{self, PipeName},
    },
};
use std::{
    io::{Read, Write},
    sync::{
        Arc,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// Serves one search and at most one cleanup, or one change of settings, then returns. Call it first in `main`.
///
/// # Errors
/// Fails if the conditions for running elevated are not met or the application is gone.
pub fn run(pipe_name: &str) -> Result<(), ElevationError> {
    elevate::shed_user_influence()?;
    if !elevate::is_elevated()? {
        return Err(ElevationError::NotElevated);
    }
    if installed_program()?.is_none() {
        return Err(ElevationError::NotInstalled);
    }
    connect_and_serve(pipe_name, &folders()?, &tweaks::Windows)
}

/// Works on an artificial drive and without administrator rights.
///
/// # Errors
/// Fails if the application is gone.
#[cfg(debug_assertions)]
pub fn run_in_sandbox(pipe_name: &str, folders: &KnownFolders) -> Result<(), ElevationError> {
    let host = tweaks::Sandbox(folders.program_data.join("tweaks.json"));
    connect_and_serve(pipe_name, folders, &host)
}

fn connect_and_serve(
    pipe_name: &str,
    folders: &KnownFolders,
    host: &dyn Host,
) -> Result<(), ElevationError> {
    let name = PipeName::parse(pipe_name).ok_or(ElevationError::Protocol)?;
    let mut stream = pipe::connect(&name)?;
    // Only the same installed program may give orders.
    let own = elevate::Process::current()?.program()?.canonicalize()?;
    if !is_same(&pipe::server_program(&stream)?.canonicalize()?, &own) {
        return Err(ElevationError::Protocol);
    }
    let rules = RuleSet::built_in().map_err(|_| ElevationError::Protocol)?;
    let watchdog = Watchdog::start(LIMITS, || std::process::exit(1))?;
    serve(&mut stream, &rules.rules, folders, host, &watchdog)
}

/// The order is fixed: one search, then at most one cleanup of what it has found. Or a single
/// change of settings.
pub(super) fn serve(
    stream: &mut (impl Read + Write),
    rules: &[Rule],
    folders: &KnownFolders,
    host: &dyn Host,
    watchdog: &Watchdog,
) -> Result<(), ElevationError> {
    let answer = watchdog.limits.answer;
    let first = watchdog.guard(answer, None, || receive(stream, REQUEST_LIMIT))?;
    let ids = match first {
        Request::Search { rules } => rules,
        Request::Change(changes) => {
            let changes = tweaks::resolve(&changes, true).ok_or(ElevationError::Protocol)?;
            let failed = watchdog.guard(answer, None, || tweaks::apply(host, &changes));
            return watchdog.guard(answer, None, || send(stream, &Response::Changed { failed }));
        }
        _ => return Err(ElevationError::Protocol),
    };
    let rules = machine_rules(rules, &ids).ok_or(ElevationError::Protocol)?;
    let control = Arc::new(ScanControl::default());
    let groups = with_progress(stream, &control, watchdog, || {
        let protection = Protection::new(folders);
        clean::scan_machine_rules(&rules, folders, &protection, &control)
    })?;
    if control.is_cancelled() {
        return watchdog.guard(answer, None, || send(stream, &Response::Cancelled));
    }
    let response = Response::Found(groups.iter().map(found).collect());
    watchdog.guard(answer, None, || send(stream, &response))?;

    let decision = watchdog.guard(watchdog.limits.decision, None, || {
        receive(stream, REQUEST_LIMIT)
    })?;
    let Request::Clean { selection } = decision else {
        return Err(ElevationError::Protocol);
    };
    let selection = selection
        .into_iter()
        .map(|items| items.into_iter().collect())
        .collect();
    // The application sends this request only after the user has confirmed the plan.
    let plan = CleanPlan::new(groups.into(), selection).confirm();
    let control = Arc::new(ScanControl::default());
    let report = with_progress(stream, &control, watchdog, || {
        clean::execute(plan, folders, &WindowsHost, &control)
    })?;
    let response = Response::Cleaned(cleaned(report));
    watchdog.guard(answer, None, || send(stream, &response))
}

/// `None` if one of the ids is unknown, repeated or not meant for this worker.
fn machine_rules(rules: &[Rule], ids: &[String]) -> Option<Vec<Rule>> {
    let mut chosen: Vec<Rule> = Vec::new();
    for id in ids {
        let rule = rules
            .iter()
            .find(|rule| rule.id == *id && rule.scope == Scope::Machine)?;
        if chosen.iter().any(|other| other.id == *id) {
            return None;
        }
        chosen.push(rule.clone());
    }
    Some(chosen)
}

/// Reports the progress while `work` runs. If the application says stop or is gone, the work is
/// cancelled, which takes effect between two items.
fn with_progress<T: Send>(
    stream: &mut (impl Read + Write),
    control: &Arc<ScanControl>,
    watchdog: &Watchdog,
    work: impl FnOnce() -> T + Send,
) -> Result<T, ElevationError> {
    thread::scope(|scope| {
        let (done, finished) = mpsc::channel::<()>();
        let worker = scope.spawn(move || {
            let result = work();
            drop(done);
            result
        });
        let mut connection = Ok(());
        while connection.is_ok()
            && finished.recv_timeout(PROGRESS_INTERVAL) == Err(RecvTimeoutError::Timeout)
        {
            connection = watchdog.guard(watchdog.limits.answer, Some(control), || {
                report_progress(stream, control)
            });
        }
        if connection.is_err() {
            control.cancel();
        }
        // The panic itself has no further use: this process has no log.
        let join = || worker.join().map_err(|_| ElevationError::Protocol);
        // Nobody waits for the result any more, so the current item must not take forever.
        if let Err(error) = connection {
            watchdog.guard(watchdog.limits.grace, None, join)?;
            return Err(error);
        }
        join()
    })
}

fn report_progress(
    stream: &mut (impl Read + Write),
    control: &ScanControl,
) -> Result<(), ElevationError> {
    let files = control.files();
    send(stream, &Response::Progress { files })?;
    match receive(stream, REQUEST_LIMIT)? {
        Request::Continue => {}
        Request::Stop => control.cancel(),
        _ => return Err(ElevationError::Protocol),
    }
    Ok(())
}

fn found(group: &Group) -> FoundGroup {
    let items = group.items.iter().map(|item| FoundItem {
        path: item.path.to_string_lossy().into_owned(),
        is_dir: item.is_dir,
        files: item.files,
        bytes: item.bytes,
        age_days: item.age_days,
        personal: item.personal,
    });
    FoundGroup {
        id: group.id.clone(),
        status: group.status,
        items: items.collect(),
        skipped: group.skipped.clone(),
    }
}

fn cleaned(report: CleanReport) -> Vec<CleanedArea> {
    report
        .areas
        .into_iter()
        .map(|area| CleanedArea {
            id: area.id,
            items: area.items,
            files: area.files,
            bytes: area.bytes,
            skipped: area.skipped,
            cancelled: report.cancelled,
        })
        .collect()
}
