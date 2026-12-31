//! SQLite music library index (`rusqlite`, WAL mode) with versioned atomic migrations
//! (`v0/v1 → v2 → v3`) and automatic pre-migration backups.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

use crate::library::{
    AlbumSummary, AlbumTagEditPayload, ArtistSummary, CodecListeningStat, FocusFilter, FolderNode,
    LibraryError, ListeningStats, PlayHistoryEntry, PlaylistSummary, SmartPlaylist, TagEditPayload,
    TrackRecord,
};

/// Current SQLite library schema version (`v5` adds `exclude_from_auto_dj`).
pub const LIBRARY_SCHEMA_VERSION: i64 = 5;

/// Thread-safe SQLite database wrapper for Vesper's library index.
pub struct LibraryDb {
    conn: Mutex<Connection>,
}

impl LibraryDb {
    /// Opens or creates the SQLite library database at `path` (or `:memory:` in tests),
    /// running atomic backward-compatible migrations with automatic pre-migration backups.
    pub fn open(path: &Path) -> Result<Self, LibraryError> {
        let is_file = path.as_os_str() != ":memory:";
        if is_file
            && let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let mut conn = Connection::open(path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = OFF;
            ",
        )?;

        let current_ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let has_tracks_table: bool = conn.query_row(
            "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type='table' AND name='tracks'",
            [],
            |r| r.get(0),
        )?;

        if !has_tracks_table {
            conn.execute_batch(FRESH_V5_SCHEMA_SQL)?;
        } else if current_ver < LIBRARY_SCHEMA_VERSION {
            if is_file && path.exists() {
                let bak = path.with_extension(format!("sqlite.bak-v{current_ver}"));
                let _ = std::fs::copy(path, bak);
            }

            if current_ver < 2 {
                let tx = conn.transaction()?;
                tx.execute_batch(MIGRATE_TO_V2_SQL)?;
                tx.commit()?;
            }

            if current_ver < 3 {
                let tx = conn.transaction()?;
                tx.execute_batch(MIGRATE_V2_TO_V3_SQL)?;
                tx.commit()?;
            }

            if current_ver < 4 {
                let tx = conn.transaction()?;
                tx.execute_batch(
                    "ALTER TABLE tracks ADD COLUMN album_norm TEXT NOT NULL DEFAULT '';",
                )?;
                let rows: Vec<(i64, String)> = {
                    let mut stmt = tx.prepare("SELECT id, album FROM tracks")?;
                    let mapped = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                    let mut list = Vec::new();
                    for item in mapped {
                        list.push(item?);
                    }
                    list
                };
                {
                    let mut upd = tx.prepare("UPDATE tracks SET album_norm = ?2 WHERE id = ?1")?;
                    for (id, album) in rows {
                        upd.execute(params![id, normalize_album_key(&album)])?;
                    }
                }
                tx.execute_batch(
                    "CREATE INDEX IF NOT EXISTS idx_tracks_album_norm ON tracks(album_norm);
                     PRAGMA user_version = 4;",
                )?;
                tx.commit()?;
            }

            if current_ver < 5 {
                let tx = conn.transaction()?;
                tx.execute_batch(
                    "ALTER TABLE tracks ADD COLUMN exclude_from_auto_dj INTEGER NOT NULL DEFAULT 0;
                     CREATE INDEX IF NOT EXISTS idx_tracks_exclude_auto_dj ON tracks(exclude_from_auto_dj);
                     PRAGMA user_version = 5;",
                )?;
                tx.commit()?;
            }
        }

        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn add_watched_folder(&self, path: &str) -> Result<(), LibraryError> {
        self.conn.lock().execute(
            "INSERT OR IGNORE INTO watched_folders (path) VALUES (?1)",
            params![path],
        )?;
        Ok(())
    }

    pub fn remove_watched_folder(&self, path: &str) -> Result<(), LibraryError> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM watched_folders WHERE path = ?1", params![path])?;
        let norm = path
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_lowercase();
        let pattern = format!("{}/%", escape_like_pattern(&norm));
        conn.execute(
            "DELETE FROM tracks
             WHERE LOWER(REPLACE(path, '\\', '/')) = ?1
                OR LOWER(REPLACE(path, '\\', '/')) LIKE ?2 ESCAPE '\\'",
            params![norm, pattern],
        )?;
        Ok(())
    }

