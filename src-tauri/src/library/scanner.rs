//! Fast recursive music folder scanner using `walkdir`, `lofty`, and `.cue` parsing.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::picture::PictureType;
use lofty::probe::{read_from_path, Probe};
use lofty::tag::{Accessor, ItemKey};
use walkdir::WalkDir;

use crate::audio::decoder::cue::parse_cue_file;
use crate::audio::decoder::open_decoder;
use crate::audio::decoder::sacd::parse_sacd_iso_tracks;
use crate::audio::decoder::symphonia_dec::probe_symphonia_metadata;
use crate::audio::types::{CodecKind, DsdMode, TrackRequest};
use crate::library::db::{LibraryDb, NewTrack};
use crate::library::{LibraryError, ScanProgress};

pub const AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "wav", "wave", "alac", "m4a", "m4b", "aif", "aiff", "aifc", "mp3", "mp2", "mp1",
    "ogg", "oga", "opus", "webm", "mka", "caf", "aac", "dsf", "dff", "wv",
];

/// Returns `true` if `path` has an indexable audio (or SACD `.iso`) extension.
pub fn is_indexable_audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .is_some_and(|ext| ext == "iso" || AUDIO_EXTENSIONS.contains(&ext.as_str()))
}

/// Scans all given folders incrementally, skipping unchanged standalone audio files whose
/// `modified_secs` matches SQLite, caching per-directory folder cover art lookups, expanding
/// `.cue`/SACD `.iso` sheets, upserting changes, and returning the total indexed track count.
pub fn scan_folders(
    folders: &[String],
    db: &LibraryDb,
    covers_dir: &Path,
    on_progress: impl FnMut(ScanProgress),
) -> Result<usize, LibraryError> {
    scan_folders_with_options(folders, db, covers_dir, false, on_progress)
}

