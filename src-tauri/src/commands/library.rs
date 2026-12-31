//! Library management, querying, playlists, favorites, and lyrics IPC commands.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use tauri::{AppHandle, Emitter, State};

use crate::library::lyrics::load_lyrics_for_track;
use crate::library::scanner::scan_folders_with_options;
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
    let _ = state.db.prune_orphan_covers(&state.covers_dir);
    let _ = app.emit("library://updated", state.db.track_count().unwrap_or(0));
    Ok(())
}

#[tauri::command]
pub fn rescan_library(
    app: AppHandle,
    state: State<'_, AppState>,
    force: Option<bool>,
) -> Result<(), String> {
    trigger_background_scan_with_options(app, &state, force.unwrap_or(false));
    Ok(())
}

pub fn trigger_background_scan(app: AppHandle, state: &AppState) {
    trigger_background_scan_with_options(app, state, false);
}

pub fn trigger_background_scan_with_options(
    app: AppHandle,
    state: &AppState,
    force_rescan: bool,
) {
    if state
        .is_scanning
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        if force_rescan {
            state.rescan_force_pending.store(true, Ordering::Release);
        }
        state.rescan_pending.store(true, Ordering::Release);
        // Re-check once in case the active scan finished just before setting `rescan_pending`.
        if state
            .is_scanning
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
    }

    let db = Arc::clone(&state.db);
    let covers_dir = state.covers_dir.clone();
    let scanning_flag = Arc::clone(&state.is_scanning);
    let pending_flag = Arc::clone(&state.rescan_pending);
    let force_pending_flag = Arc::clone(&state.rescan_force_pending);

    let spawned = std::thread::Builder::new()
        .name("vesper-scanner".to_owned())
        .spawn(move || {
            let mut run_force = force_rescan;
            loop {
                let folders = db.get_watched_folders().unwrap_or_default();
                let mut last_emit = 0usize;
                let result = scan_folders_with_options(
                    &folders,
                    &db,
                    &covers_dir,
                    run_force,
                    |progress| {
                        if progress.scanned == 1
                            || progress.scanned == progress.total
                            || progress.scanned.saturating_sub(last_emit) >= 20
                        {
                            last_emit = progress.scanned;
                            let _ = app.emit("library://scan-progress", &progress);
                        }
                    },
                );
                match result {
                    Ok(total) => {
                        let _ = app.emit("library://updated", total);
                    }
                    Err(e) => {
                        // Reset frontend scanning spinner even when scanning fails.
                        let _ = app.emit(
                            "library://scan-progress",
                            &crate::library::ScanProgress {
                                scanned: 0,
                                total: 0,
                                current_file: String::new(),
                            },
                        );
                        let _ = app.emit("audio://error", e.to_string());
                    }
                }

                if pending_flag.swap(false, Ordering::AcqRel) {
                    run_force = force_pending_flag.swap(false, Ordering::AcqRel);
                    continue;
                }
                scanning_flag.store(false, Ordering::Release);
                // Re-check once after clearing `scanning_flag` to prevent missed overlapping requests.
                if pending_flag.swap(false, Ordering::AcqRel)
                    && scanning_flag
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
                        .is_ok()
                {
                    run_force = force_pending_flag.swap(false, Ordering::AcqRel);
                    continue;
                }
                break;
            }
        });
    if spawned.is_err() {
        state.is_scanning.store(false, Ordering::Release);
    }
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
pub fn get_lyrics(
    state: State<'_, AppState>,
    track_id: i64,
    path: Option<String>,
) -> Result<LyricsPayload, String> {
    let resolved = state.resolve_track_path(track_id, path.as_deref())?;
    Ok(load_lyrics_for_track(&resolved))
}

