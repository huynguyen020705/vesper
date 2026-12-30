//! Sidecar `.lrc` parser (including Enhanced LRC `<mm:ss.xx>` word-by-word timestamps)
//! and embedded lyrics extraction.

use std::fs;
use std::path::Path;

use lofty::file::TaggedFileExt;
use lofty::probe::read_from_path;
use lofty::tag::ItemKey;

use crate::library::{LibraryError, LyricLine, LyricWord, LyricsPayload};

/// Loads synced `.lrc` sidecar lyrics if present next to `audio_path`,
/// otherwise falls back to embedded lyrics tags via `lofty`.
pub fn load_lyrics_for_track(audio_path: &Path) -> LyricsPayload {
    // 1. Check sibling `<stem>.lrc` file.
    let lrc_path = audio_path.with_extension("lrc");
    if lrc_path.is_file()
        && let Ok(text) = fs::read_to_string(&lrc_path)
    {
        let (lines, offset_ms) = parse_lrc_with_offset(&text);
        if !lines.is_empty() {
            let synced = lines.iter().any(|l| l.time_ms.is_some());
            return LyricsPayload {
                synced,
                source: "lrc".to_owned(),
                offset_ms,
                lines,
            };
        }
    }

    // 2. Fallback to embedded lyrics metadata via `lofty`.
    if let Ok(tagged) = read_from_path(audio_path)
        && let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag())
        && let Some(raw) = tag.get_string(ItemKey::Lyrics)
    {
        let (lines, offset_ms) = parse_lrc_with_offset(raw);
        let synced = lines.iter().any(|l| l.time_ms.is_some());
        return LyricsPayload {
            synced,
            source: "embedded".to_owned(),
            offset_ms,
            lines,
        };
    }

    LyricsPayload {
        synced: false,
        source: "none".to_owned(),
        offset_ms: 0,
        lines: Vec::new(),
    }
}

/// Updates or inserts the `[offset:<ms>]` header in a sibling `.lrc` sidecar file atomically,
/// returning the reloaded [`LyricsPayload`] (or `Ok(None)` when no `.lrc` sidecar exists).
pub fn save_lrc_offset(
    audio_path: &Path,
    offset_ms: i64,
) -> Result<Option<LyricsPayload>, LibraryError> {
    let lrc_path = audio_path.with_extension("lrc");
    if !lrc_path.is_file() {
        return Ok(None);
    }
    let clamped = offset_ms.clamp(-60_000, 60_000);
    let raw = fs::read_to_string(&lrc_path)?;
    let had_crlf = raw.contains("\r\n");
    let nl = if had_crlf { "\r\n" } else { "\n" };

    let mut lines: Vec<String> = Vec::new();
    let mut replaced = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        let is_offset_tag = trimmed
            .strip_prefix("[offset:")
            .and_then(|s| s.strip_suffix(']'))
            .is_some();
        if is_offset_tag {
            if !replaced && clamped != 0 {
                lines.push(format!("[offset:{clamped}]"));
                replaced = true;
            }
            continue;
        }
        lines.push(line.to_owned());
    }
    if !replaced && clamped != 0 {
        lines.insert(0, format!("[offset:{clamped}]"));
    }

    let mut out = lines.join(nl);
    if raw.ends_with('\n') && !out.ends_with('\n') {
        out.push_str(nl);
    }
    let tmp = lrc_path.with_extension("lrc.tmp");
    fs::write(&tmp, out)?;
    fs::rename(&tmp, &lrc_path)?;

    Ok(Some(load_lyrics_for_track(audio_path)))
}

/// Parses LRC-formatted text (supporting `[mm:ss.xx]`, Enhanced LRC `<mm:ss.xx>`, or plain text).
pub fn parse_lrc(text: &str) -> Vec<LyricLine> {
    parse_lrc_with_offset(text).0
}

/// Parses LRC-formatted text and also returns the parsed `[offset:+/-ms]` value.
pub fn parse_lrc_with_offset(text: &str) -> (Vec<LyricLine>, i64) {
    let mut out = Vec::new();
    let mut offset_ms: i64 = 0;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }

        // Handle optional `[offset:+/-ms]` metadata tag.
        if let Some(inner) = line.strip_prefix("[offset:").and_then(|s| s.strip_suffix(']')) {
            if let Ok(val) = inner.trim().parse::<i64>() {
                offset_ms = val;
            }
            continue;
        }

        // Collect one or more leading `[mm:ss.xx]` timestamps on the same line.
        let mut rest = line;
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(close) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..close];
            if let Some(ms) = parse_lrc_timestamp(tag) {
                timestamps.push(ms);
                rest = &rest[close + 1..];
            } else {
                // Skip non-timestamp LRC metadata headers like [ar:...], [ti:...], [al:...].
                if timestamps.is_empty() && tag.contains(':') {
                    rest = "";
                }
                break;
            }
        }

        let (plain_text, raw_words) = extract_enhanced_words(rest.trim());
        if timestamps.is_empty() {
            if !plain_text.is_empty() {
                out.push(LyricLine {
                    time_ms: None,
                    text: plain_text,
                    words: Vec::new(),
                });
            }
        } else {
            for ts in timestamps {
                let line_delta = ts as i64 + offset_ms;
                let adjusted = line_delta.max(0) as u64;
                let words = if raw_words.is_empty() {
                    Vec::new()
                } else {
                    raw_words
                        .iter()
                        .map(|w| LyricWord {
                            time_ms: (w.time_ms as i64 + offset_ms).max(0) as u64,
                            text: w.text.clone(),
                        })
                        .collect()
                };
                out.push(LyricLine {
                    time_ms: Some(adjusted),
                    text: plain_text.clone(),
                    words,
                });
            }
        }
    }

    if out.iter().any(|l| l.time_ms.is_some()) {
        out.sort_by_key(|l| l.time_ms.unwrap_or(u64::MAX));
    }
    (out, offset_ms)
}

