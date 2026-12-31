//! Playback, queue, and local Auto-DJ IPC commands.

use std::sync::atomic::Ordering;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::audio::PlaybackState;
use crate::library::auto_dj::AutoDjConfig;
use crate::library::TrackRecord;
use crate::state::{track_to_request, AppState, QueueEntry, QueueSnapshot, RepeatMode};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSnapshot {
    pub state: PlaybackState,
    pub current_track: Option<TrackRecord>,
    pub queue: Vec<TrackRecord>,
    pub queue_entries: Vec<QueueEntry>,
    pub current_index: Option<usize>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub auto_dj_enabled: bool,
    pub position_ms: u64,
}

#[tauri::command]
pub fn get_player_snapshot(state: State<'_, AppState>) -> PlayerSnapshot {
    let auto_dj_enabled = state.auto_dj.lock().enabled;
    let engine_state = state.engine.state();
    let restored =
        engine_state == PlaybackState::Stopped && state.has_restored_session.load(Ordering::Acquire);
    let (ui_state, position_ms) = if restored {
        (
            PlaybackState::Paused,
            state.restored_position_ms.load(Ordering::Acquire),
        )
    } else {
        (engine_state, state.engine.position_ms())
    };
    let q = state.queue.lock();
    PlayerSnapshot {
        state: ui_state,
        current_track: q.current().cloned(),
        queue: q.tracks(),
        queue_entries: q.entries.clone(),
        current_index: q.current_index,
        shuffle: q.shuffle,
        repeat: q.repeat,
        auto_dj_enabled,
        position_ms,
    }
}

#[tauri::command]
pub fn play_queue(
    app: AppHandle,
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
    start_index: usize,
) -> Result<(), String> {
    if track_ids.is_empty() {
        return Err("no valid tracks to play".to_owned());
    }

    let preserved = {
        let mut q = state.queue.lock();
        if q.matches_track_ids(&track_ids) {
            let idx = start_index.min(q.entries.len() - 1);
            q.current_index = Some(idx);
            q.clear_committed();
            q.invalidate_shuffle_next();
            q.entries.get(idx).map(|e| e.track.clone())
        } else {
            None
        }
    };

    let active = if let Some(track) = preserved {
        track
    } else {
        let tracks = state
            .db
            .get_tracks_by_ids(&track_ids)
            .map_err(|e| e.to_string())?;
        if tracks.is_empty() {
            return Err("no valid tracks to play".to_owned());
        }
        let idx = start_index.min(tracks.len() - 1);
        let active = tracks[idx].clone();
        state.queue.lock().set_user_queue(tracks, idx);
        active
    };

    state.clear_restored_session();
    state.begin_play_session(&active, true);
    state
        .engine
        .play_track(track_to_request(&active))
        .map_err(|e| e.to_string())?;
    state.engine.resume();
    let _ = state.maintain_auto_dj_queue(None);
    state.sync_gapless_preload();
    state.smtc.set_track(&active);
    let _ = app.emit("player://progress", 0_u64);
    let _ = app.emit("player://track-changed", &active);
    state.emit_queue_updated(&app);
    state.save_config();
    Ok(())
}