    pub fn get_watched_folders(&self) -> Result<Vec<String>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT path FROM watched_folders ORDER BY path")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        collect_rows(rows)
    }

    /// Upserts a batch of scanned tracks in a single transaction while preserving user flags
    /// (`is_favorite`, `play_count`, `last_played_at`, and previously computed DR/R128 metrics).
    pub fn upsert_tracks(&self, tracks: &[NewTrack]) -> Result<usize, LibraryError> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO tracks (
                    path, cue_start_frame, cue_end_frame,
                    iso_area, iso_track_index, iso_start_lsn, iso_end_lsn,
                    title, artist, album_artist, album, album_norm, composer,
                    track_number, disc_number, year, genre, codec, sample_rate, bit_depth,
                    channels, bitrate_kbps, duration_ms, cover_path, replay_gain_track_db,
                    replay_gain_album_db, replay_gain_peak, canonical_album_key, edition_label,
                    booklet_path, modified_secs
                ) VALUES (
                    ?1, ?2, ?3,
                    ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11, ?12, ?13,
                    ?14, ?15, ?16, ?17, ?18, ?19, ?20,
                    ?21, ?22, ?23, ?24, ?25,
                    ?26, ?27, ?28, ?29,
                    ?30, ?31
                )
                ON CONFLICT(path, COALESCE(cue_start_frame, -1), COALESCE(iso_area, ''), COALESCE(iso_track_index, -1))
                DO UPDATE SET
                    cue_end_frame = excluded.cue_end_frame,
                    iso_start_lsn = excluded.iso_start_lsn,
                    iso_end_lsn = excluded.iso_end_lsn,
                    title = excluded.title,
                    artist = excluded.artist,
                    album_artist = excluded.album_artist,
                    album = excluded.album,
                    album_norm = excluded.album_norm,
                    composer = COALESCE(excluded.composer, tracks.composer),
                    track_number = excluded.track_number,
                    disc_number = excluded.disc_number,
                    year = excluded.year,
                    genre = excluded.genre,
                    codec = excluded.codec,
                    sample_rate = excluded.sample_rate,
                    bit_depth = excluded.bit_depth,
                    channels = excluded.channels,
                    bitrate_kbps = excluded.bitrate_kbps,
                    duration_ms = excluded.duration_ms,
                    cover_path = COALESCE(excluded.cover_path, tracks.cover_path),
                    replay_gain_track_db = COALESCE(excluded.replay_gain_track_db, tracks.replay_gain_track_db),
                    replay_gain_album_db = COALESCE(excluded.replay_gain_album_db, tracks.replay_gain_album_db),
                    replay_gain_peak = COALESCE(excluded.replay_gain_peak, tracks.replay_gain_peak),
                    canonical_album_key = COALESCE(excluded.canonical_album_key, tracks.canonical_album_key),
                    edition_label = COALESCE(excluded.edition_label, tracks.edition_label),
                    booklet_path = excluded.booklet_path,
                    modified_secs = excluded.modified_secs",
            )?;

            for t in tracks {
                stmt.execute(params![
                    t.path,
                    t.cue_start_frame.map(|v| v as i64),
                    t.cue_end_frame.map(|v| v as i64),
                    t.iso_area,
                    t.iso_track_index.map(|v| v as i64),
                    t.iso_start_lsn.map(|v| v as i64),
                    t.iso_end_lsn.map(|v| v as i64),
                    t.title,
                    t.artist,
                    t.album_artist,
                    t.album,
                    normalize_album_key(&t.album),
                    t.composer,
                    t.track_number,
                    t.disc_number,
                    t.year,
                    t.genre,
                    t.codec,
                    t.sample_rate,
                    t.bit_depth,
                    t.channels,
                    t.bitrate_kbps,
                    t.duration_ms as i64,
                    t.cover_path,
                    t.replay_gain_track_db,
                    t.replay_gain_album_db,
                    t.replay_gain_peak,
                    t.canonical_album_key,
                    t.edition_label,
                    t.booklet_path,
                    t.modified_secs,
                ])?;
            }
        }
        tx.commit()?;
        Ok(tracks.len())
    }

    /// Returns a `path -> modified_secs` map for standalone (non-CUE, non-ISO) tracks
    /// so incremental scans can skip unchanged audio files completely.
    pub fn get_standalone_modified_map(&self) -> Result<HashMap<String, i64>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT path, modified_secs FROM tracks
             WHERE cue_start_frame IS NULL AND iso_track_index IS NULL",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut map = HashMap::new();
        for r in rows {
            let (p, m) = r?;
            map.insert(p, m);
        }
        Ok(map)
    }

    /// Returns a `path -> max(modified_secs)` map for CUE virtual tracks.
    pub fn get_cue_modified_map(&self) -> Result<HashMap<String, i64>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT path, MAX(modified_secs) FROM tracks
             WHERE cue_start_frame IS NOT NULL
             GROUP BY path",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut map = HashMap::new();
        for r in rows {
            let (p, m) = r?;
            map.insert(p, m);
        }
        Ok(map)
    }

    /// Returns a `path -> max(modified_secs)` map for SACD ISO virtual tracks.
    pub fn get_iso_modified_map(&self) -> Result<HashMap<String, i64>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT path, MAX(modified_secs) FROM tracks
             WHERE iso_track_index IS NOT NULL
             GROUP BY path",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut map = HashMap::new();
        for r in rows {
            let (p, m) = r?;
            map.insert(p, m);
        }
        Ok(map)
    }

    /// Returns a `path -> booklet_path` map for all indexed tracks so incremental scans can
    /// detect newly added or removed album booklets without reopening audio files.
    pub fn get_booklet_map(&self) -> Result<HashMap<String, Option<String>>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT DISTINCT path, booklet_path FROM tracks")?;
        let rows =
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
        let mut map = HashMap::new();
        for r in rows {
            let (p, b) = r?;
            map.insert(p, b);
        }
        Ok(map)
    }

    /// Updates `booklet_path` for a batch of file paths in a single SQLite transaction.
    pub fn batch_update_booklet_paths(
        &self,
        updates: &[(String, Option<String>)],
    ) -> Result<usize, LibraryError> {
        if updates.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut changed = 0usize;
        {
            let mut stmt =
                tx.prepare("UPDATE tracks SET booklet_path = ?2 WHERE path = ?1")?;
            for (path, booklet) in updates {
                changed += stmt.execute(params![path, booklet])?;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Returns a `path -> cover_path` map for all indexed tracks so incremental scans can
    /// sync newly added or updated folder cover art without Force Rescan.
    pub fn get_cover_map(&self) -> Result<HashMap<String, Option<String>>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT DISTINCT path, cover_path FROM tracks")?;
        let rows =
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
        let mut map = HashMap::new();
        for r in rows {
            let (p, c) = r?;
            map.insert(p, c);
        }
        Ok(map)
    }

    /// Updates `cover_path` for a batch of file paths in a single SQLite transaction.
    pub fn batch_update_cover_paths(
        &self,
        updates: &[(String, Option<String>)],
    ) -> Result<usize, LibraryError> {
        if updates.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut changed = 0usize;
        {
            let mut stmt = tx.prepare("UPDATE tracks SET cover_path = ?2 WHERE path = ?1")?;
            for (path, cover) in updates {
                changed += stmt.execute(params![path, cover])?;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Returns all distinct non-empty `booklet_path` values referenced by the library.
    pub fn get_distinct_booklet_paths(&self) -> Result<Vec<String>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT booklet_path FROM tracks
             WHERE booklet_path IS NOT NULL AND booklet_path != ''",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        collect_rows(rows)
    }

    /// Deletes stale CUE virtual tracks for `path` before re-inserting an updated `.cue` sheet.
    pub fn delete_cue_tracks_for_path(&self, path: &str) -> Result<usize, LibraryError> {
        let conn = self.conn.lock();
        Ok(conn.execute(
            "DELETE FROM tracks WHERE path = ?1 AND cue_start_frame IS NOT NULL",
            params![path],
        )?)
    }

    /// Removes indexed tracks whose backing files no longer exist on **online** watched folders.
    ///
    /// Performs all filesystem checks outside the DB mutex and refuses to delete tracks living
    /// under temporarily offline watched roots (e.g. unplugged USB HDD or disconnected NAS),
    /// preserving favorites, playlists, play history, and DR/R128 metrics.
    pub fn prune_missing_files(&self) -> Result<usize, LibraryError> {
        let (watched_folders, paths): (Vec<String>, Vec<String>) = {
            let conn = self.conn.lock();
            let mut wf_stmt = conn.prepare("SELECT path FROM watched_folders")?;
            let folders: Vec<String> = wf_stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .filter_map(Result::ok)
                .collect();
            drop(wf_stmt);
            let mut stmt = conn.prepare("SELECT DISTINCT path FROM tracks")?;
            let list: Vec<String> = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .filter_map(Result::ok)
                .collect();
            (folders, list)
        };

        // Check filesystem completely outside the SQLite mutex.
        let mut online_roots = Vec::<String>::new();
        let mut offline_roots = Vec::<String>::new();
        for folder in &watched_folders {
            let norm = normalize_dir_key(folder);
            if norm.is_empty() {
                continue;
            }
            if Path::new(folder).exists() {
                online_roots.push(norm);
            } else {
                offline_roots.push(norm);
            }
        }

        let is_under_root = |path_norm: &str, root_norm: &str| -> bool {
            path_norm == root_norm
                || path_norm
                    .strip_prefix(root_norm)
                    .is_some_and(|rest| rest.starts_with('\\'))
        };

        let mut to_delete = Vec::<String>::new();
        for p in paths {
            let p_norm = normalize_dir_key(&p);
            // If the track resides under an offline watched folder (and no more-specific online
            // folder matches it), protect it from cascading deletion.
            let longest_offline = offline_roots
                .iter()
                .filter(|r| is_under_root(&p_norm, r))
                .map(|r| r.len())
                .max();
            let longest_online = online_roots
                .iter()
                .filter(|r| is_under_root(&p_norm, r))
                .map(|r| r.len())
                .max();
            if let Some(off_len) = longest_offline
                && longest_online.is_none_or(|on_len| off_len >= on_len)
            {
                continue;
            }

            let path = Path::new(&p);
            if !path.exists() || !crate::library::scanner::is_indexable_audio_path(path) {
                to_delete.push(p);
            }
        }

        if to_delete.is_empty() {
            return Ok(0);
        }

        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut removed = 0usize;
        {
            let mut del = tx.prepare("DELETE FROM tracks WHERE path = ?1")?;
            for p in &to_delete {
                removed += del.execute(params![p])?;
            }
        }
        tx.commit()?;
        Ok(removed)
    }

    /// Removes any indexed rows whose file extension is no longer treated as audio (e.g. `.mp4`
    /// animated album covers indexed before `.mp4` was excluded).
    pub fn prune_non_audio_tracks(&self) -> Result<usize, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT DISTINCT path FROM tracks")?;
        let paths: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .filter_map(Result::ok)
            .collect();
        drop(stmt);

        let mut removed = 0usize;
        for p in paths {
            if !crate::library::scanner::is_indexable_audio_path(Path::new(&p)) {
                removed += conn.execute("DELETE FROM tracks WHERE path = ?1", params![p])?;
            }
        }
        Ok(removed)
    }

    /// Migrates any existing `cover_path` entries pointing outside `covers_dir` into the
    /// restricted `$APPCACHE/covers` cache so `assetProtocol.scope` stays least-privilege.
    pub fn migrate_external_covers_to_cache(
        &self,
        covers_dir: &Path,
    ) -> Result<usize, LibraryError> {
        let _ = fs::create_dir_all(covers_dir);
        let cache_prefix = covers_dir.to_string_lossy().to_ascii_lowercase();
        let distinct_covers: Vec<String> = {
            let conn = self.conn.lock();
            let mut stmt = conn.prepare(
                "SELECT DISTINCT cover_path FROM tracks WHERE cover_path IS NOT NULL AND cover_path != ''",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            rows.filter_map(Result::ok).collect()
        };

        let mut migrated = 0usize;
        let conn = self.conn.lock();
        for old_path in distinct_covers {
            if old_path.to_ascii_lowercase().starts_with(&cache_prefix) {
                continue;
            }
            if let Some(cached) =
                crate::library::scanner::cache_cover_file(Path::new(&old_path), covers_dir)
            {
                migrated += conn.execute(
                    "UPDATE tracks SET cover_path = ?1 WHERE cover_path = ?2",
                    params![cached, old_path],
                )?;
            }
        }
        Ok(migrated)
    }

    pub fn get_track_by_id(&self, id: i64) -> Result<Option<TrackRecord>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&format!("{TRACK_SELECT} WHERE id = ?1"))?;
        Ok(stmt.query_row(params![id], map_track_row).optional()?)
    }

    /// Fetches all indexed rows matching an exact filesystem `path` (e.g. `.cue` or SACD `.iso`
    /// images containing multiple virtual tracks).
    pub fn get_tracks_by_path(&self, path: &str) -> Result<Vec<TrackRecord>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&format!(
            "{TRACK_SELECT} WHERE path = ?1 ORDER BY cue_start_frame, iso_track_index"
        ))?;
        let rows = stmt.query_map(params![path], map_track_row)?;
        collect_rows(rows)
    }

    /// Batch-fetches tracks by ID in chunks of 500, preserving the exact order and duplicates
    /// of `ids` while skipping non-positive or missing IDs (eliminating N+1 queries).
    pub fn get_tracks_by_ids(&self, ids: &[i64]) -> Result<Vec<TrackRecord>, LibraryError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut unique = Vec::<i64>::with_capacity(ids.len());
        let mut seen = HashSet::<i64>::with_capacity(ids.len());
        for &id in ids {
            if id > 0 && seen.insert(id) {
                unique.push(id);
            }
        }
        if unique.is_empty() {
            return Ok(Vec::new());
        }

        let mut by_id = HashMap::<i64, TrackRecord>::with_capacity(unique.len());
        let conn = self.conn.lock();
        for chunk in unique.chunks(500) {
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!("{TRACK_SELECT} WHERE id IN ({placeholders})");
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(chunk.iter()), map_track_row)?;
            for row in rows {
                let rec = row?;
                by_id.insert(rec.id, rec);
            }
        }
        drop(conn);

        let mut ordered = Vec::with_capacity(ids.len());
        for &id in ids {
            if let Some(rec) = by_id.get(&id) {
                ordered.push(rec.clone());
            }
        }
        Ok(ordered)
    }

    /// Deletes cached image files directly inside `covers_dir` that are no longer referenced by
    /// any row in `tracks`, skipping subdirectories and files younger than 60 seconds (to protect
    /// active cover previews in `TagEditorDrawer`).
    pub fn prune_orphan_covers(&self, covers_dir: &Path) -> Result<usize, LibraryError> {
        self.prune_orphan_covers_with_min_age(covers_dir, 60)
    }

    /// Variant of [`Self::prune_orphan_covers`] with explicit minimum file age (seconds).
    pub fn prune_orphan_covers_with_min_age(
        &self,
        covers_dir: &Path,
        min_age_secs: u64,
    ) -> Result<usize, LibraryError> {
        if !covers_dir.is_dir() {
            return Ok(0);
        }
        let referenced: HashSet<String> = {
            let conn = self.conn.lock();
            let mut stmt = conn.prepare(
                "SELECT DISTINCT cover_path FROM tracks WHERE cover_path IS NOT NULL AND cover_path != ''",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            let mut set = HashSet::new();
            for p in rows.filter_map(Result::ok) {
                set.insert(p.replace('/', "\\").to_lowercase());
                if let Some(name) = Path::new(&p).file_name().and_then(|n| n.to_str()) {
                    set.insert(name.to_lowercase());
                }
            }
            set
        };

        let now = SystemTime::now();
        let mut removed = 0usize;
        for entry in fs::read_dir(covers_dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let full_key = path.to_string_lossy().replace('/', "\\").to_lowercase();
            let name_key = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_lowercase)
                .unwrap_or_default();
            if referenced.contains(&full_key) || referenced.contains(&name_key) {
                continue;
            }
            if min_age_secs > 0
                && let Ok(meta) = entry.metadata()
                && let Ok(modified) = meta.modified()
                && let Ok(age) = now.duration_since(modified)
                && age.as_secs() < min_age_secs
            {
                continue;
            }
            if fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub fn get_all_tracks(&self) -> Result<Vec<TrackRecord>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&format!(
            "{TRACK_SELECT} ORDER BY album_artist COLLATE NOCASE, album COLLATE NOCASE, disc_number, track_number, title COLLATE NOCASE"
        ))?;
        let rows = stmt.query_map([], map_track_row)?;
        collect_rows(rows)
    }

    pub fn get_favorite_tracks(&self) -> Result<Vec<TrackRecord>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&format!(
            "{TRACK_SELECT} WHERE is_favorite = 1 ORDER BY artist COLLATE NOCASE, title COLLATE NOCASE"
        ))?;
        let rows = stmt.query_map([], map_track_row)?;
        collect_rows(rows)
    }

    pub fn get_album_tracks(
        &self,
        album: &str,
        album_artist: &str,
    ) -> Result<Vec<TrackRecord>, LibraryError> {
        let watched_roots = self.normalized_watched_roots()?;
        let norm_target_album = normalize_album_key(album);
        let norm_target_artist = album_artist.trim().to_lowercase();

        let all_matching: Vec<TrackRecord> = {
            let conn = self.conn.lock();
            let mut stmt = conn.prepare(&format!("{TRACK_SELECT} WHERE album_norm = ?1"))?;
            let rows = stmt.query_map(params![norm_target_album], map_track_row)?;
            collect_rows(rows)?
        };

        if all_matching.is_empty() {
            return Ok(Vec::new());
        }

        let light_rows: Vec<AlbumGroupRow> = all_matching
            .iter()
            .map(|t| AlbumGroupRow {
                path: t.path.clone(),
                album: t.album.clone(),
                album_artist: t.album_artist.clone(),
                year: t.year,
                cover_path: t.cover_path.clone(),
                duration_ms: t.duration_ms,
                sample_rate: t.sample_rate,
                bit_depth: t.bit_depth,
                codec: t.codec.clone(),
                canonical_album_key: t.canonical_album_key.clone(),
                edition_label: t.edition_label.clone(),
                album_dr_score: t.album_dr_score,
                booklet_path: t.booklet_path.clone(),
                exclude_from_auto_dj: t.exclude_from_auto_dj,
            })
            .collect();

        let components = group_album_components(&light_rows, &watched_roots);
        let chosen = components
            .iter()
            .find(|comp| {
                let display = resolve_display_album_artist(&light_rows, comp);
                display.trim().to_lowercase() == norm_target_artist
            })
            .or_else(|| {
                components.iter().find(|comp| {
                    comp.iter()
                        .any(|&idx| all_matching[idx].album_artist.trim().to_lowercase() == norm_target_artist)
                })
            });

        let Some(comp_indices) = chosen else {
            return Ok(Vec::new());
        };

        let mut tracks: Vec<TrackRecord> = comp_indices
            .iter()
            .map(|&idx| all_matching[idx].clone())
            .collect();
        tracks.sort_by(|a, b| {
            a.disc_number
                .filter(|&d| d > 0)
                .unwrap_or(1)
                .cmp(&b.disc_number.filter(|&d| d > 0).unwrap_or(1))
                .then_with(|| {
                    a.track_number
                        .unwrap_or(u32::MAX)
                        .cmp(&b.track_number.unwrap_or(u32::MAX))
                })
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        });
        Ok(tracks)
    }

    pub fn get_albums(&self) -> Result<Vec<AlbumSummary>, LibraryError> {
        let watched_roots = self.normalized_watched_roots()?;
        let rows: Vec<AlbumGroupRow> = {
            let conn = self.conn.lock();
            let mut stmt = conn.prepare(
                "SELECT
                    path, album, album_artist, year, cover_path, duration_ms,
                    sample_rate, bit_depth, codec, canonical_album_key,
                    edition_label, album_dr_score, booklet_path, exclude_from_auto_dj
                 FROM tracks",
            )?;
            let mapped = stmt.query_map([], |r| {
                Ok(AlbumGroupRow {
                    path: r.get(0)?,
                    album: r.get(1)?,
                    album_artist: r.get(2)?,
                    year: r.get(3)?,
                    cover_path: r.get(4)?,
                    duration_ms: r.get::<_, i64>(5)? as u64,
                    sample_rate: r.get::<_, i64>(6)? as u32,
                    bit_depth: r.get::<_, i64>(7)? as u16,
                    codec: r.get(8)?,
                    canonical_album_key: r.get(9)?,
                    edition_label: r.get(10)?,
                    album_dr_score: r.get::<_, Option<i64>>(11)?.map(|v| v as u8),
                    booklet_path: r.get(12)?,
                    exclude_from_auto_dj: r.get::<_, i64>(13).unwrap_or(0) == 1,
                })
            })?;
            collect_rows(mapped)?
        };

        let components = group_album_components(&rows, &watched_roots);
        let mut albums: Vec<AlbumSummary> = components
            .iter()
            .map(|comp| summarize_album_component(&rows, comp))
            .collect();

        albums.sort_by(|a, b| {
            a.album_artist
                .to_lowercase()
                .cmp(&b.album_artist.to_lowercase())
                .then_with(|| a.year.cmp(&b.year))
                .then_with(|| a.album.to_lowercase().cmp(&b.album.to_lowercase()))
        });

        let mut key_counts: BTreeMap<String, u32> = BTreeMap::new();
        for a in &albums {
            if let Some(ref k) = a.canonical_album_key {
                *key_counts.entry(k.clone()).or_insert(0) += 1;
            }
        }
        for a in &mut albums {
            if let Some(ref k) = a.canonical_album_key {
                a.edition_count = *key_counts.get(k).unwrap_or(&1);
            }
        }
        Ok(albums)
    }

    /// Returns all editions sharing the same `canonical_album_key` for multi-version switching.
    pub fn get_album_editions(&self, canonical_key: &str) -> Result<Vec<AlbumSummary>, LibraryError> {
        let mut out: Vec<AlbumSummary> = self
            .get_albums()?
            .into_iter()
            .filter(|a| a.canonical_album_key.as_deref() == Some(canonical_key))
            .collect();
        out.sort_by(|a, b| {
            Reverse(a.max_sample_rate)
                .cmp(&Reverse(b.max_sample_rate))
                .then_with(|| a.album.to_lowercase().cmp(&b.album.to_lowercase()))
        });
        let cnt = out.len() as u32;
        for a in &mut out {
            a.edition_count = cnt;
        }
        Ok(out)
    }

    fn normalized_watched_roots(&self) -> Result<Vec<String>, LibraryError> {
        let raw = self.get_watched_folders()?;
        Ok(raw
            .into_iter()
            .map(|p| normalize_dir_key(&p))
            .filter(|s| !s.is_empty())
            .collect())
    }

    pub fn get_artists(&self) -> Result<Vec<ArtistSummary>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT album_artist, album_norm, cover_path FROM tracks")?;
        let raw_rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?;

        struct ArtistBucket {
            names: BTreeMap<String, usize>,
            albums: BTreeSet<String>,
            track_count: u32,
            cover_path: Option<String>,
        }

        let mut buckets: BTreeMap<String, ArtistBucket> = BTreeMap::new();
        for item in raw_rows {
            let (album_artist, album_norm, cover_path) = item?;
            let trimmed = album_artist.trim();
            let primary_opt = extract_artist_tokens(trimmed).into_iter().next();
            let (key, display) = match primary_opt {
                Some((k, orig)) => (k, orig),
                None => {
                    let fallback = if trimmed.is_empty() {
                        "Unknown Artist"
                    } else {
                        trimmed
                    };
                    (fallback.to_lowercase(), fallback.to_owned())
                }
            };
            let entry = buckets.entry(key).or_insert_with(|| ArtistBucket {
                names: BTreeMap::new(),
                albums: BTreeSet::new(),
                track_count: 0,
                cover_path: None,
            });
            *entry.names.entry(display).or_insert(0) += 1;
            entry.albums.insert(album_norm);
            entry.track_count += 1;
            if entry.cover_path.is_none() && cover_path.is_some() {
                entry.cover_path = cover_path;
            }
        }

        let mut out: Vec<ArtistSummary> = buckets
            .into_values()
            .map(|b| {
                let artist = b
                    .names
                    .into_iter()
                    .max_by(|(na, ca), (nb, cb)| ca.cmp(cb).then_with(|| nb.cmp(na)))
                    .map(|(n, _)| n)
                    .unwrap_or_else(|| "Unknown Artist".to_owned());
                ArtistSummary {
                    artist,
                    album_count: b.albums.len() as u32,
                    track_count: b.track_count,
                    cover_path: b.cover_path,
                }
            })
            .collect();
        out.sort_by_key(|a| a.artist.to_lowercase());
        Ok(out)
    }

    pub fn search_tracks(&self, query: &str) -> Result<Vec<TrackRecord>, LibraryError> {
        let q = format!("%{}%", query.trim());
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&format!(
            "{TRACK_SELECT} WHERE title LIKE ?1 COLLATE NOCASE
                OR artist LIKE ?1 COLLATE NOCASE
                OR album LIKE ?1 COLLATE NOCASE
                OR path LIKE ?1 COLLATE NOCASE
             ORDER BY artist COLLATE NOCASE, album COLLATE NOCASE, track_number
             LIMIT 200"
        ))?;
        let rows = stmt.query_map(params![q], map_track_row)?;
        collect_rows(rows)
    }

    /// Queries tracks matching a composable audiophile [`FocusFilter`].
    pub fn query_tracks_focus(&self, filter: &FocusFilter) -> Result<Vec<TrackRecord>, LibraryError> {
        let mut sql = format!("{TRACK_SELECT} WHERE 1=1");
        let mut binds: Vec<Value> = Vec::new();

        if !filter.codecs.is_empty() {
            let placeholders = filter
                .codecs
                .iter()
                .map(|_| "?")
                .collect::<Vec<_>>()
                .join(", ");
            sql.push_str(&format!(" AND UPPER(codec) IN ({placeholders})"));
            for c in &filter.codecs {
                binds.push(Value::Text(c.to_ascii_uppercase()));
            }
        }
        if let Some(v) = filter.min_bit_depth {
            sql.push_str(" AND bit_depth >= ?");
            binds.push(Value::Integer(v as i64));
        }
        if let Some(v) = filter.max_bit_depth {
            sql.push_str(" AND bit_depth <= ?");
            binds.push(Value::Integer(v as i64));
        }
        if let Some(v) = filter.min_sample_rate {
            sql.push_str(" AND sample_rate >= ?");
            binds.push(Value::Integer(v as i64));
        }
        if let Some(v) = filter.max_sample_rate {
            sql.push_str(" AND sample_rate <= ?");
            binds.push(Value::Integer(v as i64));
        }
        if let Some(v) = filter.min_dr {
            sql.push_str(" AND dr_score >= ?");
            binds.push(Value::Integer(v as i64));
        }
        if let Some(v) = filter.max_dr {
            sql.push_str(" AND dr_score <= ?");
            binds.push(Value::Integer(v as i64));
        }
        if let Some(v) = filter.min_year {
            sql.push_str(" AND year >= ?");
            binds.push(Value::Integer(v as i64));
        }
        if let Some(v) = filter.max_year {
            sql.push_str(" AND year <= ?");
            binds.push(Value::Integer(v as i64));
        }
        if !filter.genres.is_empty() {
            let placeholders = filter
                .genres
                .iter()
                .map(|_| "?")
                .collect::<Vec<_>>()
                .join(", ");
            sql.push_str(&format!(" AND LOWER(genre) IN ({placeholders})"));
            for g in &filter.genres {
                binds.push(Value::Text(g.to_ascii_lowercase()));
            }
        }
        if filter.only_favorites {
            sql.push_str(" AND is_favorite = 1");
        }
        if filter.only_hires {
            sql.push_str(" AND (bit_depth >= 24 OR sample_rate > 48000)");
        }
        if filter.only_dsd {
            sql.push_str(" AND UPPER(codec) IN ('DSF', 'DFF', 'SACD')");
        }
        if let Some(v) = filter.min_play_count {
            sql.push_str(" AND play_count >= ?");
            binds.push(Value::Integer(v as i64));
        }

        sql.push_str(" ORDER BY album_artist COLLATE NOCASE, album COLLATE NOCASE, disc_number, track_number, title COLLATE NOCASE");

        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(binds), map_track_row)?;
        collect_rows(rows)
    }

    pub fn get_tracks_in_folder(&self, folder: &str) -> Result<Vec<TrackRecord>, LibraryError> {
        let norm_folder = folder
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_lowercase();
        let pattern = format!("{}/%", escape_like_pattern(&norm_folder));
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&format!(
            "{TRACK_SELECT} WHERE LOWER(REPLACE(path, '\\', '/')) LIKE ?1 ESCAPE '\\' ORDER BY path, cue_start_frame"
        ))?;
        let rows = stmt.query_map(params![pattern], map_track_row)?;
        collect_rows(rows)
    }

    pub fn get_folder_tree(&self) -> Result<Vec<FolderNode>, LibraryError> {
        let roots = self.get_watched_folders()?;
        let paths: Vec<String> = {
            let conn = self.conn.lock();
            let mut stmt = conn.prepare("SELECT path FROM tracks")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            collect_rows(rows)?
        };
        let mut folder_counts: BTreeMap<String, u32> = BTreeMap::new();

        for p in &paths {
            if let Some(parent) = Path::new(p).parent() {
                let dir = parent.to_string_lossy().into_owned();
                *folder_counts.entry(dir).or_insert(0) += 1;
            }
        }

        let mut tree = Vec::new();
        for root in roots {
            let root_parts: Vec<String> = Path::new(&root)
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
                .collect();
            let root_name = Path::new(&root)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.clone());
            let mut children = Vec::new();
            let mut total = 0u32;

            for (dir, &count) in &folder_counts {
                let dir_components: Vec<std::path::Component<'_>> = Path::new(dir).components().collect();
                if dir_components.len() < root_parts.len() {
                    continue;
                }
                let matches_prefix = dir_components
                    .iter()
                    .take(root_parts.len())
                    .zip(root_parts.iter())
                    .all(|(dc, rp)| dc.as_os_str().to_string_lossy().to_lowercase() == *rp);
                if !matches_prefix {
                    continue;
                }
                total += count;
                if dir_components.len() > root_parts.len() {
                    let rel = dir_components[root_parts.len()..]
                        .iter()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("\\");
                    children.push(FolderNode {
                        path: dir.clone(),
                        name: rel,
                        track_count: count,
                        children: Vec::new(),
                    });
                }
            }

            tree.push(FolderNode {
                path: root,
                name: root_name,
                track_count: total,
                children,
            });
        }

        Ok(tree)
    }

    pub fn toggle_favorite(&self, track_id: i64) -> Result<bool, LibraryError> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE tracks SET is_favorite = CASE WHEN is_favorite = 1 THEN 0 ELSE 1 END WHERE id = ?1",
            params![track_id],
        )?;
        let fav: i64 = conn.query_row(
            "SELECT is_favorite FROM tracks WHERE id = ?1",
            params![track_id],
            |r| r.get(0),
        )?;
        Ok(fav == 1)
    }

    /// Marks a single track as excluded from (or included back into) Local Auto-DJ.
    pub fn set_track_exclude_from_auto_dj(
        &self,
        track_id: i64,
        excluded: bool,
    ) -> Result<TrackRecord, LibraryError> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE tracks SET exclude_from_auto_dj = ?2 WHERE id = ?1",
            params![track_id, if excluded { 1_i64 } else { 0_i64 }],
        )?;
        let mut stmt = conn.prepare(&format!("{TRACK_SELECT} WHERE id = ?1"))?;
        stmt.query_row(params![track_id], map_track_row)
            .map_err(LibraryError::from)
    }

    /// Marks every track in the unified album component (`album_norm` + Union-Find grouping)
    /// as excluded from (or included back into) Local Auto-DJ.
    pub fn set_album_exclude_from_auto_dj(
        &self,
        album: &str,
        album_artist: &str,
        excluded: bool,
    ) -> Result<Vec<i64>, LibraryError> {
        let tracks = self.get_album_tracks(album, album_artist)?;
        if tracks.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<i64> = tracks.iter().map(|t| t.id).collect();
        let val = if excluded { 1_i64 } else { 0_i64 };
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        {
            let mut stmt =
                tx.prepare("UPDATE tracks SET exclude_from_auto_dj = ?2 WHERE id = ?1")?;
            for &id in &ids {
                stmt.execute(params![id, val])?;
            }
        }
        tx.commit()?;
        Ok(ids)
    }

    /// Returns all tracks currently excluded from Local Auto-DJ.
    pub fn get_excluded_auto_dj_tracks(&self) -> Result<Vec<TrackRecord>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&format!(
            "{TRACK_SELECT} WHERE exclude_from_auto_dj = 1 ORDER BY album_artist COLLATE NOCASE, album COLLATE NOCASE, disc_number, track_number, title COLLATE NOCASE"
        ))?;
        let rows = stmt.query_map([], map_track_row)?;
        collect_rows(rows)
    }

    /// Returns tracks lacking EBU R128 / DR analysis (or all tracks when `force` is true).
    pub fn get_unanalyzed_tracks(&self, force: bool) -> Result<Vec<TrackRecord>, LibraryError> {
        let conn = self.conn.lock();
        let sql = if force {
            format!("{TRACK_SELECT} ORDER BY id")
        } else {
            format!("{TRACK_SELECT} WHERE analyzed_at IS NULL OR dr_score IS NULL ORDER BY id")
        };
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], map_track_row)?;
        collect_rows(rows)
    }

    /// Persists computed ReplayGain 2.0, True Peak (dBTP), and TT DR score for a single track.
    pub fn update_track_analysis(
        &self,
        track_id: i64,
        rg_track_db: f64,
        true_peak_dbtp: f64,
        dr_score: u8,
    ) -> Result<(), LibraryError> {
        let now = unix_now_secs();
        let peak_linear = 10.0_f64.powf(true_peak_dbtp / 20.0);
        self.conn.lock().execute(
            "UPDATE tracks SET
                replay_gain_track_db = ?2,
                replay_gain_peak = ?3,
                true_peak_dbtp = ?4,
                dr_score = ?5,
                analyzed_at = ?6
             WHERE id = ?1",
            params![track_id, rg_track_db, peak_linear, true_peak_dbtp, dr_score as i64, now],
        )?;
        Ok(())
    }

    /// Updates averaged album ReplayGain and integer `DR` across all tracks in the unified
    /// album component (matching `album_norm` + Union-Find featured-artist grouping).
    pub fn update_album_analysis(
        &self,
        album: &str,
        album_artist: &str,
    ) -> Result<(), LibraryError> {
        let tracks = self.get_album_tracks(album, album_artist)?;
        if tracks.is_empty() {
            return Ok(());
        }
        let analyzed: Vec<&TrackRecord> = tracks.iter().filter(|t| t.dr_score.is_some()).collect();
        if analyzed.is_empty() {
            return Ok(());
        }
        let avg_dr = analyzed
            .iter()
            .filter_map(|t| t.dr_score.map(|d| d as f64))
            .sum::<f64>()
            / analyzed.len() as f64;
        let dr_int = avg_dr.round().clamp(1.0, 30.0) as i64;
        let mut weighted_power = 0.0_f64;
        let mut total_weight = 0.0_f64;
        for t in &analyzed {
            if let Some(rg_db) = t.replay_gain_track_db
                && rg_db.is_finite()
            {
                let w = t.duration_ms.max(1) as f64;
                weighted_power += w * 10.0_f64.powf(-rg_db / 10.0);
                total_weight += w;
            }
        }
        let avg_rg = if total_weight > 0.0 && weighted_power > 0.0 {
            Some(-10.0 * (weighted_power / total_weight).log10())
        } else {
            None
        };

        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "UPDATE tracks SET replay_gain_album_db = ?2, album_dr_score = ?3 WHERE id = ?1",
        )?;
        for t in &tracks {
            stmt.execute(params![t.id, avg_rg, dr_int])?;
        }
        Ok(())
    }

    /// Updates metadata fields (and on-disk `modified_secs`) in SQLite immediately after `lofty`
    /// writes to disk so `LibraryWatcher` skips redundant re-indexing.
    pub fn update_track_metadata(
        &self,
        track_id: i64,
        payload: &TagEditPayload,
        new_cover_path: Option<Option<String>>,
        canonical_album_key: &str,
        modified_secs: i64,
    ) -> Result<(), LibraryError> {
        let album_norm = normalize_album_key(&payload.album);
        let conn = self.conn.lock();
        match new_cover_path {
            Some(cover_opt) => {
                conn.execute(
                    "UPDATE tracks SET
                        title = ?2, artist = ?3, album_artist = ?4, album = ?5,
                        album_norm = ?6, composer = ?7, year = ?8, genre = ?9,
                        track_number = ?10, disc_number = ?11, cover_path = ?12,
                        canonical_album_key = ?13, modified_secs = ?14
                     WHERE id = ?1",
                    params![
                        track_id,
                        payload.title,
                        payload.artist,
                        payload.album_artist,
                        payload.album,
                        album_norm,
                        payload.composer,
                        payload.year,
                        payload.genre,
                        payload.track_number,
                        payload.disc_number,
                        cover_opt,
                        canonical_album_key,
                        modified_secs,
                    ],
                )?;
            }
            None => {
                conn.execute(
                    "UPDATE tracks SET
                        title = ?2, artist = ?3, album_artist = ?4, album = ?5,
                        album_norm = ?6, composer = ?7, year = ?8, genre = ?9,
                        track_number = ?10, disc_number = ?11, canonical_album_key = ?12,
                        modified_secs = ?13
                     WHERE id = ?1",
                    params![
                        track_id,
                        payload.title,
                        payload.artist,
                        payload.album_artist,
                        payload.album,
                        album_norm,
                        payload.composer,
                        payload.year,
                        payload.genre,
                        payload.track_number,
                        payload.disc_number,
                        canonical_album_key,
                        modified_secs,
                    ],
                )?;
            }
        }
        Ok(())
    }

    /// Updates only shared album-level fields (and on-disk `modified_secs`) after a batch write.
    #[allow(clippy::too_many_arguments)]
    pub fn update_track_album_fields(
        &self,
        track_id: i64,
        album: &str,
        album_artist: &str,
        payload: &AlbumTagEditPayload,
        new_cover_path: Option<Option<String>>,
        canonical_album_key: &str,
        modified_secs: i64,
    ) -> Result<(), LibraryError> {
        let album_norm = normalize_album_key(album);
        let conn = self.conn.lock();
        if let Some(ref cover_opt) = new_cover_path {
            conn.execute(
                "UPDATE tracks SET
                    album = ?2, album_norm = ?3, album_artist = ?4,
                    canonical_album_key = ?5, cover_path = ?6, modified_secs = ?7
                 WHERE id = ?1",
                params![
                    track_id,
                    album,
                    album_norm,
                    album_artist,
                    canonical_album_key,
                    cover_opt,
                    modified_secs,
                ],
            )?;
        } else {
            conn.execute(
                "UPDATE tracks SET
                    album = ?2, album_norm = ?3, album_artist = ?4,
                    canonical_album_key = ?5, modified_secs = ?6
                 WHERE id = ?1",
                params![
                    track_id,
                    album,
                    album_norm,
                    album_artist,
                    canonical_album_key,
                    modified_secs,
                ],
            )?;
        }
        if let Some(ref composer) = payload.composer {
            let trimmed = composer.trim();
            let val = (!trimmed.is_empty()).then_some(trimmed);
            conn.execute(
                "UPDATE tracks SET composer = ?2 WHERE id = ?1",
                params![track_id, val],
            )?;
        }
        if let Some(year) = payload.year {
            conn.execute(
                "UPDATE tracks SET year = ?2 WHERE id = ?1",
                params![track_id, year],
            )?;
        }
        if let Some(ref genre) = payload.genre {
            let trimmed = genre.trim();
            let val = (!trimmed.is_empty()).then_some(trimmed);
            conn.execute(
                "UPDATE tracks SET genre = ?2 WHERE id = ?1",
                params![track_id, val],
            )?;
        }
        Ok(())
    }

    // --- Playlists & Smart Playlists ---

    pub fn get_playlists(&self) -> Result<Vec<PlaylistSummary>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT p.id, p.name, COUNT(pt.track_id)
             FROM playlists p
             LEFT JOIN playlist_tracks pt ON pt.playlist_id = p.id
             GROUP BY p.id
             ORDER BY p.name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(PlaylistSummary {
                id: r.get(0)?,
                name: r.get(1)?,
                track_count: r.get::<_, i64>(2)? as u32,
            })
        })?;
        collect_rows(rows)
    }

    pub fn create_playlist(&self, name: &str) -> Result<PlaylistSummary, LibraryError> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR IGNORE INTO playlists (name) VALUES (?1)",
            params![name.trim()],
        )?;
        let id: i64 = conn.query_row(
            "SELECT id FROM playlists WHERE name = ?1",
            params![name.trim()],
            |r| r.get(0),
        )?;
        Ok(PlaylistSummary {
            id,
            name: name.trim().to_owned(),
            track_count: 0,
        })
    }

    pub fn delete_playlist(&self, playlist_id: i64) -> Result<(), LibraryError> {
        self.conn
            .lock()
            .execute("DELETE FROM playlists WHERE id = ?1", params![playlist_id])?;
        Ok(())
    }

    pub fn add_track_to_playlist(
        &self,
        playlist_id: i64,
        track_id: i64,
    ) -> Result<(), LibraryError> {
        let conn = self.conn.lock();
        let next_pos: i64 = conn.query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_tracks WHERE playlist_id = ?1",
            params![playlist_id],
            |r| r.get(0),
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO playlist_tracks (playlist_id, track_id, position) VALUES (?1, ?2, ?3)",
            params![playlist_id, track_id, next_pos],
        )?;
        Ok(())
    }

    pub fn remove_track_from_playlist(
        &self,
        playlist_id: i64,
        track_id: i64,
    ) -> Result<(), LibraryError> {
        self.conn.lock().execute(
            "DELETE FROM playlist_tracks WHERE playlist_id = ?1 AND track_id = ?2",
            params![playlist_id, track_id],
        )?;
        Ok(())
    }

    pub fn get_playlist_tracks(&self, playlist_id: i64) -> Result<Vec<TrackRecord>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&format!(
            "{TRACK_SELECT_T}
             FROM tracks t
             INNER JOIN playlist_tracks pt ON pt.track_id = t.id
             WHERE pt.playlist_id = ?1
             ORDER BY pt.position"
        ))?;
        let rows = stmt.query_map(params![playlist_id], map_track_row)?;
        collect_rows(rows)
    }

    pub fn get_smart_playlists(&self) -> Result<Vec<SmartPlaylist>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT id, name, rules_json, created_at, updated_at
             FROM smart_playlists
             ORDER BY name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SmartPlaylist {
                id: r.get(0)?,
                name: r.get(1)?,
                rules_json: r.get(2)?,
                created_at: r.get(3)?,
                updated_at: r.get(4)?,
            })
        })?;
        collect_rows(rows)
    }

    pub fn create_smart_playlist(
        &self,
        name: &str,
        filter: &FocusFilter,
    ) -> Result<SmartPlaylist, LibraryError> {
        let now = unix_now_secs();
        let rules_json = serde_json::to_string(filter)
            .map_err(|e| LibraryError::Metadata(format!("failed to serialize filter: {e}")))?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO smart_playlists (name, rules_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?3)
             ON CONFLICT(name) DO UPDATE SET rules_json = excluded.rules_json, updated_at = excluded.updated_at",
            params![name.trim(), rules_json, now],
        )?;
        let row = conn.query_row(
            "SELECT id, name, rules_json, created_at, updated_at FROM smart_playlists WHERE name = ?1",
            params![name.trim()],
            |r| {
                Ok(SmartPlaylist {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    rules_json: r.get(2)?,
                    created_at: r.get(3)?,
                    updated_at: r.get(4)?,
                })
            },
        )?;
        Ok(row)
    }

    pub fn delete_smart_playlist(&self, id: i64) -> Result<(), LibraryError> {
        self.conn
            .lock()
            .execute("DELETE FROM smart_playlists WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn get_smart_playlist_tracks(&self, id: i64) -> Result<Vec<TrackRecord>, LibraryError> {
        let rules_json: String = self.conn.lock().query_row(
            "SELECT rules_json FROM smart_playlists WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?;
        let filter: FocusFilter = serde_json::from_str(&rules_json)
            .map_err(|e| LibraryError::Metadata(format!("invalid smart playlist rules: {e}")))?;
        self.query_tracks_focus(&filter)
    }

    // --- Local Play History & Listening Stats ---

    pub fn record_play_history(
        &self,
        track_id: i64,
        duration_played_ms: u64,
    ) -> Result<(), LibraryError> {
        if track_id <= 0 {
            return Ok(());
        }
        let now = unix_now_secs();
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO play_history (track_id, played_at, duration_played_ms) VALUES (?1, ?2, ?3)",
            params![track_id, now, duration_played_ms as i64],
        )?;
        conn.execute(
            "UPDATE tracks SET play_count = play_count + 1, last_played_at = ?2 WHERE id = ?1",
            params![track_id, now],
        )?;
        Ok(())
    }

    pub fn get_play_history(&self, limit: u32) -> Result<Vec<PlayHistoryEntry>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT ph.id, ph.track_id, t.title, t.artist, t.album, t.codec, ph.played_at, ph.duration_played_ms
             FROM play_history ph
             INNER JOIN tracks t ON t.id = ph.track_id
             ORDER BY ph.played_at DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.clamp(1, 500) as i64], |r| {
            Ok(PlayHistoryEntry {
                id: r.get(0)?,
                track_id: r.get(1)?,
                title: r.get(2)?,
                artist: r.get(3)?,
                album: r.get(4)?,
                codec: r.get(5)?,
                played_at: r.get(6)?,
                duration_played_ms: r.get::<_, i64>(7)? as u64,
            })
        })?;
        collect_rows(rows)
    }

    pub fn get_listening_stats(&self) -> Result<ListeningStats, LibraryError> {
        let conn = self.conn.lock();
        let (total_plays, total_duration_ms): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(duration_played_ms), 0) FROM play_history",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;

        let mut stmt_art = conn.prepare(
            "SELECT t.artist, COUNT(*) AS cnt
             FROM play_history ph
             INNER JOIN tracks t ON t.id = ph.track_id
             GROUP BY t.artist
             ORDER BY cnt DESC
             LIMIT 10",
        )?;
        let top_artists = collect_rows(stmt_art.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u32))
        })?)?;

        let mut stmt_alb = conn.prepare(
            "SELECT t.album, t.album_artist, COUNT(*) AS cnt
             FROM play_history ph
             INNER JOIN tracks t ON t.id = ph.track_id
             GROUP BY t.album_artist, t.album
             ORDER BY cnt DESC
             LIMIT 10",
        )?;
        let top_albums = collect_rows(stmt_alb.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? as u32,
            ))
        })?)?;

        let mut stmt_codec = conn.prepare(
            "SELECT UPPER(t.codec), COUNT(*), COALESCE(SUM(ph.duration_played_ms), 0)
             FROM play_history ph
             INNER JOIN tracks t ON t.id = ph.track_id
             GROUP BY UPPER(t.codec)
             ORDER BY COUNT(*) DESC",
        )?;
        let by_codec = collect_rows(stmt_codec.query_map([], |r| {
            Ok(CodecListeningStat {
                codec: r.get(0)?,
                plays: r.get::<_, i64>(1)? as u32,
                total_ms: r.get::<_, i64>(2)? as u64,
            })
        })?)?;

        Ok(ListeningStats {
            total_plays: total_plays as u32,
            total_duration_ms: total_duration_ms as u64,
            top_artists,
            top_albums,
            by_codec,
        })
    }

    pub fn track_count(&self) -> Result<u64, LibraryError> {
        let count: i64 = self
            .conn
            .lock()
            .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))?;
        Ok(count as u64)
    }
}

