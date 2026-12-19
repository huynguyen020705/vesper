//! Fast recursive music folder scanner using `walkdir`, `lofty`, and `.cue` parsing.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::PictureType;
use lofty::probe::read_from_path;
use lofty::tag::{Accessor, ItemKey};
use walkdir::WalkDir;

use crate::audio::decoder::cue::parse_cue_file;
use crate::audio::decoder::open_decoder;
use crate::audio::types::{DsdMode, TrackRequest};
use crate::library::db::{LibraryDb, NewTrack};
use crate::library::{LibraryError, ScanProgress};

const AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "wav", "wave", "alac", "m4a", "aif", "aiff", "mp3", "ogg", "oga", "opus", "dsf",
    "dff", "aac",
];

/// Scans all given folders, parses tags, caches embedded cover art, expands `.cue` sheets,
/// upserts tracks into SQLite, and returns the total number of tracks indexed.
pub fn scan_folders(
    folders: &[String],
    db: &LibraryDb,
    covers_dir: &Path,
    mut on_progress: impl FnMut(ScanProgress),
) -> Result<usize, LibraryError> {
    let _ = fs::create_dir_all(covers_dir);

    let mut cue_files = Vec::<PathBuf>::new();
    let mut audio_files = Vec::<PathBuf>::new();

    for folder in folders {
        let root = Path::new(folder);
        if !root.exists() {
            continue;
        }
        for entry in WalkDir::new(root).follow_links(true).into_iter().filter_map(Result::ok) {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            let ext_low = ext.to_ascii_lowercase();
            if ext_low == "cue" {
                cue_files.push(path.to_path_buf());
            } else if AUDIO_EXTENSIONS.contains(&ext_low.as_str()) {
                audio_files.push(path.to_path_buf());
            }
        }
    }

    let mut batch = Vec::<NewTrack>::new();
    let mut cue_referenced = HashSet::<PathBuf>::new();
    let total = cue_files.len() + audio_files.len();
    let mut scanned = 0usize;

    // 1. Expand `.cue` sheets into virtual tracks first.
    for cue_path in &cue_files {
        scanned += 1;
        on_progress(ScanProgress {
            scanned,
            total,
            current_file: cue_path.to_string_lossy().into_owned(),
        });

        let Ok(sheet) = parse_cue_file(cue_path) else {
            continue;
        };
        let folder_cover = cue_path.parent().and_then(find_folder_cover);

        for ct in sheet.tracks {
            if !ct.audio_file.exists() {
                continue;
            }
            cue_referenced.insert(ct.audio_file.clone());
            let base = inspect_audio_file(&ct.audio_file, covers_dir, folder_cover.as_deref());
            let req = ct.to_track_request(base.sample_rate);
            let start = req.start_frame.unwrap_or(0);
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
            batch.push(NewTrack {
                path: ct.audio_file.to_string_lossy().into_owned(),
                cue_start_frame: req.start_frame,
                cue_end_frame: req.end_frame,
                title: ct.title.unwrap_or(base.title),
                artist: ct
                    .performer
                    .or(sheet.performer.clone())
                    .unwrap_or(base.artist),
                album_artist: sheet.performer.clone().unwrap_or(base.album_artist),
                album: sheet.title.clone().unwrap_or(base.album),
                track_number: Some(ct.track_number),
                duration_ms,
                ..base
            });
        }
    }

    // 2. Index standalone audio files not already expanded by a `.cue` sheet.
    for path in &audio_files {
        scanned += 1;
        on_progress(ScanProgress {
            scanned,
            total,
            current_file: path.to_string_lossy().into_owned(),
        });

        if cue_referenced.contains(path) {
            continue;
        }
        let folder_cover = path.parent().and_then(find_folder_cover);
        let track = inspect_audio_file(path, covers_dir, folder_cover.as_deref());
        batch.push(track);

        if batch.len() >= 250 {
            db.upsert_tracks(&batch)?;
            batch.clear();
        }
    }

    if !batch.is_empty() {
        db.upsert_tracks(&batch)?;
    }

    let _ = db.prune_missing_files();
    Ok(db.track_count()? as usize)
}

