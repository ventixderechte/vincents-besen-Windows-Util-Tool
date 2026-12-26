pub mod autostart;
mod com;
pub(crate) mod counters;
pub mod drives;
pub mod elevate;
pub mod fs;
pub mod hash;
pub mod installed;
pub(crate) mod packages;
pub mod pipe;
pub(crate) mod policy;
pub mod preview;
pub mod process;
pub(crate) mod recycle;
pub(crate) mod service;
pub mod shell;
pub mod signature;
pub mod sysinfo;
pub mod tasks;
pub mod text;
pub mod thumbnails;
pub(crate) mod tuning;

/// Converts a fixed-size UTF-16 buffer up to its first NUL.
fn from_wide(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}