/// Scans `folders` with optional `force_rescan` bypassing `modified_secs` incremental skipping.
pub fn scan_folders_with_options(
    folders: &[String],
    db: &LibraryDb,
    covers_dir: &Path,
    force_rescan: bool,
    mut on_progress: impl FnMut(ScanProgress),
) -> Result<usize, LibraryError> {
    let _ = fs::create_dir_all(covers_dir);
    let existing_mtime = if force_rescan {
        HashMap::new()
    } else {
        db.get_standalone_modified_map().unwrap_or_default()
    };
    let existing_cue_mtime = if force_rescan {
        HashMap::new()
    } else {
        db.get_cue_modified_map().unwrap_or_default()
    };
    let existing_iso_mtime = if force_rescan {
        HashMap::new()
    } else {
        db.get_iso_modified_map().unwrap_or_default()
    };
    let mut cover_cache = HashMap::<PathBuf, (Option<String>, i64)>::new();
    let mut get_folder_cover_meta = |dir: &Path| -> (Option<String>, i64) {
        if let Some(cached) = cover_cache.get(dir) {
            return cached.clone();
        }
        let found = find_folder_cover_with_mtime(dir, covers_dir);
        cover_cache.insert(dir.to_path_buf(), found.clone());
        found
    };
    let mut booklet_cache = HashMap::<PathBuf, Option<String>>::new();
    let mut get_album_booklet = |dir: &Path| -> Option<String> {
        if let Some(cached) = booklet_cache.get(dir) {
            return cached.clone();
        }
        let found = find_album_booklet(dir);
        booklet_cache.insert(dir.to_path_buf(), found.clone());
        found
    };
    let existing_booklets = db.get_booklet_map().unwrap_or_default();
    let existing_covers = db.get_cover_map().unwrap_or_default();
    let all_cue_paths: Vec<String> = db
        .get_cue_modified_map()
        .unwrap_or_default()
        .into_keys()
        .collect();
    let mut booklet_updates = Vec::<(String, Option<String>)>::new();
    let mut cover_updates = Vec::<(String, Option<String>)>::new();

    let mut cue_files = Vec::<PathBuf>::new();
    let mut iso_files = Vec::<PathBuf>::new();
    let mut audio_files = Vec::<PathBuf>::new();
    let mut online_roots = Vec::<String>::new();

    for folder in folders {
        let root = Path::new(folder);
        if !root.exists() {
            continue;
        }
        online_roots.push(
            folder
                .trim()
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_lowercase(),
        );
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
            } else if ext_low == "iso" {
                iso_files.push(path.to_path_buf());
            } else if AUDIO_EXTENSIONS.contains(&ext_low.as_str()) {
                audio_files.push(path.to_path_buf());
            }
        }
    }

    let mut batch = Vec::<NewTrack>::new();
    let mut cue_referenced = HashSet::<PathBuf>::new();
    let mut cue_base_cache = HashMap::<PathBuf, NewTrack>::new();
    let total = cue_files.len() + iso_files.len() + audio_files.len();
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
        let cue_mtime = fs::metadata(cue_path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        // Group tracks by target audio file so we can skip unchanged CUE sheets incrementally.
        let mut by_audio = Vec::<(PathBuf, Vec<_>)>::new();
        let mut audio_idx = HashMap::<PathBuf, usize>::new();
        for ct in sheet.tracks {
            if !ct.audio_file.exists() {
                continue;
            }
            cue_referenced.insert(ct.audio_file.clone());
            if let Some(&i) = audio_idx.get(&ct.audio_file) {
                by_audio[i].1.push(ct);
            } else {
                audio_idx.insert(ct.audio_file.clone(), by_audio.len());
                by_audio.push((ct.audio_file.clone(), vec![ct]));
            }
        }

        let mut folder_cover_opt: Option<Option<String>> = None;
        for (audio_file, tracks_for_file) in by_audio {
            let audio_mtime = fs::metadata(&audio_file)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let effective_mtime = cue_mtime.max(audio_mtime);
            let audio_key = audio_file.to_string_lossy().into_owned();
            if !force_rescan
                && effective_mtime > 0
                && existing_cue_mtime.get(&audio_key) == Some(&effective_mtime)
            {
                let detected = audio_file.parent().and_then(&mut get_album_booklet);
                if existing_booklets.get(&audio_key).cloned().flatten() != detected {
                    booklet_updates.push((audio_key, detected));
                }
                continue;
            }

            // Clear stale CUE rows for this audio file before inserting the updated sheet.
            let _ = db.delete_cue_tracks_for_path(&audio_key);
            let folder_cover = folder_cover_opt
                .get_or_insert_with(|| cue_path.parent().and_then(|d| get_folder_cover_meta(d).0))
                .clone();
            let detected_booklet = audio_file.parent().and_then(&mut get_album_booklet);

            let base = if let Some(cached) = cue_base_cache.get(&audio_file) {
                let mut cloned = cached.clone();
                cloned.booklet_path = detected_booklet;
                cloned
            } else {
                let inspected = inspect_audio_file_with_booklet(
                    &audio_file,
                    covers_dir,
                    folder_cover.as_deref(),
                    detected_booklet,
                );
                cue_base_cache.insert(audio_file.clone(), inspected.clone());
                inspected
            };

            for ct in tracks_for_file {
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
                    path: audio_key.clone(),
                    cue_start_frame: req.start_frame,
                    cue_end_frame: req.end_frame,
                    title: ct.title.unwrap_or_else(|| base.title.clone()),
                    artist: ct
                        .performer
                        .or_else(|| sheet.performer.clone())
                        .unwrap_or_else(|| base.artist.clone()),
                    album_artist: sheet
                        .performer
                        .clone()
                        .unwrap_or_else(|| base.album_artist.clone()),
                    album: sheet.title.clone().unwrap_or_else(|| base.album.clone()),
                    track_number: Some(ct.track_number),
                    duration_ms,
                    modified_secs: effective_mtime,
                    ..base.clone()
                });
            }
        }
    }

    // 1b. Expand SACD `.iso` disc images into virtual tracks (skip non-SACD ISOs silently).
    for iso_path in &iso_files {
        scanned += 1;
        on_progress(ScanProgress {
            scanned,
            total,
            current_file: iso_path.to_string_lossy().into_owned(),
        });
        let modified_secs = fs::metadata(iso_path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if !force_rescan {
            let iso_key = iso_path.to_string_lossy().into_owned();
            if modified_secs > 0 && existing_iso_mtime.get(&iso_key) == Some(&modified_secs) {
                let detected = iso_path.parent().and_then(&mut get_album_booklet);
                if existing_booklets.get(&iso_key).cloned().flatten() != detected {
                    booklet_updates.push((iso_key, detected));
                }
                continue;
            }
        }
        let Ok(iso_tracks) = parse_sacd_iso_tracks(iso_path) else {
            continue;
        };
        let folder_cover = iso_path.parent().and_then(|d| get_folder_cover_meta(d).0);
        let iso_booklet = iso_path.parent().and_then(&mut get_album_booklet);
        for st in iso_tracks {
            batch.push(NewTrack {
                path: iso_path.to_string_lossy().into_owned(),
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
                booklet_path: iso_booklet.clone(),
                modified_secs,
            });
        }
    }

    // 1c. Delete orphaned `.cue` virtual tracks whose `.cue` file was removed while the
    // backing `.wav`/`.flac` remains inside an online watched folder.
    let cue_ref_norm: HashSet<String> = cue_referenced
        .iter()
        .map(|p| {
            p.to_string_lossy()
                .trim()
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_lowercase()
        })
        .collect();
    for cue_audio_path in &all_cue_paths {
        let norm = cue_audio_path
            .trim()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase();
        let is_online = online_roots.iter().any(|r| {
            norm == *r
                || norm
                    .strip_prefix(r.as_str())
                    .is_some_and(|rest| rest.starts_with('\\'))
        });
        if is_online && !cue_ref_norm.contains(&norm) {
            let _ = db.delete_cue_tracks_for_path(cue_audio_path);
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
        // Incremental scan: skip standalone files whose on-disk mtime matches SQLite,
        // while still syncing newly added or removed album booklets & folder covers via cache.
        if !force_rescan {
            let path_key = path.to_string_lossy().into_owned();
            let modified_secs = fs::metadata(path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            if modified_secs > 0
                && existing_mtime.get(&path_key) == Some(&modified_secs)
            {
                let detected = path.parent().and_then(&mut get_album_booklet);
                if existing_booklets.get(&path_key).cloned().flatten() != detected {
                    booklet_updates.push((path_key.clone(), detected));
                }
                if let Some(parent) = path.parent() {
                    let (detected_cover, cover_mtime) = get_folder_cover_meta(parent);
                    if let Some(ref new_cov) = detected_cover {
                        let cur_cov = existing_covers.get(&path_key).and_then(|c| c.as_deref());
                        let missing_cache = cur_cov.is_some_and(|c| !Path::new(c).exists());
                        let should_sync = cur_cov.is_none()
                            || missing_cache
                            || (cover_mtime > modified_secs
                                && cur_cov != Some(new_cov.as_str())
                                && !has_embedded_front_cover(path));
                        if should_sync {
                            cover_updates.push((path_key, Some(new_cov.clone())));
                        }
                    }
                }
                continue;
            }
        }
        // Skip video-only `.webm` files (e.g. animated covers/clips with no audio stream).
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("webm"))
            && open_decoder(&TrackRequest::from_path(path), DsdMode::Pcm).is_err()
        {
            continue;
        }
        let folder_cover = path.parent().and_then(|d| get_folder_cover_meta(d).0);
        let booklet = path.parent().and_then(&mut get_album_booklet);
        let track =
            inspect_audio_file_with_booklet(path, covers_dir, folder_cover.as_deref(), booklet);
        batch.push(track);

        if batch.len() >= 250 {
            db.upsert_tracks(&batch)?;
            batch.clear();
        }
    }

    if !batch.is_empty() {
        db.upsert_tracks(&batch)?;
    }

    if !booklet_updates.is_empty() {
        let _ = db.batch_update_booklet_paths(&booklet_updates);
    }
    if !cover_updates.is_empty() {
        let _ = db.batch_update_cover_paths(&cover_updates);
    }

    let _ = db.prune_missing_files();
    let _ = db.prune_orphan_covers(covers_dir);
    Ok(db.track_count()? as usize)
}

pub fn inspect_audio_file(
    path: &Path,
    covers_dir: &Path,
    folder_cover: Option<&str>,
) -> NewTrack {
    let booklet = path.parent().and_then(find_album_booklet);
    inspect_audio_file_with_booklet(path, covers_dir, folder_cover, booklet)
}

fn inspect_audio_file_with_booklet(
    path: &Path,
    covers_dir: &Path,
    folder_cover: Option<&str>,
    booklet_path: Option<String>,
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
        iso_area: None,
        iso_track_index: None,
        iso_start_lsn: None,
        iso_end_lsn: None,
        title: fallback_title,
        artist: "Unknown Artist".to_owned(),
        album_artist: "Unknown Artist".to_owned(),
        album: fallback_album,
        composer: None,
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
        canonical_album_key: None,
        edition_label: None,
        booklet_path,
        modified_secs,
    };

    // Fast path for DSD files using our native parser.
    if (ext == "DSF" || ext == "DFF")
        && let Ok(dec) = open_decoder(&TrackRequest::from_path(path), DsdMode::DoP)
    {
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

    // Read rich tags + embedded art + audio properties via content-sniffed `lofty`.
    let lofty_result = read_lofty_sniffed(path);
    let lofty_ok = lofty_result.is_ok();
    let mut is_opus_file = ext == "OPUS";

    if let Ok(tagged) = lofty_result {
        if tagged.file_type() == FileType::Opus {
            is_opus_file = true;
            track.codec = "OPUS".to_owned();
        }
        let props = tagged.properties();
        if ext != "DSF" && ext != "DFF" {
            if is_opus_file {
                // RFC 7845 §5.1: `OpusProperties::input_sample_rate` may be 0 or original
                // recording rate; Opus always decodes at 48 kHz.
                track.sample_rate = 48_000;
            } else if let Some(sr) = props.sample_rate()
                && sr > 0
            {
                track.sample_rate = sr;
            }
            if let Some(bd) = props.bit_depth()
                && bd > 0
            {
                track.bit_depth = bd as u16;
            }
            if let Some(ch) = props.channels()
                && ch > 0
            {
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
            if let Some(comp) = tag.get_string(ItemKey::Composer) {
                let s = comp.trim();
                if !s.is_empty() {
                    track.composer = Some(s.to_owned());
                }
            }
            track.track_number = tag.track();
            track.disc_number = tag.disk().filter(|&d| d > 0);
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

    // Fall back to our native Symphonia decoder whenever `lofty` failed, left missing duration /
    // sample rate, or for multi-codec containers (WebM, MKA, M4A/M4B, Ogg/Opus, AAC, ALAC, CAF)
    // where container extension alone cannot identify the codec or true playback sample rate.
    let needs_decoder_probe = ext != "DSF"
        && ext != "DFF"
        && (!lofty_ok
            || track.duration_ms == 0
            || track.sample_rate == 0
            || matches!(
                ext.as_str(),
                "WEBM"
                    | "MKA"
                    | "M4A"
                    | "M4B"
                    | "OGG"
                    | "OGA"
                    | "OPUS"
                    | "AAC"
                    | "ALAC"
                    | "CAF"
            ));

    if needs_decoder_probe {
        if let Ok(dec) = open_decoder(&TrackRequest::from_path(path), DsdMode::Pcm) {
            let fmt = dec.format();
            if fmt.codec != CodecKind::Unknown {
                track.codec = fmt.codec.badge_label().to_owned();
                if fmt.codec == CodecKind::Opus {
                    is_opus_file = true;
                }
            }
            if fmt.sample_rate > 0 {
                track.sample_rate = fmt.sample_rate;
            }
            if fmt.bit_depth > 0 && (!lofty_ok || is_opus_file || track.bit_depth == 0) {
                track.bit_depth = fmt.bit_depth;
            }
            if fmt.channels > 0 {
                track.channels = fmt.channels;
            }
            if track.bitrate_kbps.is_none() || track.bitrate_kbps == Some(0) {
                track.bitrate_kbps = fmt.bitrate_kbps;
            }
            if track.duration_ms == 0
                && let Some(frames) = fmt.total_frames
                && fmt.sample_rate > 0
            {
                track.duration_ms = (frames * 1000) / fmt.sample_rate as u64;
            }
        }

        if !lofty_ok
            && let Some(meta) = probe_symphonia_metadata(path)
        {
            if let Some(t) = meta.title {
                track.title = t;
            }
            if let Some(a) = meta.artist {
                track.artist = a.clone();
                if meta.album_artist.is_none() {
                    track.album_artist = a;
                }
            }
            if let Some(aa) = meta.album_artist {
                track.album_artist = aa;
            }
            if let Some(al) = meta.album {
                track.album = al;
            }
            if meta.track_number.is_some() {
                track.track_number = meta.track_number;
            }
            if meta.disc_number.is_some() {
                track.disc_number = meta.disc_number.filter(|&d| d > 0);
            }
            if meta.year.is_some() {
                track.year = meta.year;
            }
            if meta.genre.is_some() {
                track.genre = meta.genre;
            }
            if let Some(bytes) = meta.cover_bytes
                && let Some(saved) = cache_cover_art(&bytes, covers_dir)
            {
                track.cover_path = Some(saved);
            }
        }
    }

    if track.disc_number.is_none_or(|d| d == 0) {
        track.disc_number = infer_disc_number_from_path(path);
    }

    if is_opus_file && track.sample_rate == 0 {
        track.sample_rate = 48_000;
    }

    track.canonical_album_key = Some(canonical_album_key(&track.album_artist, &track.album));
    track.edition_label = Some(compute_edition_label(
        &track.codec,
        track.bit_depth,
        track.sample_rate,
        &track.album,
    ));
    track
}

/// Computes a normalized canonical grouping key `(album_artist, stripped_album)` for
/// Multi-Version Album Grouping without modifying source tags.
pub fn canonical_album_key(album_artist: &str, album: &str) -> String {
    let norm_artist = album_artist.trim().to_ascii_lowercase();
    let stripped = strip_edition_suffixes(album);
    let norm_album = stripped
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    format!("{norm_artist}::{norm_album}")
}

fn strip_edition_suffixes(album: &str) -> String {
    let mut s = album.trim().to_owned();
    const TOKENS: &[&str] = &[
        "remaster", "remastered", "deluxe", "expanded", "anniversary", "edition", "special",
        "dsd64", "dsd128", "dsd256", "sacd", "mqa", "24/96", "24/192", "24/88", "24/176",
        "24-96", "24-192", "16/44", "hi-res", "hires", "flac", "vinyl", "mfsl", "shm-cd",
        "cd", "limited", "bonus",
    ];
    loop {
        let trimmed = s.trim_end();
        let Some((open, close)) = trimmed
            .ends_with(')')
            .then_some(('(', ')'))
            .or_else(|| trimmed.ends_with(']').then_some(('[', ']')))
        else {
            break;
        };
        let Some(pos) = trimmed.rfind(open) else {
            break;
        };
        let inner = &trimmed[pos + 1..trimmed.len() - close.len_utf8()].to_ascii_lowercase();
        let looks_like_edition = TOKENS.iter().any(|tok| inner.contains(tok))
            || (inner.len() == 4 && inner.chars().all(|c| c.is_ascii_digit()));
        if looks_like_edition && pos > 0 {
            s = trimmed[..pos].trim_end().to_owned();
        } else {
            break;
        }
    }
    s
}

/// Builds a concise edition badge label (e.g. `FLAC 24/96`, `DSD64`, `SACD ISO`).
pub fn compute_edition_label(codec: &str, bit_depth: u16, sample_rate: u32, album: &str) -> String {
    let up = codec.to_ascii_uppercase();
    let format_tag = if up == "SACD" {
        "SACD ISO".to_owned()
    } else if up == "DSF" || up == "DFF" || bit_depth == 1 {
        format!("DSD{}", sample_rate / 44_100)
    } else {
        let khz = if sample_rate.is_multiple_of(1000) {
            format!("{}", sample_rate / 1000)
        } else {
            format!("{:.1}", sample_rate as f64 / 1000.0)
        };
        format!("{up} {bit_depth}/{khz}")
    };
    let lower = album.to_ascii_lowercase();
    if lower.contains("remaster") {
        format!("{format_tag} · Remaster")
    } else if lower.contains("deluxe") {
        format!("{format_tag} · Deluxe")
    } else {
        format_tag
    }
}

/// Case-insensitive natural string comparison so numbered pages sort as `1, 2, 10` instead of `1, 10, 2`.
pub(crate) fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut ia = 0usize;
    let mut ib = 0usize;
    while ia < ab.len() && ib < bb.len() {
        if ab[ia].is_ascii_digit() && bb[ib].is_ascii_digit() {
            let sa = ia;
            while ia < ab.len() && ab[ia].is_ascii_digit() {
                ia += 1;
            }
            let sb = ib;
            while ib < bb.len() && bb[ib].is_ascii_digit() {
                ib += 1;
            }
            let da = &ab[sa..ia];
            let db = &bb[sb..ib];
            let ta = {
                let mut k = 0;
                while k < da.len() && da[k] == b'0' {
                    k += 1;
                }
                &da[k..]
            };
            let tb = {
                let mut k = 0;
                while k < db.len() && db[k] == b'0' {
                    k += 1;
                }
                &db[k..]
            };
            let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
            // Tie-break identical numeric values by zero-padding length (e.g. `1` vs `01`).
            let len_ord = da.len().cmp(&db.len());
            if len_ord != std::cmp::Ordering::Equal {
                return len_ord;
            }
        } else {
            let ca = ab[ia].to_ascii_lowercase();
            let cb = bb[ib].to_ascii_lowercase();
            if ca != cb {
                return ca.cmp(&cb);
            }
            ia += 1;
            ib += 1;
        }
    }
    ab.len().cmp(&bb.len())
}

fn is_booklet_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("jpg")
                || ext.eq_ignore_ascii_case("jpeg")
                || ext.eq_ignore_ascii_case("png")
                || ext.eq_ignore_ascii_case("webp")
        })
}

