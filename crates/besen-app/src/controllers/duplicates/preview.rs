//! Loads the small pictures for the groups on screen, one after the other.

use crate::{
    jobs,
    ui::{AppState, AppWindow},
};
use besen_core::{duplicates::Copy, win::preview};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

/// Enough for the size on the page at 150 %.
const EDGE: i32 = 96;
/// Who scrolls quickly is only interested in where the list stops.
const MAX_WAITING: usize = 12;

type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// Groups are identified by the path of their first copy, because their order can change.
#[derive(Default)]
pub struct Previews {
    waiting: Vec<PathBuf>,
    /// Waiting, being loaded or done. A failed one is not tried again.
    known: HashSet<PathBuf>,
    running: bool,
    loaded: Arc<Mutex<Option<(PathBuf, Pixels)>>>,
}

impl Previews {
    pub fn request(&mut self, ui: &AppWindow, copy: &Copy) {
        if self.add(copy.path()) && !self.running {
            self.start(ui);
        }
    }

    fn add(&mut self, path: PathBuf) -> bool {
        if !self.known.insert(path.clone()) {
            return false;
        }
        self.waiting.push(path);
        if self.waiting.len() > MAX_WAITING {
            // Asked for again as soon as the row comes back.
            let forgotten = self.waiting.remove(0);
            self.known.remove(&forgotten);
        }
        true
    }

    /// Nothing may read the files while they are moved.
    pub fn stop(&mut self) {
        for path in self.waiting.drain(..) {
            self.known.remove(&path);
        }
    }

    /// The picture that has just been loaded and the first copy of its group. Continues with the
    /// next one.
    pub fn take(&mut self, ui: &AppWindow) -> Option<(PathBuf, Image)> {
        self.running = false;
        self.start(ui);
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        let (path, pixels) = loaded.take()?;
        Some((path, Image::from_rgba8_premultiplied(pixels)))
    }

    fn start(&mut self, ui: &AppWindow) {
        // The last one is what the user looks at now.
        let Some(path) = self.waiting.pop() else {
            return;
        };
        let loaded = self.loaded.clone();
        let started = jobs::spawn(
            "preview",
            ui.as_weak(),
            move || match preview::load(&path, EDGE) {
                Ok(found) => {
                    let pixels = Pixels::clone_from_slice(&found.rgba, found.width, found.height);
                    let mut slot = loaded.lock().unwrap_or_else(PoisonError::into_inner);
                    *slot = Some((path, pixels));
                }
                Err(error) => tracing::debug!(%error, "no preview"),
            },
            |ui, _| ui.global::<AppState>().invoke_duplicate_preview_loaded(),
        );
        match started {
            Ok(()) => self.running = true,
            Err(error) => tracing::error!(%error, "thread could not be started"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_loaded_once_and_scrolling_past_forgets_it() {
        let mut previews = Previews::default();
        let path = |i: usize| PathBuf::from(format!("{i}.jpg"));
        assert!(previews.add(path(0)));
        assert!(!previews.add(path(0)));
        for i in 1..=MAX_WAITING {
            assert!(previews.add(path(i)));
        }
        assert_eq!(previews.waiting.len(), MAX_WAITING);
        assert!(previews.add(path(0)), "it was dropped");
        previews.stop();
        assert!(previews.waiting.is_empty() && previews.add(path(5)));
    }
}
