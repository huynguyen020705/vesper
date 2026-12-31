//! Milestone 3 (`v0.4.0`) verification tests:
//! - SQLite `v0 → v3` migration preserving favorites/playlists + creating `.bak-v0`
//! - EBU R128 loudness (LUFS / ReplayGain 2.0 / True Peak) & TT DR Meter accuracy
//! - Tag & Cover Art Editor (`lofty` round-trip) + virtual `.cue`/`.iso` read-only guard
//! - Multi-version album grouping (`canonical_album_key`) & Focus Filter / Smart Playlists
//! - UTF-8 `.m3u8` export/import round-trip (Vietnamese filenames)
//! - On-demand LRCLIB JSON parser & local `.lrc` sidecar writer
//! - Semver update comparison

use std::f64::consts::PI;
use std::fs;
use std::path::PathBuf;

use hound::{SampleFormat, WavSpec, WavWriter};
use lofty::file::TaggedFileExt;
use lofty::probe::read_from_path;
use lofty::tag::{Accessor, ItemKey};
use rusqlite::Connection;
use vesper_lib::library::analysis_worker::compute_loudness_and_dr_pcm;
use vesper_lib::library::db::{LibraryDb, NewTrack, LIBRARY_SCHEMA_VERSION};
use vesper_lib::library::lyrics_fetcher::{parse_lrclib_json, save_lrc_sidecar};
use vesper_lib::library::m3u::{export_m3u8, import_m3u8};
use vesper_lib::library::scanner::{canonical_album_key, compute_edition_label};
use vesper_lib::library::tag_editor::write_track_tags;
use vesper_lib::library::{FocusFilter, TagEditPayload, TrackRecord};
use vesper_lib::platform::updater::is_newer_semver;

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("vesper_m3_{name}"))
}

#[test]
fn sqlite_v0_to_v3_migration_preserves_data_and_adds_v3_tables() {
    let db_path = temp_path("legacy_v0_to_v3.sqlite");
    let bak_path = temp_path("legacy_v0_to_v3.sqlite.bak-v0");
    let _ = fs::remove_file(&db_path);
    let _ = fs::remove_file(&bak_path);

    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "
            CREATE TABLE watched_folders (path TEXT PRIMARY KEY);
            CREATE TABLE tracks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                path TEXT NOT NULL,
                cue_start_frame INTEGER,
                cue_end_frame INTEGER,
                title TEXT NOT NULL,
                artist TEXT NOT NULL,
                album_artist TEXT NOT NULL,
                album TEXT NOT NULL,
                track_number INTEGER,
                disc_number INTEGER,
                year INTEGER,
                genre TEXT,
                codec TEXT NOT NULL,
                sample_rate INTEGER NOT NULL,
                bit_depth INTEGER NOT NULL,
                channels INTEGER NOT NULL,
                bitrate_kbps INTEGER,
                duration_ms INTEGER NOT NULL,
                cover_path TEXT,
                is_favorite INTEGER NOT NULL DEFAULT 0,
                replay_gain_track_db REAL,
                replay_gain_album_db REAL,
                replay_gain_peak REAL,
                modified_secs INTEGER NOT NULL DEFAULT 0,
                UNIQUE(path, cue_start_frame)
            );
            CREATE TABLE playlists (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE);
            CREATE TABLE playlist_tracks (
                playlist_id INTEGER NOT NULL,
                track_id INTEGER NOT NULL,
                position INTEGER NOT NULL,
                PRIMARY KEY (playlist_id, track_id)
            );
            INSERT INTO tracks (path, title, artist, album_artist, album, codec, sample_rate, bit_depth, channels, duration_ms, is_favorite)
                VALUES ('C:\\Music\\kept.flac', 'Kept V0 Song', 'Artist A', 'Artist A', 'Album A', 'FLAC', 96000, 24, 2, 180000, 1);
            INSERT INTO playlists (name) VALUES ('Favorites V0');
            INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (1, 1, 0);
            PRAGMA user_version = 0;
            ",
        )
        .unwrap();
    }

    let db = LibraryDb::open(&db_path).expect("v0 -> v3 migration should succeed");
    assert!(bak_path.exists());
    let tracks = db.get_all_tracks().unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].title, "Kept V0 Song");
    assert!(tracks[0].is_favorite);
    assert_eq!(db.get_playlist_tracks(1).unwrap().len(), 1);

    db.record_play_history(tracks[0].id, 180_000).unwrap();
    let stats = db.get_listening_stats().unwrap();
    assert_eq!(stats.total_plays, 1);
    assert_eq!(stats.total_duration_ms, 180_000);

    drop(db);
    let conn = Connection::open(&db_path).unwrap();
    let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(ver, LIBRARY_SCHEMA_VERSION);
    drop(conn);

    for ext in ["", ".bak-v0", "-wal", "-shm"] {
        let _ = fs::remove_file(temp_path(&format!("legacy_v0_to_v3.sqlite{ext}")));
    }
}

