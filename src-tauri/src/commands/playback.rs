//! Playback and queue IPC commands.

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::audio::PlaybackState;
use crate::library::TrackRecord;
use crate::state::{track_to_request, AppState, RepeatMode};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSnapshot {
    pub state: PlaybackState,
    pub current_track: Option<TrackRecord>,
    pub queue: Vec<TrackRecord>,
    pub current_index: Option<usize>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub position_ms: u64,
}

#[tauri::command]
pub fn get_player_snapshot(state: State<'_, AppState>) -> PlayerSnapshot {
    let q = state.queue.lock();
    PlayerSnapshot {
        state: state.engine.state(),
        current_track: q.current().cloned(),
        queue: q.tracks.clone(),
        current_index: q.current_index,
        shuffle: q.shuffle,
        repeat: q.repeat,
        position_ms: state.engine.position_ms(),
    }
}

#[tauri::command]
pub fn play_queue(
    app: AppHandle,
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
    start_index: usize,
) -> Result<(), String> {
    let mut tracks = Vec::with_capacity(track_ids.len());
    for id in track_ids {
        if let Ok(Some(t)) = state.db.get_track_by_id(id) {
            tracks.push(t);
        }
    }
    if tracks.is_empty() {
        return Err("no valid tracks to play".to_owned());
    }
    let idx = start_index.min(tracks.len() - 1);
    let active = tracks[idx].clone();
    {
        let mut q = state.queue.lock();
        q.tracks = tracks;
        q.current_index = Some(idx);
    }

    state
        .engine
        .play_track(track_to_request(&active))
        .map_err(|e| e.to_string())?;
    state.engine.resume();
    state.sync_gapless_preload();
    state.smtc.set_track(&active);
    let _ = app.emit("player://progress", 0_u64);
    let _ = app.emit("player://track-changed", &active);
    let _ = app.emit("player://queue-changed", idx);
    Ok(())
}

#[tauri::command]
pub fn play_next_in_queue(
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<(), String> {
    let track = state
        .db
        .get_track_by_id(track_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "track not found".to_owned())?;
    {
        let mut q = state.queue.lock();
        match q.current_index {
            Some(idx) if idx < q.tracks.len() => q.tracks.insert(idx + 1, track),
            _ => q.tracks.push(track),
        }
    }
    state.sync_gapless_preload();
    Ok(())
}

#[tauri::command]
pub fn toggle_play(state: State<'_, AppState>) {
    match state.engine.state() {
        PlaybackState::Playing => state.engine.pause(),
        PlaybackState::Paused => state.engine.resume(),
        PlaybackState::Stopped => {
            let maybe = state.queue.lock().current().cloned();
            if let Some(track) = maybe {
                let _ = state.engine.play_track(track_to_request(&track));
                state.sync_gapless_preload();
            }
        }
    }
}

#[tauri::command]
pub fn seek_track(state: State<'_, AppState>, position_ms: u64) {
    state.engine.seek(position_ms);
    if let Some(track) = state.queue.lock().current() {
        state.smtc.set_timeline(position_ms, track.duration_ms);
    }
}

#[tauri::command]
pub fn next_track(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let next = {
        let mut q = state.queue.lock();
        let Some(idx) = q.next_index() else {
            return Ok(());
        };
        q.current_index = Some(idx);
        q.tracks.get(idx).cloned()
    };
    if let Some(track) = next {
        state
            .engine
            .play_track(track_to_request(&track))
            .map_err(|e| e.to_string())?;
        state.engine.resume();
        state.sync_gapless_preload();
        state.smtc.set_track(&track);
        let _ = app.emit("player://progress", 0_u64);
        let _ = app.emit("player://track-changed", &track);
    }
    Ok(())
}

#[tauri::command]
pub fn prev_track(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if state.engine.position_ms() > 3000 {
        state.engine.seek(0);
        let _ = app.emit("player://progress", 0_u64);
        return Ok(());
    }
    let prev = {
        let mut q = state.queue.lock();
        let Some(idx) = q.prev_index() else {
            return Ok(());
        };
        q.current_index = Some(idx);
        q.tracks.get(idx).cloned()
    };
    if let Some(track) = prev {
        state
            .engine
            .play_track(track_to_request(&track))
            .map_err(|e| e.to_string())?;
        state.engine.resume();
        state.sync_gapless_preload();
        state.smtc.set_track(&track);
        let _ = app.emit("player://progress", 0_u64);
        let _ = app.emit("player://track-changed", &track);
    }
    Ok(())
}

#[tauri::command]
pub fn set_shared_volume(state: State<'_, AppState>, linear: f32) -> Result<(), String> {
    let mut cfg = state.engine.config();
    cfg.shared_volume_linear = linear.clamp(0.0, 1.0);
    state.engine.update_config(cfg).map_err(|e| e.to_string())?;
    state.save_config();
    Ok(())
}

#[tauri::command]
pub fn set_shuffle(state: State<'_, AppState>, shuffle: bool) {
    state.queue.lock().shuffle = shuffle;
}

#[tauri::command]
pub fn set_repeat(state: State<'_, AppState>, mode: RepeatMode) {
    state.queue.lock().repeat = mode;
    state.sync_gapless_preload();
}
