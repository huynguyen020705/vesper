//! Built-in tag & embedded cover art editor powered by `lofty 0.26`.
//!
//! Guards virtual tracks (`.cue` sheets and SACD `.iso` images) as read-only so underlying
//! disc images are never corrupted.

use std::fs;
use std::path::Path;

use lofty::config::WriteOptions;
use lofty::file::TaggedFileExt;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::probe::{read_from_path, Probe};
use lofty::tag::{Accessor, ItemKey, Tag, TagExt};

use crate::library::{AlbumTagEditPayload, LibraryError, TagEditPayload, TrackRecord};

/// Reads the raw embedded lyrics tag (`ItemKey::Lyrics`) from `audio_path`, if present.
pub fn read_embedded_lyrics(path: &Path) -> Result<Option<String>, LibraryError> {
    if !path.exists() {
        return Ok(None);
    }
    let tagged = Probe::open(path)
        .and_then(|p| Ok(p.guess_file_type()?))
        .and_then(Probe::read)
        .or_else(|_| read_from_path(path))
        .map_err(|e| LibraryError::Metadata(format!("failed to read tags: {e}")))?;
    Ok(tagged
        .primary_tag()
        .or_else(|| tagged.first_tag())
        .and_then(|tag| tag.get_string(ItemKey::Lyrics).map(ToOwned::to_owned)))
}

/// Reads and caches a cover image once for reuse across batch album-tag writes.
pub fn prepare_cover_asset(
    img_path: &str,
    covers_dir: &Path,
) -> Result<(Vec<u8>, MimeType, String), LibraryError> {
    let img_bytes = fs::read(img_path)?;
    let mime = if img_bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        MimeType::Png
    } else {
        MimeType::Jpeg
    };
    let ext = if mime == MimeType::Png { "png" } else { "jpg" };
    let _ = fs::create_dir_all(covers_dir);
    let hash = fnv1a_64(&img_bytes);
    let cached = covers_dir.join(format!("{hash:016x}.{ext}"));
    if !cached.exists() {
        let _ = fs::write(&cached, &img_bytes);
    }
    Ok((img_bytes, mime, cached.to_string_lossy().into_owned()))
}

/// Writes shared album-level metadata (Album, Album Artist, Composer, Year, Genre, Cover Art)
/// safely to a single non-virtual track while preserving per-track Title, Artist, Track/Disc #, and Lyrics.
pub fn write_album_track_tags(
    track: &TrackRecord,
    payload: &AlbumTagEditPayload,
    prepared_cover: Option<(&[u8], MimeType, &str)>,
) -> Result<Option<Option<String>>, LibraryError> {
    if track.cue_start_frame.is_some() || track.iso_track_index.is_some() {
        return Err(LibraryError::Metadata(
            "Virtual tracks (.cue / SACD .iso) are read-only and cannot be tag-edited".to_owned(),
        ));
    }
    let path = Path::new(&track.path);
    if !path.exists() {
        return Err(LibraryError::Metadata(format!(
            "audio file not found: {}",
            track.path
        )));
    }
    let mut tagged = Probe::open(path)
        .and_then(|p| Ok(p.guess_file_type()?))
        .and_then(Probe::read)
        .or_else(|_| read_from_path(path))
        .map_err(|e| LibraryError::Metadata(format!("failed to read tags: {e}")))?;

    let tag_type = tagged.primary_tag_type();
    let tag: &mut Tag = match tagged.primary_tag_mut() {
        Some(t) => t,
        None => {
            tagged.insert_tag(Tag::new(tag_type));
            tagged
                .primary_tag_mut()
                .ok_or_else(|| LibraryError::Metadata("failed to create tag container".to_owned()))?
        }
    };

    if let Some(ref album) = payload.album {
        let trimmed = album.trim();
        if !trimmed.is_empty() {
            tag.set_album(trimmed.to_owned());
        }
    }
    if let Some(ref aa) = payload.album_artist {
        let trimmed = aa.trim();
        if !trimmed.is_empty() {
            tag.insert_text(ItemKey::AlbumArtist, trimmed.to_owned());
        }
    }
    if let Some(ref c) = payload.composer {
        let trimmed = c.trim();
        if trimmed.is_empty() {
            tag.remove_key(ItemKey::Composer);
        } else {
            tag.insert_text(ItemKey::Composer, trimmed.to_owned());
        }
    }
    if let Some(year) = payload.year {
        tag.insert_text(ItemKey::Year, year.to_string());
    }
    if let Some(ref g) = payload.genre {
        let trimmed = g.trim();
        if trimmed.is_empty() {
            tag.remove_genre();
        } else {
            tag.set_genre(trimmed.to_owned());
        }
    }

    let mut cover_change: Option<Option<String>> = None;
    if payload.remove_cover {
        tag.remove_picture_type(PictureType::CoverFront);
        cover_change = Some(None);
    } else if let Some((bytes, mime, cached_path)) = prepared_cover {
        let pic = Picture::unchecked(bytes.to_vec())
            .pic_type(PictureType::CoverFront)
            .mime_type(mime)
            .build();
        tag.remove_picture_type(PictureType::CoverFront);
        tag.push_picture(pic);
        cover_change = Some(Some(cached_path.to_owned()));
    }

    tag.save_to_path(path, WriteOptions::default())
        .map_err(|e| LibraryError::Metadata(format!("failed to save tags to file: {e}")))?;
    Ok(cover_change)
}

