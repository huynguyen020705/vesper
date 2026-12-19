//! Strictly on-demand LRCLIB lyrics fetcher saving `.lrc` sidecars locally.
//!
//! Vesper remains 100% offline by default — this module only performs an HTTP GET when the
//! user explicitly clicks **Fetch .lrc** in Now Playing.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::library::{FetchedLyricsResult, LibraryError};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcLibResponse {
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
}

/// Parses a JSON payload returned by `https://lrclib.net/api/get`.
pub fn parse_lrclib_json(body: &str) -> Result<(bool, String), LibraryError> {
    let parsed: LrcLibResponse = serde_json::from_str(body)
        .map_err(|e| LibraryError::Network(format!("invalid LRCLIB response: {e}")))?;
    if let Some(synced) = parsed.synced_lyrics
        && !synced.trim().is_empty()
    {
        return Ok((true, synced));
    }
    if let Some(plain) = parsed.plain_lyrics
        && !plain.trim().is_empty()
    {
        return Ok((false, plain));
    }
    Err(LibraryError::Network(
        "no lyrics found on LRCLIB for this track".to_owned(),
    ))
}

/// Queries LRCLIB on demand for synced (`.lrc`) or plain lyrics.
pub fn fetch_lyrics_lrclib(
    title: &str,
    artist: &str,
    album: &str,
    duration_secs: u64,
) -> Result<(bool, String), LibraryError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();

    let mut req = agent
        .get("https://lrclib.net/api/get")
        .header("User-Agent", concat!("Vesper/", env!("CARGO_PKG_VERSION")))
        .query("track_name", title)
        .query("artist_name", artist);
    if !album.trim().is_empty() {
        req = req.query("album_name", album);
    }
    if duration_secs > 0 {
        req = req.query("duration", duration_secs.to_string());
    }

    let body = req
        .call()
        .map_err(|e| LibraryError::Network(format!("LRCLIB request failed: {e}")))?
        .body_mut()
        .read_to_string()
        .map_err(|e| LibraryError::Network(format!("failed to read LRCLIB response: {e}")))?;

    parse_lrclib_json(&body)
}

/// Writes lyrics text to `<audio_stem>.lrc` next to the audio file on disk (UTF-8).
pub fn save_lrc_sidecar(audio_path: &Path, lrc_content: &str) -> Result<PathBuf, LibraryError> {
    let lrc_path = audio_path.with_extension("lrc");
    fs::write(&lrc_path, lrc_content)?;
    Ok(lrc_path)
}

/// Fetches lyrics from LRCLIB and saves them as a local `.lrc` sidecar next to `audio_path`.
pub fn fetch_and_save_lrc(
    audio_path: &Path,
    title: &str,
    artist: &str,
    album: &str,
    duration_secs: u64,
    save_local: bool,
) -> Result<FetchedLyricsResult, LibraryError> {
    let (synced, lrc_content) = fetch_lyrics_lrclib(title, artist, album, duration_secs)?;
    let saved_path = if save_local && audio_path.exists() {
        Some(save_lrc_sidecar(audio_path, &lrc_content)?.to_string_lossy().into_owned())
    } else {
        None
    };
    Ok(FetchedLyricsResult {
        synced,
        lrc_content,
        saved_path,
    })
}
