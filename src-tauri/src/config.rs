//! Persistent JSON configuration for audio settings and watched library folders.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::audio::AudioConfig;
use crate::library::auto_dj::AutoDjConfig;
use crate::platform::taskbar_island::TaskbarIslandConfig;
use crate::state::{QueueOrigin, RepeatMode};

/// Maximum number of queue track IDs persisted in `last_session`.
pub const MAX_SESSION_QUEUE_IDS: usize = 200;

/// Compact snapshot of the user's previous listening session restored in `Paused` state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastSessionState {
    pub track_ids: Vec<i64>,
    /// Queue provenance (`User` vs `AutoDj`) aligned 1:1 with `track_ids`.
    /// Defaults to empty for v0.4.16 configs (treated as `QueueOrigin::User`).
    #[serde(default)]
    pub origins: Vec<QueueOrigin>,
    pub current_index: usize,
    pub position_ms: u64,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default)]
    pub repeat: RepeatMode,
}

impl LastSessionState {
    /// Builds a bounded session snapshot anchored around `current_index` so large queues
    /// stay compact inside `config.json` (at most [`MAX_SESSION_QUEUE_IDS`] entries).
    pub fn from_queue(
        track_ids: &[i64],
        current_index: usize,
        position_ms: u64,
        shuffle: bool,
        repeat: RepeatMode,
    ) -> Option<Self> {
        let entries: Vec<(i64, QueueOrigin)> = track_ids
            .iter()
            .copied()
            .map(|id| (id, QueueOrigin::User))
            .collect();
        Self::from_entries(&entries, current_index, position_ms, shuffle, repeat)
    }

    /// Builds a bounded session snapshot preserving per-track [`QueueOrigin`] provenance.
    pub fn from_entries(
        entries: &[(i64, QueueOrigin)],
        current_index: usize,
        position_ms: u64,
        shuffle: bool,
        repeat: RepeatMode,
    ) -> Option<Self> {
        // Filter out negative temporary IDs from unindexed external files.
        let mut filtered_ids = Vec::with_capacity(entries.len().min(MAX_SESSION_QUEUE_IDS));
        let mut filtered_origins = Vec::with_capacity(entries.len().min(MAX_SESSION_QUEUE_IDS));
        let mut mapped_cur: Option<usize> = None;
        for (i, &(id, origin)) in entries.iter().enumerate() {
            if id <= 0 {
                continue;
            }
            if i == current_index {
                mapped_cur = Some(filtered_ids.len());
            }
            filtered_ids.push(id);
            filtered_origins.push(origin);
        }
        if filtered_ids.is_empty() {
            return None;
        }
        let cur = mapped_cur.unwrap_or(0).min(filtered_ids.len() - 1);
        let (slice_ids, slice_origins, new_cur) = if filtered_ids.len() <= MAX_SESSION_QUEUE_IDS {
            (filtered_ids, filtered_origins, cur)
        } else {
            let half = MAX_SESSION_QUEUE_IDS / 2;
            let start = cur
                .saturating_sub(half)
                .min(filtered_ids.len() - MAX_SESSION_QUEUE_IDS);
            let end = start + MAX_SESSION_QUEUE_IDS;
            (
                filtered_ids[start..end].to_vec(),
                filtered_origins[start..end].to_vec(),
                cur - start,
            )
        };
        Some(Self {
            track_ids: slice_ids,
            origins: slice_origins,
            current_index: new_cur,
            position_ms,
            shuffle,
            repeat,
        })
    }

    /// Returns the persisted origin at `index`, falling back to `QueueOrigin::User` when
    /// `origins` is absent or mismatched (e.g. legacy v0.4.16 `config.json`).
    pub fn origin_at(&self, index: usize) -> QueueOrigin {
        if self.origins.len() != self.track_ids.len() {
            return QueueOrigin::User;
        }
        self.origins.get(index).copied().unwrap_or(QueueOrigin::User)
    }
}

