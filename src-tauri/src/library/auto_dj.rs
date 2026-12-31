//! 100% local, offline Auto-DJ track selection engine.
//!
//! Operates strictly on SQLite (`library.sqlite`) and in-memory `TrackRecord`
//! metadata with a lightweight `SplitMix64` PRNG — zero network calls and zero
//! extra Cargo dependencies.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::library::db::LibraryDb;
use crate::library::{FocusFilter, TrackRecord};

static ENTROPY_COUNTER: AtomicU64 = AtomicU64::new(0x243f_6a88_85a3_08d3);

/// Lightweight deterministic PRNG (`SplitMix64`) used for Auto-DJ and shuffle.
#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    /// Creates a deterministic generator from an explicit seed.
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Creates a generator seeded from wall-clock time mixed with a monotonic counter.
    pub fn from_entropy() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64 ^ ((d.as_nanos() >> 64) as u64))
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        let seq = ENTROPY_COUNTER.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed);
        let mut seed = nanos ^ seq.rotate_left(17);
        seed = (seed ^ (seed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        seed = (seed ^ (seed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        Self {
            state: seed ^ (seed >> 31),
        }
    }

    /// Returns the next uniformly distributed 64-bit integer.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Returns a floating-point value uniformly distributed in `[0.0, 1.0)`.
    pub fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    /// Returns a value in `0..bound`, or `0` when `bound == 0`.
    pub fn next_usize(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        (self.next_u64() as usize) % bound
    }
}

/// Source pool backing Auto-DJ selection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AutoDjSource {
    #[default]
    AllLibrary,
    SmartPlaylist {
        id: i64,
    },
    Playlist {
        id: i64,
    },
    Folder {
        path: String,
    },
    Favorites,
}

/// Weighting strategy applied on top of local similarity scoring.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AutoDjSelectionMode {
    #[default]
    Balanced,
    PreferFavorites,
    Rediscover,
    RecentlyAdded,
    HighDynamicRange,
}

/// Granularity appended to the queue by Auto-DJ.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AutoDjUnit {
    #[default]
    Track,
    Album,
}

fn default_true() -> bool {
    true
}
fn default_initial_size() -> usize {
    10
}
fn default_maintain_upcoming() -> usize {
    5
}
fn default_retain_history() -> usize {
    20
}
fn default_min_artist_gap() -> usize {
    3
}
fn default_min_album_gap() -> usize {
    5
}
fn default_no_repeat_track_hours() -> u32 {
    24
}
fn default_same_genre_weight() -> f64 {
    0.50
}
fn default_era_proximity_weight() -> f64 {
    0.30
}
fn default_dr_proximity_weight() -> f64 {
    0.20
}
fn default_artist_bias() -> f64 {
    -0.25
}

/// Persisted configuration for Vesper's local Auto-DJ engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AutoDjConfig {
    pub enabled: bool,
    pub source: AutoDjSource,
    pub custom_filter: Option<FocusFilter>,
    pub selection_mode: AutoDjSelectionMode,
    pub unit: AutoDjUnit,
    #[serde(default = "default_initial_size")]
    pub initial_size: usize,
    #[serde(default = "default_maintain_upcoming")]
    pub maintain_upcoming: usize,
    #[serde(default = "default_retain_history")]
    pub retain_history: usize,
    #[serde(default = "default_min_artist_gap")]
    pub min_artist_gap: usize,
    #[serde(default = "default_min_album_gap")]
    pub min_album_gap: usize,
    #[serde(default = "default_no_repeat_track_hours")]
    pub no_repeat_track_hours: u32,
    #[serde(default = "default_true")]
    pub similarity_enabled: bool,
    #[serde(default = "default_same_genre_weight")]
    pub same_genre_weight: f64,
    #[serde(default = "default_era_proximity_weight")]
    pub era_proximity_weight: f64,
    #[serde(default = "default_dr_proximity_weight")]
    pub dr_proximity_weight: f64,
    pub same_sample_rate_family: bool,
    #[serde(default = "default_artist_bias")]
    pub artist_bias: f64,
}

impl Default for AutoDjConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            source: AutoDjSource::AllLibrary,
            custom_filter: None,
            selection_mode: AutoDjSelectionMode::Balanced,
            unit: AutoDjUnit::Track,
            initial_size: default_initial_size(),
            maintain_upcoming: default_maintain_upcoming(),
            retain_history: default_retain_history(),
            min_artist_gap: default_min_artist_gap(),
            min_album_gap: default_min_album_gap(),
            no_repeat_track_hours: default_no_repeat_track_hours(),
            similarity_enabled: default_true(),
            same_genre_weight: default_same_genre_weight(),
            era_proximity_weight: default_era_proximity_weight(),
            dr_proximity_weight: default_dr_proximity_weight(),
            same_sample_rate_family: false,
            artist_bias: default_artist_bias(),
        }
    }
}

