//! SQLite music library index (`rusqlite`, WAL mode) with versioned atomic migrations
//! (`v0/v1 → v2 → v3`) and automatic pre-migration backups.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension};

use crate::library::{
    AlbumSummary, ArtistSummary, CodecListeningStat, FocusFilter, FolderNode, LibraryError,
    ListeningStats, PlayHistoryEntry, PlaylistSummary, SmartPlaylist, TagEditPayload, TrackRecord,
};

/// Current SQLite library schema version (`v3` adds EBU R128/DR, composer, multi-version grouping,
/// booklet paths, local play history, and smart playlists).
pub const LIBRARY_SCHEMA_VERSION: i64 = 3;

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
            conn.execute_batch(FRESH_V3_SCHEMA_SQL)?;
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
        let prefix = format!("{path}%");
        conn.execute("DELETE FROM tracks WHERE path LIKE ?1", params![prefix])?;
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
                    title, artist, album_artist, album, composer,
                    track_number, disc_number, year, genre, codec, sample_rate, bit_depth,
                    channels, bitrate_kbps, duration_ms, cover_path, replay_gain_track_db,
                    replay_gain_album_db, replay_gain_peak, canonical_album_key, edition_label,
                    booklet_path, modified_secs
                ) VALUES (
                    ?1, ?2, ?3,
                    ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11, ?12,
                    ?13, ?14, ?15, ?16, ?17, ?18, ?19,
                    ?20, ?21, ?22, ?23, ?24,
                    ?25, ?26, ?27, ?28,
                    ?29, ?30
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
                    booklet_path = COALESCE(excluded.booklet_path, tracks.booklet_path),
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

    pub fn prune_missing_files(&self) -> Result<usize, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT DISTINCT path FROM tracks")?;
        let paths: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .filter_map(Result::ok)
            .collect();
        drop(stmt);

        let mut removed = 0usize;
        for p in paths {
            if !Path::new(&p).exists() {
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
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&format!(
            "{TRACK_SELECT} WHERE album = ?1 AND album_artist = ?2 ORDER BY disc_number, track_number, title COLLATE NOCASE"
        ))?;
        let rows = stmt.query_map(params![album, album_artist], map_track_row)?;
        collect_rows(rows)
    }

    pub fn get_albums(&self) -> Result<Vec<AlbumSummary>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT
                album, album_artist, MAX(year), MAX(cover_path),
                COUNT(*), SUM(duration_ms), MAX(sample_rate), MAX(bit_depth), MAX(codec),
                MAX(canonical_album_key), MAX(edition_label), MAX(album_dr_score), MAX(booklet_path)
             FROM tracks
             GROUP BY album_artist, album
             ORDER BY album_artist COLLATE NOCASE, year, album COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(AlbumSummary {
                album: r.get(0)?,
                album_artist: r.get(1)?,
                year: r.get(2)?,
                cover_path: r.get(3)?,
                track_count: r.get::<_, i64>(4)? as u32,
                total_duration_ms: r.get::<_, i64>(5)? as u64,
                max_sample_rate: r.get::<_, i64>(6)? as u32,
                max_bit_depth: r.get::<_, i64>(7)? as u16,
                primary_codec: r.get(8)?,
                canonical_album_key: r.get(9)?,
                edition_label: r.get(10)?,
                album_dr_score: r.get::<_, Option<i64>>(11)?.map(|v| v as u8),
                booklet_path: r.get(12)?,
                edition_count: 1,
            })
        })?;
        let mut albums = collect_rows(rows)?;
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
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT
                album, album_artist, MAX(year), MAX(cover_path),
                COUNT(*), SUM(duration_ms), MAX(sample_rate), MAX(bit_depth), MAX(codec),
                MAX(canonical_album_key), MAX(edition_label), MAX(album_dr_score), MAX(booklet_path)
             FROM tracks
             WHERE canonical_album_key = ?1
             GROUP BY album_artist, album
             ORDER BY max(sample_rate) DESC, album COLLATE NOCASE",
        )?;
        let rows = stmt.query_map(params![canonical_key], |r| {
            Ok(AlbumSummary {
                album: r.get(0)?,
                album_artist: r.get(1)?,
                year: r.get(2)?,
                cover_path: r.get(3)?,
                track_count: r.get::<_, i64>(4)? as u32,
                total_duration_ms: r.get::<_, i64>(5)? as u64,
                max_sample_rate: r.get::<_, i64>(6)? as u32,
                max_bit_depth: r.get::<_, i64>(7)? as u16,
                primary_codec: r.get(8)?,
                canonical_album_key: r.get(9)?,
                edition_label: r.get(10)?,
                album_dr_score: r.get::<_, Option<i64>>(11)?.map(|v| v as u8),
                booklet_path: r.get(12)?,
                edition_count: 1,
            })
        })?;
        let mut out = collect_rows(rows)?;
        let cnt = out.len() as u32;
        for a in &mut out {
            a.edition_count = cnt;
        }
        Ok(out)
    }

    pub fn get_artists(&self) -> Result<Vec<ArtistSummary>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT
                album_artist, COUNT(DISTINCT album), COUNT(*), MAX(cover_path)
             FROM tracks
             GROUP BY album_artist
             ORDER BY album_artist COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ArtistSummary {
                artist: r.get(0)?,
                album_count: r.get::<_, i64>(1)? as u32,
                track_count: r.get::<_, i64>(2)? as u32,
                cover_path: r.get(3)?,
            })
        })?;
        collect_rows(rows)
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
        let prefix = format!("{folder}%");
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&format!(
            "{TRACK_SELECT} WHERE path LIKE ?1 ORDER BY path, cue_start_frame"
        ))?;
        let rows = stmt.query_map(params![prefix], map_track_row)?;
        collect_rows(rows)
    }

    pub fn get_folder_tree(&self) -> Result<Vec<FolderNode>, LibraryError> {
        let roots = self.get_watched_folders()?;
        let tracks = self.get_all_tracks()?;
        let mut folder_counts: BTreeMap<String, u32> = BTreeMap::new();

        for t in &tracks {
            if let Some(parent) = Path::new(&t.path).parent() {
                let p = parent.to_string_lossy().into_owned();
                *folder_counts.entry(p).or_insert(0) += 1;
            }
        }

        let mut tree = Vec::new();
        for root in roots {
            let root_name = Path::new(&root)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.clone());
            let mut children = Vec::new();
            let mut total = 0u32;

            for (dir, &count) in &folder_counts {
                if dir == &root {
                    total += count;
                } else if dir.starts_with(&root) {
                    total += count;
                    let rel = dir
                        .strip_prefix(&root)
                        .unwrap_or(dir)
                        .trim_start_matches(['\\', '/']);
                    children.push(FolderNode {
                        path: dir.clone(),
                        name: rel.to_owned(),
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

    /// Updates averaged album ReplayGain and integer `DR` across all tracks in an album.
    pub fn update_album_analysis(
        &self,
        album: &str,
        album_artist: &str,
    ) -> Result<(), LibraryError> {
        let conn = self.conn.lock();
        let stats: Option<(Option<f64>, Option<f64>)> = conn
            .query_row(
                "SELECT AVG(replay_gain_track_db), AVG(dr_score)
                 FROM tracks
                 WHERE album = ?1 AND album_artist = ?2 AND dr_score IS NOT NULL",
                params![album, album_artist],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((avg_rg, Some(avg_dr))) = stats {
            let dr_int = avg_dr.round().clamp(1.0, 30.0) as i64;
            conn.execute(
                "UPDATE tracks SET replay_gain_album_db = ?3, album_dr_score = ?4
                 WHERE album = ?1 AND album_artist = ?2",
                params![album, album_artist, avg_rg, dr_int],
            )?;
        }
        Ok(())
    }

    /// Updates metadata fields in SQLite immediately after `lofty` writes to disk.
    pub fn update_track_metadata(
        &self,
        track_id: i64,
        payload: &TagEditPayload,
        new_cover_path: Option<Option<String>>,
        canonical_album_key: &str,
    ) -> Result<(), LibraryError> {
        let conn = self.conn.lock();
        match new_cover_path {
            Some(cover_opt) => {
                conn.execute(
                    "UPDATE tracks SET
                        title = ?2, artist = ?3, album_artist = ?4, album = ?5,
                        composer = ?6, year = ?7, genre = ?8, track_number = ?9,
                        disc_number = ?10, cover_path = ?11, canonical_album_key = ?12
                     WHERE id = ?1",
                    params![
                        track_id,
                        payload.title,
                        payload.artist,
                        payload.album_artist,
                        payload.album,
                        payload.composer,
                        payload.year,
                        payload.genre,
                        payload.track_number,
                        payload.disc_number,
                        cover_opt,
                        canonical_album_key,
                    ],
                )?;
            }
            None => {
                conn.execute(
                    "UPDATE tracks SET
                        title = ?2, artist = ?3, album_artist = ?4, album = ?5,
                        composer = ?6, year = ?7, genre = ?8, track_number = ?9,
                        disc_number = ?10, canonical_album_key = ?11
                     WHERE id = ?1",
                    params![
                        track_id,
                        payload.title,
                        payload.artist,
                        payload.album_artist,
                        payload.album,
                        payload.composer,
                        payload.year,
                        payload.genre,
                        payload.track_number,
                        payload.disc_number,
                        canonical_album_key,
                    ],
                )?;
            }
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
    iso_area, iso_track_index, iso_start_lsn, iso_end_lsn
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
    t.iso_area, t.iso_track_index, t.iso_start_lsn, t.iso_end_lsn";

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

const FRESH_V3_SCHEMA_SQL: &str = "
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
        modified_secs INTEGER NOT NULL DEFAULT 0
    );

    CREATE UNIQUE INDEX IF NOT EXISTS idx_tracks_unique_key
        ON tracks(path, COALESCE(cue_start_frame, -1), COALESCE(iso_area, ''), COALESCE(iso_track_index, -1));
    CREATE INDEX IF NOT EXISTS idx_tracks_album ON tracks(album_artist, album);
    CREATE INDEX IF NOT EXISTS idx_tracks_artist ON tracks(artist);
    CREATE INDEX IF NOT EXISTS idx_tracks_favorite ON tracks(is_favorite);
    CREATE INDEX IF NOT EXISTS idx_tracks_canonical_album ON tracks(canonical_album_key);
    CREATE INDEX IF NOT EXISTS idx_tracks_dr ON tracks(dr_score);
    CREATE INDEX IF NOT EXISTS idx_tracks_play_count ON tracks(play_count);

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

    PRAGMA user_version = 3;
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
