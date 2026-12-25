//! Local log files, one per day, at most seven. Never add file paths below debug level.

use std::{error::Error, panic, path::Path};
use tracing::level_filters::LevelFilter;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::{
    Layer, Registry, filter::Targets, layer::SubscriberExt, reload, util::SubscriberInitExt,
};

const MAX_FILES: usize = 7;

pub struct LogHandle(reload::Handle<Targets, Registry>);

impl LogHandle {
    pub fn set_verbose(&self, verbose: bool) {
        if let Err(error) = self.0.reload(filter(verbose)) {
            tracing::warn!(%error, "log level could not be changed");
        }
    }
}

/// Other crates only log warnings: at debug level they would flood the file.
fn filter(verbose: bool) -> Targets {
    let own = if verbose {
        LevelFilter::DEBUG
    } else {
        LevelFilter::INFO
    };
    Targets::new()
        .with_default(LevelFilter::WARN)
        .with_target("besen_core", own)
        .with_target("vincents_besen", own)
}

pub fn init(dir: &Path, verbose: bool) -> Result<LogHandle, Box<dyn Error>> {
    // Writes directly instead of through tracing_appender::non_blocking, which needs its own thread.
    let file = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("besen")
        .filename_suffix("log")
        .max_log_files(MAX_FILES)
        .build(dir)?;
    let (filter, handle) = reload::Layer::new(filter(verbose));
    let output = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(file)
        .with_filter(filter);
    tracing_subscriber::registry().with(output).try_init()?;

    let default_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        // The message could contain user data, the location cannot.
        let location = info.location().map(ToString::to_string).unwrap_or_default();
        tracing::error!(location, "panic");
        tracing::debug!(%info, "panic details");
        default_hook(info);
    }));
    Ok(LogHandle(handle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing::Level;

    #[test]
    fn debug_events_need_verbose_mode() {
        for target in ["besen_core::system", "vincents_besen"] {
            assert!(filter(false).would_enable(target, &Level::INFO));
            assert!(!filter(false).would_enable(target, &Level::DEBUG));
            assert!(filter(true).would_enable(target, &Level::DEBUG));
        }
        assert!(!filter(true).would_enable("winit", &Level::INFO));
        assert!(filter(false).would_enable("winit", &Level::WARN));
    }
}