fn find_booklet_in_single_dir(dir: &Path) -> Option<String> {
    const SUBDIR_PRIORITY: &[&str] = &["booklet", "digital booklet", "scans", "artwork"];

    let Ok(entries) = fs::read_dir(dir) else {
        return None;
    };
    let mut direct_pdfs = Vec::<PathBuf>::new();
    let mut candidate_subdirs = Vec::<(usize, PathBuf)>::new();

    for entry in entries.filter_map(Result::ok) {
        let p = entry.path();
        if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        {
            direct_pdfs.push(p);
        } else if p.is_dir()
            && let Some(name) = p.file_name().and_then(|n| n.to_str())
        {
            let lower = name.trim().to_ascii_lowercase();
            if let Some(prio) = SUBDIR_PRIORITY.iter().position(|&k| k == lower) {
                candidate_subdirs.push((prio, p));
            }
        }
    }

    if !direct_pdfs.is_empty() {
        direct_pdfs.sort_by(|a, b| {
            let an = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let bn = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
            natural_cmp(an, bn)
        });
        return Some(direct_pdfs[0].to_string_lossy().into_owned());
    }

    candidate_subdirs.sort_by_key(|(prio, _)| *prio);

    // Pass 1: prefer a PDF inside booklet/scans/artwork/digital booklet subfolders.
    for (_, sub) in &candidate_subdirs {
        let Ok(sub_entries) = fs::read_dir(sub) else {
            continue;
        };
        let mut pdfs: Vec<PathBuf> = sub_entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
            })
            .collect();
        if !pdfs.is_empty() {
            pdfs.sort_by(|a, b| {
                let an = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
                let bn = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
                natural_cmp(an, bn)
            });
            return Some(pdfs[0].to_string_lossy().into_owned());
        }
    }

    // Pass 2: accept an image-scan folder containing at least one jpg/jpeg/png/webp file.
    for (_, sub) in &candidate_subdirs {
        let Ok(sub_entries) = fs::read_dir(sub) else {
            continue;
        };
        if sub_entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .any(|p| p.is_file() && is_booklet_image_ext(&p))
        {
            return Some(sub.to_string_lossy().into_owned());
        }
    }

    None
}

