//! Lists what starts together with Windows. Only reads: Windows documents no way to
//! turn entries off.
//!
//! Not listed: services, drivers and apps from the Microsoft Store. For the latter, Windows offers
//! no documented way to other programs.

pub(crate) mod command;
mod judge;

pub use judge::Concern;

use crate::{
    Result,
    win::{self, signature::Signature},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
const RUN_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const RUN_ONCE_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\RunOnce";
/// Folder of the task scheduler that belongs to Windows.
const WINDOWS_TASKS: &str = r"\Microsoft\Windows\";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Registry.
    Registry,
    /// Registry, but only at the next start.
    Once,
    /// The folder "Autostart" in the start menu.
    Folder,
    Task,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    On,
    /// Windows has a note that we do not understand.
    Unknown,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub source: Source,
    /// Applies to everybody who uses this computer.
    pub all_users: bool,
    pub state: State,
    pub program: Option<PathBuf>,
    /// Of the program. `None` if the program is not known.
    pub signature: Option<Signature>,
    /// The program, or a further one of a task, belongs to Windows and only runs something else.
    pub runs_another: bool,
    /// Command lines with all arguments. Only tasks can have several. Never log them, they may
    /// contain access data.
    pub commands: Vec<String>,
    /// Where the task scheduler shows the task.
    pub folder: Option<String>,
    /// Reasons to look closer, of all programs.
    pub concerns: Vec<Concern>,
}

#[derive(Debug, Default)]
pub struct Found {
    /// Active ones first, then by name.
    pub entries: Vec<Entry>,
    /// Tasks in the folder of Windows, which are not listed.
    pub windows_tasks: u64,
    /// Places that could not be read, so entries may be missing.
    pub unreadable: u64,
}

struct Raw {
    name: String,
    source: Source,
    all_users: bool,
    state: State,
    command: Option<String>,
    /// Further commands of the same task.
    more: Vec<String>,
    folder: Option<String>,
}

fn exists(path: &Path) -> bool {
    win::drives::is_local(path) && path.is_file()
}

/// Reads all places and checks the signatures. Takes a while, so call it from a worker thread.
pub fn collect() -> Found {
    let mut found = Found::default();
    let mut raw = vec![];
    for (all_users, key, source, approved) in [
        (false, RUN, Source::Registry, "Run"),
        (true, RUN, Source::Registry, "Run"),
        (true, RUN_32, Source::Registry, "Run32"),
        (false, RUN_ONCE, Source::Once, ""),
        (true, RUN_ONCE, Source::Once, ""),
        (true, RUN_ONCE_32, Source::Once, ""),
    ] {
        match win::autostart::values(all_users, key) {
            Ok(values) => raw.extend(values.into_iter().map(|(name, command)| Raw {
                state: approval(all_users, approved, &name),
                name,
                source,
                all_users,
                command,
                more: vec![],
                folder: None,
            })),
            Err(error) => {
                tracing::warn!(%error, "startup entries in the registry not readable");
                found.unreadable += 1;
            }
        }
    }
    for all_users in [false, true] {
        match win::autostart::folder(all_users) {
            Ok(files) => raw.extend(files.into_iter().map(|(name, target)| {
                Raw {
                    state: approval(all_users, "StartupFolder", &name),
                    name: Path::new(&name)
                        .file_stem()
                        .map_or(name.clone(), |stem| stem.to_string_lossy().into_owned()),
                    source: Source::Folder,
                    all_users,
                    command: target,
                    more: vec![],
                    folder: None,
                }
            })),
            Err(error) => {
                tracing::warn!(%error, "startup folder not readable");
                found.unreadable += 1;
            }
        }
    }
    match win::tasks::at_start() {
        Ok(tasks) => {
            found.unreadable += tasks.unreadable;
            for task in tasks.tasks {
                if task.path.starts_with(WINDOWS_TASKS) {
                    found.windows_tasks += 1;
                    continue;
                }
                let mut commands = task.programs.iter().map(|(program, arguments)| {
                    let program = win::autostart::expand(program.trim().trim_matches('"'));
                    let arguments = win::autostart::expand(arguments);
                    format!("\"{program}\" {arguments}").trim_end().to_owned()
                });
                raw.push(Raw {
                    name: task.name,
                    source: Source::Task,
                    all_users: false,
                    state: if task.enabled { State::On } else { State::Off },
                    command: commands.next(),
                    more: commands.collect(),
                    folder: Some(task_folder(&task.path).to_owned()),
                });
            }
        }
        Err(error) => {
            tracing::warn!(%error, "scheduled tasks not readable");
            found.unreadable += 1;
        }
    }
    let folders = system_folders();
    let temporary = temporary_folders();
    let mut checked = HashMap::new();
    let mut signature = |path: &Path| {
        let known = checked.entry(path.to_owned());
        known.or_insert_with(|| win::signature::check(path)).clone()
    };
    found.entries = raw
        .into_iter()
        .map(|raw| {
            let commands: Vec<String> = raw.command.into_iter().chain(raw.more).collect();
            let program = |command: &String| command::program(command, &folders, &exists);
            let first = commands.first().and_then(program);
            let programs: Vec<_> = commands.iter().map(program).collect();
            let mut concerns = vec![];
            for (command, program) in commands.iter().zip(&programs) {
                if let Some(path) = program {
                    concerns.extend(judge::concerns(path, &signature(path), command, &temporary));
                }
            }
            concerns.sort();
            concerns.dedup();
            Entry {
                name: raw.name,
                source: raw.source,
                all_users: raw.all_users,
                state: raw.state,
                folder: raw.folder,
                signature: first.as_deref().map(&mut signature),
                program: first,
                runs_another: programs.iter().flatten().any(|path| command::is_host(path)),
                commands,
                concerns,
            }
        })
        .collect();
    found
        .entries
        .sort_by_cached_key(|entry| (entry.state, entry.name.to_lowercase()));
    found
}

