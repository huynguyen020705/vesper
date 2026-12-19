//! Shared Tauri managed application state.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

use crate::audio::types::TrackRequest;
use crate::audio::AudioEngine;
use crate::config::PersistedConfig;
use crate::library::db::LibraryDb;
use crate::library::watcher::LibraryWatcher;
use crate::library::TrackRecord;
use crate::platform::smtc::SmtcController;

/// Queue repeat behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

/// Active play queue owned by `AppState`.
#[derive(Debug, Clone, Default)]
pub struct PlayQueue {
    pub tracks: Vec<TrackRecord>,
    pub current_index: Option<usize>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
}

impl PlayQueue {
    /// Returns the currently active track, if any.
    pub fn current(&self) -> Option<&TrackRecord> {
        self.current_index.and_then(|idx| self.tracks.get(idx))
    }

    /// Computes the next track index respecting `repeat` mode.
    pub fn next_index(&self) -> Option<usize> {
        if self.tracks.is_empty() {
            return None;
        }
        let cur = self.current_index?;
        match self.repeat {
            RepeatMode::One => Some(cur),
            RepeatMode::All => Some((cur + 1) % self.tracks.len()),
            RepeatMode::Off => (cur + 1 < self.tracks.len()).then_some(cur + 1),
        }
    }

    /// Computes the previous track index respecting `repeat` mode.
    pub fn prev_index(&self) -> Option<usize> {
        if self.tracks.is_empty() {
            return None;
        }
        let cur = self.current_index?;
        if cur > 0 {
            Some(cur - 1)
        } else if self.repeat == RepeatMode::All {
            Some(self.tracks.len() - 1)
        } else {
            Some(0)
        }
    }
}

/// Converts a database [`TrackRecord`] into an audio engine [`TrackRequest`].
pub fn track_to_request(t: &TrackRecord) -> TrackRequest {
    TrackRequest {
        path: PathBuf::from(&t.path),
        start_frame: t.cue_start_frame,
        end_frame: t.cue_end_frame,
        replay_gain_track_db: t.replay_gain_track_db,
        replay_gain_album_db: t.replay_gain_album_db,
        replay_gain_peak: t.replay_gain_peak,
        iso_area: t.iso_area.clone(),
        iso_track_index: t.iso_track_index,
        iso_start_lsn: t.iso_start_lsn,
        iso_end_lsn: t.iso_end_lsn,
    }
}

/// Central Tauri managed state shared across commands and background bridges.
pub struct AppState {
    pub engine: Arc<AudioEngine>,
    pub db: Arc<LibraryDb>,
    pub queue: Arc<Mutex<PlayQueue>>,
    pub watcher: Mutex<Option<LibraryWatcher>>,
    pub fft_channel: Arc<Mutex<Option<Channel<Vec<u8>>>>>,
    pub is_scanning: Arc<AtomicBool>,
    pub is_analyzing: Arc<AtomicBool>,
    pub cancel_analysis: Arc<AtomicBool>,
    pub config_path: PathBuf,
    pub covers_dir: PathBuf,
    pub smtc: SmtcController,
}

impl AppState {
    /// Persists the current audio config and watched folders to disk.
    pub fn save_config(&self) {
        let cfg = PersistedConfig {
            audio: self.engine.config(),
            watched_folders: self.db.get_watched_folders().unwrap_or_default(),
        };
        let _ = cfg.save(&self.config_path);
    }

    /// Updates gapless preload for the upcoming track in the queue.
    pub fn sync_gapless_preload(&self) {
        let next_req = {
            let q = self.queue.lock();
            q.next_index()
                .and_then(|idx| q.tracks.get(idx))
                .map(track_to_request)
        };
        let _ = self.engine.preload_next(next_req);
    }
}