/// Locates a digital booklet (`.pdf` file or `Booklet/` / `Digital Booklet/` / `Scans/` /
/// `Artwork/` image-scan folder) inside an album directory, falling back to the parent folder
/// when `dir` is a multi-disc subfolder (`CD 1/`, `Disc 02/`, `Disk 1/`).
pub(crate) fn find_album_booklet(dir: &Path) -> Option<String> {
    if let Some(found) = find_booklet_in_single_dir(dir) {
        return Some(found);
    }
    if dir
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(parse_disc_folder_name)
        .is_some()
        && let Some(parent) = dir.parent()
    {
        return find_booklet_in_single_dir(parent);
    }
    None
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

/// Reads an external cover image file (up to 15 MB), validates its image signature,
/// caches it inside `covers_dir` (content-hashed), and returns the cached path.
pub(crate) fn cache_cover_file(src_path: &Path, covers_dir: &Path) -> Option<String> {
    const MAX_COVER_BYTES: u64 = 15 * 1024 * 1024;
    let meta = fs::metadata(src_path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_COVER_BYTES {
        return None;
    }
    let bytes = fs::read(src_path).ok()?;
    let is_image = bytes.starts_with(&[0x89, b'P', b'N', b'G'])
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP");
    if !is_image {
        return None;
    }
    let _ = fs::create_dir_all(covers_dir);
    cache_cover_art(&bytes, covers_dir)
}

fn find_folder_cover_with_mtime(dir: &Path, covers_dir: &Path) -> (Option<String>, i64) {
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
            let mtime = fs::metadata(&candidate)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            return (cache_cover_file(&candidate, covers_dir), mtime);
        }
    }
    (None, 0)
}

