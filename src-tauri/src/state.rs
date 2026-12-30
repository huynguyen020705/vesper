//! Shared Tauri managed application state.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter};

use crate::audio::types::{PlaybackState, TrackRequest};
use crate::audio::AudioEngine;
use crate::config::{LastSessionState, PersistedConfig};
use crate::library::auto_dj::{
    resolve_source_pool, select_upcoming_tracks, unix_now_secs, AutoDjConfig, SplitMix64,
};
use crate::library::db::LibraryDb;
use crate::library::watcher::LibraryWatcher;
use crate::library::TrackRecord;
use crate::platform::smtc::SmtcController;
use crate::platform::taskbar_island::{TaskbarIslandConfig, TaskbarIslandController};

/// Queue repeat behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

/// Provenance of a track inside [`PlayQueue`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum QueueOrigin {
    #[default]
    User,
    AutoDj,
}

/// Single queued track paired with its origin (`User` vs `AutoDj`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueEntry {
    pub track: TrackRecord,
    pub origin: QueueOrigin,
}

/// Authoritative queue state emitted to the frontend via `player://queue-updated`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueSnapshot {
    pub entries: Vec<QueueEntry>,
    pub current_index: Option<usize>,
    pub auto_dj_enabled: bool,
    pub shuffle: bool,
}

/// Active play queue owned by `AppState`.
#[derive(Debug, Clone)]
pub struct PlayQueue {
    pub entries: Vec<QueueEntry>,
    pub current_index: Option<usize>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    shuffle_next: Option<usize>,
    shuffle_rng: SplitMix64,
}

impl Default for PlayQueue {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            current_index: None,
            shuffle: false,
            repeat: RepeatMode::Off,
            shuffle_next: None,
            shuffle_rng: SplitMix64::from_entropy(),
        }
    }
}

impl PlayQueue {
    /// Creates an empty queue with a deterministic shuffle RNG seed (for tests).
    #[cfg(test)]
    pub fn new_with_seed(seed: u64) -> Self {
        Self {
            entries: Vec::new(),
            current_index: None,
            shuffle: false,
            repeat: RepeatMode::Off,
            shuffle_next: None,
            shuffle_rng: SplitMix64::new(seed),
        }
    }

    /// Returns the currently active track, if any.
    pub fn current(&self) -> Option<&TrackRecord> {
        self.current_index
            .and_then(|idx| self.entries.get(idx))
            .map(|e| &e.track)
    }

    /// Returns a plain `Vec<TrackRecord>` projection of all entries.
    pub fn tracks(&self) -> Vec<TrackRecord> {
        self.entries.iter().map(|e| e.track.clone()).collect()
    }

    /// Replaces the entire queue with explicit [`QueueEntry`] provenance starting at `start_index`.
    pub fn set_entries(&mut self, entries: Vec<QueueEntry>, start_index: usize) {
        let len = entries.len();
        self.entries = entries;
        self.current_index = (len > 0).then(|| start_index.min(len - 1));
        self.shuffle_next = None;
    }

    /// Replaces the entire queue with user-selected tracks starting at `start_index`.
    pub fn set_user_queue(&mut self, tracks: Vec<TrackRecord>, start_index: usize) {
        let len = tracks.len();
        self.entries = tracks
            .into_iter()
            .map(|track| QueueEntry {
                track,
                origin: QueueOrigin::User,
            })
            .collect();
        self.current_index = (len > 0).then(|| start_index.min(len - 1));
        self.shuffle_next = None;
    }

    /// Returns `true` if `track_ids` matches the exact sequence currently in the queue.
    pub fn matches_track_ids(&self, track_ids: &[i64]) -> bool {
        self.entries.len() == track_ids.len()
            && self
                .entries
                .iter()
                .zip(track_ids.iter())
                .all(|(entry, id)| entry.track.id == *id)
    }