#[test]
fn ebur128_loudness_and_dr_meter_accuracy() {
    let sr = 48_000u32;
    let frames = sr as usize * 4;
    // Steady -20 dBFS 1 kHz stereo sine -> approx -20 LUFS (stereo sums +3 dB -> ~-17 to -20 depending on BS.1770).
    let amp = 0.1_f64; // -20 dBFS
    let mut sine = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let v = (2.0 * PI * 1000.0 * i as f64 / sr as f64).sin() * amp;
        sine.push(v);
        sine.push(v);
    }
    let res_sine = compute_loudness_and_dr_pcm(sr, 2, &sine).unwrap();
    assert!(res_sine.lufs > -22.0 && res_sine.lufs < -14.0, "lufs={}", res_sine.lufs);
    assert!(res_sine.true_peak_dbtp > -20.5 && res_sine.true_peak_dbtp < -19.5);
    assert!(res_sine.dr_score <= 2, "steady sine DR should be ~1, got {}", res_sine.dr_score);

    // Dynamic pulsed signal (loud peak + quiet bed) must score substantially higher DR than steady sine.
    let mut dynamic = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let env = if (i % (sr as usize / 2)) < 2400 {
            0.9
        } else {
            0.05
        };
        let v = (2.0 * PI * 440.0 * i as f64 / sr as f64).sin() * env;
        dynamic.push(v);
        dynamic.push(v);
    }
    let res_dyn = compute_loudness_and_dr_pcm(sr, 2, &dynamic).unwrap();
    assert!(
        res_dyn.dr_score > res_sine.dr_score + 4,
        "dynamic DR={} should exceed sine DR={}",
        res_dyn.dr_score,
        res_sine.dr_score
    );
}