/// Path of a task without its name.
fn task_folder(path: &str) -> &str {
    match path.rfind('\\') {
        Some(end) if end > 0 => &path[..end],
        _ => "\\",
    }
}

fn temporary_folders() -> Vec<PathBuf> {
    let known = [
        &win::shell::FOLDERID_LocalAppData,
        &win::shell::FOLDERID_Windows,
    ];
    let folders = known
        .into_iter()
        .filter_map(|id| win::shell::known_folder(id).ok());
    folders.map(|folder| folder.join("Temp")).collect()
}

pub(crate) fn system_folders() -> Vec<PathBuf> {
    let windows: Result<_> = win::shell::known_folder(&win::shell::FOLDERID_Windows);
    windows.map_or(vec![], |windows| vec![windows.join("System32"), windows])
}

fn approval(all_users: bool, kind: &str, name: &str) -> State {
    if kind.is_empty() {
        return State::On;
    }
    state(win::autostart::approval(all_users, kind, name).as_deref())
}

/// Meaning of the note that the task manager makes when the user turns an entry off or on. The
/// format is not documented. Only values that were observed are interpreted.
fn state(note: Option<&[u8]>) -> State {
    match note {
        None => State::On,
        Some([2 | 6, rest @ ..]) if rest.len() == 11 => State::On,
        Some([3, rest @ ..]) if rest.len() == 11 => State::Off,
        Some(_) => State::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_observed_notes_are_interpreted() {
        let note = |first: u8| {
            let mut note = [0; 12];
            note[0] = first;
            state(Some(&note))
        };
        assert_eq!(state(None), State::On);
        assert_eq!(
            [note(2), note(6), note(3)],
            [State::On, State::On, State::Off]
        );
        assert_eq!([note(0), note(1), note(7)], [State::Unknown; 3]);
        assert_eq!(state(Some(&[])), State::Unknown);
        assert_eq!(state(Some(&[2])), State::Unknown);
    }

    #[test]
    fn the_folder_of_a_task() {
        assert_eq!(task_folder(r"\App"), r"\");
        assert_eq!(task_folder(r"\Maker\Sub\App"), r"\Maker\Sub");
        assert_eq!(task_folder(""), r"\");
    }

    /// Reads the startup entries of this computer without changing anything.
    #[test]
    #[ignore = "shows the entries of this computer"]
    fn startup_of_this_computer() {
        let start = std::time::Instant::now();
        let found = collect();
        println!("{:?}", start.elapsed());
        for e in &found.entries {
            println!(
                "{:?} {:?} all={} {} | {:?} | {:?}{}",
                e.state,
                e.source,
                e.all_users,
                e.name,
                e.program,
                e.signature,
                if e.runs_another { " HOST" } else { "" }
            );
        }
        println!(
            "{} of Windows, {} unreadable",
            found.windows_tasks, found.unreadable
        );
    }
}