    /// Inserts a `User` track immediately after `current_index` (or appends when stopped).
    pub fn insert_next_user(&mut self, track: TrackRecord) {
        let entry = QueueEntry {
            track,
            origin: QueueOrigin::User,
        };
        match self.current_index {
            Some(idx) if idx < self.entries.len() => self.entries.insert(idx + 1, entry),
            _ => self.entries.push(entry),
        }
        self.shuffle_next = None;
    }

    /// Inserts a `User` track at the end of the contiguous upcoming `User` block,
    /// strictly before the first upcoming `AutoDj` track.
    pub fn insert_last_user(&mut self, track: TrackRecord) {
        let entry = QueueEntry {
            track,
            origin: QueueOrigin::User,
        };
        let start = self.current_index.map(|i| i + 1).unwrap_or(0);
        let mut insert_at = start.min(self.entries.len());
        while insert_at < self.entries.len()
            && self.entries[insert_at].origin == QueueOrigin::User
        {
            insert_at += 1;
        }
        self.entries.insert(insert_at, entry);
        self.shuffle_next = None;
    }

    /// Removes the entry at `index`, keeping `current_index` aligned.
    pub fn remove_entry(&mut self, index: usize) -> Option<QueueEntry> {
        if index >= self.entries.len() {
            return None;
        }
        let removed = self.entries.remove(index);
        if let Some(cur) = self.current_index {
            if self.entries.is_empty() {
                self.current_index = None;
            } else if index < cur {
                self.current_index = Some(cur - 1);
            } else if index == cur && cur >= self.entries.len() {
                self.current_index = Some(self.entries.len() - 1);
            }
        }
        self.shuffle_next = None;
        Some(removed)
    }

    /// Trims history entries strictly before `current_index` down to `retain_history`,
    /// updating `current_index` accurately. Returns the number of entries removed.
    pub fn trim_history(&mut self, retain_history: usize) -> usize {
        let Some(cur) = self.current_index else {
            return 0;
        };
        if cur <= retain_history {
            return 0;
        }
        let drop_count = cur - retain_history;
        self.entries.drain(0..drop_count);
        self.current_index = Some(cur - drop_count);
        self.shuffle_next = None;
        drop_count
    }

    /// Removes all upcoming `AutoDj` entries strictly after `current_index`,
    /// preserving all `User` entries. Returns the number of entries removed.
    pub fn clear_upcoming_auto_dj(&mut self) -> usize {
        let before = self.entries.len();
        let cur = self.current_index;
        let mut idx = 0usize;
        self.entries.retain(|entry| {
            let keep = match cur {
                Some(c) if idx > c => entry.origin != QueueOrigin::AutoDj,
                None => entry.origin != QueueOrigin::AutoDj,
                _ => true,
            };
            idx += 1;
            keep
        });
        self.shuffle_next = None;
        before - self.entries.len()
    }

    /// Returns the number of entries strictly after `current_index`.
    pub fn upcoming_count(&self) -> usize {
        match self.current_index {
            Some(cur) if cur < self.entries.len() => self.entries.len() - (cur + 1),
            None => self.entries.len(),
            _ => 0,
        }
    }

    /// Clears the cached shuffle pick (call when queue order, shuffle, or repeat changes).
    pub fn invalidate_shuffle_next(&mut self) {
        self.shuffle_next = None;
    }

    /// Computes the next track index respecting `repeat` and `shuffle` without advancing.
    ///
    /// When `shuffle` is enabled, the chosen index is cached in `shuffle_next` so
    /// `sync_gapless_preload()` and `TrackFinished` always agree on the same track.
    pub fn peek_next_index(&mut self) -> Option<usize> {
        let len = self.entries.len();
        if len == 0 {
            return None;
        }
        let cur = self.current_index?;
        if self.repeat == RepeatMode::One {
            return Some(cur);
        }
        if self.shuffle {
            if let Some(cached) = self.shuffle_next
                && cached < len
                && (len == 1 || cached != cur)
            {
                return Some(cached);
            }
            let picked = if len == 1 {
                0
            } else {
                let offset = 1 + self.shuffle_rng.next_usize(len - 1);
                (cur + offset) % len
            };
            self.shuffle_next = Some(picked);
            return Some(picked);
        }
        match self.repeat {
            RepeatMode::One => Some(cur),
            RepeatMode::All => Some((cur + 1) % len),
            RepeatMode::Off => (cur + 1 < len).then_some(cur + 1),
        }
    }

