//! UTF-8 `.m3u` / `.m3u8` local playlist import and export.

use std::fs;
use std::path::{Path, PathBuf};

use crate::library::db::LibraryDb;
use crate::library::{LibraryError, M3uImportResult, TrackRecord};

/// Exports `tracks` to a UTF-8 `#EXTM3U` playlist file at `path`.
pub fn export_m3u8(path: &Path, tracks: &[TrackRecord]) -> Result<(), LibraryError> {
    let mut out = String::from("#EXTM3U\n");
    for t in tracks {
        let secs = t.duration_ms / 1000;
        out.push_str(&format!("#EXTINF:{secs},{} - {}\n", t.artist, t.title));
        out.push_str(&t.path);
        out.push('\n');
    }
    fs::write(path, out)?;
    Ok(())
}

/// Imports a `.m3u` / `.m3u8` playlist file into SQLite, resolving both relative and
/// absolute UTF-8 file paths against indexed library tracks.
pub fn import_m3u8(path: &Path, db: &LibraryDb) -> Result<M3uImportResult, LibraryError> {
    let content = fs::read_to_string(path)?;
    let content = content.strip_prefix('\u{feff}').unwrap_or(&content);
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));

    let playlist_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported Playlist")
        .to_owned();
    let playlist = db.create_playlist(&playlist_name)?;

    let all_tracks = db.get_all_tracks()?;
    let mut matched = 0usize;
    let mut missing = 0usize;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let candidate = PathBuf::from(line);
        let resolved = if candidate.is_absolute() {
            candidate
        } else {
            base_dir.join(candidate)
        };
        let norm_target = normalize_path(&resolved);

        if let Some(found) = all_tracks
            .iter()
            .find(|t| normalize_path(Path::new(&t.path)) == norm_target)
        {
            let _ = db.add_track_to_playlist(playlist.id, found.id);
            matched += 1;
        } else {
            missing += 1;
        }
    }

    let updated = db
        .get_playlists()?
        .into_iter()
        .find(|p| p.id == playlist.id)
        .unwrap_or(playlist);

    Ok(M3uImportResult {
        playlist: updated,
        matched,
        missing,
    })
}

fn normalize_path(p: &Path) -> String {
    let s = p.to_string_lossy().replace('/', "\\");
    s.to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::db::NewTrack;

    #[test]
    fn m3u8_export_import_roundtrip_relative_bom_and_missing() {
        let dir = std::env::temp_dir().join(format!("vesper_m3u_unit_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let p1 = dir.join("song_one.flac");
        let p2 = dir.join("nhạc_việt.flac");

        let db = LibraryDb::open(Path::new(":memory:")).expect("open in-memory db");
        db.upsert_tracks(&[
            NewTrack {
                path: p1.to_string_lossy().into_owned(),
                cue_start_frame: None,
                cue_end_frame: None,
                iso_area: None,
                iso_track_index: None,
                iso_start_lsn: None,
                iso_end_lsn: None,
                title: "Song One".to_owned(),
                artist: "Artist A".to_owned(),
                album_artist: "Artist A".to_owned(),
                album: "Album A".to_owned(),
                composer: None,
                track_number: Some(1),
                disc_number: Some(1),
                year: Some(2024),
                genre: None,
                codec: "FLAC".to_owned(),
                sample_rate: 44_100,
                bit_depth: 16,
                channels: 2,
                bitrate_kbps: None,
                duration_ms: 185_000,
                cover_path: None,
                replay_gain_track_db: None,
                replay_gain_album_db: None,
                replay_gain_peak: None,
                canonical_album_key: None,
                edition_label: None,
                booklet_path: None,
                modified_secs: 0,
            },
            NewTrack {
                path: p2.to_string_lossy().into_owned(),
                cue_start_frame: None,
                cue_end_frame: None,
                iso_area: None,
                iso_track_index: None,
                iso_start_lsn: None,
                iso_end_lsn: None,
                title: "Nhạc Việt".to_owned(),
                artist: "Ca Sĩ".to_owned(),
                album_artist: "Ca Sĩ".to_owned(),
                album: "Tuyển Tập".to_owned(),
                composer: None,
                track_number: Some(2),
                disc_number: Some(1),
                year: Some(2025),
                genre: None,
                codec: "FLAC".to_owned(),
                sample_rate: 96_000,
                bit_depth: 24,
                channels: 2,
                bitrate_kbps: None,
                duration_ms: 210_000,
                cover_path: None,
                replay_gain_track_db: None,
                replay_gain_album_db: None,
                replay_gain_peak: None,
                canonical_album_key: None,
                edition_label: None,
                booklet_path: None,
                modified_secs: 0,
            },
        ])
        .expect("insert tracks");

        let all = db.get_all_tracks().expect("load tracks");
        let export_path = dir.join("roundtrip.m3u8");
        export_m3u8(&export_path, &all).expect("export m3u8");
        let imported = import_m3u8(&export_path, &db).expect("import exported m3u8");
        assert_eq!(imported.matched, 2);
        assert_eq!(imported.missing, 0);
        assert_eq!(imported.playlist.track_count, 2);

        // Import BOM + relative path + comment + missing entry.
        let rel_path = dir.join("relative_bom.m3u8");
        let text = format!(
            "\u{feff}#EXTM3U\n# user comment\nsong_one.flac\n\n{}\nmissing_track.flac\n",
            p2.to_string_lossy()
        );
        fs::write(&rel_path, text).expect("write relative m3u8");
        let imp_rel = import_m3u8(&rel_path, &db).expect("import relative m3u8");
        assert_eq!(imp_rel.matched, 2);
        assert_eq!(imp_rel.missing, 1);
        assert_eq!(imp_rel.playlist.name, "relative_bom");

        let _ = fs::remove_dir_all(&dir);
    }
}