impl AutoDjConfig {
    /// Clamps numeric settings to safe, sensible bounds.
    pub fn sanitized(mut self) -> Self {
        self.initial_size = self.initial_size.clamp(1, 100);
        self.maintain_upcoming = self.maintain_upcoming.clamp(1, 50);
        self.retain_history = self.retain_history.clamp(0, 200);
        self.min_artist_gap = self.min_artist_gap.clamp(0, 50);
        self.min_album_gap = self.min_album_gap.clamp(0, 50);
        self.no_repeat_track_hours = self.no_repeat_track_hours.clamp(0, 720);
        self.same_genre_weight = sanitize_unit(self.same_genre_weight, default_same_genre_weight());
        self.era_proximity_weight =
            sanitize_unit(self.era_proximity_weight, default_era_proximity_weight());
        self.dr_proximity_weight =
            sanitize_unit(self.dr_proximity_weight, default_dr_proximity_weight());
        self.artist_bias = if self.artist_bias.is_finite() {
            self.artist_bias.clamp(-1.0, 1.0)
        } else {
            default_artist_bias()
        };
        self
    }
}

fn sanitize_unit(v: f64, fallback: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

/// Sample-rate clock family used to minimize DAC relay clicks when enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleRateFamily {
    Family44k,
    Family48k,
    Other(u32),
}

/// Classifies a PCM or DSD sample rate into the 44.1 kHz family, 48 kHz family, or other.
pub fn sample_rate_family(sr: u32) -> SampleRateFamily {
    if sr == 22_050 || (sr > 0 && sr.is_multiple_of(44_100)) {
        SampleRateFamily::Family44k
    } else if sr == 24_000 || (sr > 0 && sr.is_multiple_of(48_000)) {
        SampleRateFamily::Family48k
    } else {
        SampleRateFamily::Other(sr)
    }
}

/// In-memory equivalent of `LibraryDb::query_tracks_focus`.
pub fn matches_focus_filter(track: &TrackRecord, filter: &FocusFilter) -> bool {
    if !filter.codecs.is_empty() {
        let codec_upper = track.codec.to_ascii_uppercase();
        if !filter
            .codecs
            .iter()
            .any(|c| c.to_ascii_uppercase() == codec_upper)
        {
            return false;
        }
    }
    if let Some(v) = filter.min_bit_depth
        && track.bit_depth < v
    {
        return false;
    }
    if let Some(v) = filter.max_bit_depth
        && track.bit_depth > v
    {
        return false;
    }
    if let Some(v) = filter.min_sample_rate
        && track.sample_rate < v
    {
        return false;
    }
    if let Some(v) = filter.max_sample_rate
        && track.sample_rate > v
    {
        return false;
    }
    if let Some(v) = filter.min_dr {
        match track.dr_score {
            Some(dr) if dr >= v => {}
            _ => return false,
        }
    }
    if let Some(v) = filter.max_dr {
        match track.dr_score {
            Some(dr) if dr <= v => {}
            _ => return false,
        }
    }
    if let Some(v) = filter.min_year {
        match track.year {
            Some(y) if y >= v => {}
            _ => return false,
        }
    }
    if let Some(v) = filter.max_year {
        match track.year {
            Some(y) if y <= v => {}
            _ => return false,
        }
    }
    if !filter.genres.is_empty() {
        let track_genre = track
            .genre
            .as_deref()
            .map(|g| g.to_ascii_lowercase())
            .unwrap_or_default();
        if !filter
            .genres
            .iter()
            .any(|g| g.to_ascii_lowercase() == track_genre)
        {
            return false;
        }
    }
    if filter.only_favorites && !track.is_favorite {
        return false;
    }
    if filter.only_hires && !(track.bit_depth >= 24 || track.sample_rate > 48_000) {
        return false;
    }
    if filter.only_dsd {
        let codec_upper = track.codec.to_ascii_uppercase();
        if !matches!(codec_upper.as_str(), "DSF" | "DFF" | "SACD") {
            return false;
        }
    }
    if let Some(v) = filter.min_play_count
        && track.play_count < v
    {
        return false;
    }
    true
}

/// Loads the candidate pool from SQLite for `config.source`, applying `custom_filter` if present.
pub fn resolve_source_pool(
    db: &LibraryDb,
    config: &AutoDjConfig,
) -> Result<Vec<TrackRecord>, String> {
    let mut tracks = match &config.source {
        AutoDjSource::AllLibrary => db.get_all_tracks(),
        AutoDjSource::SmartPlaylist { id } => db.get_smart_playlist_tracks(*id),
        AutoDjSource::Playlist { id } => db.get_playlist_tracks(*id),
        AutoDjSource::Folder { path } => db.get_tracks_in_folder(path),
        AutoDjSource::Favorites => db.get_favorite_tracks(),
    }
    .map_err(|e| format!("failed to load Auto-DJ source pool: {e}"))?;

    tracks.retain(|t| !t.exclude_from_auto_dj);
    if let Some(ref filter) = config.custom_filter {
        tracks.retain(|t| matches_focus_filter(t, filter));
    }
    Ok(tracks)
}