    /// Advances `current_index` to the next track index and clears any cached shuffle pick.
    pub fn advance_to_next_index(&mut self) -> Option<usize> {
        let next = self.peek_next_index()?;
        self.current_index = Some(next);
        self.shuffle_next = None;
        Some(next)
    }

    /// Computes the previous track index respecting `repeat` mode.
    pub fn prev_index(&self) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        let cur = self.current_index?;
        if cur > 0 {
            Some(cur - 1)
        } else if self.repeat == RepeatMode::All {
            Some(self.entries.len() - 1)
        } else {
            Some(0)
        }
    }

    /// Collects history up to and including `current_index` for Auto-DJ context.
    pub fn history_context(&self) -> Vec<TrackRecord> {
        match self.current_index {
            Some(cur) => self
                .entries
                .iter()
                .take(cur + 1)
                .map(|e| e.track.clone())
                .collect(),
            None => Vec::new(),
        }
    }

    /// Collects IDs of all upcoming tracks strictly after `current_index`.
    pub fn upcoming_ids(&self) -> HashSet<i64> {
        let start = self.current_index.map(|i| i + 1).unwrap_or(0);
        self.entries
            .iter()
            .skip(start)
            .map(|e| e.track.id)
            .collect()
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
    pub auto_dj: Mutex<AutoDjConfig>,
    pub auto_dj_rng: Mutex<SplitMix64>,
    pub taskbar_island_config: Mutex<TaskbarIslandConfig>,
    pub island_controller: Arc<TaskbarIslandController>,
    pub main_visible: AtomicBool,
    pub app_exiting: AtomicBool,
    pub watcher: Mutex<Option<LibraryWatcher>>,
    pub fft_channels: Arc<Mutex<HashMap<String, FftChannelSlot>>>,
    pub fft_wake: Arc<Condvar>,
    pub restored_position_ms: AtomicU64,
    pub has_restored_session: AtomicBool,
    pub is_scanning: Arc<AtomicBool>,
    pub is_analyzing: Arc<AtomicBool>,
    pub cancel_analysis: Arc<AtomicBool>,
    pub config_path: PathBuf,
    pub covers_dir: PathBuf,
    pub smtc: SmtcController,
}

impl AppState {
    /// Builds a bounded `LastSessionState` snapshot of the current queue and position.
    pub fn build_last_session(&self) -> Option<LastSessionState> {
        let (entries, current_index, shuffle, repeat) = {
            let q = self.queue.lock();
            let list: Vec<(i64, QueueOrigin)> =
                q.entries.iter().map(|e| (e.track.id, e.origin)).collect();
            let cur = q.current_index.unwrap_or(0);
            (list, cur, q.shuffle, q.repeat)
        };
        let position_ms = if self.engine.state() == PlaybackState::Stopped
            && self.has_restored_session.load(Ordering::Acquire)
        {
            self.restored_position_ms.load(Ordering::Acquire)
        } else {
            self.engine.position_ms()
        };
        LastSessionState::from_entries(&entries, current_index, position_ms, shuffle, repeat)
    }