/// Insert payload produced by [`crate::library::scanner`].
#[derive(Debug, Clone)]
pub struct NewTrack {
    pub path: String,
    pub cue_start_frame: Option<u64>,
    pub cue_end_frame: Option<u64>,
    pub iso_area: Option<String>,
    pub iso_track_index: Option<u32>,
    pub iso_start_lsn: Option<u32>,
    pub iso_end_lsn: Option<u32>,
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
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
    pub replay_gain_track_db: Option<f64>,
    pub replay_gain_album_db: Option<f64>,
    pub replay_gain_peak: Option<f64>,
    pub canonical_album_key: Option<String>,
    pub edition_label: Option<String>,
    pub booklet_path: Option<String>,
    pub modified_secs: i64,
}

const TRACK_SELECT: &str = "SELECT
    id, path, title, artist, album_artist, album, composer,
    track_number, disc_number, year, genre, codec,
    sample_rate, bit_depth, channels, bitrate_kbps,
    duration_ms, cover_path, is_favorite,
    cue_start_frame, cue_end_frame,
    replay_gain_track_db, replay_gain_album_db, replay_gain_peak,
    true_peak_dbtp, dr_score, album_dr_score,
    canonical_album_key, edition_label, play_count, last_played_at, booklet_path,
    iso_area, iso_track_index, iso_start_lsn, iso_end_lsn, exclude_from_auto_dj
 FROM tracks";