/// Returns current UNIX epoch time in seconds.
pub fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Selects up to `count` upcoming tracks (or complete albums when `unit == Album`).
///
/// Uses 4-tier graceful relaxation so small libraries/playlists never stall.
/// Returns `Err` only when `pool` is empty.
pub fn select_upcoming_tracks(
    pool: &[TrackRecord],
    context_history: &[TrackRecord],
    upcoming_ids: &HashSet<i64>,
    count: usize,
    config: &AutoDjConfig,
    now_secs: i64,
    rng: &mut SplitMix64,
) -> Result<Vec<TrackRecord>, String> {
    let eligible: Vec<TrackRecord> = pool
        .iter()
        .filter(|t| !t.exclude_from_auto_dj)
        .cloned()
        .collect();
    if eligible.is_empty() {
        return Err("Auto-DJ source pool is empty".to_owned());
    }
    if count == 0 {
        return Ok(Vec::new());
    }

    let id_range = pool_id_range(&eligible);
    let mut recent: Vec<TrackRecord> = context_history.to_vec();
    let mut queued: HashSet<i64> = upcoming_ids.clone();

    match config.unit {
        AutoDjUnit::Track => {
            let mut chosen = Vec::with_capacity(count);
            for _ in 0..count {
                let seed = recent.last();
                let picked = pick_next_track(
                    &eligible, &recent, &queued, seed, config, now_secs, id_range, rng,
                );
                let Some(track) = picked else {
                    break;
                };
                queued.insert(track.id);
                recent.push(track.clone());
                chosen.push(track.clone());
            }
            Ok(chosen)
        }
        AutoDjUnit::Album => {
            let albums = group_and_sort_albums(&eligible);
            if albums.is_empty() {
                return Err("Auto-DJ source pool is empty".to_owned());
            }
            let mut chosen = Vec::new();
            while chosen.len() < count {
                let seed = recent.last();
                let Some(album_tracks) = pick_next_album(
                    &albums, &recent, &queued, seed, config, now_secs, id_range, rng,
                ) else {
                    break;
                };
                for &t in album_tracks {
                    queued.insert(t.id);
                    recent.push(t.clone());
                    chosen.push(t.clone());
                }
            }
            Ok(chosen)
        }
    }
}

fn pool_id_range(pool: &[TrackRecord]) -> (i64, i64) {
    let mut min_id = i64::MAX;
    let mut max_id = i64::MIN;
    for t in pool {
        if t.id < min_id {
            min_id = t.id;
        }
        if t.id > max_id {
            max_id = t.id;
        }
    }
    (min_id, max_id)
}

struct RecentContext {
    immediate_prev_id: Option<i64>,
    recent_ids: HashSet<i64>,
    recent_artists: HashSet<String>,
    recent_albums: HashSet<(String, String)>,
}

