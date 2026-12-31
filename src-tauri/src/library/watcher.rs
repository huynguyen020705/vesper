//! Debounced filesystem watcher (`notify 9.0`) triggering incremental library updates.

use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use notify::event::ModifyKind;
use notify::{recommended_watcher, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::library::LibraryError;

const DEBOUNCE_WINDOW: Duration = Duration::from_millis(1200);

const RELEVANT_EXTENSIONS: &[&str] = &[
    "flac", "wav", "wave", "alac", "m4a", "m4b", "aif", "aiff", "aifc", "dsf", "dff", "wv", "iso",
    "mp3", "mp2", "mp1", "ogg", "oga", "opus", "webm", "mka", "caf", "aac", "cue", "pdf", "jpg",
    "jpeg", "png", "webp",
];

fn is_ignored_filename(name: &str) -> bool {
    name.eq_ignore_ascii_case("thumbs.db") || name.eq_ignore_ascii_case("desktop.ini")
}

/// Filters filesystem events so only library-relevant media/artwork/folder mutations
/// trigger a debounced incremental rescan.
pub fn is_relevant_watcher_event(evt: &Event) -> bool {
    match evt.kind {
        EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_)) => return false,
        EventKind::Create(_)
        | EventKind::Remove(_)
        | EventKind::Modify(_)
        | EventKind::Any => {}
        _ => return false,
    }

    if evt.paths.is_empty() {
        return false;
    }

    evt.paths.iter().any(|p| {
        if let Some(name) = p.file_name().and_then(|n| n.to_str())
            && is_ignored_filename(name)
        {
            return false;
        }
        // Always allow directory create/remove/rename events (e.g. adding/removing Booklet/ or albums).
        if p.extension().is_none() && (p.is_dir() || evt.kind.is_remove()) {
            return true;
        }
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| RELEVANT_EXTENSIONS.iter().any(|&r| ext.eq_ignore_ascii_case(r)))
    })
}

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
                && is_relevant_watcher_event(&evt)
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
                    match last_event {
                        None => {
                            // Zero CPU wakeups while idle.
                            if rx.recv().is_err() {
                                break;
                            }
                            last_event = Some(Instant::now());
                        }
                        Some(ts) => {
                            let remaining = DEBOUNCE_WINDOW.saturating_sub(ts.elapsed());
                            match rx.recv_timeout(remaining) {
                                Ok(()) => {
                                    last_event = Some(Instant::now());
                                }
                                Err(mpsc::RecvTimeoutError::Timeout) => {
                                    last_event = None;
                                    on_change();
                                }
                                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            }
                        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, CreateKind, DataChange};
    use std::path::PathBuf;

    fn mk_evt(kind: EventKind, path: &str) -> Event {
        Event {
            kind,
            paths: vec![PathBuf::from(path)],
            attrs: Default::default(),
        }
    }

    #[test]
    fn watcher_filter_accepts_media_and_ignores_noise() {
        assert!(is_relevant_watcher_event(&mk_evt(
            EventKind::Create(CreateKind::File),
            r"D:\Music\song.flac"
        )));
        assert!(is_relevant_watcher_event(&mk_evt(
            EventKind::Modify(ModifyKind::Data(DataChange::Content)),
            r"D:\Music\disc.cue"
        )));
        assert!(is_relevant_watcher_event(&mk_evt(
            EventKind::Create(CreateKind::File),
            r"D:\Music\Album\booklet.pdf"
        )));
        assert!(is_relevant_watcher_event(&mk_evt(
            EventKind::Create(CreateKind::File),
            r"D:\Music\Album\cover.jpg"
        )));

        assert!(!is_relevant_watcher_event(&mk_evt(
            EventKind::Access(AccessKind::Read),
            r"D:\Music\song.flac"
        )));
        assert!(!is_relevant_watcher_event(&mk_evt(
            EventKind::Modify(ModifyKind::Metadata(notify::event::MetadataKind::Any)),
            r"D:\Music\song.flac"
        )));
        assert!(!is_relevant_watcher_event(&mk_evt(
            EventKind::Create(CreateKind::File),
            r"D:\Music\song.lrc"
        )));
        assert!(!is_relevant_watcher_event(&mk_evt(
            EventKind::Create(CreateKind::File),
            r"D:\Music\song.tmp"
        )));
        assert!(!is_relevant_watcher_event(&mk_evt(
            EventKind::Create(CreateKind::File),
            r"D:\Music\Thumbs.db"
        )));
        assert!(!is_relevant_watcher_event(&mk_evt(
            EventKind::Create(CreateKind::File),
            r"D:\Music\desktop.ini"
        )));
    }
}