const TRACK_SELECT_T: &str = "SELECT
    t.id, t.path, t.title, t.artist, t.album_artist, t.album, t.composer,
    t.track_number, t.disc_number, t.year, t.genre, t.codec,
    t.sample_rate, t.bit_depth, t.channels, t.bitrate_kbps,
    t.duration_ms, t.cover_path, t.is_favorite,
    t.cue_start_frame, t.cue_end_frame,
    t.replay_gain_track_db, t.replay_gain_album_db, t.replay_gain_peak,
    t.true_peak_dbtp, t.dr_score, t.album_dr_score,
    t.canonical_album_key, t.edition_label, t.play_count, t.last_played_at, t.booklet_path,
    t.iso_area, t.iso_track_index, t.iso_start_lsn, t.iso_end_lsn, t.exclude_from_auto_dj";

fn map_track_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<TrackRecord> {
    Ok(TrackRecord {
        id: r.get(0)?,
        path: r.get(1)?,
        title: r.get(2)?,
        artist: r.get(3)?,
        album_artist: r.get(4)?,
        album: r.get(5)?,
        composer: r.get(6)?,
        track_number: r.get(7)?,
        disc_number: r.get(8)?,
        year: r.get(9)?,
        genre: r.get(10)?,
        codec: r.get(11)?,
        sample_rate: r.get::<_, i64>(12)? as u32,
        bit_depth: r.get::<_, i64>(13)? as u16,
        channels: r.get::<_, i64>(14)? as u16,
        bitrate_kbps: r.get::<_, Option<i64>>(15)?.map(|v| v as u32),
        duration_ms: r.get::<_, i64>(16)? as u64,
        cover_path: r.get(17)?,
        is_favorite: r.get::<_, i64>(18)? == 1,
        cue_start_frame: r.get::<_, Option<i64>>(19)?.map(|v| v as u64),
        cue_end_frame: r.get::<_, Option<i64>>(20)?.map(|v| v as u64),
        replay_gain_track_db: r.get(21)?,
        replay_gain_album_db: r.get(22)?,
        replay_gain_peak: r.get(23)?,
        true_peak_dbtp: r.get(24)?,
        dr_score: r.get::<_, Option<i64>>(25)?.map(|v| v as u8),
        album_dr_score: r.get::<_, Option<i64>>(26)?.map(|v| v as u8),
        canonical_album_key: r.get(27)?,
        edition_label: r.get(28)?,
        play_count: r.get::<_, i64>(29).unwrap_or(0) as u32,
        last_played_at: r.get(30)?,
        booklet_path: r.get(31)?,
        iso_area: r.get(32)?,
        iso_track_index: r.get::<_, Option<i64>>(33)?.map(|v| v as u32),
        iso_start_lsn: r.get::<_, Option<i64>>(34)?.map(|v| v as u32),
        iso_end_lsn: r.get::<_, Option<i64>>(35)?.map(|v| v as u32),
        exclude_from_auto_dj: r.get::<_, i64>(36).unwrap_or(0) == 1,
    })
}