/// Root configuration persisted inside the OS app config directory.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedConfig {
    pub audio: AudioConfig,
    pub watched_folders: Vec<String>,
    #[serde(default)]
    pub auto_dj: AutoDjConfig,
    #[serde(default)]
    pub taskbar_island: TaskbarIslandConfig,
    #[serde(default)]
    pub last_session: Option<LastSessionState>,
}

impl PersistedConfig {
    /// Loads configuration from `path`, returning defaults when missing or corrupt.
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    /// Persists configuration atomically (best-effort temp file + rename).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create config dir failed: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("serialize config failed: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| format!("write temp config failed: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("commit config failed: {e}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_config_defaults_last_session_for_old_json() {
        let mut value = serde_json::to_value(PersistedConfig {
            watched_folders: vec!["D:\\MusicFLAC".to_owned()],
            ..Default::default()
        })
        .expect("default config should serialize");
        value
            .as_object_mut()
            .expect("root should be object")
            .remove("lastSession");
        let old = serde_json::to_string(&value).expect("stringify legacy config");
        let parsed: PersistedConfig = serde_json::from_str(&old).expect("deserialize old config");
        assert!(parsed.last_session.is_none());
        assert_eq!(parsed.watched_folders, vec!["D:\\MusicFLAC"]);
    }

    #[test]
    fn last_session_windows_large_queues_and_skips_negative_ids() {
        let ids: Vec<i64> = (1..=350).collect();
        let sess = LastSessionState::from_queue(&ids, 250, 42_500, true, RepeatMode::All)
            .expect("should produce session");
        assert_eq!(sess.track_ids.len(), MAX_SESSION_QUEUE_IDS);
        assert_eq!(sess.track_ids[sess.current_index], 251);
        assert_eq!(sess.position_ms, 42_500);
        assert!(sess.shuffle);
        assert_eq!(sess.repeat, RepeatMode::All);

        // External negative IDs are omitted cleanly.
        let mixed = vec![-1, 10, -2, 20, 30];
        let sess2 = LastSessionState::from_queue(&mixed, 3, 1_000, false, RepeatMode::Off)
            .expect("mixed session");
        assert_eq!(sess2.track_ids, vec![10, 20, 30]);
        assert_eq!(sess2.current_index, 1);

        assert!(LastSessionState::from_queue(&[-1, -2], 0, 0, false, RepeatMode::Off).is_none());
    }

    #[test]
    fn last_session_preserves_origins_and_defaults_legacy_json() {
        // Round-trip mixed User / AutoDj origins across negative ID filtering.
        let entries = vec![
            (10, QueueOrigin::User),
            (-1, QueueOrigin::User),
            (20, QueueOrigin::AutoDj),
            (30, QueueOrigin::AutoDj),
        ];
        let sess = LastSessionState::from_entries(&entries, 2, 12_345, false, RepeatMode::Off)
            .expect("session with origins");
        assert_eq!(sess.track_ids, vec![10, 20, 30]);
        assert_eq!(
            sess.origins,
            vec![QueueOrigin::User, QueueOrigin::AutoDj, QueueOrigin::AutoDj]
        );
        assert_eq!(sess.current_index, 1);
        assert_eq!(sess.origin_at(0), QueueOrigin::User);
        assert_eq!(sess.origin_at(1), QueueOrigin::AutoDj);

        // Legacy v0.4.16 JSON without `origins` must parse cleanly and default to User.
        let legacy = r#"{
            "trackIds": [10, 20, 30],
            "currentIndex": 1,
            "positionMs": 5000,
            "shuffle": false,
            "repeat": "off"
        }"#;
        let parsed: LastSessionState =
            serde_json::from_str(legacy).expect("parse legacy lastSession");
        assert!(parsed.origins.is_empty());
        assert_eq!(parsed.origin_at(0), QueueOrigin::User);
        assert_eq!(parsed.origin_at(1), QueueOrigin::User);
    }
}
