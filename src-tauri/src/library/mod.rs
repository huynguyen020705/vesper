//! Local music library indexing, SQLite storage, file watching, and lyrics parsing.

pub mod db;
pub mod lyrics;
pub mod scanner;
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
}

/// Aggregated album summary card.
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
