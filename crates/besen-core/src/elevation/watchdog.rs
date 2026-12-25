//! Ends the worker if the application stops answering. A process with administrator rights must
//! not stay behind, whatever the other side does.

use crate::fsops::walk::ScanControl;
use std::{
    io,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// How long the user may look at the result.
    pub decision: Duration,
    /// How long the application may take to send or accept a message.
    pub answer: Duration,
    /// How long the current item may take after the application was lost.
    pub grace: Duration,
}

pub const LIMITS: Limits = Limits {
    decision: Duration::from_secs(10 * 60),
    answer: Duration::from_secs(30),
    grace: Duration::from_secs(30),
};

#[derive(Debug, Default)]
struct State {
    deadline: Option<Instant>,
    /// Work that is going on in the meantime. It is asked to stop first.
    work: Option<Arc<ScanControl>>,
}

pub struct Watchdog {
    pub limits: Limits,
    state: Arc<Mutex<State>>,
}

impl Watchdog {
    /// Calls `end` once when a deadline has passed. `end` is expected to end the process.
    ///
    /// # Errors
    /// Fails if Windows cannot create a thread.
    pub fn start(limits: Limits, end: impl FnOnce() + Send + 'static) -> io::Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        // The thread ends together with the value that it watches.
        let watched = Arc::downgrade(&state);
        let pause = (limits.answer.min(limits.grace) / 10).min(Duration::from_millis(500));
        thread::Builder::new().spawn(move || {
            while let Some(state) = watched.upgrade() {
                {
                    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
                    if state.deadline.is_some_and(|at| Instant::now() >= at) {
                        match state.work.take() {
                            // Deleting stops between two items, so none is left half deleted.
                            Some(work) => {
                                work.cancel();
                                state.deadline = Some(Instant::now() + limits.grace);
                            }
                            // The lock is held on purpose: nothing new can begin any more.
                            None => return end(),
                        }
                    }
                }
                drop(state);
                thread::sleep(pause);
            }
        })?;
        Ok(Self { limits, state })
    }

    /// Runs `action`, which must not take longer than `limit`.
    pub fn guard<T>(
        &self,
        limit: Duration,
        work: Option<&Arc<ScanControl>>,
        action: impl FnOnce() -> T,
    ) -> T {
        self.set(Some(Instant::now() + limit), work.cloned());
        let result = action();
        self.set(None, None);
        result
    }

    fn set(&self, deadline: Option<Instant>, work: Option<Arc<ScanControl>>) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        *state = State { deadline, work };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const SHORT: Limits = Limits {
        decision: Duration::from_millis(100),
        answer: Duration::from_millis(100),
        grace: Duration::from_millis(100),
    };
    const LONG: Duration = Duration::from_secs(10);

    #[test]
    fn work_is_asked_to_stop_before_the_end() {
        let (ended, end) = mpsc::channel();
        let watchdog = Watchdog::start(SHORT, move || ended.send(()).unwrap()).unwrap();
        let work = Arc::new(ScanControl::default());
        watchdog.guard(SHORT.answer, Some(&work), || {
            while !work.is_cancelled() {
                assert!(end.try_recv().is_err());
                thread::sleep(Duration::from_millis(5));
            }
            end.recv_timeout(LONG).unwrap();
        });
    }

    #[test]
    fn finishing_in_time_has_no_consequences() {
        let (ended, end) = mpsc::channel();
        let watchdog = Watchdog::start(SHORT, move || ended.send(()).unwrap()).unwrap();
        watchdog.guard(LONG, None, || ());
        assert!(end.recv_timeout(Duration::from_millis(400)).is_err());
    }
}
