//! Cleaning and switching settings with administrator rights.
//!
//! The application itself never runs elevated. It starts its own program file as a short-lived
//! worker, after Windows has asked the user. The worker searches and deletes on its own; it accepts
//! only ids of built-in rules and tweaks and numbers of items it has found itself, never a path.

mod protocol;
mod session;
mod watchdog;
mod worker;

#[cfg(debug_assertions)]
pub use session::change_in_sandbox;
pub use session::{Session, change, clean};
pub use worker::run;

#[cfg(debug_assertions)]
pub use worker::run_in_sandbox;

use crate::{
    Result,
    fsops::{is_within, strip_verbatim},
    paths::KnownFolders,
    win::{pipe::Server, shell},
};
use std::{
    io,
    path::{Path, PathBuf},
};

/// First command line argument of the worker. The second one is the name of the pipe.
pub const WORKER_ARGUMENT: &str = "--elevated-worker";

/// The session as the application uses it.
pub type WorkerSession = Session<Server>;

#[derive(Debug, thiserror::Error)]
pub enum ElevationError {
    #[error("the user did not agree")]
    Declined,
    #[error("cancelled")]
    Cancelled,
    #[error("the program is not installed in a protected folder")]
    NotInstalled,
    #[error("the worker has no administrator rights")]
    NotElevated,
    #[error("the other side sent something unexpected")]
    Protocol,
    #[error("connection failed: {0}")]
    Connection(#[from] io::Error),
    #[error(transparent)]
    Core(#[from] crate::Error),
}

/// Whether the elevated worker may be used, see [`installed_program`].
///
/// # Errors
/// Fails if the location cannot be determined.
pub fn is_available() -> Result<bool> {
    installed_program().map(|program| program.is_some())
}

/// The running program, if it lies where only administrators can change it. Elsewhere, any
/// program of the user could replace it and get administrator rights with the next question.
/// The path is free of links, so it still leads to the same file when it is started.
fn installed_program() -> Result<Option<PathBuf>> {
    let program = std::env::current_exe().map_err(|e| crate::Error::io("", e))?;
    let folders = [
        &shell::FOLDERID_ProgramFiles,
        &shell::FOLDERID_ProgramFilesX86,
    ];
    Ok(folders
        .iter()
        .filter_map(|id| shell::known_folder(id).ok())
        .find_map(|folder| real_path_in(&program, &folder)))
}

/// The resolved path of `program` if it really lies in `folder`.
fn real_path_in(program: &Path, folder: &Path) -> Option<PathBuf> {
    let (program, folder) = (program.canonicalize().ok()?, folder.canonicalize().ok()?);
    is_within(&program, &folder).then(|| strip_verbatim(&program))
}

/// The worker never asks for personal folders: the user can redirect them, even into a network,
/// and machine rules do not need them.
fn folders() -> Result<KnownFolders> {
    KnownFolders::machine_only()
}

#[cfg(test)]
mod tests;
