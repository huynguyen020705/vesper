//! Debounced filesystem watcher (`notify 9.0`) triggering incremental library updates.

use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use notify::{recommended_watcher, Event, RecommendedWatcher, RecursiveMode, Watcher};

use crate::library::LibraryError;

/// Watches music library folders and invokes `on_change` debounced after filesystem activity.
pub struct LibraryWatcher {
    watcher: RecommendedWatcher,
}

impl LibraryWatcher {
    /// Starts watching `folders`, debouncing bursts over 1.2 seconds before triggering `on_change`.
    pub fn start(
        folders: &[String],
        on_change: impl Fn() + Send + 'static,
    ) -> Result<Self, LibraryError> {
        let (tx, rx) = mpsc::channel::<()>();
        let mut watcher = recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(evt) = res
                && (evt.kind.is_create() || evt.kind.is_modify() || evt.kind.is_remove())
            {
                let _ = tx.send(());
            }
        })
        .map_err(|e| LibraryError::Watcher(format!("watcher init failed: {e}")))?;

        for folder in folders {
            let p = Path::new(folder);
            if p.exists() {
                let _ = watcher.watch(p, RecursiveMode::Recursive);
            }
        }

        let _ = thread::Builder::new()
            .name("vesper-fs-watcher".to_owned())
            .spawn(move || {
                let mut last_event: Option<Instant> = None;
                loop {
                    match rx.recv_timeout(Duration::from_millis(300)) {
                        Ok(()) => {
                            last_event = Some(Instant::now());
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if let Some(ts) = last_event
                                && ts.elapsed() >= Duration::from_millis(1200)
                            {
                                last_event = None;
                                on_change();
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            });

        Ok(Self { watcher })
    }

    /// Adds a newly configured folder to the active watcher.
    pub fn watch_folder(&mut self, folder: &str) {
        let p = Path::new(folder);
        if p.exists() {
            let _ = self.watcher.watch(p, RecursiveMode::Recursive);
        }
    }

    /// Stops watching a removed folder.
    pub fn unwatch_folder(&mut self, folder: &str) {
        let _ = self.watcher.unwatch(Path::new(folder));
    }
}
