//! Unit tests for Vesper's SQLite library database and LRC synced lyrics parser.

use std::path::Path;

use vesper_lib::library::db::{LibraryDb, NewTrack};
use vesper_lib::library::lyrics::parse_lrc;

#[test]
fn lrc_parser_supports_synced_and_offset_lines() {
    let sample = "\
[ti:Midnight Signal]
[ar:Vesper]
[offset:500]
[00:01.20]First line
[00:05.50][00:20.00]Chorus line
";
    let lines = parse_lrc(sample);
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].time_ms, Some(1700));
    assert_eq!(lines[0].text, "First line");
    assert_eq!(lines[1].time_ms, Some(6000));
    assert_eq!(lines[2].time_ms, Some(20500));
}

#[test]
fn lrc_parser_extracts_enhanced_word_timestamps() {
    let enhanced = "[00:12.00]<00:12.00>Hello <00:12.40>world <00:12.90>tonight\n";
    let lines = parse_lrc(enhanced);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, "Hello world tonight");
    assert_eq!(lines[0].words.len(), 3);
    assert_eq!(lines[0].words[0].time_ms, 12_000);
    assert_eq!(lines[0].words[0].text, "Hello");
    assert_eq!(lines[0].words[1].time_ms, 12_400);
    assert_eq!(lines[0].words[2].text, "tonight");
}

#[test]
fn sqlite_library_upsert_query_favorite_and_playlist() {
    let db = LibraryDb::open(Path::new(":memory:")).expect("open in-memory db");
    db.add_watched_folder(r"D:\Music\HiRes").unwrap();

    db.upsert_tracks(&[
        NewTrack {
            path: r"D:\Music\HiRes\01.flac".to_owned(),
            cue_start_frame: None,
            cue_end_frame: None,
            title: "Nocturne".to_owned(),
            artist: "Clara".to_owned(),
            album_artist: "Clara".to_owned(),
            album: "Obsidian Sessions".to_owned(),
            composer: None,
            track_number: Some(1),
            disc_number: Some(1),
            year: Some(2025),
            genre: Some("Jazz".to_owned()),
            codec: "FLAC".to_owned(),
            sample_rate: 96_000,
            bit_depth: 24,
            channels: 2,
            bitrate_kbps: Some(3120),
            duration_ms: 240_000,
            cover_path: None,
            replay_gain_track_db: Some(-4.2),
            replay_gain_album_db: Some(-3.8),
            replay_gain_peak: Some(0.95),
            canonical_album_key: None,
            edition_label: None,
            booklet_path: None,
            iso_area: None,
            iso_track_index: None,
            iso_start_lsn: None,
            iso_end_lsn: None,
            modified_secs: 100,
        },
        NewTrack {
            path: r"D:\Music\HiRes\02.dsf".to_owned(),
            cue_start_frame: None,
            cue_end_frame: None,
            title: "Twilight Pulse".to_owned(),
            artist: "Clara".to_owned(),
            album_artist: "Clara".to_owned(),
            album: "Obsidian Sessions".to_owned(),
            composer: None,
            track_number: Some(2),
            disc_number: Some(1),
            year: Some(2025),
            genre: Some("Jazz".to_owned()),
            codec: "DSF".to_owned(),
            sample_rate: 2_822_400,
            bit_depth: 1,
            channels: 2,
            bitrate_kbps: Some(5644),
            duration_ms: 190_000,
            cover_path: None,
            replay_gain_track_db: None,
            replay_gain_album_db: None,
            replay_gain_peak: None,
            canonical_album_key: None,
            edition_label: None,
            booklet_path: None,
            iso_area: None,
            iso_track_index: None,
            iso_start_lsn: None,
            iso_end_lsn: None,
            modified_secs: 101,
        },
    ])
    .unwrap();

    assert_eq!(db.track_count().unwrap(), 2);
    assert_eq!(db.get_albums().unwrap().len(), 1);
    assert_eq!(db.get_artists().unwrap().len(), 1);
    assert_eq!(db.search_tracks("Twilight").unwrap().len(), 1);

    let tracks = db.get_all_tracks().unwrap();
    let fav = db.toggle_favorite(tracks[0].id).unwrap();
    assert!(fav);
    assert_eq!(db.get_favorite_tracks().unwrap().len(), 1);

    let pl = db.create_playlist("Reference Tracks").unwrap();
    db.add_track_to_playlist(pl.id, tracks[0].id).unwrap();
    assert_eq!(db.get_playlist_tracks(pl.id).unwrap().len(), 1);
}
