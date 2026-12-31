//! External file/folder routing for Windows File Associations, Single-Instance
//! second launches, and WebView drag-and-drop.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tauri::{AppHandle, Emitter, Manager};

use crate::audio::decoder::cue::parse_cue_file;
use crate::audio::decoder::sacd::parse_sacd_iso_tracks;
use crate::library::db::{LibraryDb, NewTrack};
use crate::library::scanner::{
    canonical_album_key, compute_edition_label, find_album_booklet, find_folder_cover,
    inspect_audio_file,
};
use crate::library::TrackRecord;
use crate::state::{track_to_request, AppState};

/// Extensions accepted by Vesper for File Associations, Open With, and drag-and-drop.
pub const SUPPORTED_OPEN_EXTENSIONS: &[&str] = &[
    "flac", "wav", "wave", "alac", "m4a", "m4b", "aif", "aiff", "aifc", "dsf", "dff", "wv", "iso",
    "mp3", "mp2", "mp1", "ogg", "oga", "opus", "webm", "mka", "caf", "aac", "cue",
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

fn new_track_to_record(id: i64, nt: NewTrack) -> TrackRecord {
    TrackRecord {
        id,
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
        exclude_from_auto_dj: false,
    }
}

/// Resolves external audio files, expanding `.cue` sheets and SACD `.iso` disc images into
/// ordered virtual [`TrackRecord`]s (matching indexed SQLite rows when available, otherwise
/// assigning sequential negative temporary IDs).
pub fn build_external_tracks(
    files: &[PathBuf],
    db: &LibraryDb,
    covers_dir: &Path,
) -> Vec<TrackRecord> {
    let mut tracks = Vec::<TrackRecord>::with_capacity(files.len());
    let mut temp_id = -1_i64;
    let mut cover_cache = HashMap::<PathBuf, Option<String>>::new();
    let mut get_cover = |dir: &Path| -> Option<String> {
        if let Some(c) = cover_cache.get(dir) {
            return c.clone();
        }
        let found = find_folder_cover(dir, covers_dir);
        cover_cache.insert(dir.to_path_buf(), found.clone());
        found
    };

    for path in files {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();

        if ext == "cue" {
            let Ok(sheet) = parse_cue_file(path) else {
                continue;
            };
            let folder_cover = path.parent().and_then(&mut get_cover);
            let mut base_cache = HashMap::<PathBuf, NewTrack>::new();
            let mut db_cache = HashMap::<String, Vec<TrackRecord>>::new();

            for ct in sheet.tracks {
                if !ct.audio_file.exists() {
                    continue;
                }
                let audio_str = ct.audio_file.to_string_lossy().into_owned();
                let base = if let Some(b) = base_cache.get(&ct.audio_file) {
                    b.clone()
                } else {
                    let inspected =
                        inspect_audio_file(&ct.audio_file, covers_dir, folder_cover.as_deref());
                    base_cache.insert(ct.audio_file.clone(), inspected.clone());
                    inspected
                };
                let req = ct.to_track_request(base.sample_rate);
                let start = req.start_frame.unwrap_or(0);
                let db_rows = db_cache
                    .entry(audio_str.clone())
                    .or_insert_with(|| db.get_tracks_by_path(&audio_str).unwrap_or_default());
                if let Some(existing) = db_rows
                    .iter()
                    .find(|r| r.cue_start_frame == req.start_frame)
                {
                    tracks.push(existing.clone());
                    continue;
                }
                let duration_ms = match req.end_frame {
                    Some(end) if base.sample_rate > 0 => {
                        (end.saturating_sub(start) * 1000) / base.sample_rate as u64
                    }
                    _ => base.duration_ms.saturating_sub(if base.sample_rate > 0 {
                        (start * 1000) / base.sample_rate as u64
                    } else {
                        0
                    }),
                };
                let nt = NewTrack {
                    path: audio_str,
                    cue_start_frame: req.start_frame,
                    cue_end_frame: req.end_frame,
                    title: ct.title.unwrap_or(base.title),
                    artist: ct
                        .performer
                        .or_else(|| sheet.performer.clone())
                        .unwrap_or(base.artist),
                    album_artist: sheet.performer.clone().unwrap_or(base.album_artist),
                    album: sheet.title.clone().unwrap_or(base.album),
                    track_number: Some(ct.track_number),
                    duration_ms,
                    ..base
                };
                tracks.push(new_track_to_record(temp_id, nt));
                temp_id -= 1;
            }
            continue;
        }

        if ext == "iso" {
            let Ok(iso_tracks) = parse_sacd_iso_tracks(path) else {
                continue;
            };
            let iso_str = path.to_string_lossy().into_owned();
            let folder_cover = path.parent().and_then(&mut get_cover);
            let booklet = path.parent().and_then(find_album_booklet);
            let existing_rows = db.get_tracks_by_path(&iso_str).unwrap_or_default();

            for st in iso_tracks {
                if let Some(existing) = existing_rows.iter().find(|r| {
                    r.iso_area.as_deref() == Some(st.area.as_str())
                        && r.iso_track_index == Some(st.track_index)
                }) {
                    tracks.push(existing.clone());
                    continue;
                }
                let nt = NewTrack {
                    path: iso_str.clone(),
                    cue_start_frame: None,
                    cue_end_frame: None,
                    iso_area: Some(st.area),
                    iso_track_index: Some(st.track_index),
                    iso_start_lsn: Some(st.start_lsn),
                    iso_end_lsn: Some(st.end_lsn),
                    title: st.title,
                    artist: st.artist,
                    album_artist: st.album_artist.clone(),
                    album: st.album.clone(),
                    composer: None,
                    track_number: Some(st.track_index),
                    disc_number: None,
                    year: st.year,
                    genre: None,
                    codec: "SACD".to_owned(),
                    sample_rate: st.dsd_rate,
                    bit_depth: 1,
                    channels: st.channels,
                    bitrate_kbps: Some((st.dsd_rate * st.channels as u32) / 1000),
                    duration_ms: st.duration_ms,
                    cover_path: folder_cover.clone(),
                    replay_gain_track_db: None,
                    replay_gain_album_db: None,
                    replay_gain_peak: None,
                    canonical_album_key: Some(canonical_album_key(&st.album_artist, &st.album)),
                    edition_label: Some(compute_edition_label("SACD", 1, st.dsd_rate, &st.album)),
                    booklet_path: booklet.clone(),
                    modified_secs: 0,
                };
                tracks.push(new_track_to_record(temp_id, nt));
                temp_id -= 1;
            }
            continue;
        }

        let path_str = path.to_string_lossy().into_owned();
        if let Ok(rows) = db.get_tracks_by_path(&path_str)
            && let Some(existing) = rows.into_iter().find(|r| r.cue_start_frame.is_none())
        {
            tracks.push(existing);
            continue;
        }
        let folder_cover = path.parent().and_then(&mut get_cover);
        let nt = inspect_audio_file(path, covers_dir, folder_cover.as_deref());
        tracks.push(new_track_to_record(temp_id, nt));
        temp_id -= 1;
    }

    tracks
}

/// Handles external file/folder paths: adds folders to watched library (triggering scan)
/// and plays any dropped/opened audio files (including `.cue` and SACD `.iso`) immediately.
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

    // 2. Build/lookup TrackRecords (expanding .cue / SACD .iso) and play immediately.
    if !files.is_empty() {
        let tracks = build_external_tracks(&files, &state.db, &state.covers_dir);
        if let Some(first) = tracks.first().cloned() {
            state.clear_restored_session();
            let count = tracks.len();
            state.queue.lock().set_user_queue(tracks, 0);
            state.begin_play_session(&first, true);
            let _ = state.engine.play_track(track_to_request(&first));
            state.engine.resume();
            let _ = state.maintain_auto_dj_queue(None);
            state.sync_gapless_preload();
            state.smtc.set_track(&first);
            let _ = app.emit("player://progress", 0_u64);
            let _ = app.emit("player://track-changed", &first);
            state.emit_queue_updated(app);
            handled += count;
        }
    }

    Ok(handled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{SampleFormat, WavSpec, WavWriter};
    use std::fs;

    #[test]
    fn build_external_tracks_expands_cue_into_virtual_tracks() {
        let dir = std::env::temp_dir().join(format!(
            "vesper_ext_cue_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        let wav_path = dir.join("disc.wav");
        let cue_path = dir.join("disc.cue");

        let spec = WavSpec {
            channels: 2,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut w = WavWriter::create(&wav_path, spec).expect("create wav");
        for _ in 0..(44_100 * 4 * 2) {
            w.write_sample(0i16).expect("write");
        }
        w.finalize().expect("finalize");

        let cue = r#"PERFORMER "Test Artist"
TITLE "Test Album"
FILE "disc.wav" WAVE
  TRACK 01 AUDIO
    TITLE "Intro"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE "Second"
    INDEX 01 00:02:00
"#;
        fs::write(&cue_path, cue).expect("write cue");

        let db = LibraryDb::open(Path::new(":memory:")).expect("open db");
        let covers = dir.join("covers");
        let out = build_external_tracks(&[cue_path], &db, &covers);
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(out.len(), 2);
        assert_eq!(out[0].id, -1);
        assert_eq!(out[1].id, -2);
        assert_eq!(out[0].title, "Intro");
        assert_eq!(out[1].title, "Second");
        assert_eq!(out[0].cue_start_frame, Some(0));
        assert_eq!(out[0].cue_end_frame, Some(44_100 * 2));
        assert_eq!(out[1].cue_start_frame, Some(44_100 * 2));
    }
}
