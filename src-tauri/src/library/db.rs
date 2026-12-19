//! SQLite music library index (`rusqlite`, WAL mode).

use std::collections::BTreeMap;
use std::path::Path;

use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};

use crate::library::{
    AlbumSummary, ArtistSummary, FolderNode, LibraryError, PlaylistSummary, TrackRecord,
};

/// Thread-safe SQLite database wrapper for Vesper's library index.
pub struct LibraryDb {
    conn: Mutex<Connection>,
}

impl LibraryDb {
    /// Opens or creates the SQLite library database at `path` (or `:memory:` in tests).
    pub fn open(path: &Path) -> Result<Self, LibraryError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS watched_folders (
                path TEXT PRIMARY KEY
            );

            CREATE TABLE IF NOT EXISTS tracks (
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

            CREATE INDEX IF NOT EXISTS idx_tracks_album ON tracks(album_artist, album);
            CREATE INDEX IF NOT EXISTS idx_tracks_artist ON tracks(artist);
            CREATE INDEX IF NOT EXISTS idx_tracks_favorite ON tracks(is_favorite);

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
            ",
        )?;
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
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Upserts a batch of scanned tracks in a single transaction while preserving `is_favorite`.
    pub fn upsert_tracks(&self, tracks: &[NewTrack]) -> Result<usize, LibraryError> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO tracks (
                    path, cue_start_frame, cue_end_frame, title, artist, album_artist, album,
                    track_number, disc_number, year, genre, codec, sample_rate, bit_depth,
                    channels, bitrate_kbps, duration_ms, cover_path, replay_gain_track_db,
                    replay_gain_album_db, replay_gain_peak, modified_secs
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                    ?15, ?16, ?17, ?18, ?19,
                    ?20, ?21, ?22
                )
                ON CONFLICT(path, cue_start_frame) DO UPDATE SET
                    cue_end_frame = excluded.cue_end_frame,
                    title = excluded.title,
                    artist = excluded.artist,
                    album_artist = excluded.album_artist,
                    album = excluded.album,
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
                    replay_gain_track_db = excluded.replay_gain_track_db,
                    replay_gain_album_db = excluded.replay_gain_album_db,
                    replay_gain_peak = excluded.replay_gain_peak,
                    modified_secs = excluded.modified_secs",
            )?;

            for t in tracks {
                stmt.execute(params![
                    t.path,
                    t.cue_start_frame.map(|v| v as i64),
                    t.cue_end_frame.map(|v| v as i64),
                    t.title,
                    t.artist,
                    t.album_artist,
                    t.album,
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
                    t.modified_secs,
                ])?;
            }
        }
        tx.commit()?;
        Ok(tracks.len())
    }

    /// Removes indexed tracks whose underlying files no longer exist on disk.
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
                COUNT(*), SUM(duration_ms), MAX(sample_rate), MAX(bit_depth), MAX(codec)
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
            })
        })?;
        collect_rows(rows)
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

    pub fn get_playlists(&self) -> Result<Vec<PlaylistSummary>, LibraryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT p.id, p.name, COUNT(pt.track_id)
             FROM playlists p
             LEFT JOIN playlist_tracks pt ON p.id = pt.playlist_id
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
        let trimmed = name.trim();
        let conn = self.conn.lock();
        conn.execute("INSERT INTO playlists (name) VALUES (?1)", params![trimmed])?;
        let id = conn.last_insert_rowid();
        Ok(PlaylistSummary {
            id,
            name: trimmed.to_owned(),
            track_count: 0,
        })
    }

    pub fn delete_playlist(&self, playlist_id: i64) -> Result<(), LibraryError> {
        self.conn
            .lock()
            .execute("DELETE FROM playlists WHERE id = ?1", params![playlist_id])?;
        Ok(())
    }

    pub fn add_track_to_playlist(&self, playlist_id: i64, track_id: i64) -> Result<(), LibraryError> {
        let conn = self.conn.lock();
        let next_pos: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(position), 0) + 1 FROM playlist_tracks WHERE playlist_id = ?1",
                params![playlist_id],
                |r| r.get(0),
            )
            .unwrap_or(1);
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
        let mut stmt = conn.prepare(
            "SELECT t.id, t.path, t.title, t.artist, t.album_artist, t.album,
                    t.track_number, t.disc_number, t.year, t.genre, t.codec,
                    t.sample_rate, t.bit_depth, t.channels, t.bitrate_kbps,
                    t.duration_ms, t.cover_path, t.is_favorite,
                    t.cue_start_frame, t.cue_end_frame,
                    t.replay_gain_track_db, t.replay_gain_album_db, t.replay_gain_peak
             FROM tracks t
             INNER JOIN playlist_tracks pt ON pt.track_id = t.id
             WHERE pt.playlist_id = ?1
             ORDER BY pt.position",
        )?;
        let rows = stmt.query_map(params![playlist_id], map_track_row)?;
        collect_rows(rows)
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
    pub replay_gain_track_db: Option<f64>,
    pub replay_gain_album_db: Option<f64>,
    pub replay_gain_peak: Option<f64>,
    pub modified_secs: i64,
}

const TRACK_SELECT: &str = "SELECT
    id, path, title, artist, album_artist, album,
    track_number, disc_number, year, genre, codec,
    sample_rate, bit_depth, channels, bitrate_kbps,
    duration_ms, cover_path, is_favorite,
    cue_start_frame, cue_end_frame,
    replay_gain_track_db, replay_gain_album_db, replay_gain_peak
 FROM tracks";

fn map_track_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<TrackRecord> {
    Ok(TrackRecord {
        id: r.get(0)?,
        path: r.get(1)?,
        title: r.get(2)?,
        artist: r.get(3)?,
        album_artist: r.get(4)?,
        album: r.get(5)?,
        track_number: r.get(6)?,
        disc_number: r.get(7)?,
        year: r.get(8)?,
        genre: r.get(9)?,
        codec: r.get(10)?,
        sample_rate: r.get::<_, i64>(11)? as u32,
        bit_depth: r.get::<_, i64>(12)? as u16,
        channels: r.get::<_, i64>(13)? as u16,
        bitrate_kbps: r.get::<_, Option<i64>>(14)?.map(|v| v as u32),
        duration_ms: r.get::<_, i64>(15)? as u64,
        cover_path: r.get(16)?,
        is_favorite: r.get::<_, i64>(17)? == 1,
        cue_start_frame: r.get::<_, Option<i64>>(18)?.map(|v| v as u64),
        cue_end_frame: r.get::<_, Option<i64>>(19)?.map(|v| v as u64),
        replay_gain_track_db: r.get(20)?,
        replay_gain_album_db: r.get(21)?,
        replay_gain_peak: r.get(22)?,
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
