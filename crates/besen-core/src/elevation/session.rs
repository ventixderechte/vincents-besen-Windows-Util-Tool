//! The side of the application, without administrator rights.

use super::{
    ElevationError, WORKER_ARGUMENT, WorkerSession, installed_program,
    protocol::{FoundGroup, RESPONSE_LIMIT, Request, Response, receive, send},
};
use crate::{
    clean::{AreaReport, CleanReport, ConfirmedPlan, Content, Group, Item, Status, WorkerState},
    fsops::walk::ScanControl,
    rules::{Rule, Scope},
    tweaks::ConfirmedChanges,
    win::{
        elevate,
        pipe::{Clients, PipeName, Server},
    },
};
use std::{
    io::{Read, Write},
    time::Duration,
};

/// The worker reports ten times a second, so this much silence means that something is wrong.
const LIMIT: Duration = Duration::from_secs(30);

/// A running worker that has finished its search and waits for the decision of the user.
/// Dropping it ends the worker.
#[derive(Debug)]
pub struct Session<S> {
    stream: S,
    /// In the order of the search.
    ids: Vec<String>,
}

/// Starts the worker, which makes Windows ask the user.
fn launch() -> Result<Server, ElevationError> {
    let program = installed_program()?.ok_or(ElevationError::NotInstalled)?;
    let name = PipeName::random()?;
    let mut server = Server::create(&name, Clients::Administrators, LIMIT)?;
    let parameters = format!("{WORKER_ARGUMENT} {}", name.as_str());
    let worker =
        elevate::run_as_administrator(&program, &parameters)?.ok_or(ElevationError::Declined)?;
    server.accept(worker)?;
    Ok(server)
}

#[cfg(debug_assertions)]
fn launch_in_sandbox() -> Result<Server, ElevationError> {
    let name = PipeName::random()?;
    let mut server = Server::create(&name, Clients::SameUser, LIMIT)?;
    let worker = std::process::Command::new(std::env::current_exe()?)
        .args([WORKER_ARGUMENT, name.as_str()])
        .spawn()?;
    server.accept(elevate::Process::open(worker.id())?)?;
    Ok(server)
}

/// Lets a new worker switch the settings that need administrator rights. Windows asks the user
/// first. Returns the ids of those that could not be changed.
///
/// # Errors
/// Fails if the user declines, if the program is not installed safely or if the worker is lost. In
/// the last case, some of the settings may have been changed.
pub fn change(changes: &ConfirmedChanges) -> Result<Vec<String>, ElevationError> {
    request_change(launch()?, changes)
}

/// Like [`change`], but without administrator rights and on the artificial drive.
///
/// # Errors
/// Fails if the worker cannot be started or is lost.
#[cfg(debug_assertions)]
pub fn change_in_sandbox(changes: &ConfirmedChanges) -> Result<Vec<String>, ElevationError> {
    request_change(launch_in_sandbox()?, changes)
}

pub(super) fn request_change(
    mut stream: impl Read + Write,
    changes: &ConfirmedChanges,
) -> Result<Vec<String>, ElevationError> {
    send(&mut stream, &Request::Change(changes.part(true)))?;
    match receive(&mut stream, RESPONSE_LIMIT)? {
        Response::Changed { failed } => Ok(failed),
        _ => Err(ElevationError::Protocol),
    }
}

impl WorkerSession {
    /// Starts the worker, which makes Windows ask the user, and searches all machine rules.
    /// Blocks until the user has answered.
    ///
    /// # Errors
    /// Fails if the user declines or cancels, or if the program is not installed safely.
    pub fn start(
        rules: &[Rule],
        control: &ScanControl,
    ) -> Result<(Self, Vec<Group>), ElevationError> {
        Self::search(launch()?, rules, control)
    }

    /// Like [`Self::start`], but the worker runs without administrator rights and inherits the
    /// environment, which names the artificial drive.
    ///
    /// # Errors
    /// Fails if the worker cannot be started.
    #[cfg(debug_assertions)]
    pub fn start_in_sandbox(
        rules: &[Rule],
        control: &ScanControl,
    ) -> Result<(Self, Vec<Group>), ElevationError> {
        Self::search(launch_in_sandbox()?, rules, control)
    }
}

