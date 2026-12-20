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

/// Generation-guarded slot preventing a stale `unsubscribe_fft` IPC call from
/// wiping out a newer `subscribe_fft` channel during rapid view transitions.
pub struct VersionedSlot<T> {
    pub generation: u64,
    pub channel: Option<T>,
}

impl<T> Default for VersionedSlot<T> {
    fn default() -> Self {
        Self {
            generation: 0,
            channel: None,
        }
    }
}

impl<T> VersionedSlot<T> {
    /// Installs `channel` only if `generation` is at least the latest seen generation.
    pub fn subscribe(&mut self, generation: u64, channel: T) {
        if generation >= self.generation {
            self.generation = generation;
            self.channel = Some(channel);
        }
    }

    /// Clears the active channel only if `generation` is at least the latest seen generation.
    pub fn unsubscribe(&mut self, generation: u64) {
        if generation >= self.generation {
            self.generation = generation;
            self.channel = None;
        }
    }
}

/// FFT IPC channel slot guarded by a monotonic generation counter.
pub type FftChannelSlot = VersionedSlot<Channel<Vec<u8>>>;

/// Central Tauri managed state shared across commands and background bridges.
pub struct AppState {
    pub engine: Arc<AudioEngine>,
    pub db: Arc<LibraryDb>,
    pub queue: Arc<Mutex<PlayQueue>>,
    pub watcher: Mutex<Option<LibraryWatcher>>,
    pub fft_channel: Arc<Mutex<FftChannelSlot>>,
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

#[cfg(test)]
mod tests {
    use super::VersionedSlot;

    #[test]
    fn fft_channel_slot_ignores_stale_unsubscribe_and_subscribe() {
        let mut slot = VersionedSlot::<&'static str>::default();
        assert_eq!(slot.channel, None);

        // New subscription (gen 2) wins even if older unsubscribe (gen 1) arrives later.
        slot.subscribe(2, "ch2");
        assert_eq!(slot.generation, 2);
        assert_eq!(slot.channel, Some("ch2"));

        slot.unsubscribe(1);
        assert_eq!(slot.generation, 2);
        assert_eq!(slot.channel, Some("ch2"));

        // Stale subscribe (gen 1) must not replace gen 2.
        slot.subscribe(1, "ch1");
        assert_eq!(slot.channel, Some("ch2"));

        // Matching unsubscribe (gen 2) cleanly clears the slot.
        slot.unsubscribe(2);
        assert_eq!(slot.channel, None);

        // Subsequent higher generation re-subscribes cleanly.
        slot.subscribe(3, "ch3");
        assert_eq!(slot.generation, 3);
        assert_eq!(slot.channel, Some("ch3"));
    }
}
