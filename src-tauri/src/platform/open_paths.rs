//! External file/folder routing for Windows File Associations, Single-Instance
//! second launches, and WebView drag-and-drop.

use std::path::{Path, PathBuf};

use tauri::{AppHandle, Emitter, Manager};

use crate::library::scanner::{find_folder_cover, inspect_audio_file};
use crate::library::TrackRecord;
use crate::state::{track_to_request, AppState};

/// Extensions accepted by Vesper for File Associations, Open With, and drag-and-drop.
pub const SUPPORTED_OPEN_EXTENSIONS: &[&str] = &[
    "flac", "wav", "wave", "alac", "m4a", "m4b", "mp4", "aif", "aiff", "aifc", "dsf", "dff", "wv",
    "iso", "mp3", "mp2", "mp1", "ogg", "oga", "opus", "webm", "mka", "caf", "aac", "cue",
];

/// Returns `true` if `path` has a supported audio/playlist/image extension.
pub fn is_supported_audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .is_some_and(|ext| SUPPORTED_OPEN_EXTENSIONS.contains(&ext.as_str()))
}

/// Filters a raw CLI argument or drag-drop list into existing audio files and directories.
pub fn partition_external_paths(raw_paths: &[String]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for raw in raw_paths {
        let p = PathBuf::from(raw.trim().trim_matches('"'));
        if !p.exists() {
            continue;
        }
        if p.is_dir() {
            dirs.push(p);
        } else if p.is_file() && is_supported_audio_path(&p) {
            files.push(p);
        }
    }
    (files, dirs)
}

/// Handles external file/folder paths: adds folders to watched library (triggering scan)
/// and plays any dropped/opened audio files immediately in the queue.
pub fn handle_external_paths(app: &AppHandle, raw_paths: &[String]) -> Result<usize, String> {
    let (files, dirs) = partition_external_paths(raw_paths);
    if files.is_empty() && dirs.is_empty() {
        return Ok(0);
    }

    let state = app.state::<AppState>();
    let mut handled = 0usize;

    // 1. Add dropped directories to watched folders and start background indexing.
    let mut added_folder = false;
    for dir in &dirs {
        let dir_str = dir.to_string_lossy().into_owned();
        let _ = state.db.add_watched_folder(&dir_str);
        added_folder = true;
        handled += 1;
    }
    if added_folder {
        state.save_config();
        crate::commands::library::trigger_background_scan(app.clone(), &state);
    }

    // 2. Build/lookup TrackRecords for opened audio files and play them immediately.
    if !files.is_empty() {
        let mut tracks = Vec::<TrackRecord>::with_capacity(files.len());
        let mut temp_id = -1_i64;
        for path in &files {
            let folder_cover = path
                .parent()
                .and_then(|dir| find_folder_cover(dir, &state.covers_dir));
            let nt = inspect_audio_file(path, &state.covers_dir, folder_cover.as_deref());
            // Check if this exact file is already indexed in SQLite to preserve ID/favorites/RG.
            let found = state
                .db
                .search_tracks(&nt.title)
                .ok()
                .and_then(|rows| rows.into_iter().find(|r| Path::new(&r.path) == path));
            if let Some(existing) = found {
                tracks.push(existing);
            } else {
                tracks.push(TrackRecord {
                    id: temp_id,
                    path: nt.path,
                    cue_start_frame: nt.cue_start_frame,
                    cue_end_frame: nt.cue_end_frame,
                    title: nt.title,
                    artist: nt.artist,
                    album_artist: nt.album_artist,
                    album: nt.album,
                    track_number: nt.track_number,
                    disc_number: nt.disc_number,
                    year: nt.year,
                    genre: nt.genre,
                    codec: nt.codec,
                    sample_rate: nt.sample_rate,
                    bit_depth: nt.bit_depth,
                    channels: nt.channels,
                    bitrate_kbps: nt.bitrate_kbps,
                    duration_ms: nt.duration_ms,
                    cover_path: nt.cover_path,
                    is_favorite: false,
                    replay_gain_track_db: nt.replay_gain_track_db,
                    replay_gain_album_db: nt.replay_gain_album_db,
                    replay_gain_peak: nt.replay_gain_peak,
                    composer: nt.composer,
                    true_peak_dbtp: None,
                    dr_score: None,
                    album_dr_score: None,
                    canonical_album_key: nt.canonical_album_key,
                    edition_label: nt.edition_label,
                    play_count: 0,
                    last_played_at: None,
                    booklet_path: nt.booklet_path,
                    iso_area: nt.iso_area,
                    iso_track_index: nt.iso_track_index,
                    iso_start_lsn: nt.iso_start_lsn,
                    iso_end_lsn: nt.iso_end_lsn,
                });
                temp_id -= 1;
            }
        }

        if let Some(first) = tracks.first().cloned() {
            state.queue.lock().set_user_queue(tracks, 0);
            let _ = state.engine.play_track(track_to_request(&first));
            state.engine.resume();
            let _ = state.maintain_auto_dj_queue(None);
            state.sync_gapless_preload();
            state.smtc.set_track(&first);
            let _ = app.emit("player://progress", 0_u64);
            let _ = app.emit("player://track-changed", &first);
            state.emit_queue_updated(app);
            handled += files.len();
        }
    }

    Ok(handled)
}
