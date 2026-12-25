//! Core logic of Vincents Besen. This crate knows nothing about the GUI.

pub mod browser;
pub mod clean;
pub mod disk;
pub mod duplicates;
pub mod elevation;
pub mod error;
pub mod format;
pub mod fsops;
pub mod history;
pub mod lang;
pub mod leftovers;
pub mod paths;
pub mod privacy;
pub mod rules;
pub mod services;
pub mod settings;
pub mod startup;
mod store;
pub mod system;
pub mod tweaks;

/// Safe wrappers around Windows APIs. The only module that may use `unsafe`.
#[allow(unsafe_code)]
pub mod win;

/// Name of the application's own folder below `%LOCALAPPDATA%`.
pub const DATA_FOLDER: &str = "VincentsBesen";

pub use error::{Error, Result};