impl RecentContext {
    fn from_slice(recent: &[TrackRecord], config: &AutoDjConfig) -> Self {
        let immediate_prev_id = recent.last().map(|t| t.id);
        let recent_ids = recent.iter().map(|r| r.id).collect();
        let recent_artists = if config.min_artist_gap > 0 {
            recent
                .iter()
                .rev()
                .take(config.min_artist_gap)
                .map(norm_artist_key)
                .filter(|k| !k.is_empty())
                .collect()
        } else {
            HashSet::new()
        };
        let recent_albums = if config.min_album_gap > 0 {
            recent
                .iter()
                .rev()
                .take(config.min_album_gap)
                .map(norm_album_key)
                .filter(|k| !k.1.is_empty())
                .collect()
        } else {
            HashSet::new()
        };
        Self {
            immediate_prev_id,
            recent_ids,
            recent_artists,
            recent_albums,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn pick_next_track<'a>(
    pool: &'a [TrackRecord],
    recent: &[TrackRecord],
    queued: &HashSet<i64>,
    seed: Option<&TrackRecord>,
    config: &AutoDjConfig,
    now_secs: i64,
    id_range: (i64, i64),
    rng: &mut SplitMix64,
) -> Option<&'a TrackRecord> {
    let ctx = RecentContext::from_slice(recent, config);

    // 4-tier Graceful Relaxation: strict -> relax album/hours -> relax artist/family -> any
    for tier in 0..=3 {
        let candidates: Vec<&'a TrackRecord> = pool
            .iter()
            .filter(|t| {
                track_passes_tier(t, &ctx, queued, seed, config, now_secs, tier)
            })
            .collect();
        if !candidates.is_empty() {
            let weights: Vec<f64> = candidates
                .iter()
                .map(|t| score_track(t, seed, config, id_range))
                .collect();
            let idx = roulette_select(&weights, rng);
            return candidates.get(idx).copied();
        }
    }

    // Ultimate fallback if immediate_prev_id was the only item in a 1-track pool.
    pool.first()
}

#[allow(clippy::too_many_arguments)]
fn track_passes_tier(
    track: &TrackRecord,
    ctx: &RecentContext,
    queued: &HashSet<i64>,
    seed: Option<&TrackRecord>,
    config: &AutoDjConfig,
    now_secs: i64,
    tier: u8,
) -> bool {
    if tier < 3 {
        if queued.contains(&track.id) {
            return false;
        }
        if ctx.immediate_prev_id == Some(track.id) {
            return false;
        }
    } else {
        // Tier 3 avoids repeating the exact immediate previous track whenever another exists.
        return pool_has_other_than(ctx.immediate_prev_id, track.id);
    }

    if tier <= 1 {
        if config.same_sample_rate_family
            && let Some(s) = seed
            && sample_rate_family(track.sample_rate) != sample_rate_family(s.sample_rate)
        {
            return false;
        }
        if !ctx.recent_artists.is_empty() {
            let key = norm_artist_key(track);
            if !key.is_empty() && ctx.recent_artists.contains(&key) {
                return false;
            }
        }
    }

    if tier == 0 {
        if !ctx.recent_albums.is_empty() {
            let key = norm_album_key(track);
            if !key.1.is_empty() && ctx.recent_albums.contains(&key) {
                return false;
            }
        }
        if config.no_repeat_track_hours > 0
            && violates_no_repeat_hours(track, &ctx.recent_ids, config.no_repeat_track_hours, now_secs)
        {
            return false;
        }
    }

    true
}

fn pool_has_other_than(prev_id: Option<i64>, candidate_id: i64) -> bool {
    prev_id != Some(candidate_id)
}

fn norm_artist_key(track: &TrackRecord) -> String {
    let raw = if !track.artist.trim().is_empty() {
        track.artist.as_str()
    } else {
        track.album_artist.as_str()
    };
    raw.trim().to_lowercase()
}

fn norm_album_key(track: &TrackRecord) -> (String, String) {
    let artist = if !track.album_artist.trim().is_empty() {
        track.album_artist.trim().to_lowercase()
    } else {
        track.artist.trim().to_lowercase()
    };
    (artist, track.album.trim().to_lowercase())
}

fn violates_no_repeat_hours(
    track: &TrackRecord,
    recent_ids: &HashSet<i64>,
    hours: u32,
    now_secs: i64,
) -> bool {
    if recent_ids.contains(&track.id) {
        return true;
    }
    if let Some(last_played) = track.last_played_at {
        let window_secs = (hours as i64).saturating_mul(3600);
        if now_secs.saturating_sub(last_played) < window_secs {
            return true;
        }
    }
    false
}

fn group_and_sort_albums(pool: &[TrackRecord]) -> Vec<Vec<&TrackRecord>> {
    let mut groups: BTreeMap<(String, String), Vec<&TrackRecord>> = BTreeMap::new();
    for t in pool {
        groups.entry(norm_album_key(t)).or_default().push(t);
    }
    let mut albums: Vec<Vec<&TrackRecord>> = groups.into_values().collect();
    for tracks in &mut albums {
        tracks.sort_by(|a, b| {
            a.disc_number
                .unwrap_or(1)
                .cmp(&b.disc_number.unwrap_or(1))
                .then_with(|| {
                    a.track_number
                        .unwrap_or(u32::MAX)
                        .cmp(&b.track_number.unwrap_or(u32::MAX))
                })
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        });
    }
    albums
}

#[allow(clippy::too_many_arguments)]
fn pick_next_album<'a>(
    albums: &'a [Vec<&'a TrackRecord>],
    recent: &[TrackRecord],
    queued: &HashSet<i64>,
    seed: Option<&TrackRecord>,
    config: &AutoDjConfig,
    now_secs: i64,
    id_range: (i64, i64),
    rng: &mut SplitMix64,
) -> Option<&'a [&'a TrackRecord]> {
    let prev_album_key = seed.map(norm_album_key);
    let ctx = RecentContext::from_slice(recent, config);

    for tier in 0..=3 {
        let candidates: Vec<&'a Vec<&'a TrackRecord>> = albums
            .iter()
            .filter(|alb| {
                let Some(first) = alb.first() else {
                    return false;
                };
                if tier < 3 {
                    if alb.iter().any(|t| queued.contains(&t.id)) {
                        return false;
                    }
                    if prev_album_key.as_ref() == Some(&norm_album_key(first)) {
                        return false;
                    }
                }
                if tier <= 1 {
                    if config.same_sample_rate_family
                        && let Some(s) = seed
                        && sample_rate_family(first.sample_rate)
                            != sample_rate_family(s.sample_rate)
                    {
                        return false;
                    }
                    if !ctx.recent_artists.is_empty() {
                        let key = norm_artist_key(first);
                        if !key.is_empty() && ctx.recent_artists.contains(&key) {
                            return false;
                        }
                    }
                }
                if tier == 0 {
                    if !ctx.recent_albums.is_empty() {
                        let key = norm_album_key(first);
                        if !key.1.is_empty() && ctx.recent_albums.contains(&key) {
                            return false;
                        }
                    }
                    if config.no_repeat_track_hours > 0
                        && alb.iter().any(|t| {
                            violates_no_repeat_hours(
                                t,
                                &ctx.recent_ids,
                                config.no_repeat_track_hours,
                                now_secs,
                            )
                        })
                    {
                        return false;
                    }
                }
                true
            })
            .collect();

        if !candidates.is_empty() {
            let weights: Vec<f64> = candidates
                .iter()
                .map(|alb| {
                    let sum: f64 = alb
                        .iter()
                        .map(|t| score_track(t, seed, config, id_range))
                        .sum();
                    (sum / alb.len().max(1) as f64).max(0.01)
                })
                .collect();
            let idx = roulette_select(&weights, rng);
            return candidates.get(idx).map(|v| v.as_slice());
        }
    }

    albums.first().map(|v| v.as_slice())
}