/// Parses inline Enhanced LRC `<mm:ss.xx>word` spans, returning `(clean_text, words)`.
fn extract_enhanced_words(raw: &str) -> (String, Vec<LyricWord>) {
    if !raw.contains('<') || !raw.contains('>') {
        return (raw.to_owned(), Vec::new());
    }

    let mut words = Vec::<LyricWord>::new();
    let mut clean = String::with_capacity(raw.len());
    let mut cursor = raw;
    let mut pending_ts: Option<u64> = None;

    while let Some(lt) = cursor.find('<') {
        let before = &cursor[..lt];
        if !before.is_empty() {
            clean.push_str(before);
            if let Some(ts) = pending_ts.take() {
                let trimmed = before.trim();
                if !trimmed.is_empty() {
                    words.push(LyricWord {
                        time_ms: ts,
                        text: trimmed.to_owned(),
                    });
                }
            }
        }

        let after_lt = &cursor[lt + 1..];
        let Some(gt) = after_lt.find('>') else {
            clean.push_str(&cursor[lt..]);
            cursor = "";
            break;
        };

        let tag = &after_lt[..gt];
        if let Some(ms) = parse_lrc_timestamp(tag) {
            pending_ts = Some(ms);
        } else {
            clean.push('<');
            clean.push_str(tag);
            clean.push('>');
        }
        cursor = &after_lt[gt + 1..];
    }

    if !cursor.is_empty() {
        clean.push_str(cursor);
        if let Some(ts) = pending_ts.take() {
            let trimmed = cursor.trim();
            if !trimmed.is_empty() {
                words.push(LyricWord {
                    time_ms: ts,
                    text: trimmed.to_owned(),
                });
            }
        }
    }

    (clean.trim().to_owned(), words)
}

fn parse_lrc_timestamp(tag: &str) -> Option<u64> {
    let (mm_str, sec_part) = tag.split_once(':')?;
    let mm = mm_str.trim().parse::<u64>().ok()?;
    let (ss_str, frac_str) = match sec_part.split_once('.') {
        Some(pair) => pair,
        None => (sec_part, "0"),
    };
    let ss = ss_str.trim().parse::<u64>().ok()?;
    if ss >= 60 {
        return None;
    }
    let frac = frac_str.trim();
    let ms = match frac.len() {
        0 => 0,
        1 => frac.parse::<u64>().ok()? * 100,
        2 => frac.parse::<u64>().ok()? * 10,
        _ => frac[..3].parse::<u64>().ok()?,
    };
    Some((mm * 60 + ss) * 1000 + ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_lrc_offset_roundtrip_insert_update_and_clear() {
        let dir = std::env::temp_dir().join(format!(
            "vesper_lrc_off_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        let audio = dir.join("song.flac");
        let lrc = dir.join("song.lrc");
        fs::write(&lrc, "[00:05.00]Hello\n[00:10.00]World\n").expect("write lrc");

        let p1 = save_lrc_offset(&audio, 500)
            .expect("save +500")
            .expect("sidecar present");
        assert_eq!(p1.offset_ms, 500);
        assert_eq!(p1.lines[0].time_ms, Some(5_500));

        let p2 = save_lrc_offset(&audio, -250)
            .expect("save -250")
            .expect("sidecar present");
        assert_eq!(p2.offset_ms, -250);
        assert_eq!(p2.lines[0].time_ms, Some(4_750));

        let p3 = save_lrc_offset(&audio, 0)
            .expect("clear offset")
            .expect("sidecar present");
        assert_eq!(p3.offset_ms, 0);
        assert_eq!(p3.lines[0].time_ms, Some(5_000));
        assert!(!fs::read_to_string(&lrc).expect("read").contains("[offset:"));

        assert!(save_lrc_offset(&dir.join("missing.flac"), 250)
            .expect("missing sidecar ok")
            .is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
