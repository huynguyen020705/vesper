//! Local music library indexing, SQLite storage, EBU R128/DR analysis,
//! tag editing, M3U8 playlists, on-demand `.lrc` saving, and file watching.

pub mod analysis_worker;
pub mod auto_dj;
pub mod db;
pub mod lyrics;
pub mod lyrics_fetcher;
pub mod m3u;
pub mod scanner;
pub mod tag_editor;
pub mod watcher;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Unified error type for Vesper's local music library.
#[derive(Debug, Error)]
pub enum LibraryError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("metadata error: {0}")]
    Metadata(String),

    #[error("watcher error: {0}")]
    Watcher(String),

    #[error("network error: {0}")]
    Network(String),

    #[error("analysis cancelled")]
    AnalysisCancelled,
}

/// Complete track metadata record returned to the frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackRecord {
    pub id: i64,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    #[serde(default)]
    pub composer: Option<String>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub year: Option<u32>,
    pub genre: Option<String>,
    pub codec: String,
    pub sample_rate: u32,
    pub bit_depth: u16,
    pub channels: u16,
    pub bitrate_kbps: Option<u32>,
    pub duration_ms: u64,
    pub cover_path: Option<String>,
    pub is_favorite: bool,
    pub cue_start_frame: Option<u64>,
    pub cue_end_frame: Option<u64>,
    pub replay_gain_track_db: Option<f64>,
    pub replay_gain_album_db: Option<f64>,
    pub replay_gain_peak: Option<f64>,
    #[serde(default)]
    pub true_peak_dbtp: Option<f64>,
    #[serde(default)]
    pub dr_score: Option<u8>,
    #[serde(default)]
    pub album_dr_score: Option<u8>,
    #[serde(default)]
    pub canonical_album_key: Option<String>,
    #[serde(default)]
    pub edition_label: Option<String>,
    #[serde(default)]
    pub play_count: u32,
    #[serde(default)]
    pub last_played_at: Option<i64>,
    #[serde(default)]
    pub booklet_path: Option<String>,
    #[serde(default)]
    pub iso_area: Option<String>,
    #[serde(default)]
    pub iso_track_index: Option<u32>,
    #[serde(default)]
    pub iso_start_lsn: Option<u32>,
    #[serde(default)]
    pub iso_end_lsn: Option<u32>,
    #[serde(default)]
    pub exclude_from_auto_dj: bool,
}

/// Aggregated album summary card (with multi-version edition & DR metadata).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumSummary {
    pub album: String,
    pub album_artist: String,
    pub year: Option<u32>,
    pub cover_path: Option<String>,
    pub track_count: u32,
    pub total_duration_ms: u64,
    pub max_sample_rate: u32,
    pub max_bit_depth: u16,
    pub primary_codec: String,
    #[serde(default)]
    pub canonical_album_key: Option<String>,
    #[serde(default)]
    pub edition_label: Option<String>,
    #[serde(default)]
    pub album_dr_score: Option<u8>,
    #[serde(default)]
    pub booklet_path: Option<String>,
    #[serde(default)]
    pub edition_count: u32,
    #[serde(default)]
    pub all_excluded_from_auto_dj: bool,
    #[serde(default)]
    pub excluded_track_count: u32,
}

/// Aggregated artist summary row.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistSummary {
    pub artist: String,
    pub album_count: u32,
    pub track_count: u32,
    pub cover_path: Option<String>,
}

/// User-created playlist metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistSummary {
    pub id: i64,
    pub name: String,
    pub track_count: u32,
}

/// Saved Focus Filter smart playlist definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartPlaylist {
    pub id: i64,
    pub name: String,
    pub rules_json: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Composable audiophile Focus Filter criteria stored as JSON in Smart Playlists.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusFilter {
    #[serde(default)]
    pub codecs: Vec<String>,
    #[serde(default)]
    pub min_bit_depth: Option<u16>,
    #[serde(default)]
    pub max_bit_depth: Option<u16>,
    #[serde(default)]
    pub min_sample_rate: Option<u32>,
    #[serde(default)]
    pub max_sample_rate: Option<u32>,
    #[serde(default)]
    pub min_dr: Option<u8>,
    #[serde(default)]
    pub max_dr: Option<u8>,
    #[serde(default)]
    pub min_year: Option<u32>,
    #[serde(default)]
    pub max_year: Option<u32>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub only_favorites: bool,
    #[serde(default)]
    pub only_hires: bool,
    #[serde(default)]
    pub only_dsd: bool,
    #[serde(default)]
    pub min_play_count: Option<u32>,
}