fn has_embedded_front_cover(path: &Path) -> bool {
    let Ok(tagged) = read_lofty_sniffed(path) else {
        return false;
    };
    tagged
        .primary_tag()
        .or_else(|| tagged.first_tag())
        .is_some_and(|tag| {
            tag.pictures()
                .iter()
                .any(|p| p.pic_type() == PictureType::CoverFront)
                || !tag.pictures().is_empty()
        })
}

pub(crate) fn find_folder_cover(dir: &Path, covers_dir: &Path) -> Option<String> {
    find_folder_cover_with_mtime(dir, covers_dir).0
}

fn read_lofty_sniffed(path: &Path) -> Result<lofty::file::TaggedFile, lofty::error::FileParseError> {
    Probe::open(path)
        .and_then(|p| Ok(p.guess_file_type()?))
        .and_then(Probe::read)
        .or_else(|_| read_from_path(path))
}

fn parse_db_tag(raw: &str) -> Option<f64> {
    raw.split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
}

/// Parses an immediate disc subfolder name such as `CD 1`, `CD2`, `Disc 02`, `disk_3`, or `cd-1`.
pub(crate) fn parse_disc_folder_name(name: &str) -> Option<u32> {
    let trimmed = name.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("disc")
        .or_else(|| lower.strip_prefix("disk"))
        .or_else(|| lower.strip_prefix("cd"))?;
    let digits = rest.trim_start_matches([' ', '.', '_', '-']);
    if digits.is_empty() || digits.len() > 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = digits.parse::<u32>().ok()?;
    (1..=99).contains(&num).then_some(num)
}