fn collect_rows<T>(
    rows: rusqlite::MappedRows<'_, impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>>,
) -> Result<Vec<T>, LibraryError> {
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

const FRESH_V5_SCHEMA_SQL: &str = "
    CREATE TABLE IF NOT EXISTS watched_folders (
        path TEXT PRIMARY KEY
    );

    CREATE TABLE IF NOT EXISTS tracks (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        path TEXT NOT NULL,
        cue_start_frame INTEGER,
        cue_end_frame INTEGER,
        iso_area TEXT,
        iso_track_index INTEGER,
        iso_start_lsn INTEGER,
        iso_end_lsn INTEGER,
        title TEXT NOT NULL,
        artist TEXT NOT NULL,
        album_artist TEXT NOT NULL,
        album TEXT NOT NULL,
        album_norm TEXT NOT NULL DEFAULT '',
        composer TEXT,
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
        true_peak_dbtp REAL,
        dr_score INTEGER,
        album_dr_score INTEGER,
        analyzed_at INTEGER,
        canonical_album_key TEXT,
        edition_label TEXT,
        play_count INTEGER NOT NULL DEFAULT 0,
        last_played_at INTEGER,
        booklet_path TEXT,
        exclude_from_auto_dj INTEGER NOT NULL DEFAULT 0,
        modified_secs INTEGER NOT NULL DEFAULT 0
    );

    CREATE UNIQUE INDEX IF NOT EXISTS idx_tracks_unique_key
        ON tracks(path, COALESCE(cue_start_frame, -1), COALESCE(iso_area, ''), COALESCE(iso_track_index, -1));
    CREATE INDEX IF NOT EXISTS idx_tracks_album ON tracks(album_artist, album);
    CREATE INDEX IF NOT EXISTS idx_tracks_album_norm ON tracks(album_norm);
    CREATE INDEX IF NOT EXISTS idx_tracks_artist ON tracks(artist);
    CREATE INDEX IF NOT EXISTS idx_tracks_favorite ON tracks(is_favorite);
    CREATE INDEX IF NOT EXISTS idx_tracks_canonical_album ON tracks(canonical_album_key);
    CREATE INDEX IF NOT EXISTS idx_tracks_dr ON tracks(dr_score);
    CREATE INDEX IF NOT EXISTS idx_tracks_play_count ON tracks(play_count);
    CREATE INDEX IF NOT EXISTS idx_tracks_exclude_auto_dj ON tracks(exclude_from_auto_dj);

    CREATE TABLE IF NOT EXISTS playlists (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL UNIQUE
    );

    CREATE TABLE IF NOT EXISTS playlist_tracks (
        playlist_id INTEGER NOT NULL,
        track_id INTEGER NOT NULL,
        position INTEGER NOT NULL,
        PRIMARY KEY (playlist_id, track_id),
        FOREIGN KEY (playlist_id) REFERENCES playlists(id) ON DELETE CASCADE,
        FOREIGN KEY (track_id) REFERENCES tracks(id) ON DELETE CASCADE
    );

    CREATE TABLE IF NOT EXISTS play_history (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        track_id INTEGER NOT NULL,
        played_at INTEGER NOT NULL,
        duration_played_ms INTEGER NOT NULL,
        FOREIGN KEY (track_id) REFERENCES tracks(id) ON DELETE CASCADE
    );
    CREATE INDEX IF NOT EXISTS idx_play_history_played_at ON play_history(played_at DESC);

    CREATE TABLE IF NOT EXISTS smart_playlists (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL UNIQUE,
        rules_json TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );

    PRAGMA user_version = 5;
";

const MIGRATE_TO_V2_SQL: &str = "
    CREATE TABLE tracks_v2 (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        path TEXT NOT NULL,
        cue_start_frame INTEGER,
        cue_end_frame INTEGER,
        iso_area TEXT,
        iso_track_index INTEGER,
        iso_start_lsn INTEGER,
        iso_end_lsn INTEGER,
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
        modified_secs INTEGER NOT NULL DEFAULT 0
    );

    INSERT INTO tracks_v2 (
        id, path, cue_start_frame, cue_end_frame,
        title, artist, album_artist, album,
        track_number, disc_number, year, genre,
        codec, sample_rate, bit_depth, channels,
        bitrate_kbps, duration_ms, cover_path, is_favorite,
        replay_gain_track_db, replay_gain_album_db, replay_gain_peak,
        modified_secs
    )
    SELECT
        id, path, cue_start_frame, cue_end_frame,
        title, artist, album_artist, album,
        track_number, disc_number, year, genre,
        codec, sample_rate, bit_depth, channels,
        bitrate_kbps, duration_ms, cover_path, is_favorite,
        replay_gain_track_db, replay_gain_album_db, replay_gain_peak,
        modified_secs
    FROM tracks;

    DROP TABLE tracks;
    ALTER TABLE tracks_v2 RENAME TO tracks;

    CREATE UNIQUE INDEX IF NOT EXISTS idx_tracks_unique_key
        ON tracks(path, COALESCE(cue_start_frame, -1), COALESCE(iso_area, ''), COALESCE(iso_track_index, -1));
    CREATE INDEX IF NOT EXISTS idx_tracks_album ON tracks(album_artist, album);
    CREATE INDEX IF NOT EXISTS idx_tracks_artist ON tracks(artist);
    CREATE INDEX IF NOT EXISTS idx_tracks_favorite ON tracks(is_favorite);

    PRAGMA user_version = 2;
";

const MIGRATE_V2_TO_V3_SQL: &str = "
    ALTER TABLE tracks ADD COLUMN composer TEXT;
    ALTER TABLE tracks ADD COLUMN true_peak_dbtp REAL;
    ALTER TABLE tracks ADD COLUMN dr_score INTEGER;
    ALTER TABLE tracks ADD COLUMN album_dr_score INTEGER;
    ALTER TABLE tracks ADD COLUMN analyzed_at INTEGER;
    ALTER TABLE tracks ADD COLUMN canonical_album_key TEXT;
    ALTER TABLE tracks ADD COLUMN edition_label TEXT;
    ALTER TABLE tracks ADD COLUMN play_count INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE tracks ADD COLUMN last_played_at INTEGER;
    ALTER TABLE tracks ADD COLUMN booklet_path TEXT;

    CREATE INDEX IF NOT EXISTS idx_tracks_canonical_album ON tracks(canonical_album_key);
    CREATE INDEX IF NOT EXISTS idx_tracks_dr ON tracks(dr_score);
    CREATE INDEX IF NOT EXISTS idx_tracks_play_count ON tracks(play_count);

    CREATE TABLE IF NOT EXISTS play_history (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        track_id INTEGER NOT NULL,
        played_at INTEGER NOT NULL,
        duration_played_ms INTEGER NOT NULL,
        FOREIGN KEY (track_id) REFERENCES tracks(id) ON DELETE CASCADE
    );
    CREATE INDEX IF NOT EXISTS idx_play_history_played_at ON play_history(played_at DESC);

    CREATE TABLE IF NOT EXISTS smart_playlists (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL UNIQUE,
        rules_json TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );

    PRAGMA user_version = 3;
";

struct AlbumGroupRow {
    path: String,
    album: String,
    album_artist: String,
    year: Option<u32>,
    cover_path: Option<String>,
    duration_ms: u64,
    sample_rate: u32,
    bit_depth: u16,
    codec: String,
    canonical_album_key: Option<String>,
    edition_label: Option<String>,
    album_dr_score: Option<u8>,
    booklet_path: Option<String>,
    exclude_from_auto_dj: bool,
}

struct DisjointSet {
    parent: Vec<usize>,
    rank: Vec<u8>,
}

impl DisjointSet {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
            rank: vec![0; n],
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return;
        }
        if self.rank[ra] < self.rank[rb] {
            self.parent[ra] = rb;
        } else if self.rank[ra] > self.rank[rb] {
            self.parent[rb] = ra;
        } else {
            self.parent[rb] = ra;
            self.rank[ra] += 1;
        }
    }
}

fn normalize_album_key(album: &str) -> String {
    album.trim().to_lowercase()
}