#[test]
fn tag_editor_lofty_roundtrip_and_virtual_track_guard() {
    let wav_path = temp_path("tag_test.wav");
    let covers_dir = temp_path("covers_test");
    let spec = WavSpec {
        channels: 2,
        sample_rate: 44_100,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut w = WavWriter::create(&wav_path, spec).unwrap();
    for _ in 0..1024 {
        w.write_sample(0i16).unwrap();
        w.write_sample(0i16).unwrap();
    }
    w.finalize().unwrap();

    let track = TrackRecord {
        id: 1,
        path: wav_path.to_string_lossy().into_owned(),
        title: "Old".to_owned(),
        artist: "Old Artist".to_owned(),
        album_artist: "Old Artist".to_owned(),
        album: "Old Album".to_owned(),
        composer: None,
        track_number: Some(1),
        disc_number: Some(1),
        year: Some(2020),
        genre: None,
        codec: "WAV".to_owned(),
        sample_rate: 44_100,
        bit_depth: 16,
        channels: 2,
        bitrate_kbps: None,
        duration_ms: 23,
        cover_path: None,
        is_favorite: false,
        cue_start_frame: None,
        cue_end_frame: None,
        replay_gain_track_db: None,
        replay_gain_album_db: None,
        replay_gain_peak: None,
        true_peak_dbtp: None,
        dr_score: None,
        album_dr_score: None,
        canonical_album_key: None,
        edition_label: None,
        play_count: 0,
        last_played_at: None,
        booklet_path: None,
        iso_area: None,
        iso_track_index: None,
        iso_start_lsn: None,
        iso_end_lsn: None,
        exclude_from_auto_dj: false,
    };

    let payload = TagEditPayload {
        title: "Nocturne Op.9".to_owned(),
        artist: "Clara".to_owned(),
        album_artist: "Clara".to_owned(),
        album: "Twilight".to_owned(),
        composer: Some("Chopin".to_owned()),
        year: Some(2026),
        genre: Some("Classical".to_owned()),
        track_number: Some(2),
        disc_number: Some(1),
        embedded_lyrics: Some("[00:01.00]Silent night".to_owned()),
        cover_image_path: None,
        remove_cover: false,
    };
    write_track_tags(&track, &payload, &covers_dir).expect("tag write should succeed");

    let tagged = read_from_path(&wav_path).unwrap();
    let tag = tagged.primary_tag().unwrap();
    assert_eq!(tag.title().as_deref(), Some("Nocturne Op.9"));
    assert_eq!(tag.artist().as_deref(), Some("Clara"));
    assert_eq!(tag.get_string(ItemKey::Composer), Some("Chopin"));

    // Virtual `.cue` / `.iso` tracks must be guarded read-only.
    let virtual_cue = TrackRecord {
        cue_start_frame: Some(0),
        ..track.clone()
    };
    assert!(write_track_tags(&virtual_cue, &payload, &covers_dir).is_err());

    let virtual_iso = TrackRecord {
        iso_track_index: Some(1),
        ..track
    };
    assert!(write_track_tags(&virtual_iso, &payload, &covers_dir).is_err());

    let _ = fs::remove_file(wav_path);
    let _ = fs::remove_dir_all(covers_dir);
}

#[test]
fn multi_version_canonical_album_key_and_focus_filters() {
    let k1 = canonical_album_key("Pink Floyd", "Wish You Were Here");
    let k2 = canonical_album_key("Pink Floyd", "Wish You Were Here (24/96 Remaster)");
    let k3 = canonical_album_key("Pink Floyd", "Wish You Were Here [SACD]");
    assert_eq!(k1, k2);
    assert_eq!(k2, k3);
    assert!(compute_edition_label("FLAC", 24, 96_000, "Test (Remaster)").contains("24/96"));

    let db = LibraryDb::open(std::path::Path::new(":memory:")).unwrap();
    db.upsert_tracks(&[
        NewTrack {
            path: r"C:\Music\cd.flac".to_owned(),
            cue_start_frame: None,
            cue_end_frame: None,
            iso_area: None,
            iso_track_index: None,
            iso_start_lsn: None,
            iso_end_lsn: None,
            title: "Track CD".to_owned(),
            artist: "PF".to_owned(),
            album_artist: "PF".to_owned(),
            album: "WYWH".to_owned(),
            composer: None,
            track_number: Some(1),
            disc_number: Some(1),
            year: Some(1975),
            genre: Some("Rock".to_owned()),
            codec: "FLAC".to_owned(),
            sample_rate: 44_100,
            bit_depth: 16,
            channels: 2,
            bitrate_kbps: None,
            duration_ms: 300_000,
            cover_path: None,
            replay_gain_track_db: None,
            replay_gain_album_db: None,
            replay_gain_peak: None,
            canonical_album_key: Some(k1.clone()),
            edition_label: Some("FLAC 16/44.1".to_owned()),
            booklet_path: None,
            modified_secs: 0,
        },
        NewTrack {
            path: r"C:\Music\hires.dsf".to_owned(),
            cue_start_frame: None,
            cue_end_frame: None,
            iso_area: None,
            iso_track_index: None,
            iso_start_lsn: None,
            iso_end_lsn: None,
            title: "Track DSD".to_owned(),
            artist: "PF".to_owned(),
            album_artist: "PF".to_owned(),
            album: "WYWH (DSD64)".to_owned(),
            composer: None,
            track_number: Some(1),
            disc_number: Some(1),
            year: Some(1975),
            genre: Some("Rock".to_owned()),
            codec: "DSF".to_owned(),
            sample_rate: 2_822_400,
            bit_depth: 1,
            channels: 2,
            bitrate_kbps: None,
            duration_ms: 300_000,
            cover_path: None,
            replay_gain_track_db: None,
            replay_gain_album_db: None,
            replay_gain_peak: None,
            canonical_album_key: Some(k1.clone()),
            edition_label: Some("DSD64".to_owned()),
            booklet_path: None,
            modified_secs: 0,
        },
    ])
    .unwrap();

    assert_eq!(db.get_album_editions(&k1).unwrap().len(), 2);

    let filter = FocusFilter {
        only_dsd: true,
        ..FocusFilter::default()
    };
    let res = db.query_tracks_focus(&filter).unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].codec, "DSF");

    let sp = db.create_smart_playlist("My DSD", &filter).unwrap();
    assert_eq!(db.get_smart_playlist_tracks(sp.id).unwrap().len(), 1);
}