#[tauri::command]
pub fn set_lyrics_offset(
    state: State<'_, AppState>,
    track_id: i64,
    path: Option<String>,
    offset_ms: i64,
) -> Result<Option<LyricsPayload>, String> {
    let resolved = state.resolve_track_path(track_id, path.as_deref())?;
    crate::library::lyrics::save_lrc_offset(&resolved, offset_ms).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_embedded_lyrics(
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<Option<String>, String> {
    let track = state
        .db
        .get_track_by_id(track_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "track not found".to_owned())?;
    if track.cue_start_frame.is_some() || track.iso_track_index.is_some() {
        return Ok(None);
    }
    crate::library::tag_editor::read_embedded_lyrics(Path::new(&track.path))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn edit_album_tags(
    app: AppHandle,
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
    payload: crate::library::AlbumTagEditPayload,
) -> Result<crate::library::BatchTagEditResult, String> {
    let db = Arc::clone(&state.db);
    let covers_dir = state.covers_dir.clone();

    let result = tokio::task::spawn_blocking(move || {
        let prepared_cover = if !payload.remove_cover
            && let Some(ref img_path) = payload.cover_image_path
        {
            Some(
                crate::library::tag_editor::prepare_cover_asset(img_path, &covers_dir)
                    .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };

        let mut updated = 0usize;
        let mut skipped_virtual = 0usize;
        let mut failed = 0usize;
        let mut updated_ids = Vec::<i64>::new();

        for id in track_ids {
            let Ok(Some(track)) = db.get_track_by_id(id) else {
                failed += 1;
                continue;
            };
            if track.cue_start_frame.is_some() || track.iso_track_index.is_some() {
                skipped_virtual += 1;
                continue;
            }
            let cover_ref = prepared_cover
                .as_ref()
                .map(|(b, m, p)| (b.as_slice(), m.clone(), p.as_str()));
            match crate::library::tag_editor::write_album_track_tags(&track, &payload, cover_ref) {
                Ok(cover_change) => {
                    let next_album = payload
                        .album
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&track.album);
                    let next_aa = payload
                        .album_artist
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&track.album_artist);
                    let canonical =
                        crate::library::scanner::canonical_album_key(next_aa, next_album);
                    let mtime = crate::library::tag_editor::file_modified_secs(Path::new(&track.path));
                    if db
                        .update_track_album_fields(
                            id,
                            next_album,
                            next_aa,
                            &payload,
                            cover_change,
                            &canonical,
                            mtime,
                        )
                        .is_ok()
                    {
                        updated += 1;
                        updated_ids.push(id);
                    } else {
                        failed += 1;
                    }
                }
                Err(_) => {
                    failed += 1;
                }
            }
        }

        Ok::<_, String>((
            crate::library::BatchTagEditResult {
                updated,
                skipped_virtual,
                failed,
            },
            updated_ids,
        ))
    })
    .await
    .map_err(|e| format!("album tag edit task failed: {e}"))??;

    let (summary, updated_ids) = result;
    state.refresh_queue_tracks_from_db(&app, &updated_ids);
    let _ = app.emit("library://updated", 0usize);
    Ok(summary)
}

#[tauri::command]
pub fn start_loudness_scan(app: AppHandle, state: State<'_, AppState>, force: bool) {
    let db = Arc::clone(&state.db);
    let is_analyzing = Arc::clone(&state.is_analyzing);
    let cancel_analysis = Arc::clone(&state.cancel_analysis);
    let app_emit = app.clone();
    crate::library::analysis_worker::spawn_analysis_worker(
        db,
        is_analyzing,
        cancel_analysis,
        force,
        move |prog| {
            let _ = app_emit.emit("library://analysis-progress", &prog);
            if !prog.running {
                let _ = app_emit.emit("library://updated", 0usize);
            }
        },
    );
}

#[tauri::command]
pub fn cancel_loudness_scan(state: State<'_, AppState>) {
    state
        .cancel_analysis
        .store(true, std::sync::atomic::Ordering::Release);
}

#[tauri::command]
pub fn analyze_single_track(
    app: AppHandle,
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<TrackRecord, String> {
    let track = state
        .db
        .get_track_by_id(track_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "track not found".to_owned())?;
    let req = crate::state::track_to_request(&track);
    let res = crate::library::analysis_worker::analyze_track_loudness_and_dr(&req)
        .map_err(|e| e.to_string())?;
    state
        .db
        .update_track_analysis(
            track_id,
            res.replay_gain_track_db,
            res.true_peak_dbtp,
            res.dr_score,
        )
        .map_err(|e| e.to_string())?;
    let _ = state
        .db
        .update_album_analysis(&track.album, &track.album_artist);
    let updated = state
        .db
        .get_track_by_id(track_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "track not found".to_owned())?;
    state.refresh_queue_tracks_from_db(&app, &[track_id]);
    let _ = app.emit("library://track-updated", &updated);
    Ok(updated)
}

#[tauri::command]
pub fn edit_track_tags(
    app: AppHandle,
    state: State<'_, AppState>,
    track_id: i64,
    payload: crate::library::TagEditPayload,
) -> Result<TrackRecord, String> {
    let track = state
        .db
        .get_track_by_id(track_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "track not found".to_owned())?;
    let cover_change = crate::library::tag_editor::write_track_tags(
        &track,
        &payload,
        &state.covers_dir,
    )
    .map_err(|e| e.to_string())?;
    let canonical =
        crate::library::scanner::canonical_album_key(&payload.album_artist, &payload.album);
    let mtime = crate::library::tag_editor::file_modified_secs(Path::new(&track.path));
    state
        .db
        .update_track_metadata(track_id, &payload, cover_change, &canonical, mtime)
        .map_err(|e| e.to_string())?;
    let updated = state
        .db
        .get_track_by_id(track_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "track not found".to_owned())?;
    state.refresh_queue_tracks_from_db(&app, &[track_id]);
    let identity_changed = updated.album != track.album
        || updated.album_artist != track.album_artist
        || updated.artist != track.artist
        || updated.cover_path != track.cover_path
        || updated.year != track.year;
    if identity_changed {
        let _ = app.emit("library://updated", 0usize);
    } else {
        let _ = app.emit("library://track-updated", &updated);
    }
    Ok(updated)
}

#[tauri::command]
pub fn get_album_editions(
    state: State<'_, AppState>,
    canonical_key: String,
) -> Result<Vec<AlbumSummary>, String> {
    state
        .db
        .get_album_editions(&canonical_key)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn query_focus_tracks(
    state: State<'_, AppState>,
    filter: crate::library::FocusFilter,
) -> Result<Vec<TrackRecord>, String> {
    state
        .db
        .query_tracks_focus(&filter)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_smart_playlists(
    state: State<'_, AppState>,
) -> Result<Vec<crate::library::SmartPlaylist>, String> {
    state.db.get_smart_playlists().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn create_smart_playlist(
    state: State<'_, AppState>,
    name: String,
    filter: crate::library::FocusFilter,
) -> Result<crate::library::SmartPlaylist, String> {
    state
        .db
        .create_smart_playlist(&name, &filter)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_smart_playlist(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    state
        .db
        .delete_smart_playlist(id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_smart_playlist_tracks(
    state: State<'_, AppState>,
    id: i64,
) -> Result<Vec<TrackRecord>, String> {
    state
        .db
        .get_smart_playlist_tracks(id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn import_m3u8_playlist(
    state: State<'_, AppState>,
    path: String,
) -> Result<crate::library::M3uImportResult, String> {
    crate::library::m3u::import_m3u8(Path::new(&path), &state.db).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn export_m3u8_playlist(
    state: State<'_, AppState>,
    playlist_id: i64,
    path: String,
) -> Result<(), String> {
    let tracks = state
        .db
        .get_playlist_tracks(playlist_id)
        .map_err(|e| e.to_string())?;
    crate::library::m3u::export_m3u8(Path::new(&path), &tracks).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_play_history(
    state: State<'_, AppState>,
    limit: u32,
) -> Result<Vec<crate::library::PlayHistoryEntry>, String> {
    state.db.get_play_history(limit).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_listening_stats(
    state: State<'_, AppState>,
) -> Result<crate::library::ListeningStats, String> {
    state.db.get_listening_stats().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn fetch_and_save_lyrics(
    state: State<'_, AppState>,
    track_id: i64,
    save_local: bool,
) -> Result<crate::library::FetchedLyricsResult, String> {
    let track = if track_id > 0 {
        state
            .db
            .get_track_by_id(track_id)
            .map_err(|e| e.to_string())?
    } else {
        None
    }
    .or_else(|| {
        state
            .queue
            .lock()
            .entries
            .iter()
            .find(|e| e.track.id == track_id)
            .map(|e| e.track.clone())
    })
    .ok_or_else(|| "track not found".to_owned())?;

    let is_virtual = track.cue_start_frame.is_some() || track.iso_track_index.is_some();
    let effective_save_local = save_local && !is_virtual;
    let warning = if save_local && is_virtual {
        Some(
            "Skipped saving .lrc sidecar for shared CUE/ISO disc image — loaded for this session"
                .to_owned(),
        )
    } else {
        None
    };

    tokio::task::spawn_blocking(move || {
        let mut res = crate::library::lyrics_fetcher::fetch_and_save_lrc(
            Path::new(&track.path),
            &track.title,
            &track.artist,
            &track.album,
            track.duration_ms / 1000,
            effective_save_local,
        )
        .map_err(|e| e.to_string())?;
        let (lines, offset_ms) =
            crate::library::lyrics::parse_lrc_with_offset(&res.lrc_content);
        let synced = lines.iter().any(|l| l.time_ms.is_some());
        res.payload = Some(LyricsPayload {
            synced,
            source: if res.saved_path.is_some() {
                "lrc".to_owned()
            } else {
                "lrclib".to_owned()
            },
            offset_ms,
            lines,
        });
        res.warning = warning;
        Ok::<_, String>(res)
    })
    .await
    .map_err(|e| format!("lyrics fetch task failed: {e}"))?
}

#[tauri::command]
pub async fn check_for_updates() -> Result<crate::library::UpdateCheckResult, String> {
    tokio::task::spawn_blocking(|| {
        crate::platform::updater::check_github_update().map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("update check task failed: {e}"))?
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    installer_url: String,
    installer_name: String,
    checksums_url: String,
) -> Result<(), String> {
    let installer_path = tokio::task::spawn_blocking(move || {
        crate::platform::updater::download_and_verify_installer(
            &installer_url,
            &installer_name,
            &checksums_url,
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("update download task failed: {e}"))??;

    std::process::Command::new(&installer_path)
        .spawn()
        .map_err(|e| format!("failed to launch installer: {e}"))?;

    // Cleanly stop playback, save session, and release watchers/WASAPI before NSIS runs.
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        crate::platform::taskbar_island::exit_app(&app);
    });
    Ok(())
}

#[tauri::command]
pub fn stage_cover_preview(
    state: State<'_, AppState>,
    source_path: String,
) -> Result<String, String> {
    crate::library::scanner::cache_cover_file(Path::new(&source_path), &state.covers_dir)
        .ok_or_else(|| "Selected file is not a supported cover image (PNG, JPEG, or WebP)".to_owned())
}

const MAX_BOOKLET_PAGE_BYTES: u64 = 64 * 1024 * 1024;

fn is_booklet_image_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| {
                ext.eq_ignore_ascii_case("jpg")
                    || ext.eq_ignore_ascii_case("jpeg")
                    || ext.eq_ignore_ascii_case("png")
                    || ext.eq_ignore_ascii_case("webp")
            })
}

fn path_is_within_dir(child: &Path, parent: &Path) -> bool {
    let child_parts: Vec<String> = child
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    let parent_parts: Vec<String> = parent
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    child_parts.len() >= parent_parts.len() && child_parts[..parent_parts.len()] == parent_parts[..]
}

fn strip_verbatim_prefix(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        s.into_owned()
    }
}

fn validate_booklet_path(
    db: &crate::library::db::LibraryDb,
    raw: &str,
) -> Result<std::path::PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Booklet path is empty".to_owned());
    }
    let candidate = Path::new(trimmed);
    if candidate
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err("Invalid booklet path (parent traversal rejected)".to_owned());
    }
    let canon = std::fs::canonicalize(candidate)
        .map_err(|e| format!("Booklet path unavailable: {e}"))?;

    // Check registered watched folders first (fast O(watched_count) prefix match).
    if let Ok(folders) = db.get_watched_folders()
        && folders.iter().any(|f| {
            std::fs::canonicalize(Path::new(f))
                .ok()
                .is_some_and(|fc| path_is_within_dir(&canon, &fc))
        })
    {
        return Ok(canon);
    }

    // Fall back to exact match against indexed SQLite `tracks.booklet_path`.
    let canon_key = canon.to_string_lossy().to_lowercase();
    if let Ok(booklets) = db.get_distinct_booklet_paths()
        && booklets.iter().any(|b| {
            std::fs::canonicalize(Path::new(b))
                .ok()
                .is_some_and(|bc| bc.to_string_lossy().to_lowercase() == canon_key)
        })
    {
        return Ok(canon);
    }

    Err("Access denied: booklet path is outside the Vesper library".to_owned())
}

fn dir_modified_secs(dir: &Path) -> i64 {
    std::fs::metadata(dir)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn list_booklet_images_cached(
    cache: &parking_lot::Mutex<crate::state::BookletDirCache>,
    dir: &Path,
) -> Result<Arc<Vec<std::path::PathBuf>>, String> {
    let mtime = dir_modified_secs(dir);
    let key = dir.to_path_buf();
    if let Some(hit) = cache.lock().get(&key, mtime) {
        return Ok(hit);
    }
    let list = Arc::new(list_booklet_images(dir)?);
    cache.lock().insert(key, mtime, Arc::clone(&list));
    Ok(list)
}

fn list_booklet_images(dir: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("Failed to read booklet directory: {e}"))?;
    let mut files: Vec<std::path::PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| is_booklet_image_file(p))
        .collect();
    files.sort_by(|a, b| {
        let an = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let bn = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
        crate::library::scanner::natural_cmp(an, bn)
    });
    Ok(files)
}

#[tauri::command]
pub fn get_booklet_info(
    state: State<'_, AppState>,
    booklet_path: String,
) -> Result<crate::library::BookletInfo, String> {
    let canon = validate_booklet_path(&state.db, &booklet_path)?;
    if canon.is_file() {
        let is_pdf = canon
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        if !is_pdf {
            return Err("Unsupported booklet file format (expected PDF or image folder)".to_owned());
        }
        return Ok(crate::library::BookletInfo {
            kind: "pdf".to_owned(),
            path: booklet_path,
            page_count: 0,
            page_names: Vec::new(),
        });
    }
    if canon.is_dir() {
        let images = list_booklet_images_cached(&state.booklet_cache, &canon)?;
        if images.is_empty() {
            return Err("Booklet folder contains no supported images (JPG/PNG/WebP)".to_owned());
        }
        let page_names = images
            .iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect::<Vec<_>>();
        return Ok(crate::library::BookletInfo {
            kind: "images".to_owned(),
            path: booklet_path,
            page_count: page_names.len(),
            page_names,
        });
    }
    Err("Booklet path is neither a file nor a directory".to_owned())
}

#[tauri::command]
pub async fn read_booklet_page(
    state: State<'_, AppState>,
    booklet_path: String,
    page_index: usize,
) -> Result<tauri::ipc::Response, String> {
    let db = Arc::clone(&state.db);
    let cache = Arc::clone(&state.booklet_cache);
    let bytes = tokio::task::spawn_blocking(move || {
        let canon = validate_booklet_path(&db, &booklet_path)?;
        if !canon.is_dir() {
            return Err("Booklet path is not an image folder".to_owned());
        }
        let images = list_booklet_images_cached(&cache, &canon)?;
        let target = images
            .get(page_index)
            .ok_or_else(|| format!("Booklet page index {page_index} out of range"))?;
        let meta = std::fs::metadata(target)
            .map_err(|e| format!("Failed to stat booklet page: {e}"))?;
        if meta.len() > MAX_BOOKLET_PAGE_BYTES {
            return Err("Booklet page exceeds 64 MB safety limit".to_owned());
        }
        std::fs::read(target).map_err(|e| format!("Failed to read booklet page: {e}"))
    })
    .await
    .map_err(|e| format!("booklet read task failed: {e}"))??;

    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub fn open_booklet_external(
    app: AppHandle,
    state: State<'_, AppState>,
    booklet_path: String,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let canon = validate_booklet_path(&state.db, &booklet_path)?;
    let clean = strip_verbatim_prefix(&canon);
    app.opener()
        .open_path(clean, None::<&str>)
        .map_err(|e| format!("Failed to open booklet externally: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    #[test]
    fn booklet_natural_sort_orders_numeric_filenames() {
        let dir = std::env::temp_dir().join(format!(
            "vesper_booklet_sort_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        for name in ["10.jpg", "2.jpg", "1.jpg", "147.jpg", "001.jpg", "note.txt"] {
            std::fs::write(dir.join(name), b"x").expect("write");
        }
        let sorted: Vec<String> = list_booklet_images(&dir)
            .expect("list")
            .iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        assert_eq!(sorted, vec!["1.jpg", "001.jpg", "2.jpg", "10.jpg", "147.jpg"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_booklet_path_rejects_outside_library_and_traversal() {
        let dir = std::env::temp_dir().join(format!(
            "vesper_booklet_sec_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let lib_dir = dir.join("library");
        let booklet_dir = lib_dir.join("Album").join("Booklet");
        let outside_dir = dir.join("outside");
        std::fs::create_dir_all(&booklet_dir).expect("mkdir booklet");
        std::fs::create_dir_all(&outside_dir).expect("mkdir outside");
        std::fs::write(booklet_dir.join("001.jpg"), b"ok").expect("write ok");
        std::fs::write(outside_dir.join("secret.jpg"), b"no").expect("write secret");

        let db = crate::library::db::LibraryDb::open(Path::new(":memory:")).expect("open db");
        db.add_watched_folder(&lib_dir.to_string_lossy())
            .expect("add folder");

        // Valid path inside watched folder succeeds.
        assert!(validate_booklet_path(&db, &booklet_dir.to_string_lossy()).is_ok());

        // Path traversal is rejected.
        let traversal = format!(
            "{}\\..\\..\\outside\\secret.jpg",
            booklet_dir.to_string_lossy()
        );
        assert!(validate_booklet_path(&db, &traversal).is_err());

        // Outside path is rejected.
        assert!(
            validate_booklet_path(&db, &outside_dir.join("secret.jpg").to_string_lossy()).is_err()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
