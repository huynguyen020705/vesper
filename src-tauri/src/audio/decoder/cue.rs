//! CUE sheet parser for single-file CD/Hi-Res album images.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::audio::types::{AudioError, TrackRequest};

/// Parsed CUE sheet representing an album and its referenced tracks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CueSheet {
    pub title: Option<String>,
    pub performer: Option<String>,
    pub tracks: Vec<CueTrack>,
}

/// Single virtual track inside a CUE sheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CueTrack {
    pub track_number: u32,
    pub title: Option<String>,
    pub performer: Option<String>,
    pub audio_file: PathBuf,
    /// Pre-gap (`INDEX 00`) timestamp in CD frames (75 frames/sec), if present.
    pub index00_frames: Option<u64>,
    /// Start (`INDEX 01`) timestamp in CD frames (75 frames/sec).
    pub index01_frames: u64,
    /// Exclusive end timestamp in CD frames (`None` = until audio file EOF).
    pub end_frames: Option<u64>,
}

impl CueTrack {
    /// Converts this virtual track entry into a [`TrackRequest`] for the given sample rate.
    pub fn to_track_request(&self, sample_rate: u32) -> TrackRequest {
        let sr = sample_rate as u64;
        let start_frame = Some((self.index01_frames * sr) / 75);
        let end_frame = self.end_frames.map(|f| (f * sr) / 75);
        TrackRequest {
            path: self.audio_file.clone(),
            start_frame,
            end_frame,
            replay_gain_track_db: None,
            replay_gain_album_db: None,
            replay_gain_peak: None,
            iso_area: None,
            iso_track_index: None,
            iso_start_lsn: None,
            iso_end_lsn: None,
        }
    }
}

/// Parses a `.cue` sheet from disk, resolving relative `FILE` paths against its parent folder.
pub fn parse_cue_file(cue_path: &Path) -> Result<CueSheet, AudioError> {
    let bytes = std::fs::read(cue_path)?;
    // Strip UTF-8 BOM if present; fall back to lossy UTF-8 for legacy sheets.
    let text = if let Some(stripped) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(stripped).into_owned()
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let base_dir = cue_path.parent().unwrap_or_else(|| Path::new("."));
    parse_cue_str(&text, base_dir)
}

/// Parses CUE sheet contents relative to `base_dir`.
pub fn parse_cue_str(content: &str, base_dir: &Path) -> Result<CueSheet, AudioError> {
    let mut sheet_title: Option<String> = None;
    let mut sheet_performer: Option<String> = None;
    let mut current_file: Option<PathBuf> = None;
    let mut tracks: Vec<CueTrack> = Vec::new();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("REM ") {
            continue;
        }

        if let Some(rest) = line.strip_prefix("FILE ") {
            let file_name = extract_quoted_or_first(rest)
                .ok_or_else(|| AudioError::Cue(format!("invalid FILE line: {line}")))?;
            let path = Path::new(file_name);
            current_file = Some(if path.is_absolute() {
                path.to_path_buf()
            } else {
                base_dir.join(path)
            });
        } else if let Some(rest) = line.strip_prefix("TRACK ") {
            let num_str = rest
                .split_whitespace()
                .next()
                .ok_or_else(|| AudioError::Cue(format!("invalid TRACK line: {line}")))?;
            let track_number = num_str
                .parse::<u32>()
                .map_err(|_| AudioError::Cue(format!("invalid track number: {num_str}")))?;
            let audio_file = current_file
                .clone()
                .ok_or_else(|| AudioError::Cue("TRACK appeared before FILE".to_owned()))?;
            tracks.push(CueTrack {
                track_number,
                title: None,
                performer: sheet_performer.clone(),
                audio_file,
                index00_frames: None,
                index01_frames: 0,
                end_frames: None,
            });
        } else if let Some(rest) = line.strip_prefix("TITLE ") {
            let val = strip_quotes(rest).to_owned();
            if let Some(last) = tracks.last_mut() {
                last.title = Some(val);
            } else {
                sheet_title = Some(val);
            }
        } else if let Some(rest) = line.strip_prefix("PERFORMER ") {
            let val = strip_quotes(rest).to_owned();
            if let Some(last) = tracks.last_mut() {
                last.performer = Some(val);
            } else {
                sheet_performer = Some(val);
            }
        } else if let Some(rest) = line.strip_prefix("INDEX ") {
            let mut parts = rest.split_whitespace();
            let idx_str = parts.next().unwrap_or_default();
            let ts_str = parts.next().unwrap_or_default();
            let cd_frames = parse_cue_timestamp(ts_str)?;
            if let Some(last) = tracks.last_mut() {
                match idx_str {
                    "00" => last.index00_frames = Some(cd_frames),
                    "01" => last.index01_frames = cd_frames,
                    _ => {}
                }
            }
        }
    }

    if tracks.is_empty() {
        return Err(AudioError::Cue("CUE sheet contains no tracks".to_owned()));
    }

    // Backfill `end_frames` for consecutive tracks sharing the same audio file.
    for i in 0..tracks.len().saturating_sub(1) {
        if tracks[i].audio_file == tracks[i + 1].audio_file {
            tracks[i].end_frames = Some(tracks[i + 1].index01_frames);
        }
    }

    Ok(CueSheet {
        title: sheet_title,
        performer: sheet_performer,
        tracks,
    })
}