#[test]
fn m3u8_export_and_import_unicode_roundtrip() {
    let m3u_path = temp_path("playlist_vi.m3u8");
    let db = LibraryDb::open(std::path::Path::new(":memory:")).unwrap();
    let track_path = r"D:\Nhạc\Phải Lớn Rồi.flac".to_owned();
    db.upsert_tracks(&[NewTrack {
        path: track_path.clone(),
        cue_start_frame: None,
        cue_end_frame: None,
        iso_area: None,
        iso_track_index: None,
        iso_start_lsn: None,
        iso_end_lsn: None,
        title: "Phải Lớn Rồi".to_owned(),
        artist: "Orange".to_owned(),
        album_artist: "Orange".to_owned(),
        album: "DADOI".to_owned(),
        composer: None,
        track_number: Some(1),
        disc_number: Some(1),
        year: Some(2026),
        genre: None,
        codec: "FLAC".to_owned(),
        sample_rate: 48_000,
        bit_depth: 24,
        channels: 2,
        bitrate_kbps: None,
        duration_ms: 218_000,
        cover_path: None,
        replay_gain_track_db: None,
        replay_gain_album_db: None,
        replay_gain_peak: None,
        canonical_album_key: None,
        edition_label: None,
        booklet_path: None,
        modified_secs: 0,
    }])
    .unwrap();

    let tracks = db.get_all_tracks().unwrap();
    export_m3u8(&m3u_path, &tracks).unwrap();
    let imported = import_m3u8(&m3u_path, &db).unwrap();
    assert_eq!(imported.matched, 1);
    assert_eq!(imported.missing, 0);
    let _ = fs::remove_file(m3u_path);
}

#[test]
fn lyrics_fetcher_parser_and_local_sidecar_save() {
    let sample = r#"{"syncedLyrics":"[00:05.00]Hello Vesper\n","plainLyrics":"Hello Vesper"}"#;
    let (synced, lrc) = parse_lrclib_json(sample).unwrap();
    assert!(synced);
    assert!(lrc.contains("[00:05.00]Hello Vesper"));

    let audio = temp_path("sample_track.flac");
    fs::write(&audio, b"").unwrap();
    let saved = save_lrc_sidecar(&audio, &lrc).unwrap();
    assert_eq!(fs::read_to_string(&saved).unwrap(), lrc);
    let _ = fs::remove_file(audio);
    let _ = fs::remove_file(saved);

    assert!(is_newer_semver("0.5.0", "0.4.0"));
    assert!(is_newer_semver("1.0.0", "0.9.9"));
    assert!(!is_newer_semver("0.4.0", "0.4.0"));
    assert!(!is_newer_semver("0.3.9", "0.4.0"));
}