fn normalize_dir_key(path: &str) -> String {
    path.trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn non_root_parent_dir(path: &str, watched_roots_lower: &[String]) -> Option<String> {
    let mut parent = Path::new(path).parent()?;
    if parent
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(crate::library::scanner::parse_disc_folder_name)
        .is_some()
        && let Some(grandparent) = parent.parent()
    {
        parent = grandparent;
    }
    let norm = normalize_dir_key(&parent.to_string_lossy());
    if norm.is_empty() || watched_roots_lower.iter().any(|r| r == &norm) {
        return None;
    }
    Some(norm)
}

/// Splits multi-artist / featured-artist tags (e.g. `"Wren Evans; itsnk"`,
/// `"Artist A feat. Artist B"`) into `(lowercase_key, original_trimmed)` tokens.
fn extract_artist_tokens(raw: &str) -> Vec<(String, String)> {
    const DELIMS: &[&str] = &[
        " featuring ",
        " feat. ",
        " feat ",
        " ft. ",
        " ft ",
        " with ",
        " vs. ",
        " vs ",
        " / ",
        " & ",
        " + ",
        " × ",
        " x ",
        ";",
        ",",
    ];
    let mut parts = vec![raw.trim().to_owned()];
    for delim in DELIMS {
        let mut next = Vec::with_capacity(parts.len());
        for part in parts {
            let lower = part.to_lowercase();
            if !lower.contains(delim) {
                next.push(part);
                continue;
            }
            let mut cursor = 0usize;
            while let Some(rel) = lower[cursor..].find(delim) {
                let abs = cursor + rel;
                next.push(part[cursor..abs].to_owned());
                cursor = abs + delim.len();
            }
            next.push(part[cursor..].to_owned());
        }
        parts = next;
    }

    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for part in parts {
        let cleaned = part
            .trim()
            .trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']'))
            .trim();
        let key = cleaned.to_lowercase();
        if key.is_empty() || key == "various artists" || key == "unknown artist" {
            continue;
        }
        if seen.insert(key.clone()) {
            out.push((key, cleaned.to_owned()));
        }
    }
    out
}

/// Groups track rows into logical albums using Union-Find so albums split by
/// per-track featured artists (e.g. `"Wren Evans"` vs `"Wren Evans; itsnk"`),
/// shared content-hashed cover art, or dedicated album subfolder merge cleanly
/// while keeping unrelated same-title albums and `"Unknown Album"` separate.
fn group_album_components(rows: &[AlbumGroupRow], watched_roots_lower: &[String]) -> Vec<Vec<usize>> {
    let mut by_album: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, row) in rows.iter().enumerate() {
        let norm_album = row.album.trim().to_lowercase();
        by_album.entry(norm_album).or_default().push(idx);
    }

    let mut components = Vec::new();
    for (norm_album, indices) in by_album {
        let is_unknown = norm_album.is_empty() || norm_album == "unknown album";
        let mut bucket_map: HashMap<(String, Option<String>, Option<String>), usize> =
            HashMap::new();
        let mut bucket_rows: Vec<Vec<usize>> = Vec::new();
        let mut bucket_artists: Vec<String> = Vec::new();
        let mut bucket_covers: Vec<Option<String>> = Vec::new();
        let mut bucket_dirs: Vec<Option<String>> = Vec::new();
        let mut bucket_tokens: Vec<Vec<String>> = Vec::new();

        for idx in indices {
            let r = &rows[idx];
            let norm_artist = r.album_artist.trim().to_lowercase();
            let norm_cover = r
                .cover_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.replace('/', "\\").to_lowercase());
            let norm_dir = non_root_parent_dir(&r.path, watched_roots_lower);
            let key = (norm_artist.clone(), norm_cover.clone(), norm_dir.clone());
            if let Some(&b) = bucket_map.get(&key) {
                bucket_rows[b].push(idx);
            } else {
                let b = bucket_rows.len();
                bucket_map.insert(key, b);
                let tokens = extract_artist_tokens(&r.album_artist)
                    .into_iter()
                    .map(|(k, _)| k)
                    .collect();
                bucket_rows.push(vec![idx]);
                bucket_artists.push(norm_artist);
                bucket_covers.push(norm_cover);
                bucket_dirs.push(norm_dir);
                bucket_tokens.push(tokens);
            }
        }

        let mut dsu = DisjointSet::new(bucket_rows.len());
        let mut artist_owner: HashMap<&str, usize> = HashMap::new();
        let mut token_owner: HashMap<&str, usize> = HashMap::new();
        let mut cover_owner: HashMap<&str, usize> = HashMap::new();
        let mut dir_owner: HashMap<&str, usize> = HashMap::new();

        for b in 0..bucket_rows.len() {
            if let Some(&first) = artist_owner.get(bucket_artists[b].as_str()) {
                dsu.union(first, b);
            } else {
                artist_owner.insert(bucket_artists[b].as_str(), b);
            }

            if !is_unknown {
                for tok in &bucket_tokens[b] {
                    if let Some(&first) = token_owner.get(tok.as_str()) {
                        dsu.union(first, b);
                    } else {
                        token_owner.insert(tok.as_str(), b);
                    }
                }
                if let Some(ref cover) = bucket_covers[b] {
                    if let Some(&first) = cover_owner.get(cover.as_str()) {
                        dsu.union(first, b);
                    } else {
                        cover_owner.insert(cover.as_str(), b);
                    }
                }
                if let Some(ref dir) = bucket_dirs[b] {
                    if let Some(&first) = dir_owner.get(dir.as_str()) {
                        dsu.union(first, b);
                    } else {
                        dir_owner.insert(dir.as_str(), b);
                    }
                }
            }
        }

        let mut grouped: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (b, row_list) in bucket_rows.into_iter().enumerate() {
            let root = dsu.find(b);
            grouped.entry(root).or_default().extend(row_list);
        }
        components.extend(grouped.into_values());
    }
    components
}

fn most_frequent_string<'a>(iter: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut counts: BTreeMap<&'a str, usize> = BTreeMap::new();
    for s in iter {
        *counts.entry(s).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .max_by(|(sa, ca), (sb, cb)| ca.cmp(cb).then_with(|| sb.cmp(sa)))
        .map(|(s, _)| s.to_owned())
}

fn resolve_display_album_artist(rows: &[AlbumGroupRow], comp: &[usize]) -> String {
    let norm_set: BTreeSet<String> = comp
        .iter()
        .map(|&i| rows[i].album_artist.trim().to_lowercase())
        .collect();
    if norm_set.len() == 1 {
        return most_frequent_string(comp.iter().map(|&i| rows[i].album_artist.trim()))
            .unwrap_or_else(|| "Unknown Artist".to_owned());
    }
    if norm_set.contains("various artists") {
        return "Various Artists".to_owned();
    }

    let mut token_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut token_display: HashMap<String, String> = HashMap::new();
    for &i in comp {
        for (tok_key, tok_orig) in extract_artist_tokens(&rows[i].album_artist) {
            *token_counts.entry(tok_key.clone()).or_insert(0) += 1;
            token_display.entry(tok_key).or_insert(tok_orig);
        }
    }

    if let Some((top_tok, top_count)) = token_counts
        .into_iter()
        .max_by(|(ka, ca), (kb, cb)| ca.cmp(cb).then_with(|| kb.cmp(ka)))
        && top_count * 2 >= comp.len()
    {
        if let Some(exact_single) = most_frequent_string(
            comp.iter()
                .map(|&i| rows[i].album_artist.trim())
                .filter(|s| s.to_lowercase() == top_tok),
        ) {
            return exact_single;
        }
        if let Some(orig) = token_display.get(&top_tok) {
            return orig.clone();
        }
    }

    "Various Artists".to_owned()
}

fn summarize_album_component(rows: &[AlbumGroupRow], comp: &[usize]) -> AlbumSummary {
    let album = most_frequent_string(comp.iter().map(|&i| rows[i].album.trim()))
        .unwrap_or_else(|| "Unknown Album".to_owned());
    let album_artist = resolve_display_album_artist(rows, comp);
    let norm_display_artist = album_artist.trim().to_lowercase();

    let year = comp.iter().filter_map(|&i| rows[i].year).max();
    let cover_path = comp
        .iter()
        .filter_map(|&i| rows[i].cover_path.as_deref())
        .max()
        .map(ToOwned::to_owned);
    let total_duration_ms: u64 = comp.iter().map(|&i| rows[i].duration_ms).sum();
    let max_sample_rate = comp.iter().map(|&i| rows[i].sample_rate).max().unwrap_or(44_100);
    let max_bit_depth = comp.iter().map(|&i| rows[i].bit_depth).max().unwrap_or(16);
    let primary_codec = comp
        .iter()
        .map(|&i| rows[i].codec.as_str())
        .max()
        .unwrap_or("FLAC")
        .to_owned();
    let edition_label = comp
        .iter()
        .filter_map(|&i| rows[i].edition_label.as_deref())
        .max()
        .map(ToOwned::to_owned);
    let album_dr_score = comp.iter().filter_map(|&i| rows[i].album_dr_score).max();
    let booklet_path = comp
        .iter()
        .filter_map(|&i| rows[i].booklet_path.as_deref())
        .max()
        .map(ToOwned::to_owned);

    let canonical_album_key = comp
        .iter()
        .filter(|&&i| rows[i].album_artist.trim().to_lowercase() == norm_display_artist)
        .filter_map(|&i| rows[i].canonical_album_key.as_deref())
        .next()
        .or_else(|| {
            comp.iter()
                .filter_map(|&i| rows[i].canonical_album_key.as_deref())
                .next()
        })
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| crate::library::scanner::canonical_album_key(&album_artist, &album));

    let excluded_track_count = comp
        .iter()
        .filter(|&&i| rows[i].exclude_from_auto_dj)
        .count() as u32;
    let all_excluded_from_auto_dj = !comp.is_empty() && excluded_track_count == comp.len() as u32;

    AlbumSummary {
        album,
        album_artist,
        year,
        cover_path,
        track_count: comp.len() as u32,
        total_duration_ms,
        max_sample_rate,
        max_bit_depth,
        primary_codec,
        canonical_album_key: Some(canonical_album_key),
        edition_label,
        album_dr_score,
        booklet_path,
        edition_count: 1,
        all_excluded_from_auto_dj,
        excluded_track_count,
    }
}

