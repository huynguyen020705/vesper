//! Persistent JSON configuration for audio settings and watched library folders.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::audio::AudioConfig;
use crate::library::auto_dj::AutoDjConfig;
use crate::platform::taskbar_island::TaskbarIslandConfig;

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