    /// Reloads updated metadata/cover paths from SQLite into matching entries in `self.queue`,
    /// refreshing SMTC and emitting `player://track-changed` / `player://queue-updated`.
    pub fn refresh_queue_tracks_from_db(&self, app: &AppHandle, updated_ids: &[i64]) {
        if updated_ids.is_empty() {
            return;
        }
        let Ok(fresh_list) = self.db.get_tracks_by_ids(updated_ids) else {
            return;
        };
        let fresh_map: HashMap<i64, TrackRecord> =
            fresh_list.into_iter().map(|t| (t.id, t)).collect();
        if fresh_map.is_empty() {
            return;
        }

        let mut any_changed = false;
        let mut current_updated: Option<TrackRecord> = None;
        {
            let mut q = self.queue.lock();
            let cur_idx = q.current_index;
            for (idx, entry) in q.entries.iter_mut().enumerate() {
                if let Some(fresh) = fresh_map.get(&entry.track.id) {
                    entry.track = fresh.clone();
                    any_changed = true;
                    if cur_idx == Some(idx) {
                        current_updated = Some(fresh.clone());
                    }
                }
            }
        }

        if let Some(cur) = current_updated {
            self.smtc.set_track(&cur);
            let _ = app.emit("player://track-changed", &cur);
        }
        if any_changed {
            self.emit_queue_updated(app);
        }
    }

    /// Clears the lazy restored-session marker once live playback begins or replaces the queue.
    pub fn clear_restored_session(&self) {
        self.has_restored_session.store(false, Ordering::Release);
        self.restored_position_ms.store(0, Ordering::Release);
    }

    /// Takes the restored position in ms (if a restored session is waiting to start).
    pub fn take_restored_position_ms(&self) -> u64 {
        if self.has_restored_session.swap(false, Ordering::AcqRel) {
            self.restored_position_ms.swap(0, Ordering::AcqRel)
        } else {
            0
        }
    }

    /// Resolves a filesystem path for lyrics/spectrogram requests, supporting unindexed
    /// external files (Open With / drag-drop) via explicit `path` or negative temp IDs in `PlayQueue`.
    pub fn resolve_track_path(
        &self,
        track_id: i64,
        explicit_path: Option<&str>,
    ) -> Result<PathBuf, String> {
        if let Some(p) = explicit_path {
            let trimmed = p.trim();
            if !trimmed.is_empty() {
                let pb = PathBuf::from(trimmed);
                if pb.exists() {
                    return Ok(pb);
                }
            }
        }
        if track_id > 0
            && let Ok(Some(t)) = self.db.get_track_by_id(track_id)
        {
            return Ok(PathBuf::from(t.path));
        }
        if let Some(found) = self
            .queue
            .lock()
            .entries
            .iter()
            .find(|e| e.track.id == track_id)
            .map(|e| PathBuf::from(&e.track.path))
            && found.exists()
        {
            return Ok(found);
        }
        Err("track not found".to_owned())
    }

    /// Resumes playback, or starts a lazily restored paused session from its saved timestamp.
    pub fn toggle_play_or_restore(&self) {
        match self.engine.state() {
            PlaybackState::Playing => self.engine.pause(),
            PlaybackState::Paused => self.engine.resume(),
            PlaybackState::Stopped => {
                let start_ms = self.take_restored_position_ms();
                let maybe = self.queue.lock().current().cloned();
                if let Some(track) = maybe {
                    let _ = self.engine.play_track_at(track_to_request(&track), start_ms);
                    self.sync_gapless_preload();
                }
            }
        }
    }

    /// Persists the current audio config, watched folders, Auto-DJ, Island, and last session.
    pub fn save_config(&self) {
        let cfg = PersistedConfig {
            audio: self.engine.config(),
            watched_folders: self.db.get_watched_folders().unwrap_or_default(),
            auto_dj: self.auto_dj.lock().clone(),
            taskbar_island: self.taskbar_island_config.lock().clone(),
            last_session: self.build_last_session(),
        };
        let _ = cfg.save(&self.config_path);
    }

