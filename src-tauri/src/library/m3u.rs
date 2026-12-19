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
