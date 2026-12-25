//! Runs work outside the UI thread. A thread exists only while its job runs.

use crate::ui::AppWindow;
use std::{
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    thread,
};

/// The job panicked. The panic hook has already logged the details.
#[derive(Debug)]
pub struct Crashed;

/// Runs `work` on a new thread and then `done` on the UI thread. `done` always runs while the
/// window exists, even if `work` panics, so no page can get stuck in its loading state.
///
/// # Errors
/// Fails if the operating system cannot create a thread. `done` does not run then.
pub fn spawn<T: Send + 'static>(
    name: &str,
    ui: slint::Weak<AppWindow>,
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(AppWindow, Result<T, Crashed>) + Send + 'static,
) -> io::Result<()> {
    thread::Builder::new().name(name.into()).spawn(move || {
        // Nothing captured by `work` is used after a panic.
        let result = catch_unwind(AssertUnwindSafe(work)).map_err(|_| Crashed);
        if ui
            .upgrade_in_event_loop(move |ui| done(ui, result))
            .is_err()
        {
            tracing::debug!("result dropped, the window is closed");
        }
    })?;
    Ok(())
}