/// Infers a 1-based disc number from the track's immediate parent directory name.
pub(crate) fn infer_disc_number_from_path(path: &Path) -> Option<u32> {
    path.parent()?.file_name()?.to_str().and_then(parse_disc_folder_name)
}

fn fnv1a_64(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_disc_folder_name_and_path_inference() {
        assert_eq!(parse_disc_folder_name("CD 1"), Some(1));
        assert_eq!(parse_disc_folder_name("CD2"), Some(2));
        assert_eq!(parse_disc_folder_name("Disc 02"), Some(2));
        assert_eq!(parse_disc_folder_name("disk_3"), Some(3));
        assert_eq!(parse_disc_folder_name("cd-12"), Some(12));
        assert_eq!(parse_disc_folder_name("  DISC.01  "), Some(1));

        assert_eq!(parse_disc_folder_name("ACDC"), None);
        assert_eq!(parse_disc_folder_name("2025"), None);
        assert_eq!(parse_disc_folder_name("CD 0"), None);
        assert_eq!(parse_disc_folder_name("CD 100"), None);
        assert_eq!(parse_disc_folder_name("CD1 Bonus"), None);
        assert_eq!(parse_disc_folder_name("Bonus Disc"), None);

        assert_eq!(
            infer_disc_number_from_path(Path::new(r"D:\MusicFLAC\Artist\Album\CD 2\01.flac")),
            Some(2)
        );
        assert_eq!(
            infer_disc_number_from_path(Path::new(r"D:\MusicFLAC\Artist\Album\01.flac")),
            None
        );
    }

    #[test]
    fn incremental_scan_skips_unchanged_and_reindexes_modified_or_new() {
        let dir = std::env::temp_dir().join(format!("vesper_inc_scan_{}", std::process::id()));
        let covers = dir.join("covers");
        let music = dir.join("music");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&music).expect("create music dir");

        // Write a tiny valid 44.1 kHz 16-bit mono WAV file.
        fn write_wav(path: &Path, sample_count: usize) {
            let mut spec = hound::WavSpec {
                channels: 1,
                sample_rate: 44_100,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            spec.channels = 1;
            let mut w = hound::WavWriter::create(path, spec).expect("create wav");
            for i in 0..sample_count {
                let s = ((i as f32 * 0.05).sin() * 12_000.0) as i16;
                w.write_sample(s).expect("write sample");
            }
            w.finalize().expect("finalize wav");
        }

        let wav1 = music.join("one.wav");
        write_wav(&wav1, 4410);

        let db = LibraryDb::open(Path::new(":memory:")).expect("open db");
        let folder = music.to_string_lossy().into_owned();
        db.add_watched_folder(&folder).expect("add folder");

        let count1 = scan_folders(std::slice::from_ref(&folder), &db, &covers, |_| {})
            .expect("first scan");
        assert_eq!(count1, 1);

        // Mutate stored title in DB; an incremental rescan with identical mtime must skip
        // re-parsing `one.wav` and therefore preserve our sentinel title.
        let t1 = db.get_all_tracks().expect("tracks")[0].clone();
        db.update_track_metadata(
            t1.id,
            &crate::library::TagEditPayload {
                title: "SENTINEL_CACHED".to_owned(),
                artist: t1.artist.clone(),
                album_artist: t1.album_artist.clone(),
                album: t1.album.clone(),
                ..Default::default()
            },
            None,
            "artist::album",
            crate::library::tag_editor::file_modified_secs(Path::new(&t1.path)),
        )
        .expect("set sentinel");

        // Add a brand-new second WAV file; rescan must index `two.wav` while skipping `one.wav`.
        let wav2 = music.join("two.wav");
        write_wav(&wav2, 4410);
        let count2 = scan_folders(std::slice::from_ref(&folder), &db, &covers, |_| {})
            .expect("second scan");
        assert_eq!(count2, 2);

        let tracks = db.get_all_tracks().expect("tracks after rescan");
        assert!(tracks.iter().any(|t| t.title == "SENTINEL_CACHED"));
        assert!(tracks.iter().any(|t| t.path.ends_with("two.wav")));

        // Force rescan re-parses `one.wav` and restores filename-derived title.
        let count3 = scan_folders_with_options(
            std::slice::from_ref(&folder),
            &db,
            &covers,
            true,
            |_| {},
        )
        .expect("forced scan");
        assert_eq!(count3, 2);
        let tracks_after_force = db.get_all_tracks().expect("tracks after force");
        assert!(tracks_after_force.iter().all(|t| t.title != "SENTINEL_CACHED"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn incremental_scan_skips_unchanged_cue_and_reindexes_on_edit() {
        let dir = std::env::temp_dir().join(format!(
            "vesper_cue_inc_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let music = dir.join("music");
        let covers = dir.join("covers");
        fs::create_dir_all(&music).expect("mkdir");
        let wav = music.join("disc.wav");
        {
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: 44_100,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut w = hound::WavWriter::create(&wav, spec).expect("create wav");
            for i in 0..(44_100 * 3) {
                let s = ((i as f32 * 0.05).sin() * 12_000.0) as i16;
                w.write_sample(s).expect("write sample");
            }
            w.finalize().expect("finalize wav");
        }
        let cue = music.join("disc.cue");
        let cue_v1 = r#"PERFORMER "Artist"
TITLE "Album"
FILE "disc.wav" WAVE
  TRACK 01 AUDIO
    TITLE "First Original"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE "Second Original"
    INDEX 01 00:01:00
"#;
        fs::write(&cue, cue_v1).expect("write cue v1");

        let db = LibraryDb::open(Path::new(":memory:")).expect("open db");
        let folder = music.to_string_lossy().into_owned();
        db.add_watched_folder(&folder).expect("add folder");

        let c1 = scan_folders(std::slice::from_ref(&folder), &db, &covers, |_| {})
            .expect("scan 1");
        assert_eq!(c1, 2);

        // Set a sentinel on track 1 and rescan without modifying the `.cue` or `.wav` files.
        let t1 = db
            .get_all_tracks()
            .expect("tracks")
            .into_iter()
            .find(|t| t.title == "First Original")
            .expect("track 1");
        let cue_mtimes = db.get_cue_modified_map().expect("cue mtimes");
        let kept_mtime = *cue_mtimes.get(&t1.path).expect("cue mtime entry");
        db.update_track_metadata(
            t1.id,
            &crate::library::TagEditPayload {
                title: "CUE_SENTINEL".to_owned(),
                artist: t1.artist.clone(),
                album_artist: t1.album_artist.clone(),
                album: t1.album.clone(),
                ..Default::default()
            },
            None,
            "artist::album",
            kept_mtime,
        )
        .expect("set sentinel");

        let c2 = scan_folders(std::slice::from_ref(&folder), &db, &covers, |_| {})
            .expect("scan 2");
        assert_eq!(c2, 2);
        let after_skip = db.get_all_tracks().expect("tracks 2");
        assert!(
            after_skip.iter().any(|t| t.title == "CUE_SENTINEL"),
            "unchanged CUE sheet must be skipped"
        );

        // Modify `.cue` and ensure mtime advances by at least 2 seconds (filesystem granularity).
        std::thread::sleep(std::time::Duration::from_millis(1200));
        let cue_v2 = cue_v1.replace("First Original", "First Updated");
        fs::write(&cue, cue_v2).expect("write cue v2");

        let c3 = scan_folders(std::slice::from_ref(&folder), &db, &covers, |_| {})
            .expect("scan 3");
        assert_eq!(c3, 2);
        let after_edit = db.get_all_tracks().expect("tracks 3");
        assert!(
            after_edit.iter().any(|t| t.title == "First Updated"),
            "modified CUE sheet must be re-indexed, got: {:?}",
            after_edit.iter().map(|t| &t.title).collect::<Vec<_>>()
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_album_booklet_detects_pdf_image_folder_and_multidisc_parent() {
        let dir = std::env::temp_dir().join(format!(
            "vesper_booklet_detect_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let alb_img = dir.join("AlbumImg");
        let scans = alb_img.join("Booklet");
        fs::create_dir_all(&scans).expect("mkdir scans");
        fs::write(scans.join("001.jpg"), b"img").expect("write jpg");
        assert_eq!(
            find_album_booklet(&alb_img),
            Some(scans.to_string_lossy().into_owned())
        );

        // Multi-disc subfolder inherits parent booklet folder.
        let cd1 = alb_img.join("CD 1");
        fs::create_dir_all(&cd1).expect("mkdir cd1");
        assert_eq!(
            find_album_booklet(&cd1),
            Some(scans.to_string_lossy().into_owned())
        );

        // PDF takes priority over image-scan folders.
        let alb_pdf = dir.join("AlbumPdf");
        let art = alb_pdf.join("artwork");
        fs::create_dir_all(&art).expect("mkdir art");
        fs::write(art.join("page1.png"), b"png").expect("write png");
        assert_eq!(
            find_album_booklet(&alb_pdf),
            Some(art.to_string_lossy().into_owned())
        );
        let pdf_path = alb_pdf.join("Digital Booklet.pdf");
        fs::write(&pdf_path, b"%PDF-1.4").expect("write pdf");
        assert_eq!(
            find_album_booklet(&alb_pdf),
            Some(pdf_path.to_string_lossy().into_owned())
        );

        // Case-insensitive "Digital Booklet" folder with images.
        let alb_db = dir.join("AlbumDigitalBooklet");
        let db_dir = alb_db.join("digital booklet");
        fs::create_dir_all(&db_dir).expect("mkdir db");
        fs::write(db_dir.join("01.webp"), b"webp").expect("write webp");
        assert_eq!(
            find_album_booklet(&alb_db),
            Some(db_dir.to_string_lossy().into_owned())
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn incremental_scan_syncs_added_and_removed_booklet_without_mtime_change() {
        let dir = std::env::temp_dir().join(format!(
            "vesper_booklet_inc_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let music = dir.join("Album");
        let covers = dir.join("covers");
        fs::create_dir_all(&music).expect("mkdir");
        let wav = music.join("track.wav");
        {
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: 44_100,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut w = hound::WavWriter::create(&wav, spec).expect("create wav");
            for i in 0..4410 {
                w.write_sample(((i as f32 * 0.05).sin() * 10_000.0) as i16)
                    .expect("sample");
            }
            w.finalize().expect("finalize");
        }

        let db = LibraryDb::open(Path::new(":memory:")).expect("open db");
        let folder = dir.to_string_lossy().into_owned();
        db.add_watched_folder(&folder).expect("add");

        scan_folders(std::slice::from_ref(&folder), &db, &covers, |_| {}).expect("scan 1");
        assert_eq!(db.get_all_tracks().unwrap()[0].booklet_path, None);

        // Add Booklet/001.jpg without touching `track.wav` mtime.
        let booklet_dir = music.join("Booklet");
        fs::create_dir_all(&booklet_dir).expect("mkdir booklet");
        fs::write(booklet_dir.join("001.jpg"), b"scan").expect("write scan");

        scan_folders(std::slice::from_ref(&folder), &db, &covers, |_| {}).expect("scan 2");
        assert_eq!(
            db.get_all_tracks().unwrap()[0].booklet_path,
            Some(booklet_dir.to_string_lossy().into_owned())
        );

        // Remove Booklet/ and verify incremental scan clears `booklet_path` back to None.
        fs::remove_dir_all(&booklet_dir).expect("rm booklet");
        scan_folders(std::slice::from_ref(&folder), &db, &covers, |_| {}).expect("scan 3");
        assert_eq!(db.get_all_tracks().unwrap()[0].booklet_path, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_cue_removes_orphan_virtual_tracks_and_rescan_indexes_standalone() {
        let dir = std::env::temp_dir().join(format!(
            "vesper_orphan_cue_{}",
            std::process::id()
        ));
        let music = dir.join("music");
        let covers = dir.join("covers");
        fs::create_dir_all(&music).expect("mkdir");
        let wav = music.join("disc.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&wav, spec).expect("wav");
        for _ in 0..(44_100 * 2) {
            w.write_sample(0i16).expect("s");
        }
        w.finalize().expect("fin");

        let cue = music.join("disc.cue");
        fs::write(
            &cue,
            r#"PERFORMER "Art"
TITLE "Alb"
FILE "disc.wav" WAVE
  TRACK 01 AUDIO
    TITLE "T1"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE "T2"
    INDEX 01 00:01:00
"#,
        )
        .expect("cue");

        let db = LibraryDb::open(Path::new(":memory:")).expect("db");
        let folder = music.to_string_lossy().into_owned();
        db.add_watched_folder(&folder).expect("add");
        assert_eq!(
            scan_folders(std::slice::from_ref(&folder), &db, &covers, |_| {}).unwrap(),
            2
        );

        // Delete the `.cue` while keeping `disc.wav`. Rescan must drop both CUE rows
        // and leave exactly 1 standalone track.
        fs::remove_file(&cue).expect("rm cue");
        assert_eq!(
            scan_folders(std::slice::from_ref(&folder), &db, &covers, |_| {}).unwrap(),
            1
        );
        let remaining = db.get_all_tracks().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].cue_start_frame, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn incremental_scan_syncs_newly_added_folder_cover_without_force() {
        let dir = std::env::temp_dir().join(format!(
            "vesper_inc_cover_{}",
            std::process::id()
        ));
        let music = dir.join("album");
        let covers = dir.join("covers");
        fs::create_dir_all(&music).expect("mkdir");
        let wav = music.join("track.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&wav, spec).expect("wav");
        for _ in 0..4410 {
            w.write_sample(0i16).expect("s");
        }
        w.finalize().expect("fin");

        let db = LibraryDb::open(Path::new(":memory:")).expect("db");
        let folder = dir.to_string_lossy().into_owned();
        db.add_watched_folder(&folder).expect("add");

        scan_folders(std::slice::from_ref(&folder), &db, &covers, |_| {}).expect("scan 1");
        assert_eq!(db.get_all_tracks().unwrap()[0].cover_path, None);

        // Minimal PNG header bytes.
        fs::write(music.join("cover.png"), b"\x89PNG\r\n\x1a\nfake").expect("cover");
        scan_folders(std::slice::from_ref(&folder), &db, &covers, |_| {}).expect("scan 2");
        assert!(db.get_all_tracks().unwrap()[0].cover_path.is_some());

        let _ = fs::remove_dir_all(&dir);
    }
}