/// Parses `MM:SS:FF` (75 CD frames per second) into total CD frames.
fn parse_cue_timestamp(ts: &str) -> Result<u64, AudioError> {
    let mut parts = ts.split(':');
    let mm = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| AudioError::Cue(format!("invalid CUE timestamp: {ts}")))?;
    let ss = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| AudioError::Cue(format!("invalid CUE timestamp: {ts}")))?;
    let ff = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| AudioError::Cue(format!("invalid CUE timestamp: {ts}")))?;
    if ss >= 60 || ff >= 75 {
        return Err(AudioError::Cue(format!("out-of-range CUE timestamp: {ts}")));
    }
    Ok((mm * 60 + ss) * 75 + ff)
}

fn strip_quotes(s: &str) -> &str {
    let trimmed = s.trim();
    trimmed
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .unwrap_or(trimmed)
}

fn extract_quoted_or_first(s: &str) -> Option<&str> {
    let trimmed = s.trim();
    if let Some(after_open) = trimmed.strip_prefix('"') {
        let end = after_open.find('"')?;
        Some(&after_open[..end])
    } else {
        trimmed.split_whitespace().next()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cue_index00_index01_end_frames_and_track_request() {
        let cue = "\
REM GENRE Jazz
PERFORMER \"Bill Evans\"
TITLE \"Sunday at the Village Vanguard\"
FILE \"album.flac\" WAVE
  TRACK 01 AUDIO
    TITLE \"Gloria's Step\"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE \"My Man's Gone Now\"
    PERFORMER \"Bill Evans Trio\"
    INDEX 00 06:08:50
    INDEX 01 06:10:00
";
        let sheet = parse_cue_str(cue, Path::new(r"C:\Music")).expect("valid CUE");
        assert_eq!(sheet.performer.as_deref(), Some("Bill Evans"));
        assert_eq!(sheet.title.as_deref(), Some("Sunday at the Village Vanguard"));
        assert_eq!(sheet.tracks.len(), 2);

        let t1 = &sheet.tracks[0];
        let t2 = &sheet.tracks[1];
        assert_eq!(t1.end_frames, Some((6 * 60 + 10) * 75));
        assert_eq!(t2.index00_frames, Some((6 * 60 + 8) * 75 + 50));
        assert_eq!(t2.end_frames, None);
        assert_eq!(t2.performer.as_deref(), Some("Bill Evans Trio"));

        let req = t1.to_track_request(44_100);
        assert_eq!(req.start_frame, Some(0));
        assert_eq!(req.end_frame, Some(370 * 44_100));
        assert_eq!(req.path, PathBuf::from(r"C:\Music\album.flac"));
    }

    #[test]
    fn parse_cue_file_strips_utf8_bom() {
        let dir = std::env::temp_dir().join(format!("vesper_cue_bom_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let cue_path = dir.join("bom.cue");
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(
            b"FILE \"disc.flac\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"B\xc3\xb6m\"\n    INDEX 01 00:02:00\n",
        );
        std::fs::write(&cue_path, bytes).expect("write bom cue");

        let sheet = parse_cue_file(&cue_path).expect("parse BOM cue");
        assert_eq!(sheet.tracks.len(), 1);
        assert_eq!(sheet.tracks[0].title.as_deref(), Some("Böm"));
        assert_eq!(sheet.tracks[0].index01_frames, 150);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_cue_rejects_invalid_inputs() {
        let base = Path::new(".");
        assert!(parse_cue_str("", base).is_err());
        assert!(parse_cue_str("TRACK 01 AUDIO\nINDEX 01 00:00:00\n", base).is_err());
        assert!(
            parse_cue_str("FILE \"a.flac\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:65:00\n", base).is_err()
        );
        assert!(
            parse_cue_str("FILE \"a.flac\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:75\n", base).is_err()
        );
        assert!(
            parse_cue_str("FILE \"a.flac\" WAVE\nTRACK XX AUDIO\nINDEX 01 00:00:00\n", base).is_err()
        );
    }
}