impl<S: Read + Write> Session<S> {
    pub(super) fn search(
        mut stream: S,
        rules: &[Rule],
        control: &ScanControl,
    ) -> Result<(Self, Vec<Group>), ElevationError> {
        let rules: Vec<_> = rules
            .iter()
            .filter(|rule| rule.scope == Scope::Machine)
            .collect();
        let ids: Vec<_> = rules.iter().map(|rule| rule.id.clone()).collect();
        send(&mut stream, &Request::Search { rules: ids.clone() })?;
        let found = match wait(&mut stream, control)? {
            Response::Found(found) => found,
            Response::Cancelled => return Err(ElevationError::Cancelled),
            _ => return Err(ElevationError::Protocol),
        };
        if !found.iter().map(|group| &group.id).eq(&ids) {
            return Err(ElevationError::Protocol);
        }
        let groups = rules
            .into_iter()
            .zip(found)
            .map(|(rule, found)| group(rule, found))
            .collect();
        Ok((Self { stream, ids }, groups))
    }

    fn clean(mut self, plan: &ConfirmedPlan, control: &ScanControl) -> CleanReport {
        let failed = |worker| CleanReport {
            worker,
            ..Default::default()
        };
        let selection = self.ids.iter().map(|id| plan.plan().selected(id)).collect();
        if let Err(error) = send(&mut self.stream, &Request::Clean { selection }) {
            // An incomplete request is never carried out.
            tracing::warn!(%error, "the elevated worker has ended before the cleanup");
            return failed(WorkerState::Gone);
        }
        let areas = match wait(&mut self.stream, control) {
            Ok(Response::Cleaned(areas)) => areas,
            Ok(_) => {
                tracing::error!("the elevated worker sent something unexpected");
                return failed(WorkerState::Lost);
            }
            Err(error) => {
                tracing::error!(%error, "the elevated worker was lost");
                return failed(WorkerState::Lost);
            }
        };
        let mut report = CleanReport::default();
        for area in areas {
            tracing::info!(
                rule = area.id,
                files = area.files,
                bytes = area.bytes,
                skipped = area.skipped.values().sum::<u64>(),
                "cleaned by the elevated worker"
            );
            report.cancelled |= area.cancelled;
            report.areas.push(AreaReport {
                name: plan.name(&area.id),
                id: area.id,
                is_recycle_bin: false,
                items: area.items,
                files: area.files,
                bytes: area.bytes,
                skipped: area.skipped,
            });
        }
        report.cancelled |= control.is_cancelled();
        report
    }
}

/// Lets the worker clean its part of the plan. The rest of the plan is left to
/// [`crate::clean::execute`]. Without a session, nothing happens and the report says so.
pub fn clean<S: Read + Write>(
    session: Option<Session<S>>,
    plan: &ConfirmedPlan,
    control: &ScanControl,
) -> CleanReport {
    if !plan.needs_elevation() {
        return CleanReport::default();
    }
    match session {
        Some(session) => session.clean(plan, control),
        None => CleanReport {
            worker: WorkerState::Gone,
            ..Default::default()
        },
    }
}

/// Answers progress messages until something else arrives.
pub(super) fn wait(
    stream: &mut (impl Read + Write),
    control: &ScanControl,
) -> Result<Response, ElevationError> {
    loop {
        match receive(stream, RESPONSE_LIMIT)? {
            Response::Progress { files } => {
                control.set_files(files);
                let answer = if control.is_cancelled() {
                    Request::Stop
                } else {
                    Request::Continue
                };
                send(stream, &answer)?;
            }
            other => return Ok(other),
        }
    }
}

/// Names and texts come from the own rules, only the findings from the worker.
fn group(rule: &Rule, found: FoundGroup) -> Group {
    let mut group = Group::empty(rule);
    group.status = found.status;
    group.skipped = found.skipped;
    // The worker has sorted them already. Sorting again would change their numbers.
    group.items = found
        .items
        .into_iter()
        .map(|item| Item {
            path: item.path.into(),
            is_dir: item.is_dir,
            files: item.files,
            bytes: item.bytes,
            age_days: item.age_days,
            personal: item.personal,
            content: Content::Elevated,
        })
        .collect();
    group.files = group.items.iter().map(|item| item.files).sum();
    group.bytes = group.items.iter().map(|item| item.bytes).sum();
    if group.status == Status::NeedsAdmin {
        group.status = Status::Failed;
    }
    group
}