fn score_track(
    track: &TrackRecord,
    seed: Option<&TrackRecord>,
    config: &AutoDjConfig,
    id_range: (i64, i64),
) -> f64 {
    let mode_mult = match config.selection_mode {
        AutoDjSelectionMode::Balanced => 1.0,
        AutoDjSelectionMode::PreferFavorites => {
            if track.is_favorite {
                3.0
            } else {
                0.7
            }
        }
        AutoDjSelectionMode::Rediscover => {
            let base = 1.0 / (1.0 + track.play_count as f64);
            if track.play_count == 0 {
                base * 1.35
            } else {
                base
            }
        }
        AutoDjSelectionMode::RecentlyAdded => {
            let (min_id, max_id) = id_range;
            if max_id <= min_id {
                1.0
            } else {
                let rank = ((track.id - min_id) as f64 / (max_id - min_id) as f64).clamp(0.0, 1.0);
                0.3 + 2.7 * rank
            }
        }
        AutoDjSelectionMode::HighDynamicRange => match track.dr_score {
            Some(dr) if dr >= 12 => 3.2,
            Some(dr) if dr >= 10 => 2.4,
            Some(dr) if dr >= 8 => 1.0,
            Some(_) => 0.35,
            None => 0.6,
        },
    };

    let mut sim_mult = 1.0;
    let mut artist_mult = 1.0;

    if let Some(s) = seed {
        if config.similarity_enabled {
            let genre_sim = genre_jaccard(track.genre.as_deref(), s.genre.as_deref());
            let era_sim = match (track.year, s.year) {
                (Some(y1), Some(y2)) => (-((y1 as f64 - y2 as f64).abs()) / 10.0).exp(),
                _ => 0.0,
            };
            let dr_sim = match (track.dr_score, s.dr_score) {
                (Some(d1), Some(d2)) => (-((d1 as f64 - d2 as f64).abs()) / 4.0).exp(),
                _ => 0.0,
            };
            sim_mult = 1.0
                + genre_sim * config.same_genre_weight * 2.5
                + era_sim * config.era_proximity_weight * 2.0
                + dr_sim * config.dr_proximity_weight * 1.8;
        }

        let same_artist = !norm_artist_key(s).is_empty() && norm_artist_key(track) == norm_artist_key(s);
        if same_artist {
            if config.artist_bias >= 0.0 {
                artist_mult = 1.0 + config.artist_bias * 2.5;
            } else {
                artist_mult = (1.0 + config.artist_bias * 0.85).max(0.05);
            }
        }
    }

    (mode_mult * sim_mult * artist_mult).max(0.01)
}

fn genre_jaccard(a: Option<&str>, b: Option<&str>) -> f64 {
    let ta = tokenize_genres(a);
    let tb = tokenize_genres(b);
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    let inter = ta.intersection(&tb).count();
    let union = ta.union(&tb).count();
    if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    }
}

fn tokenize_genres(raw: Option<&str>) -> HashSet<String> {
    let Some(s) = raw else {
        return HashSet::new();
    };
    s.split([',', ';', '/', '&'])
        .map(|part| part.trim().to_lowercase())
        .filter(|part| !part.is_empty())
        .collect()
}

