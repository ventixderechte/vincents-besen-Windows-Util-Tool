//! Clears the lists of recently used files through the interface of Windows. No files are deleted.
//!
//! Not cleared: the jump lists of single programs in the taskbar and what is pinned
//! [observed on build 26300]. The cache for internet addresses is left out, because Windows
//! demands administrator rights for it.

use crate::{Result, win};
use std::{thread, time::Duration};

/// Windows does not say when it is done, so the result is looked at several times.
const LOOKS: u32 = 20;
const PAUSE: Duration = Duration::from_millis(100);

/// What is needed from Windows, exchangeable for tests.
pub trait Host {
    /// Number of recently used files and folders.
    ///
    /// # Errors
    /// Fails if the list cannot be read.
    fn recent_items(&self) -> Result<u64>;

    /// Asks Windows to clear the list. Windows does not report whether it worked.
    fn clear_recent_items(&self);
}

pub struct WindowsHost;

impl Host for WindowsHost {
    fn recent_items(&self) -> Result<u64> {
        win::shell::recent_items()
    }

    fn clear_recent_items(&self) {
        win::shell::clear_recent_items();
    }
}

/// Proof that the user agreed.
#[derive(Debug)]
pub struct Confirmed(());

impl Confirmed {
    /// Call this only after the user has read what will be lost and agreed to it.
    pub fn by_user() -> Self {
        Self(())
    }
}

/// Number of entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cleared {
    pub before: u64,
    pub after: u64,
}

/// # Errors
/// Fails if the list cannot be read, before or after.
pub fn clear_recent(_: Confirmed, host: &dyn Host) -> Result<Cleared> {
    let before = host.recent_items()?;
    host.clear_recent_items();
    let mut after = host.recent_items()?;
    for _ in 0..LOOKS {
        if after == 0 {
            break;
        }
        thread::sleep(PAUSE);
        after = host.recent_items()?;
    }
    tracing::info!(before, after, "list of recent items cleared");
    Ok(Cleared { before, after })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Fake {
        items: Cell<u64>,
        /// Looks until the list is empty. `None` if Windows ignores the request.
        delay: Option<u32>,
        cleared: Cell<bool>,
        looks: Cell<u32>,
    }

    impl Fake {
        fn new(items: u64, delay: Option<u32>) -> Self {
            Self {
                items: Cell::new(items),
                delay,
                cleared: Cell::new(false),
                looks: Cell::new(0),
            }
        }
    }

    impl Host for Fake {
        fn recent_items(&self) -> Result<u64> {
            if self.cleared.get() {
                self.looks.set(self.looks.get() + 1);
                if self.delay.is_some_and(|delay| self.looks.get() > delay) {
                    self.items.set(0);
                }
            }
            Ok(self.items.get())
        }

        fn clear_recent_items(&self) {
            self.cleared.set(true);
        }
    }

    #[test]
    fn waits_for_windows_and_reports_what_really_happened() {
        for (delay, after) in [(Some(0), 0), (Some(3), 0), (None, 5)] {
            let host = Fake::new(5, delay);
            let cleared = clear_recent(Confirmed::by_user(), &host).unwrap();
            assert_eq!(cleared, Cleared { before: 5, after });
        }
    }
}