    /// Builds an authoritative snapshot of the current queue and mode flags.
    pub fn queue_snapshot(&self) -> QueueSnapshot {
        let auto_dj_enabled = self.auto_dj.lock().enabled;
        let q = self.queue.lock();
        QueueSnapshot {
            entries: q.entries.clone(),
            current_index: q.current_index,
            auto_dj_enabled,
            shuffle: q.shuffle,
        }
    }

    /// Emits `player://queue-updated` with the latest authoritative queue snapshot.
    pub fn emit_queue_updated(&self, app: &AppHandle) {
        let snap = self.queue_snapshot();
        let _ = app.emit("player://queue-updated", snap);
    }

    /// Updates gapless preload for the upcoming track in the queue.
    pub fn sync_gapless_preload(&self) {
        let next_req = {
            let mut q = self.queue.lock();
            q.peek_next_index()
                .and_then(|idx| q.entries.get(idx))
                .map(|e| track_to_request(&e.track))
        };
        let _ = self.engine.preload_next(next_req);
    }

    /// Trims history and replenishes upcoming `AutoDj` entries when Auto-DJ is enabled.
    ///
    /// Resolves the SQLite source pool without holding `self.queue` lock.
    pub fn maintain_auto_dj_queue(
        &self,
        target_upcoming_override: Option<usize>,
    ) -> Result<usize, String> {
        let cfg = self.auto_dj.lock().clone();
        if !cfg.enabled {
            return Ok(0);
        }

        let target = target_upcoming_override
            .unwrap_or(cfg.maintain_upcoming)
            .clamp(1, 100);

        let initial_needed = {
            let mut q = self.queue.lock();
            q.trim_history(cfg.retain_history);
            target.saturating_sub(q.upcoming_count())
        };
        if initial_needed == 0 {
            return Ok(0);
        }

        let pool = resolve_source_pool(&self.db, &cfg)?;
        let now_secs = unix_now_secs();

        let mut q = self.queue.lock();
        let needed = target.saturating_sub(q.upcoming_count());
        if needed == 0 {
            return Ok(0);
        }
        let history = q.history_context();
        let upcoming_ids = q.upcoming_ids();
        let mut rng = self.auto_dj_rng.lock();
        let picked = select_upcoming_tracks(
            &pool,
            &history,
            &upcoming_ids,
            needed,
            &cfg,
            now_secs,
            &mut rng,
        )?;
        let added = picked.len();
        for track in picked {
            q.entries.push(QueueEntry {
                track,
                origin: QueueOrigin::AutoDj,
            });
        }
        if added > 0 {
            q.invalidate_shuffle_next();
        }
        Ok(added)
    }

    /// Centralized handler invoked when `AudioEngineEvent::TrackFinished` fires.
    ///
    /// Records play history first, advances `current_index`, maintains Auto-DJ,
    /// refreshes gapless preload, updates SMTC, and emits frontend events.
    pub fn advance_on_track_finished(&self, app: &AppHandle) {
        let finished_track = self.queue.lock().current().cloned();
        if let Some(ft) = finished_track {
            let _ = self.db.record_play_history(ft.id, ft.duration_ms);
        }

        let next_track = {
            let mut q = self.queue.lock();
            q.advance_to_next_index()
                .and_then(|idx| q.entries.get(idx))
                .map(|e| e.track.clone())
        };

        let _ = self.maintain_auto_dj_queue(None);
        self.sync_gapless_preload();
        self.clear_restored_session();

        if let Some(track) = next_track {
            self.smtc.set_track(&track);
            let _ = app.emit("player://progress", 0_u64);
            let _ = app.emit("player://track-changed", &track);
        }
        self.emit_queue_updated(app);
        self.save_config();
    }

