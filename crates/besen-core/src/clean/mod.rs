//! Search, plan and execution of a cleanup.
//!
//! The types enforce the order: only a search creates [`Group`]s, only groups make a [`CleanPlan`],
//! and only a confirmed plan can be executed.

mod execute;
mod plan;
mod scan;

pub use execute::{AreaReport, CleanReport, Host, WindowsHost, WorkerState, execute, rehearse};
pub use plan::{Area, CleanPlan, ConfirmedPlan};
pub(crate) use scan::filetime_now;
pub(crate) use scan::scan_machine_rules;
pub use scan::{scan_browsers, scan_rules};

use crate::{
    fsops::{delete::PlannedEntry, walk::SkipReason},
    rules::{NativeAction, Risk},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

/// Result for one rule or one browser profile.
#[derive(Debug, Clone)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub description: String,
    pub effect: String,
    pub risk: Risk,
    pub enabled_by_default: bool,
    pub status: Status,
    /// This program must not be running during the cleanup.
    pub process: Option<String>,
    /// Largest first.
    pub items: Vec<Item>,
    pub files: u64,
    /// Occupied space on disk.
    pub bytes: u64,
    pub skipped: BTreeMap<SkipReason, u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Searched,
    /// The folder does not exist on this computer.
    Missing,
    NeedsAdmin,
    /// The browser is running, so its cache is in use.
    InUse,
    Failed,
}

/// Something that would only be cleaned as a whole: a file or a folder with its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub path: PathBuf,
    pub is_dir: bool,
    pub files: u64,
    pub bytes: u64,
    /// Full days since the newest change inside.
    pub age_days: u32,
    /// Contains file types that are often somebody's own work.
    pub personal: bool,
    pub(crate) content: Content,
}

/// What cleaning an item means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Content {
    Files {
        /// The checked folder of the search. It is never deleted itself.
        root: PathBuf,
        /// Folders come before their content.
        entries: Vec<PlannedEntry>,
    },
    /// Handled by Windows itself.
    Native(NativeAction),
    /// Known only to the elevated worker, which found it and is the only one to delete it.
    Elevated,
}

impl Group {
    /// Whether this is the recycle bin, whose items may be files or whole folders.
    pub fn is_recycle_bin(&self) -> bool {
        self.items
            .iter()
            .any(|item| item.content == Content::Native(NativeAction::RecycleBin))
    }

    /// Whether only the elevated worker can clean this group.
    pub fn is_elevated(&self) -> bool {
        self.items
            .iter()
            .any(|item| item.content == Content::Elevated)
    }

    /// Whether the items of this group may be cleaned at all.
    pub fn is_cleanable(&self) -> bool {
        self.status == Status::Searched && !self.items.is_empty()
    }
}