fn escape_like_pattern(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_track(
        path: &str,
        title: &str,
        artist: &str,
        album_artist: &str,
        album: &str,
        track_number: u32,
        cover_path: Option<&str>,
    ) -> NewTrack {
        NewTrack {
            path: path.to_owned(),
            cue_start_frame: None,
            cue_end_frame: None,
            iso_area: None,
            iso_track_index: None,
            iso_start_lsn: None,
            iso_end_lsn: None,
            title: title.to_owned(),
            artist: artist.to_owned(),
            album_artist: album_artist.to_owned(),
            album: album.to_owned(),
            composer: None,
            track_number: Some(track_number),
            disc_number: Some(1),
            year: Some(2026),
            genre: None,
            codec: "FLAC".to_owned(),
            sample_rate: 48_000,
            bit_depth: 16,
            channels: 2,
            bitrate_kbps: None,
            duration_ms: 180_000,
            cover_path: cover_path.map(ToOwned::to_owned),
            replay_gain_track_db: None,
            replay_gain_album_db: None,
            replay_gain_peak: None,
            canonical_album_key: Some(crate::library::scanner::canonical_album_key(
                album_artist,
                album,
            )),
            edition_label: Some("FLAC 16/48".to_owned()),
            booklet_path: None,
            modified_secs: 0,
        }
    }

    #[test]
    fn merges_split_album_with_featured_artists_and_fetches_all_tracks() {
        let db = LibraryDb::open(Path::new(":memory:")).expect("open memory db");
        db.add_watched_folder(r"D:\MusicFLAC").expect("add root");

        let mut tracks = Vec::new();
        for n in [1u32, 5, 7, 9] {
            tracks.push(make_track(
                &format!(r"D:\MusicFLAC\track_{n}.flac"),
                &format!("Track {n}"),
                "Wren Evans",
                "Wren Evans",
                "NỔ",
                n,
                Some(r"C:\Cache\covers\no_cover_a.jpg"),
            ));
        }
        for n in [2u32, 3, 4, 6, 8, 10, 11, 12] {
            tracks.push(make_track(
                &format!(r"D:\MusicFLAC\track_{n}.flac"),
                &format!("Track {n}"),
                "Wren Evans; itsnk",
                "Wren Evans; itsnk",
                "NỔ",
                n,
                Some(r"C:\Cache\covers\no_cover_b.jpg"),
            ));
        }
        db.upsert_tracks(&tracks).expect("insert split NỔ tracks");

        let albums = db.get_albums().expect("get albums");
        assert_eq!(albums.len(), 1, "split album NỔ must merge into one album");
        assert_eq!(albums[0].album, "NỔ");
        assert_eq!(albums[0].album_artist, "Wren Evans");
        assert_eq!(albums[0].track_count, 12);

        let fetched = db.get_album_tracks("NỔ", "Wren Evans").expect("get album tracks");
        assert_eq!(fetched.len(), 12);
        let nums: Vec<Option<u32>> = fetched.iter().map(|t| t.track_number).collect();
        let expected: Vec<Option<u32>> = (1..=12).map(Some).collect();
        assert_eq!(nums, expected);
        assert_eq!(fetched[0].artist, "Wren Evans");
        assert_eq!(fetched[1].artist, "Wren Evans; itsnk");
    }

    #[test]
    fn merges_compilation_by_cover_or_subfolder_and_keeps_unrelated_albums_separate() {
        let db = LibraryDb::open(Path::new(":memory:")).expect("open memory db");
        db.add_watched_folder(r"D:\MusicFLAC").expect("add root");

        let tracks = vec![
            // OST tracks with 3 distinct artists sharing one cover hash inside watched root.
            make_track(
                r"D:\MusicFLAC\ost1.flac",
                "OST 1",
                "Alpha",
                "Alpha",
                "Neon Soundtrack",
                1,
                Some(r"C:\Cache\covers\ost_shared.jpg"),
            ),
            make_track(
                r"D:\MusicFLAC\ost2.flac",
                "OST 2",
                "Beta",
                "Beta",
                "Neon Soundtrack",
                2,
                Some(r"C:\Cache\covers\ost_shared.jpg"),
            ),
            make_track(
                r"D:\MusicFLAC\ost3.flac",
                "OST 3",
                "Gamma",
                "Gamma",
                "Neon Soundtrack",
                3,
                Some(r"C:\Cache\covers\ost_shared.jpg"),
            ),
            // Two unrelated artists sharing same album title in different subfolders & covers.
            make_track(
                r"D:\MusicFLAC\BandOne\Greatest Hits\01.flac",
                "Hit 1",
                "Band One",
                "Band One",
                "Greatest Hits",
                1,
                Some(r"C:\Cache\covers\band1.jpg"),
            ),
            make_track(
                r"D:\MusicFLAC\BandTwo\Greatest Hits\01.flac",
                "Hit 2",
                "Band Two",
                "Band Two",
                "Greatest Hits",
                1,
                Some(r"C:\Cache\covers\band2.jpg"),
            ),
            // Unknown Album tracks from different artists sharing folder/cover must stay separate.
            make_track(
                r"D:\MusicFLAC\Unknown\a.flac",
                "Loose A",
                "Solo A",
                "Solo A",
                "Unknown Album",
                1,
                Some(r"C:\Cache\covers\same.jpg"),
            ),
            make_track(
                r"D:\MusicFLAC\Unknown\b.flac",
                "Loose B",
                "Solo B",
                "Solo B",
                "Unknown Album",
                1,
                Some(r"C:\Cache\covers\same.jpg"),
            ),
        ];
        db.upsert_tracks(&tracks).expect("insert test tracks");

        let albums = db.get_albums().expect("get albums");
        let ost: Vec<&AlbumSummary> = albums
            .iter()
            .filter(|a| a.album == "Neon Soundtrack")
            .collect();
        assert_eq!(ost.len(), 1);
        assert_eq!(ost[0].album_artist, "Various Artists");
        assert_eq!(ost[0].track_count, 3);

        let gh: Vec<&AlbumSummary> = albums
            .iter()
            .filter(|a| a.album == "Greatest Hits")
            .collect();
        assert_eq!(gh.len(), 2, "unrelated Greatest Hits albums must stay separate");

        let unk: Vec<&AlbumSummary> = albums
            .iter()
            .filter(|a| a.album == "Unknown Album")
            .collect();
        assert_eq!(unk.len(), 2, "Unknown Album tracks by different artists must stay separate");
    }

    #[test]
    fn multi_disc_subfolders_merge_into_one_album_and_sort_by_disc() {
        let db = LibraryDb::open(Path::new(":memory:")).expect("open memory db");
        db.add_watched_folder(r"D:\MusicFLAC").expect("add root");

        let mut cd1_t1 = make_track(
            r"D:\MusicFLAC\Justin Bieber\SWAG II [E]\CD 1\01. SPEED DEMON.flac",
            "SPEED DEMON",
            "Justin Bieber",
            "Justin Bieber",
            "SWAG II",
            1,
            Some(r"C:\Cache\covers\swag_cd1.jpg"),
        );
        cd1_t1.disc_number = None; // verify None sorts as disc 1

        let mut cd1_t2 = make_track(
            r"D:\MusicFLAC\Justin Bieber\SWAG II [E]\CD 1\02. BETTER MAN.flac",
            "BETTER MAN",
            "Justin Bieber",
            "Justin Bieber",
            "SWAG II",
            2,
            Some(r"C:\Cache\covers\swag_cd1.jpg"),
        );
        cd1_t2.disc_number = Some(1);

        let mut cd2_t1 = make_track(
            r"D:\MusicFLAC\Justin Bieber\SWAG II [E]\CD 2\24. ALL I CAN TAKE.flac",
            "ALL I CAN TAKE",
            "Justin Bieber",
            "Justin Bieber",
            "SWAG II",
            24,
            Some(r"C:\Cache\covers\swag_cd2.jpg"),
        );
        cd2_t1.disc_number = Some(2);

        let mut cd2_t2 = make_track(
            r"D:\MusicFLAC\Justin Bieber\SWAG II [E]\CD 2\44. FORGIVENESS.flac",
            "FORGIVENESS",
            "Marvin Winans",
            "Marvin Winans",
            "SWAG II",
            44,
            Some(r"C:\Cache\covers\swag_cd2_alt.jpg"),
        );
        cd2_t2.disc_number = Some(2);

        let mut cd2_notrack = make_track(
            r"D:\MusicFLAC\Justin Bieber\SWAG II [E]\CD 2\bonus.flac",
            "BONUS TRACK",
            "Justin Bieber",
            "Justin Bieber",
            "SWAG II",
            1,
            Some(r"C:\Cache\covers\swag_cd2.jpg"),
        );
        cd2_notrack.disc_number = Some(2);
        cd2_notrack.track_number = None;

        // Insert intentionally out of order.
        db.upsert_tracks(&[cd2_t2, cd1_t2, cd2_notrack, cd2_t1, cd1_t1])
            .expect("insert multi-disc tracks");

        let albums = db.get_albums().expect("get albums");
        assert_eq!(albums.len(), 1, "CD 1 and CD 2 subfolders must merge into one album");
        assert_eq!(albums[0].album, "SWAG II");
        assert_eq!(albums[0].track_count, 5);

        let fetched = db
            .get_album_tracks("SWAG II", &albums[0].album_artist)
            .expect("get album tracks");
        let titles: Vec<&str> = fetched.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "SPEED DEMON",
                "BETTER MAN",
                "ALL I CAN TAKE",
                "FORGIVENESS",
                "BONUS TRACK",
            ]
        );
    }

    #[test]
    fn sqlite_v3_to_v4_migration_creates_backup_and_backfills_unicode_album_norm() {
        let dir = std::env::temp_dir().join(format!("vesper_v3_v4_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let db_path = dir.join("library.sqlite");

        // Seed a realistic v3 database (without `album_norm`).
        {
            let conn = Connection::open(&db_path).expect("open raw v3");
            conn.execute_batch(
                "CREATE TABLE watched_folders (path TEXT PRIMARY KEY);
                 CREATE TABLE tracks (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     path TEXT NOT NULL, cue_start_frame INTEGER, cue_end_frame INTEGER,
                     iso_area TEXT, iso_track_index INTEGER, iso_start_lsn INTEGER, iso_end_lsn INTEGER,
                     title TEXT NOT NULL, artist TEXT NOT NULL, album_artist TEXT NOT NULL, album TEXT NOT NULL,
                     composer TEXT, track_number INTEGER, disc_number INTEGER, year INTEGER, genre TEXT,
                     codec TEXT NOT NULL, sample_rate INTEGER NOT NULL, bit_depth INTEGER NOT NULL,
                     channels INTEGER NOT NULL, bitrate_kbps INTEGER, duration_ms INTEGER NOT NULL,
                     cover_path TEXT, is_favorite INTEGER NOT NULL DEFAULT 0,
                     replay_gain_track_db REAL, replay_gain_album_db REAL, replay_gain_peak REAL,
                     true_peak_dbtp REAL, dr_score INTEGER, album_dr_score INTEGER, analyzed_at INTEGER,
                     canonical_album_key TEXT, edition_label TEXT, play_count INTEGER NOT NULL DEFAULT 0,
                     last_played_at INTEGER, booklet_path TEXT, modified_secs INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE UNIQUE INDEX idx_tracks_unique_key
                     ON tracks(path, COALESCE(cue_start_frame, -1), COALESCE(iso_area, ''), COALESCE(iso_track_index, -1));
                 INSERT INTO tracks (path, title, artist, album_artist, album, codec, sample_rate, bit_depth, channels, duration_ms)
                 VALUES ('D:\\Music\\no.flac', 'Thu Doi', 'Wren Evans', 'Wren Evans', '  NỔ  ', 'FLAC', 48000, 16, 2, 200000);
                 PRAGMA user_version = 3;",
            )
            .expect("seed v3 schema");
        }

        let db = LibraryDb::open(&db_path).expect("migrate v3 -> v4");
        let bak_path = dir.join("library.sqlite.bak-v3");
        assert!(bak_path.exists(), "must create .bak-v3 backup before migrating");

        let ver: i64 = db
            .conn
            .lock()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .expect("read user_version");
        assert_eq!(ver, LIBRARY_SCHEMA_VERSION);

        let norm: String = db
            .conn
            .lock()
            .query_row("SELECT album_norm FROM tracks WHERE path = 'D:\\Music\\no.flac'", [], |r| {
                r.get(0)
            })
            .expect("read album_norm");
        assert_eq!(norm, "nổ");

        // Indexed Unicode lookup matches regardless of case (`Nổ` vs `NỔ`).
        let found = db
            .get_album_tracks("Nổ", "Wren Evans")
            .expect("lookup unicode album");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Thu Doi");

        drop(db);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn get_artists_consolidates_featured_artists() {
        let db = LibraryDb::open(Path::new(":memory:")).expect("open db");
        let t1 = make_track(
            r"D:\Music\Wren\1.flac",
            "Track 1",
            "Wren Evans",
            "Wren Evans",
            "NỔ",
            1,
            None,
        );
        let t2 = make_track(
            r"D:\Music\Wren\2.flac",
            "Track 2",
            "Wren Evans; itsnk",
            "Wren Evans; itsnk",
            "NỔ",
            2,
            None,
        );
        let t3 = make_track(
            r"D:\Music\Wren\3.flac",
            "Track 3",
            "Wren Evans feat. Guest",
            "Wren Evans feat. Guest",
            "LOI CHOI",
            1,
            None,
        );
        db.upsert_tracks(&[t1, t2, t3]).expect("insert");

        let artists = db.get_artists().expect("get artists");
        assert_eq!(artists.len(), 1, "featured variants should consolidate under Wren Evans");
        assert_eq!(artists[0].artist, "Wren Evans");
        assert_eq!(artists[0].album_count, 2);
        assert_eq!(artists[0].track_count, 3);
    }

    #[test]
    fn get_tracks_by_ids_batches_over_600_preserves_order_and_duplicates() {
        let db = LibraryDb::open(Path::new(":memory:")).expect("open db");
        let batch: Vec<NewTrack> = (1..=620)
            .map(|i| {
                make_track(
                    &format!(r"D:\Music\Batch\{i}.flac"),
                    &format!("Track {i}"),
                    "Artist",
                    "Artist",
                    "Album",
                    i,
                    None,
                )
            })
            .collect();
        db.upsert_tracks(&batch).expect("insert 620 tracks");
        let all = db.get_all_tracks().expect("get all");
        assert_eq!(all.len(), 620);

        let mut query_ids: Vec<i64> = all.iter().rev().map(|t| t.id).collect();
        // Inject duplicate ID, negative external ID, and missing ID.
        let dup_id = all[0].id;
        query_ids.push(dup_id);
        query_ids.push(-5);
        query_ids.push(999_999);

        let fetched = db.get_tracks_by_ids(&query_ids).expect("batch fetch");
        assert_eq!(fetched.len(), 621);
        assert_eq!(fetched[0].id, all[619].id);
        assert_eq!(fetched[619].id, all[0].id);
        assert_eq!(fetched[620].id, dup_id);
    }

    #[test]
    fn prune_orphan_covers_keeps_referenced_fresh_and_dirs() {
        let dir = std::env::temp_dir().join(format!(
            "vesper_prune_covers_{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let covers_dir = dir.join("covers");
        let sub_dir = covers_dir.join("nested");
        fs::create_dir_all(&sub_dir).expect("mkdir");

        let kept_cover = covers_dir.join("kept.jpg");
        let orphan_cover = covers_dir.join("orphan.jpg");
        let nested_file = sub_dir.join("ignore.jpg");
        fs::write(&kept_cover, b"kept").expect("write kept");
        fs::write(&orphan_cover, b"orphan").expect("write orphan");
        fs::write(&nested_file, b"nested").expect("write nested");

        let db = LibraryDb::open(&dir.join("library.sqlite")).expect("open db");
        let mut t = make_track(
            r"D:\Music\A\1.flac",
            "Track 1",
            "Artist",
            "Artist",
            "Album",
            1,
            None,
        );
        t.cover_path = Some(kept_cover.to_string_lossy().into_owned());
        db.upsert_tracks(&[t]).expect("upsert");

        // Fresh orphan (< 60s old) must be protected for active TagEditor previews.
        let removed_fresh = db.prune_orphan_covers(&covers_dir).expect("prune fresh");
        assert_eq!(removed_fresh, 0);
        assert!(orphan_cover.exists());

        // With min_age_secs = 0, orphan is removed while referenced cover & subdirs remain.
        let removed_aged = db
            .prune_orphan_covers_with_min_age(&covers_dir, 0)
            .expect("prune aged");
        assert_eq!(removed_aged, 1);
        assert!(kept_cover.exists());
        assert!(!orphan_cover.exists());
        assert!(nested_file.exists());

        drop(db);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn folder_queries_respect_separator_boundaries_and_escape_wildcards() {
        let db = LibraryDb::open(Path::new(":memory:")).expect("open db");
        db.add_watched_folder(r"D:\Music").expect("add root");
        db.add_watched_folder(r"D:\Music\Rock").expect("add rock root");

        let rows = vec![
            make_track(r"D:\Music\Rock\a.flac", "A", "Art", "Art", "Alb", 1, None),
            make_track(r"D:\Music\Rockabilly\b.flac", "B", "Art", "Art", "Alb", 1, None),
            make_track(r"D:\Music\CD 1\c.flac", "C", "Art", "Art", "Alb", 1, None),
            make_track(r"D:\Music\CD 10\d.flac", "D", "Art", "Art", "Alb", 1, None),
            make_track(r"D:\Music\100%_Live\e.flac", "E", "Art", "Art", "Alb", 1, None),
            make_track(r"D:\Music\100X_Live\f.flac", "F", "Art", "Art", "Alb", 1, None),
        ];
        db.upsert_tracks(&rows).expect("upsert");

        let rock = db.get_tracks_in_folder(r"D:\Music\Rock").expect("rock");
        assert_eq!(rock.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), vec!["A"]);

        let cd1 = db.get_tracks_in_folder(r"D:\Music\CD 1").expect("cd 1");
        assert_eq!(cd1.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), vec!["C"]);

        let pct = db.get_tracks_in_folder(r"D:\Music\100%_Live").expect("wildcards");
        assert_eq!(pct.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), vec!["E"]);

        let tree = db.get_folder_tree().expect("folder tree");
        let rock_node = tree
            .iter()
            .find(|n| n.path == r"D:\Music\Rock")
            .expect("rock root node");
        assert_eq!(rock_node.track_count, 1, "Rock must not count Rockabilly");
    }

    #[test]
    fn remove_watched_folder_does_not_delete_sibling_prefixes() {
        let db = LibraryDb::open(Path::new(":memory:")).expect("open db");
        db.add_watched_folder(r"D:\Music").expect("add music");
        db.add_watched_folder(r"D:\MusicFLAC").expect("add musicflac");
        db.add_watched_folder(r"D:\Music_100%").expect("add music_100%");
        db.add_watched_folder(r"D:\MusicX1000").expect("add musicx1000");

        let rows = vec![
            make_track(r"D:\Music\a.flac", "A", "Art", "Art", "Alb", 1, None),
            make_track(r"D:\Music\Sub\b.flac", "B", "Art", "Art", "Alb", 2, None),
            make_track(r"D:\MusicFLAC\c.flac", "C", "Art", "Art", "Alb", 1, None),
            make_track(r"D:\Music_100%\d.flac", "D", "Art", "Art", "Alb", 1, None),
            make_track(r"D:\MusicX1000\e.flac", "E", "Art", "Art", "Alb", 1, None),
        ];
        db.upsert_tracks(&rows).expect("upsert");

        db.remove_watched_folder(r"D:\Music").expect("remove music");
        let after = db.get_all_tracks().expect("all tracks");
        let titles: Vec<&str> = after.iter().map(|t| t.title.as_str()).collect();
        assert!(!titles.contains(&"A") && !titles.contains(&"B"));
        assert!(titles.contains(&"C"), "MusicFLAC track must remain");
        assert!(titles.contains(&"D"), "Music_100% track must remain");
        assert!(titles.contains(&"E"), "MusicX1000 track must remain");

        db.remove_watched_folder(r"D:\Music_100%").expect("remove wildcard dir");
        let after2 = db.get_all_tracks().expect("all tracks 2");
        let titles2: Vec<&str> = after2.iter().map(|t| t.title.as_str()).collect();
        assert!(!titles2.contains(&"D"));
        assert!(titles2.contains(&"C"));
        assert!(titles2.contains(&"E"), "wildcard folder delete must not touch MusicX1000");
    }

    #[test]
    fn update_album_analysis_uses_duration_weighted_power_domain() {
        let db = LibraryDb::open(Path::new(":memory:")).expect("open db");
        let mut long_loud = make_track(r"D:\M\01.flac", "LongLoud", "Art", "Art", "Alb", 1, None);
        long_loud.duration_ms = 300_000;
        let mut short_quiet = make_track(r"D:\M\02.flac", "ShortQuiet", "Art", "Art", "Alb", 2, None);
        short_quiet.duration_ms = 10_000;
        db.upsert_tracks(&[long_loud, short_quiet]).expect("upsert");

        let all = db.get_all_tracks().expect("all");
        let id_long = all.iter().find(|t| t.title == "LongLoud").unwrap().id;
        let id_short = all.iter().find(|t| t.title == "ShortQuiet").unwrap().id;

        db.update_track_analysis(id_long, -10.0, -0.5, 8).expect("loud");
        db.update_track_analysis(id_short, 10.0, -3.0, 14).expect("quiet");
        db.update_album_analysis("Alb", "Art").expect("album rg");

        let after = db.get_all_tracks().expect("all after");
        let album_rg = after[0].replay_gain_album_db.expect("album rg set");
        // Expected: -10*log10((300*10 + 10*0.1)/310) = -9.858 dB (NOT 0.0 dB arithmetic mean).
        assert!(
            (album_rg - (-9.858)).abs() < 0.1,
            "expected power-domain weighted album RG ~ -9.86 dB, got {album_rg}"
        );
    }

    #[test]
    fn get_folder_tree_handles_unicode_case_folding_safely() {
        let db = LibraryDb::open(Path::new(":memory:")).expect("open db");
        // U+0130 (`İ`) is 2 bytes UTF-8 uppercase, 3 bytes lowercase (`i\u{307}`).
        db.add_watched_folder(r"D:\Müzik\İSTANBUL").expect("add unicode root");
        let t = make_track(
            r"D:\Müzik\İSTANBUL\Canlı\01.flac",
            "Track",
            "Art",
            "Art",
            "Alb",
            1,
            None,
        );
        db.upsert_tracks(&[t]).expect("upsert");

        let tree = db.get_folder_tree().expect("folder tree");
        let node = tree
            .iter()
            .find(|n| n.path == r"D:\Müzik\İSTANBUL")
            .expect("unicode root node");
        assert_eq!(node.track_count, 1);
        assert_eq!(node.children.len(), 1);
        assert_eq!(node.children[0].name, "Canlı");
    }

    #[test]
    fn prune_missing_files_protects_offline_watched_folders() {
        let dir = std::env::temp_dir().join(format!(
            "vesper_prune_offline_{}",
            std::process::id()
        ));
        let online_dir = dir.join("online");
        let offline_dir = dir.join("unplugged_usb_nonexistent");
        fs::create_dir_all(&online_dir).expect("mkdir online");
        let kept_file = online_dir.join("kept.flac");
        let deleted_file = online_dir.join("deleted.flac");
        fs::write(&kept_file, b"ok").expect("write kept");

        let db = LibraryDb::open(Path::new(":memory:")).expect("open db");
        db.add_watched_folder(&online_dir.to_string_lossy()).expect("add online");
        db.add_watched_folder(&offline_dir.to_string_lossy()).expect("add offline");

        let offline_file = offline_dir.join("album").join("usb_song.flac");
        let rows = vec![
            make_track(&kept_file.to_string_lossy(), "Kept", "A", "A", "Alb", 1, None),
            make_track(&deleted_file.to_string_lossy(), "Deleted", "A", "A", "Alb", 2, None),
            make_track(&offline_file.to_string_lossy(), "UsbSong", "B", "B", "UsbAlb", 1, None),
        ];
        db.upsert_tracks(&rows).expect("upsert");

        let usb_id = db
            .get_all_tracks()
            .unwrap()
            .into_iter()
            .find(|t| t.title == "UsbSong")
            .unwrap()
            .id;
        db.toggle_favorite(usb_id).expect("fav usb");
        let pl = db.create_playlist("Roadtrip").expect("pl");
        db.add_track_to_playlist(pl.id, usb_id).expect("add to pl");

        let removed = db.prune_missing_files().expect("prune");
        assert_eq!(removed, 1);

        let remaining = db.get_all_tracks().expect("remaining");
        let titles: Vec<&str> = remaining.iter().map(|t| t.title.as_str()).collect();
        assert!(titles.contains(&"Kept"));
        assert!(!titles.contains(&"Deleted"));
        assert!(titles.contains(&"UsbSong"));
        assert_eq!(db.get_favorite_tracks().unwrap().len(), 1);
        assert_eq!(db.get_playlist_tracks(pl.id).unwrap().len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sqlite_v4_to_v5_migration_creates_backup_and_preserves_exclude_flag_on_rescan() {
        let dir = std::env::temp_dir().join(format!(
            "vesper_v4_to_v5_{}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        let db_path = dir.join("library.sqlite");
        let bak_path = dir.join("library.sqlite.bak-v4");
        let _ = fs::remove_file(&db_path);
        let _ = fs::remove_file(&bak_path);

        // Seed a genuine v4 schema DB without `exclude_from_auto_dj`.
        {
            let conn = Connection::open(&db_path).expect("open raw v4");
            conn.execute_batch(
                "CREATE TABLE watched_folders (path TEXT PRIMARY KEY);
                 CREATE TABLE tracks (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    path TEXT NOT NULL, cue_start_frame INTEGER, cue_end_frame INTEGER,
                    iso_area TEXT, iso_track_index INTEGER, iso_start_lsn INTEGER, iso_end_lsn INTEGER,
                    title TEXT NOT NULL, artist TEXT NOT NULL, album_artist TEXT NOT NULL,
                    album TEXT NOT NULL, album_norm TEXT NOT NULL DEFAULT '', composer TEXT,
                    track_number INTEGER, disc_number INTEGER, year INTEGER, genre TEXT,
                    codec TEXT NOT NULL, sample_rate INTEGER NOT NULL, bit_depth INTEGER NOT NULL,
                    channels INTEGER NOT NULL, bitrate_kbps INTEGER, duration_ms INTEGER NOT NULL,
                    cover_path TEXT, is_favorite INTEGER NOT NULL DEFAULT 0,
                    replay_gain_track_db REAL, replay_gain_album_db REAL, replay_gain_peak REAL,
                    true_peak_dbtp REAL, dr_score INTEGER, album_dr_score INTEGER,
                    analyzed_at INTEGER, canonical_album_key TEXT, edition_label TEXT,
                    play_count INTEGER NOT NULL DEFAULT 0, last_played_at INTEGER,
                    booklet_path TEXT, modified_secs INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE UNIQUE INDEX idx_tracks_unique_key
                    ON tracks(path, COALESCE(cue_start_frame, -1), COALESCE(iso_area, ''), COALESCE(iso_track_index, -1));
                 INSERT INTO tracks (path, title, artist, album_artist, album, album_norm, codec, sample_rate, bit_depth, channels, duration_ms, is_favorite)
                 VALUES ('D:\\M\\01.flac', 'Old Song', 'Art', 'Art', 'Alb', 'alb', 'FLAC', 44100, 16, 2, 180000, 1);
                 PRAGMA user_version = 4;",
            )
            .expect("seed v4");
        }

        let db = LibraryDb::open(&db_path).expect("migrate v4 -> v5");
        assert!(bak_path.exists(), "expected .bak-v4 backup");

        let ver: i64 = db
            .conn
            .lock()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .expect("ver");
        assert_eq!(ver, LIBRARY_SCHEMA_VERSION);

        let t0 = &db.get_all_tracks().expect("all")[0];
        assert!(t0.is_favorite);
        assert!(!t0.exclude_from_auto_dj);

        // Exclude track and confirm upsert_tracks rescan preserves exclude_from_auto_dj = true.
        let excluded = db
            .set_track_exclude_from_auto_dj(t0.id, true)
            .expect("exclude");
        assert!(excluded.exclude_from_auto_dj);
        let refreshed = make_track(r"D:\M\01.flac", "Old Song", "Art", "Art", "Alb", 1, None);
        db.upsert_tracks(&[refreshed]).expect("rescan upsert");
        assert!(db.get_track_by_id(t0.id).unwrap().unwrap().exclude_from_auto_dj);
        assert_eq!(db.get_excluded_auto_dj_tracks().unwrap().len(), 1);
        assert!(db.get_albums().unwrap()[0].all_excluded_from_auto_dj);

        let _ = fs::remove_dir_all(&dir);
    }
}