#[tauri::command]
pub fn play_next_in_queue(
    app: AppHandle,
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<(), String> {
    let track = state
        .db
        .get_track_by_id(track_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "track not found".to_owned())?;
    state.queue.lock().insert_next_user(track);
    state.sync_gapless_preload();
    state.emit_queue_updated(&app);
    Ok(())
}

#[tauri::command]
pub fn queue_last_in_queue(
    app: AppHandle,
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<(), String> {
    let track = state
        .db
        .get_track_by_id(track_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "track not found".to_owned())?;
    state.queue.lock().insert_last_user(track);
    state.sync_gapless_preload();
    state.emit_queue_updated(&app);
    Ok(())
}

#[tauri::command]
pub fn remove_from_queue(
    app: AppHandle,
    state: State<'_, AppState>,
    index: usize,
) -> Result<QueueSnapshot, String> {
    {
        let mut q = state.queue.lock();
        if q.is_locked_index(index) {
            return Err("cannot remove the currently playing or buffered gapless track".to_owned());
        }
        if q.remove_entry(index).is_none() {
            return Err("queue index out of range".to_owned());
        }
    }
    state.sync_gapless_preload();
    let snap = state.queue_snapshot();
    let _ = app.emit("player://queue-updated", &snap);
    Ok(snap)
}

#[tauri::command]
pub fn toggle_play(state: State<'_, AppState>) {
    state.toggle_play_or_restore();
}

#[tauri::command]
pub fn seek_track(state: State<'_, AppState>, position_ms: u64) {
    if state.engine.state() == PlaybackState::Stopped
        && state.has_restored_session.load(Ordering::Acquire)
    {
        state
            .restored_position_ms
            .store(position_ms, Ordering::Release);
        if let Some(track) = state.queue.lock().current() {
            state.smtc.set_timeline(position_ms, track.duration_ms);
        }
        return;
    }
    state.queue.lock().clear_committed();
    state.engine.seek(position_ms);
    if let Some(track) = state.queue.lock().current() {
        state.smtc.set_timeline(position_ms, track.duration_ms);
    }
}

#[tauri::command]
pub fn next_track(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let _ = state.advance_next_track(&app)?;
    Ok(())
}

#[tauri::command]
pub fn prev_track(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let _ = state.go_prev_track(&app)?;
    Ok(())
}

#[tauri::command]
pub fn set_shared_volume(
    state: State<'_, AppState>,
    linear: f32,
    persist: Option<bool>,
) -> Result<(), String> {
    let clamped = linear.clamp(0.0, 1.0);
    state.engine.set_shared_volume_live(clamped);
    if persist.unwrap_or(true) {
        state.save_config();
    }
    Ok(())
}

#[tauri::command]
pub fn set_shuffle(app: AppHandle, state: State<'_, AppState>, shuffle: bool) {
    let mut disabled_auto_dj = false;
    if shuffle {
        let mut adj = state.auto_dj.lock();
        if adj.enabled {
            adj.enabled = false;
            disabled_auto_dj = true;
        }
    }
    {
        let mut q = state.queue.lock();
        q.shuffle = shuffle;
        q.invalidate_shuffle_next();
    }
    if disabled_auto_dj {
        state.save_config();
    }
    state.sync_gapless_preload();
    state.emit_queue_updated(&app);
}

#[tauri::command]
pub fn set_repeat(state: State<'_, AppState>, mode: RepeatMode) {
    let mut q = state.queue.lock();
    q.repeat = mode;
    q.invalidate_shuffle_next();
    drop(q);
    state.sync_gapless_preload();
}

#[tauri::command]
pub fn get_auto_dj_config(state: State<'_, AppState>) -> AutoDjConfig {
    state.auto_dj.lock().clone()
}

#[tauri::command]
pub fn update_auto_dj_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: AutoDjConfig,
) -> Result<AutoDjConfig, String> {
    let sanitized = config.sanitized();
    let enabled = sanitized.enabled;
    *state.auto_dj.lock() = sanitized.clone();
    if enabled {
        let mut q = state.queue.lock();
        q.shuffle = false;
        q.invalidate_shuffle_next();
    }
    state.save_config();

    if enabled {
        let _ = state.maintain_auto_dj_queue(Some(sanitized.initial_size));
    }
    state.sync_gapless_preload();
    state.emit_queue_updated(&app);
    Ok(sanitized)
}

#[tauri::command]
pub fn toggle_auto_dj(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<AutoDjConfig, String> {
    let cfg = {
        let mut adj = state.auto_dj.lock();
        adj.enabled = enabled;
        adj.clone()
    };

    if enabled {
        let queue_was_empty = {
            let mut q = state.queue.lock();
            q.shuffle = false;
            q.invalidate_shuffle_next();
            q.entries.is_empty()
        };
        state.save_config();
        let added = state.maintain_auto_dj_queue(Some(cfg.initial_size))?;
        if queue_was_empty && added > 0 {
            let first = {
                let mut q = state.queue.lock();
                q.current_index = Some(0);
                q.entries.first().map(|e| e.track.clone())
            };
            if let Some(track) = first {
                state.clear_restored_session();
                state.begin_play_session(&track, true);
                state
                    .engine
                    .play_track(track_to_request(&track))
                    .map_err(|e| e.to_string())?;
                state.engine.resume();
                state.smtc.set_track(&track);
                let _ = app.emit("player://progress", 0_u64);
                let _ = app.emit("player://track-changed", &track);
            }
        }
    } else {
        state.save_config();
        state.queue.lock().clear_upcoming_auto_dj();
    }

    state.sync_gapless_preload();
    state.emit_queue_updated(&app);
    Ok(cfg)
}

#[tauri::command]
pub fn regenerate_auto_dj_upcoming(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<QueueSnapshot, String> {
    let cfg = state.auto_dj.lock().clone();
    if !cfg.enabled {
        return Err("Auto-DJ is not enabled".to_owned());
    }
    state.queue.lock().clear_upcoming_auto_dj();
    let target = cfg.initial_size.max(cfg.maintain_upcoming);
    state.maintain_auto_dj_queue(Some(target))?;
    state.sync_gapless_preload();
    let snap = state.queue_snapshot();
    let _ = app.emit("player://queue-updated", &snap);
    Ok(snap)
}

#[tauri::command]
pub fn seed_auto_dj_from_track(
    app: AppHandle,
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<QueueSnapshot, String> {
    let track = state
        .db
        .get_track_by_id(track_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "track not found".to_owned())?;

    let initial_size = {
        let mut adj = state.auto_dj.lock();
        adj.enabled = true;
        adj.initial_size
    };
    {
        let mut q = state.queue.lock();
        q.shuffle = false;
        q.set_user_queue(vec![track.clone()], 0);
    }
    state.clear_restored_session();
    state.save_config();

    state.begin_play_session(&track, true);
    state
        .engine
        .play_track(track_to_request(&track))
        .map_err(|e| e.to_string())?;
    state.engine.resume();
    let _ = state.maintain_auto_dj_queue(Some(initial_size));
    state.sync_gapless_preload();
    state.smtc.set_track(&track);
    let _ = app.emit("player://progress", 0_u64);
    let _ = app.emit("player://track-changed", &track);
    let snap = state.queue_snapshot();
    let _ = app.emit("player://queue-updated", &snap);
    state.save_config();
    Ok(snap)
}

#[tauri::command]
pub fn set_track_exclude_from_auto_dj(
    app: AppHandle,
    state: State<'_, AppState>,
    track_id: i64,
    excluded: bool,
) -> Result<TrackRecord, String> {
    let updated = state
        .db
        .set_track_exclude_from_auto_dj(track_id, excluded)
        .map_err(|e| e.to_string())?;
    let mut queue_changed = false;
    if excluded {
        let mut ids = std::collections::HashSet::with_capacity(1);
        ids.insert(track_id);
        let removed = state.queue.lock().remove_upcoming_auto_dj_by_ids(&ids);
        if removed > 0 {
            queue_changed = true;
            let _ = state.maintain_auto_dj_queue(None);
        }
        state.sync_gapless_preload();
    }
    state.refresh_queue_tracks_from_db(&app, &[track_id]);
    let _ = app.emit("library://track-updated", &updated);
    if queue_changed {
        state.emit_queue_updated(&app);
    }
    Ok(updated)
}

#[tauri::command]
pub fn set_album_exclude_from_auto_dj(
    app: AppHandle,
    state: State<'_, AppState>,
    album: String,
    album_artist: String,
    excluded: bool,
) -> Result<usize, String> {
    let affected_ids = state
        .db
        .set_album_exclude_from_auto_dj(&album, &album_artist, excluded)
        .map_err(|e| e.to_string())?;
    if affected_ids.is_empty() {
        return Ok(0);
    }
    let mut queue_changed = false;
    if excluded {
        let id_set: std::collections::HashSet<i64> = affected_ids.iter().copied().collect();
        let removed = state.queue.lock().remove_upcoming_auto_dj_by_ids(&id_set);
        if removed > 0 {
            queue_changed = true;
            let _ = state.maintain_auto_dj_queue(None);
        }
        state.sync_gapless_preload();
    }
    state.refresh_queue_tracks_from_db(&app, &affected_ids);
    let _ = app.emit("library://updated", 0usize);
    if queue_changed {
        state.emit_queue_updated(&app);
    }
    Ok(affected_ids.len())
}

#[tauri::command]
pub fn get_excluded_auto_dj_tracks(
    state: State<'_, AppState>,
) -> Result<Vec<TrackRecord>, String> {
    state
        .db
        .get_excluded_auto_dj_tracks()
        .map_err(|e| e.to_string())
}
