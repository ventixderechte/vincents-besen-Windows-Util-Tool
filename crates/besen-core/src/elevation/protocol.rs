//! Messages between the application and the elevated worker: JSON with a length in front.

use super::ElevationError;
use crate::{clean::Status, fsops::walk::SkipReason, tweaks::Change};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
};

/// Rule ids, item numbers and ids of built-in tweaks. This is all that can influence the worker.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Request {
    Search {
        rules: Vec<String>,
    },
    /// Item numbers for each rule of the search, in the same order. The user has confirmed them.
    Clean {
        selection: Vec<Vec<usize>>,
    },
    /// Instead of a search: switches settings of Windows. The user has confirmed them.
    Change(Vec<Change>),
    /// Answers to [`Response::Progress`].
    Continue,
    Stop,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Response {
    Progress {
        files: u64,
    },
    Found(Vec<FoundGroup>),
    Cleaned(Vec<CleanedArea>),
    /// Ids of the settings that could not be changed.
    Changed {
        failed: Vec<String>,
    },
    Cancelled,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct FoundGroup {
    pub id: String,
    pub status: Status,
    pub items: Vec<FoundItem>,
    pub skipped: BTreeMap<SkipReason, u64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct FoundItem {
    /// For display only. The worker never gets it back.
    pub path: String,
    pub is_dir: bool,
    pub files: u64,
    pub bytes: u64,
    pub age_days: u32,
    pub personal: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CleanedArea {
    pub id: String,
    pub items: u64,
    pub files: u64,
    pub bytes: u64,
    pub skipped: BTreeMap<SkipReason, u64>,
    pub cancelled: bool,
}

/// Enough for a selection of a million items.
pub const REQUEST_LIMIT: u32 = 16 * 1024 * 1024;
/// Enough for 100,000 items with long paths.
pub const RESPONSE_LIMIT: u32 = 64 * 1024 * 1024;

pub fn send(stream: &mut impl Write, message: &impl Serialize) -> Result<(), ElevationError> {
    let data = serde_json::to_vec(message).map_err(|_| ElevationError::Protocol)?;
    let length = u32::try_from(data.len()).map_err(|_| ElevationError::Protocol)?;
    stream.write_all(&length.to_le_bytes())?;
    stream.write_all(&data)?;
    Ok(stream.flush()?)
}

pub fn receive<T: DeserializeOwned>(
    stream: &mut impl Read,
    limit: u32,
) -> Result<T, ElevationError> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length);
    if length > limit {
        return Err(ElevationError::Protocol);
    }
    // Grows with what really arrives instead of trusting the announced length.
    let mut data = Vec::new();
    stream.take(length.into()).read_to_end(&mut data)?;
    if data.len() != length as usize {
        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
    }
    serde_json::from_slice(&data).map_err(|_| ElevationError::Protocol)
}