fn roulette_select(weights: &[f64], rng: &mut SplitMix64) -> usize {
    if weights.len() <= 1 {
        return 0;
    }
    let total: f64 = weights.iter().copied().filter(|w| *w > 0.0 && w.is_finite()).sum();
    if total <= 0.0 || !total.is_finite() {
        return rng.next_usize(weights.len());
    }
    let mut target = rng.next_f64() * total;
    for (i, &w) in weights.iter().enumerate() {
        if w > 0.0 && w.is_finite() {
            if target < w {
                return i;
            }
            target -= w;
        }
    }
    weights.len() - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_track(
        id: i64,
        title: &str,
        artist: &str,
        album: &str,
        sample_rate: u32,
        disc: Option<u32>,
        track_no: Option<u32>,
    ) -> TrackRecord {
        TrackRecord {
            id,
            path: format!("C:\\Music\\{album}\\{id}.flac"),
            title: title.to_owned(),
            artist: artist.to_owned(),
            album_artist: artist.to_owned(),
            album: album.to_owned(),
            composer: None,
            track_number: track_no,
            disc_number: disc,
            year: Some(2020),
            genre: Some("Jazz".to_owned()),
            codec: "FLAC".to_owned(),
            sample_rate,
            bit_depth: 24,
            channels: 2,
            bitrate_kbps: Some(1500),
            duration_ms: 210_000,
            cover_path: None,
            is_favorite: false,
            cue_start_frame: None,
            cue_end_frame: None,
            replay_gain_track_db: None,
            replay_gain_album_db: None,
            replay_gain_peak: None,
            true_peak_dbtp: None,
            dr_score: Some(10),
            album_dr_score: Some(10),
            canonical_album_key: None,
            edition_label: None,
            play_count: 0,
            last_played_at: None,
            booklet_path: None,
            iso_area: None,
            iso_track_index: None,
            iso_start_lsn: None,
            iso_end_lsn: None,
            exclude_from_auto_dj: false,
        }
    }

    #[test]
    fn splitmix64_is_deterministic_with_fixed_seed() {
        let mut a = SplitMix64::new(0x1234_5678_9abc_def0);
        let mut b = SplitMix64::new(0x1234_5678_9abc_def0);
        for _ in 0..32 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        let mut c = SplitMix64::new(42);
        let v = c.next_f64();
        assert!((0.0..1.0).contains(&v));
        assert_eq!(c.next_usize(0), 0);
    }

    #[test]
    fn anti_repeat_enforces_artist_album_and_hours_gaps() {
        let now = 1_700_000_000;
        let mut seed = mk_track(1, "Seed", "ArtistA", "AlbumA", 48_000, Some(1), Some(1));
        seed.last_played_at = Some(now - 60);
        let mut same_artist = mk_track(2, "SameArt", "ArtistA", "AlbumX", 48_000, Some(1), Some(1));
        same_artist.last_played_at = None;
        let mut same_album = mk_track(3, "SameAlb", "ArtistB", "AlbumA", 48_000, Some(1), Some(2));
        same_album.album_artist = "ArtistA".to_owned();
        same_album.last_played_at = None;
        let mut recent_track = mk_track(4, "Recent", "ArtistC", "AlbumC", 48_000, Some(1), Some(1));
        recent_track.last_played_at = Some(now - 3600); // 1h ago < 24h
        let mut valid_track = mk_track(5, "Valid", "ArtistD", "AlbumD", 48_000, Some(1), Some(1));
        valid_track.last_played_at = Some(now - 48 * 3600); // 48h ago > 24h

        let pool = vec![
            seed.clone(),
            same_artist,
            same_album,
            recent_track,
            valid_track,
        ];
        let cfg = AutoDjConfig {
            enabled: true,
            min_artist_gap: 3,
            min_album_gap: 5,
            no_repeat_track_hours: 24,
            ..Default::default()
        };
        let mut rng = SplitMix64::new(7);
        let picked = select_upcoming_tracks(&pool, &[seed], &HashSet::new(), 1, &cfg, now, &mut rng)
            .expect("should pick valid track");
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].id, 5);
    }

    #[test]
    fn graceful_relaxation_handles_tiny_pools_1_to_3_tracks() {
        let now = 1_700_000_000;
        let cfg = AutoDjConfig {
            enabled: true,
            min_artist_gap: 5,
            min_album_gap: 5,
            no_repeat_track_hours: 48,
            ..Default::default()
        };
        let mut rng = SplitMix64::new(99);

        // Empty pool must error.
        let empty = select_upcoming_tracks(&[], &[], &HashSet::new(), 3, &cfg, now, &mut rng);
        assert!(empty.is_err());

        // 1-track pool still yields requested count without stalling.
        let one = vec![mk_track(1, "Only", "A", "Alb", 44_100, Some(1), Some(1))];
        let res1 = select_upcoming_tracks(&one, &one, &HashSet::new(), 3, &cfg, now, &mut rng)
            .expect("1-track pool should relax");
        assert_eq!(res1.len(), 3);
        assert!(res1.iter().all(|t| t.id == 1));

        // 2-track pool alternates cleanly without stalling.
        let two = vec![
            mk_track(1, "T1", "A", "Alb", 44_100, Some(1), Some(1)),
            mk_track(2, "T2", "A", "Alb", 44_100, Some(1), Some(2)),
        ];
        let res2 = select_upcoming_tracks(
            &two,
            std::slice::from_ref(&two[0]),
            &HashSet::new(),
            4,
            &cfg,
            now,
            &mut rng,
        )
        .expect("2-track pool should relax");
        assert_eq!(res2.len(), 4);
        assert_eq!(res2[0].id, 2);

        // 3-track pool succeeds too.
        let three = vec![
            mk_track(1, "T1", "A", "Alb", 44_100, Some(1), Some(1)),
            mk_track(2, "T2", "A", "Alb", 44_100, Some(1), Some(2)),
            mk_track(3, "T3", "A", "Alb", 44_100, Some(1), Some(3)),
        ];
        let res3 = select_upcoming_tracks(&three, &[], &HashSet::new(), 5, &cfg, now, &mut rng)
            .expect("3-track pool should relax");
        assert_eq!(res3.len(), 5);
    }

    #[test]
    fn same_sample_rate_family_locks_44k_vs_48k_families() {
        assert_eq!(sample_rate_family(44_100), SampleRateFamily::Family44k);
        assert_eq!(sample_rate_family(88_200), SampleRateFamily::Family44k);
        assert_eq!(sample_rate_family(176_400), SampleRateFamily::Family44k);
        assert_eq!(sample_rate_family(2_822_400), SampleRateFamily::Family44k);
        assert_eq!(sample_rate_family(48_000), SampleRateFamily::Family48k);
        assert_eq!(sample_rate_family(96_000), SampleRateFamily::Family48k);
        assert_eq!(sample_rate_family(192_000), SampleRateFamily::Family48k);
        assert_eq!(sample_rate_family(768_000), SampleRateFamily::Family48k);

        let seed = mk_track(1, "S", "A", "AA", 44_100, Some(1), Some(1));
        let t_48 = mk_track(2, "F48", "B", "BB", 96_000, Some(1), Some(1));
        let t_88 = mk_track(3, "F88", "C", "CC", 88_200, Some(1), Some(1));
        let pool = vec![seed.clone(), t_48, t_88];

        let cfg = AutoDjConfig {
            enabled: true,
            same_sample_rate_family: true,
            min_artist_gap: 0,
            min_album_gap: 0,
            no_repeat_track_hours: 0,
            ..Default::default()
        };
        let mut rng = SplitMix64::new(123);
        let picked = select_upcoming_tracks(&pool, &[seed], &HashSet::new(), 1, &cfg, 0, &mut rng)
            .expect("should select matching sample rate family");
        assert_eq!(picked[0].id, 3);
    }

    #[test]
    fn album_unit_preserves_disc_and_track_order() {
        let seed = mk_track(1, "Intro", "SeedArtist", "SeedAlbum", 44_100, Some(1), Some(1));
        // Intentionally shuffled insertion order across two discs.
        let pool = vec![
            seed.clone(),
            mk_track(13, "D2T2", "NextArtist", "NextAlbum", 44_100, Some(2), Some(2)),
            mk_track(11, "D1T2", "NextArtist", "NextAlbum", 44_100, Some(1), Some(2)),
            mk_track(12, "D2T1", "NextArtist", "NextAlbum", 44_100, Some(2), Some(1)),
            mk_track(10, "D1T1", "NextArtist", "NextAlbum", 44_100, Some(1), Some(1)),
        ];
        let cfg = AutoDjConfig {
            enabled: true,
            unit: AutoDjUnit::Album,
            min_artist_gap: 1,
            min_album_gap: 1,
            no_repeat_track_hours: 0,
            ..Default::default()
        };
        let mut rng = SplitMix64::new(55);
        let picked = select_upcoming_tracks(&pool, &[seed], &HashSet::new(), 4, &cfg, 0, &mut rng)
            .expect("album pick should succeed");
        let order: Vec<i64> = picked.iter().map(|t| t.id).collect();
        assert_eq!(order, vec![10, 11, 12, 13]);
    }

    #[test]
    fn selection_modes_and_similarity_bias_weights() {
        let mut seed = mk_track(1, "Seed", "ArtistA", "AlbA", 44_100, Some(1), Some(1));
        seed.genre = Some("Jazz, Fusion".to_owned());
        seed.year = Some(1975);
        seed.dr_score = Some(14);

        let mut close_hi_dr = mk_track(2, "Close", "ArtistB", "AlbB", 44_100, Some(1), Some(1));
        close_hi_dr.genre = Some("Jazz, Fusion".to_owned());
        close_hi_dr.year = Some(1976);
        close_hi_dr.dr_score = Some(13);
        close_hi_dr.is_favorite = true;
        close_hi_dr.play_count = 0;

        let mut far_low_dr = mk_track(3, "Far", "ArtistC", "AlbC", 44_100, Some(1), Some(1));
        far_low_dr.genre = Some("EDM".to_owned());
        far_low_dr.year = Some(2024);
        far_low_dr.dr_score = Some(4);
        far_low_dr.is_favorite = false;
        far_low_dr.play_count = 20;

        let hdr_cfg = AutoDjConfig {
            selection_mode: AutoDjSelectionMode::HighDynamicRange,
            similarity_enabled: true,
            ..Default::default()
        };
        let id_range = (1, 3);
        let s_close = score_track(&close_hi_dr, Some(&seed), &hdr_cfg, id_range);
        let s_far = score_track(&far_low_dr, Some(&seed), &hdr_cfg, id_range);
        assert!(s_close > s_far * 10.0);

        let fav_cfg = AutoDjConfig {
            selection_mode: AutoDjSelectionMode::PreferFavorites,
            similarity_enabled: false,
            ..Default::default()
        };
        assert!(
            score_track(&close_hi_dr, Some(&seed), &fav_cfg, id_range)
                > score_track(&far_low_dr, Some(&seed), &fav_cfg, id_range)
        );

        let red_cfg = AutoDjConfig {
            selection_mode: AutoDjSelectionMode::Rediscover,
            similarity_enabled: false,
            ..Default::default()
        };
        assert!(
            score_track(&close_hi_dr, Some(&seed), &red_cfg, id_range)
                > score_track(&far_low_dr, Some(&seed), &red_cfg, id_range)
        );
    }

    #[test]
    fn focus_filter_matches_expected_tracks() {
        let mut t = mk_track(1, "Hi", "A", "Alb", 96_000, Some(1), Some(1));
        t.dr_score = Some(12);
        t.year = Some(2019);
        t.genre = Some("Classical".to_owned());
        t.is_favorite = true;
        t.play_count = 4;

        let f = FocusFilter {
            codecs: vec!["flac".to_owned()],
            min_bit_depth: Some(24),
            min_sample_rate: Some(88_200),
            min_dr: Some(10),
            min_year: Some(2010),
            max_year: Some(2025),
            genres: vec!["classical".to_owned()],
            only_favorites: true,
            only_hires: true,
            min_play_count: Some(2),
            ..Default::default()
        };
        assert!(matches_focus_filter(&t, &f));

        let mut dsd_only = f;
        dsd_only.only_dsd = true;
        assert!(!matches_focus_filter(&t, &dsd_only));
    }

    #[test]
    fn tier3_never_repeats_immediate_prev_on_two_track_pool() {
        let t1 = mk_track(1, "One", "A", "Alb", 44_100, Some(1), Some(1));
        let t2 = mk_track(2, "Two", "A", "Alb", 44_100, Some(2), Some(1));
        let pool = vec![t1.clone(), t2.clone()];
        let queued: HashSet<i64> = [1, 2].into_iter().collect();
        let cfg = AutoDjConfig::default();

        for seed in 0..32 {
            let mut rng = SplitMix64::new(seed);
            let picked = pick_next_track(
                &pool,
                std::slice::from_ref(&t1),
                &queued,
                Some(&t1),
                &cfg,
                1_700_000_000,
                (1, 2),
                &mut rng,
            )
            .expect("must pick a track");
            assert_eq!(picked.id, 2, "Tier 3 must not repeat immediate prev track 1");
        }
    }

    #[test]
    fn excluded_tracks_and_albums_never_appear_in_auto_dj_output() {
        let mut t1 = mk_track(1, "Keep1", "A", "Alb1", 44_100, Some(1), Some(1));
        let mut t2 = mk_track(2, "SweepTest", "Test", "TestAlb", 44_100, Some(1), Some(1));
        t2.exclude_from_auto_dj = true;
        let mut t3 = mk_track(3, "MixedKeep", "B", "MixedAlb", 44_100, Some(1), Some(1));
        let mut t4 = mk_track(4, "MixedExcl", "B", "MixedAlb", 44_100, Some(2), Some(1));
        t4.exclude_from_auto_dj = true;
        t1.id = 1;
        t3.id = 3;

        let pool = vec![t1.clone(), t2, t3, t4];
        let mut rng = SplitMix64::new(42);
        let picked_tracks = select_upcoming_tracks(
            &pool,
            &[],
            &HashSet::new(),
            10,
            &AutoDjConfig {
                unit: AutoDjUnit::Track,
                ..Default::default()
            },
            1_700_000_000,
            &mut rng,
        )
        .expect("select track unit");
        assert!(picked_tracks.iter().all(|t| !t.exclude_from_auto_dj));
        assert!(picked_tracks.iter().all(|t| t.id == 1 || t.id == 3));

        let picked_albums = select_upcoming_tracks(
            &pool,
            &[],
            &HashSet::new(),
            6,
            &AutoDjConfig {
                unit: AutoDjUnit::Album,
                ..Default::default()
            },
            1_700_000_000,
            &mut rng,
        )
        .expect("select album unit");
        assert!(picked_albums.iter().all(|t| !t.exclude_from_auto_dj));
        assert!(picked_albums.iter().all(|t| t.id == 1 || t.id == 3));

        // When every track in the pool is excluded, return Err instead of picking excluded tracks.
        let mut only_excl = t1;
        only_excl.exclude_from_auto_dj = true;
        assert!(
            select_upcoming_tracks(
                &[only_excl],
                &[],
                &HashSet::new(),
                1,
                &AutoDjConfig::default(),
                1_700_000_000,
                &mut rng,
            )
            .is_err()
        );
    }
}