/// Local playback history entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayHistoryEntry {
    pub id: i64,
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub codec: String,
    pub played_at: i64,
    pub duration_played_ms: u64,
}

/// Aggregated listening duration per codec.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodecListeningStat {
    pub codec: String,
    pub plays: u32,
    pub total_ms: u64,
}

/// 100% local listening statistics summary.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListeningStats {
    pub total_plays: u32,
    pub total_duration_ms: u64,
    pub top_artists: Vec<(String, u32)>,
    pub top_albums: Vec<(String, String, u32)>,
    pub by_codec: Vec<CodecListeningStat>,
}

/// Payload for editing track tags & embedded front cover art via `lofty`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagEditPayload {
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    #[serde(default)]
    pub composer: Option<String>,
    #[serde(default)]
    pub year: Option<u32>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub track_number: Option<u32>,
    #[serde(default)]
    pub disc_number: Option<u32>,
    #[serde(default)]
    pub embedded_lyrics: Option<String>,
    /// Optional path to a new front-cover image file to embed into the audio file.
    #[serde(default)]
    pub cover_image_path: Option<String>,
    #[serde(default)]
    pub remove_cover: bool,
}

/// Payload for batch-editing shared album-level metadata across non-virtual tracks.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumTagEditPayload {
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub composer: Option<String>,
    pub year: Option<u32>,
    pub genre: Option<String>,
    #[serde(default)]
    pub cover_image_path: Option<String>,
    #[serde(default)]
    pub remove_cover: bool,
}

/// Summary returned after batch-editing album tags.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchTagEditResult {
    pub updated: usize,
    pub skipped_virtual: usize,
    pub failed: usize,
}

/// Result of importing a `.m3u` / `.m3u8` playlist file.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct M3uImportResult {
    pub playlist: PlaylistSummary,
    pub matched: usize,
    pub missing: usize,
}

/// Metadata returned for an album digital booklet (`.pdf` file or folder of scanned images).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookletInfo {
    /// `"pdf"` or `"images"`.
    pub kind: String,
    pub path: String,
    pub page_count: usize,
    pub page_names: Vec<String>,
}

/// Result of a manual on-demand lyrics fetch from LRCLIB.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchedLyricsResult {
    pub synced: bool,
    pub lrc_content: String,
    pub saved_path: Option<String>,
    #[serde(default)]
    pub payload: Option<LyricsPayload>,
    #[serde(default)]
    pub warning: Option<String>,
}

/// Result of an opt-in GitHub Releases update check.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    pub notes: String,
    #[serde(default)]
    pub installer_url: Option<String>,
    #[serde(default)]
    pub installer_name: Option<String>,
    #[serde(default)]
    pub checksums_url: Option<String>,
}

/// Node in the filesystem folder browser.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderNode {
    pub path: String,
    pub name: String,
    pub track_count: u32,
    pub children: Vec<FolderNode>,
}

/// Single word timestamp inside an Enhanced LRC line (`<mm:ss.xx>word`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricWord {
    pub time_ms: u64,
    pub text: String,
}

/// Parsed lyric line with optional millisecond timestamp (synced `.lrc`)
/// and optional Enhanced LRC word-by-word timestamps.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    pub time_ms: Option<u64>,
    pub text: String,
    #[serde(default)]
    pub words: Vec<LyricWord>,
}

/// Lyrics payload returned to the Synced Lyrics drawer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricsPayload {
    pub synced: bool,
    pub source: String,
    #[serde(default)]
    pub offset_ms: i64,
    pub lines: Vec<LyricLine>,
}

/// Progress snapshot emitted while scanning music folders.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub scanned: usize,
    pub total: usize,
    pub current_file: String,
}

/// Progress snapshot emitted by the background EBU R128 + DR Meter worker.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisProgress {
    pub analyzed: usize,
    pub total: usize,
    pub current_title: String,
    pub running: bool,
}