    /// Centralized skip-to-next used by IPC, tray menu, and SMTC hardware media keys.
    pub fn advance_next_track(&self, app: &AppHandle) -> Result<Option<TrackRecord>, String> {
        let auto_dj_enabled = self.auto_dj.lock().enabled;
        if auto_dj_enabled && self.queue.lock().upcoming_count() == 0 {
            let _ = self.maintain_auto_dj_queue(None);
        }

        let next_track = {
            let mut q = self.queue.lock();
            q.advance_to_next_index()
                .and_then(|idx| q.entries.get(idx))
                .map(|e| e.track.clone())
        };

        let Some(track) = next_track else {
            self.emit_queue_updated(app);
            return Ok(None);
        };

        self.clear_restored_session();
        self.engine
            .play_track(track_to_request(&track))
            .map_err(|e| e.to_string())?;
        self.engine.resume();
        let _ = self.maintain_auto_dj_queue(None);
        self.sync_gapless_preload();
        self.smtc.set_track(&track);
        let _ = app.emit("player://progress", 0_u64);
        let _ = app.emit("player://track-changed", &track);
        self.emit_queue_updated(app);
        self.save_config();
        Ok(Some(track))
    }

    /// Centralized previous-track handler used by IPC and SMTC hardware media keys.
    pub fn go_prev_track(&self, app: &AppHandle) -> Result<Option<TrackRecord>, String> {
        if self.engine.position_ms() > 3000 {
            self.engine.seek(0);
            let _ = app.emit("player://progress", 0_u64);
            return Ok(None);
        }
        let prev_track = {
            let mut q = self.queue.lock();
            let Some(idx) = q.prev_index() else {
                return Ok(None);
            };
            q.current_index = Some(idx);
            q.invalidate_shuffle_next();
            q.entries.get(idx).map(|e| e.track.clone())
        };
        if let Some(track) = prev_track {
            self.clear_restored_session();
            self.engine
                .play_track(track_to_request(&track))
                .map_err(|e| e.to_string())?;
            self.engine.resume();
            self.sync_gapless_preload();
            self.smtc.set_track(&track);
            let _ = app.emit("player://progress", 0_u64);
            let _ = app.emit("player://track-changed", &track);
            self.emit_queue_updated(app);
            self.save_config();
            return Ok(Some(track));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_track(id: i64, title: &str) -> TrackRecord {
        TrackRecord {
            id,
            path: format!("C:\\Music\\{id}.flac"),
            title: title.to_owned(),
            artist: "Artist".to_owned(),
            album_artist: "Artist".to_owned(),
            album: "Album".to_owned(),
            composer: None,
            track_number: Some(id as u32),
            disc_number: Some(1),
            year: Some(2022),
            genre: Some("Rock".to_owned()),
            codec: "FLAC".to_owned(),
            sample_rate: 44_100,
            bit_depth: 16,
            channels: 2,
            bitrate_kbps: Some(900),
            duration_ms: 180_000,
            cover_path: None,
            is_favorite: false,
            cue_start_frame: None,
            cue_end_frame: None,
            replay_gain_track_db: None,
            replay_gain_album_db: None,
            replay_gain_peak: None,
            true_peak_dbtp: None,
            dr_score: Some(10),
            album_dr_score: Some(10),
            canonical_album_key: None,
            edition_label: None,
            play_count: 0,
            last_played_at: None,
            booklet_path: None,
            iso_area: None,
            iso_track_index: None,
            iso_start_lsn: None,
            iso_end_lsn: None,
        }
    }

    #[test]
    fn fft_channel_slot_ignores_stale_unsubscribe_and_subscribe() {
        let mut slot = VersionedSlot::<&'static str>::default();
        assert_eq!(slot.channel, None);

        slot.subscribe(2, "ch2");
        assert_eq!(slot.generation, 2);
        assert_eq!(slot.channel, Some("ch2"));

        slot.unsubscribe(1);
        assert_eq!(slot.generation, 2);
        assert_eq!(slot.channel, Some("ch2"));

        slot.subscribe(1, "ch1");
        assert_eq!(slot.channel, Some("ch2"));

        slot.unsubscribe(2);
        assert_eq!(slot.channel, None);

        slot.subscribe(3, "ch3");
        assert_eq!(slot.generation, 3);
        assert_eq!(slot.channel, Some("ch3"));
    }

    #[test]
    fn queue_last_in_queue_inserts_before_auto_dj_group() {
        let mut q = PlayQueue::new_with_seed(1);
        q.entries = vec![
            QueueEntry {
                track: mk_track(1, "Current"),
                origin: QueueOrigin::User,
            },
            QueueEntry {
                track: mk_track(2, "UserNext"),
                origin: QueueOrigin::User,
            },
            QueueEntry {
                track: mk_track(3, "Auto1"),
                origin: QueueOrigin::AutoDj,
            },
            QueueEntry {
                track: mk_track(4, "Auto2"),
                origin: QueueOrigin::AutoDj,
            },
        ];
        q.current_index = Some(0);

        q.insert_last_user(mk_track(5, "UserLast"));
        let ids: Vec<(i64, QueueOrigin)> =
            q.entries.iter().map(|e| (e.track.id, e.origin)).collect();
        assert_eq!(
            ids,
            vec![
                (1, QueueOrigin::User),
                (2, QueueOrigin::User),
                (5, QueueOrigin::User),
                (3, QueueOrigin::AutoDj),
                (4, QueueOrigin::AutoDj),
            ]
        );
    }

    #[test]
    fn retain_history_trims_front_and_updates_current_index() {
        let mut q = PlayQueue::new_with_seed(1);
        q.set_user_queue(
            (1..=8).map(|i| mk_track(i, &format!("T{i}"))).collect(),
            5,
        );
        assert_eq!(q.current_index, Some(5));
        assert_eq!(q.current().map(|t| t.id), Some(6));

        let dropped = q.trim_history(2);
        assert_eq!(dropped, 3);
        assert_eq!(q.current_index, Some(2));
        assert_eq!(q.current().map(|t| t.id), Some(6));
        assert_eq!(
            q.entries.iter().map(|e| e.track.id).collect::<Vec<_>>(),
            vec![4, 5, 6, 7, 8]
        );
    }

    #[test]
    fn clear_upcoming_auto_dj_preserves_user_tracks() {
        let mut q = PlayQueue::new_with_seed(1);
        q.entries = vec![
            QueueEntry {
                track: mk_track(1, "PastAuto"),
                origin: QueueOrigin::AutoDj,
            },
            QueueEntry {
                track: mk_track(2, "Current"),
                origin: QueueOrigin::User,
            },
            QueueEntry {
                track: mk_track(3, "UpcomingUser"),
                origin: QueueOrigin::User,
            },
            QueueEntry {
                track: mk_track(4, "UpcomingAuto"),
                origin: QueueOrigin::AutoDj,
            },
            QueueEntry {
                track: mk_track(5, "UpcomingAuto2"),
                origin: QueueOrigin::AutoDj,
            },
        ];
        q.current_index = Some(1);

        let removed = q.clear_upcoming_auto_dj();
        assert_eq!(removed, 2);
        assert_eq!(
            q.entries.iter().map(|e| e.track.id).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
    }

    #[test]
    fn standard_shuffle_works_and_is_stable_for_preload() {
        let mut q = PlayQueue::new_with_seed(2026);
        q.set_user_queue(
            (1..=12).map(|i| mk_track(i, &format!("T{i}"))).collect(),
            0,
        );
        q.shuffle = true;

        let first_peek = q.peek_next_index().expect("shuffle should pick next");
        let second_peek = q.peek_next_index().expect("peek must be stable");
        assert_eq!(first_peek, second_peek);
        assert_ne!(first_peek, 0);

        let advanced = q.advance_to_next_index().expect("advance should match peek");
        assert_eq!(advanced, first_peek);
        assert_eq!(q.current_index, Some(first_peek));

        let next_peek = q.peek_next_index().expect("next shuffle pick");
        assert_ne!(next_peek, advanced);
    }
}