fn inspect_audio_file(
    path: &Path,
    covers_dir: &Path,
    folder_cover: Option<&str>,
) -> NewTrack {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_else(|| "AUDIO".to_owned());

    let fallback_title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown Track")
        .to_owned();
    let fallback_album = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown Album")
        .to_owned();
    let modified_secs = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let mut track = NewTrack {
        path: path.to_string_lossy().into_owned(),
        cue_start_frame: None,
        cue_end_frame: None,
        title: fallback_title,
        artist: "Unknown Artist".to_owned(),
        album_artist: "Unknown Artist".to_owned(),
        album: fallback_album,
        track_number: None,
        disc_number: None,
        year: None,
        genre: None,
        codec: ext.clone(),
        sample_rate: 44_100,
        bit_depth: 16,
        channels: 2,
        bitrate_kbps: None,
        duration_ms: 0,
        cover_path: folder_cover.map(ToOwned::to_owned),
        replay_gain_track_db: None,
        replay_gain_album_db: None,
        replay_gain_peak: None,
        modified_secs,
    };

    // Fast path for DSD files using our native parser.
    if ext == "DSF" || ext == "DFF" {
        if let Ok(dec) = open_decoder(&TrackRequest::from_path(path), DsdMode::DoP) {
            let fmt = dec.format();
            track.codec = fmt.codec.badge_label().to_owned();
            track.sample_rate = fmt.dsd_rate.unwrap_or(fmt.sample_rate);
            track.bit_depth = 1;
            track.channels = fmt.channels;
            track.bitrate_kbps = fmt.bitrate_kbps;
            if let Some(frames) = fmt.total_frames
                && fmt.sample_rate > 0
            {
                track.duration_ms = (frames * 1000) / fmt.sample_rate as u64;
            }
        }
    }

    // Read rich tags + embedded art + audio properties via `lofty`.
    if let Ok(tagged) = read_from_path(path) {
        let props = tagged.properties();
        if ext != "DSF" && ext != "DFF" {
            if let Some(sr) = props.sample_rate() {
                track.sample_rate = sr;
            }
            if let Some(bd) = props.bit_depth() {
                track.bit_depth = bd as u16;
            }
            if let Some(ch) = props.channels() {
                track.channels = ch as u16;
            }
            track.bitrate_kbps = props.audio_bitrate();
            track.duration_ms = props.duration().as_millis() as u64;
        }

        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
            if let Some(t) = tag.title() {
                let s = t.trim();
                if !s.is_empty() {
                    track.title = s.to_owned();
                }
            }
            if let Some(a) = tag.artist() {
                let s = a.trim();
                if !s.is_empty() {
                    track.artist = s.to_owned();
                    track.album_artist = s.to_owned();
                }
            }
            if let Some(aa) = tag.get_string(ItemKey::AlbumArtist) {
                let s = aa.trim();
                if !s.is_empty() {
                    track.album_artist = s.to_owned();
                }
            }
            if let Some(al) = tag.album() {
                let s = al.trim();
                if !s.is_empty() {
                    track.album = s.to_owned();
                }
            }
            track.track_number = tag.track();
            track.disc_number = tag.disk();
            track.year = tag.date().map(|d| d.year as u32);
            track.genre = tag.genre().map(|g| g.into_owned());

            track.replay_gain_track_db = tag
                .get_string(ItemKey::ReplayGainTrackGain)
                .and_then(parse_db_tag);
            track.replay_gain_album_db = tag
                .get_string(ItemKey::ReplayGainAlbumGain)
                .and_then(parse_db_tag);
            track.replay_gain_peak = tag
                .get_string(ItemKey::ReplayGainTrackPeak)
                .or_else(|| tag.get_string(ItemKey::ReplayGainAlbumPeak))
                .and_then(|s| s.trim().parse::<f64>().ok());

            // Cache embedded cover art once by content hash.
            if let Some(pic) = tag
                .pictures()
                .iter()
                .find(|p| p.pic_type() == PictureType::CoverFront)
                .or_else(|| tag.pictures().first())
                && let Some(saved) = cache_cover_art(pic.data(), covers_dir)
            {
                track.cover_path = Some(saved);
            }
        }
    }

    track
}

fn cache_cover_art(bytes: &[u8], covers_dir: &Path) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let ext = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg"
    } else if bytes.starts_with(b"RIFF") {
        "webp"
    } else {
        "jpg"
    };
    let hash = fnv1a_64(bytes);
    let out_path = covers_dir.join(format!("{hash:016x}.{ext}"));
    if !out_path.exists() {
        let _ = fs::write(&out_path, bytes);
    }
    Some(out_path.to_string_lossy().into_owned())
}

fn find_folder_cover(dir: &Path) -> Option<String> {
    const NAMES: &[&str] = &[
        "cover.jpg",
        "cover.png",
        "folder.jpg",
        "folder.png",
        "front.jpg",
        "front.png",
        "Cover.jpg",
        "Folder.jpg",
    ];
    for name in NAMES {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

fn parse_db_tag(raw: &str) -> Option<f64> {
    raw.split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
}

fn fnv1a_64(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}