/// Writes updated metadata and optional embedded front cover art safely to `track.path`.
///
/// Returns `Some(Some(new_cover_path))` when cover art was replaced, `Some(None)` when removed,
/// or `None` when cover art was left untouched.
pub fn write_track_tags(
    track: &TrackRecord,
    payload: &TagEditPayload,
    covers_dir: &Path,
) -> Result<Option<Option<String>>, LibraryError> {
    if track.cue_start_frame.is_some() || track.iso_track_index.is_some() {
        return Err(LibraryError::Metadata(
            "Virtual tracks (.cue / SACD .iso) are read-only and cannot be tag-edited".to_owned(),
        ));
    }

    let path = Path::new(&track.path);
    if !path.exists() {
        return Err(LibraryError::Metadata(format!(
            "audio file not found: {}",
            track.path
        )));
    }

    let mut tagged = Probe::open(path)
        .and_then(|p| Ok(p.guess_file_type()?))
        .and_then(Probe::read)
        .or_else(|_| read_from_path(path))
        .map_err(|e| LibraryError::Metadata(format!("failed to read tags: {e}")))?;

    let tag_type = tagged.primary_tag_type();
    let tag: &mut Tag = match tagged.primary_tag_mut() {
        Some(t) => t,
        None => {
            tagged.insert_tag(Tag::new(tag_type));
            tagged
                .primary_tag_mut()
                .ok_or_else(|| LibraryError::Metadata("failed to create tag container".to_owned()))?
        }
    };

    tag.set_title(payload.title.trim().to_owned());
    tag.set_artist(payload.artist.trim().to_owned());
    tag.set_album(payload.album.trim().to_owned());
    tag.insert_text(ItemKey::AlbumArtist, payload.album_artist.trim().to_owned());

    if let Some(ref c) = payload.composer {
        let trimmed = c.trim();
        if trimmed.is_empty() {
            tag.remove_key(ItemKey::Composer);
        } else {
            tag.insert_text(ItemKey::Composer, trimmed.to_owned());
        }
    }
    if let Some(ref g) = payload.genre {
        let trimmed = g.trim();
        if trimmed.is_empty() {
            tag.remove_genre();
        } else {
            tag.set_genre(trimmed.to_owned());
        }
    }
    if let Some(year) = payload.year {
        tag.insert_text(ItemKey::Year, year.to_string());
    }
    if let Some(tn) = payload.track_number {
        tag.set_track(tn);
    }
    if let Some(dn) = payload.disc_number {
        tag.set_disk(dn);
    }
    if let Some(ref lyr) = payload.embedded_lyrics {
        if lyr.trim().is_empty() {
            tag.remove_key(ItemKey::Lyrics);
        } else {
            tag.insert_text(ItemKey::Lyrics, lyr.clone());
        }
    }

    let mut cover_change: Option<Option<String>> = None;
    if payload.remove_cover {
        tag.remove_picture_type(PictureType::CoverFront);
        cover_change = Some(None);
    } else if let Some(ref img_path) = payload.cover_image_path {
        let img_bytes = fs::read(img_path)?;
        let mime = if img_bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
            MimeType::Png
        } else {
            MimeType::Jpeg
        };
        let ext = if mime == MimeType::Png { "png" } else { "jpg" };
        let pic = Picture::unchecked(img_bytes.clone())
            .pic_type(PictureType::CoverFront)
            .mime_type(mime)
            .build();
        tag.remove_picture_type(PictureType::CoverFront);
        tag.push_picture(pic);

        let _ = fs::create_dir_all(covers_dir);
        let hash = fnv1a_64(&img_bytes);
        let cached = covers_dir.join(format!("{hash:016x}.{ext}"));
        if !cached.exists() {
            let _ = fs::write(&cached, &img_bytes);
        }
        cover_change = Some(Some(cached.to_string_lossy().into_owned()));
    }

    tag.save_to_path(path, WriteOptions::default())
        .map_err(|e| LibraryError::Metadata(format!("failed to save tags to file: {e}")))?;

    Ok(cover_change)
}

/// Reads the file's current on-disk modification time in Unix seconds (`0` if unavailable).
pub fn file_modified_secs(path: &Path) -> i64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn fnv1a_64(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}
