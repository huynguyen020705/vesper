//! Library management, querying, playlists, favorites, and lyrics IPC commands.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use tauri::{AppHandle, Emitter, State};

use crate::library::lyrics::load_lyrics_for_track;
use crate::library::scanner::scan_folders;
use crate::library::{
    AlbumSummary, ArtistSummary, FolderNode, LyricsPayload, PlaylistSummary, TrackRecord,
};
use crate::state::AppState;

#[tauri::command]
pub fn get_watched_folders(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    state.db.get_watched_folders().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_music_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<usize, String> {
    state
        .db
        .add_watched_folder(&path)
        .map_err(|e| e.to_string())?;
    if let Some(w) = state.watcher.lock().as_mut() {
        w.watch_folder(&path);
    }
    state.save_config();
    trigger_background_scan(app, &state);
    state
        .db
        .track_count()
        .map(|c| c as usize)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_music_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<(), String> {
    state
        .db
        .remove_watched_folder(&path)
        .map_err(|e| e.to_string())?;
    if let Some(w) = state.watcher.lock().as_mut() {
        w.unwatch_folder(&path);
    }
    state.save_config();
    let _ = app.emit("library://updated", state.db.track_count().unwrap_or(0));
    Ok(())
}

#[tauri::command]
pub fn rescan_library(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    trigger_background_scan(app, &state);
    Ok(())
}

pub fn trigger_background_scan(app: AppHandle, state: &AppState) {
    if state
        .is_scanning
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return;
    }

    let db = Arc::clone(&state.db);
    let covers_dir = state.covers_dir.clone();
    let scanning_flag = Arc::clone(&state.is_scanning);

    std::thread::Builder::new()
        .name("vesper-scanner".to_owned())
        .spawn(move || {
            let folders = db.get_watched_folders().unwrap_or_default();
            let mut last_emit = 0usize;
            let result = scan_folders(&folders, &db, &covers_dir, |progress| {
                if progress.scanned == 1
                    || progress.scanned == progress.total
                    || progress.scanned.saturating_sub(last_emit) >= 20
                {
                    last_emit = progress.scanned;
                    let _ = app.emit("library://scan-progress", &progress);
                }
            });
            scanning_flag.store(false, Ordering::Release);
            if let Ok(total) = result {
                let _ = app.emit("library://updated", total);
            }
        })
        .ok();
}

#[tauri::command]
pub fn get_albums(state: State<'_, AppState>) -> Result<Vec<AlbumSummary>, String> {
    state.db.get_albums().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_album_tracks(
    state: State<'_, AppState>,
    album: String,
    album_artist: String,
) -> Result<Vec<TrackRecord>, String> {
    state
        .db
        .get_album_tracks(&album, &album_artist)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_artists(state: State<'_, AppState>) -> Result<Vec<ArtistSummary>, String> {
    state.db.get_artists().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_all_tracks(state: State<'_, AppState>) -> Result<Vec<TrackRecord>, String> {
    state.db.get_all_tracks().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_favorite_tracks(state: State<'_, AppState>) -> Result<Vec<TrackRecord>, String> {
    state.db.get_favorite_tracks().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_folder_tree(state: State<'_, AppState>) -> Result<Vec<FolderNode>, String> {
    state.db.get_folder_tree().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_tracks_in_folder(
    state: State<'_, AppState>,
    folder: String,
) -> Result<Vec<TrackRecord>, String> {
    state
        .db
        .get_tracks_in_folder(&folder)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn search_library(
    state: State<'_, AppState>,
    query: String,
) -> Result<Vec<TrackRecord>, String> {
    state.db.search_tracks(&query).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn toggle_favorite(state: State<'_, AppState>, track_id: i64) -> Result<bool, String> {
    state.db.toggle_favorite(track_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_playlists(state: State<'_, AppState>) -> Result<Vec<PlaylistSummary>, String> {
    state.db.get_playlists().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn create_playlist(
    state: State<'_, AppState>,
    name: String,
) -> Result<PlaylistSummary, String> {
    state.db.create_playlist(&name).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_playlist(state: State<'_, AppState>, playlist_id: i64) -> Result<(), String> {
    state
        .db
        .delete_playlist(playlist_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_track_to_playlist(
    state: State<'_, AppState>,
    playlist_id: i64,
    track_id: i64,
) -> Result<(), String> {
    state
        .db
        .add_track_to_playlist(playlist_id, track_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_track_from_playlist(
    state: State<'_, AppState>,
    playlist_id: i64,
    track_id: i64,
) -> Result<(), String> {
    state
        .db
        .remove_track_from_playlist(playlist_id, track_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_playlist_tracks(
    state: State<'_, AppState>,
    playlist_id: i64,
) -> Result<Vec<TrackRecord>, String> {
    state
        .db
        .get_playlist_tracks(playlist_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_lyrics(state: State<'_, AppState>, track_id: i64) -> Result<LyricsPayload, String> {
    let track = state
        .db
        .get_track_by_id(track_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "track not found".to_owned())?;
    Ok(load_lyrics_for_track(Path::new(&track.path)))
}
