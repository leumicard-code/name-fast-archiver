// ============================================================================
// config.rs — Persistent User Configuration for Fast Archiver
// ============================================================================

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::engine::{ConflictPolicy, Format};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct ArchiverConfig {
    pub theme_index: usize,
    pub format: Format,
    pub level: i32,
    pub conflict_policy: ConflictPolicy,
    pub last_dir: Option<PathBuf>,
}

impl Default for ArchiverConfig {
    fn default() -> Self {
        Self {
            theme_index: 0,
            format: Format::TarZstd,
            level: 5,
            conflict_policy: ConflictPolicy::Overwrite,
            last_dir: dirs::home_dir(),
        }
    }
}

impl ArchiverConfig {
    fn config_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("fast-archiver").join("config.json"))
    }

    pub fn load() -> Self {
        Self::config_path()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(path) = Self::config_path() {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Ok(json) = serde_json::to_string_pretty(self) {
                let _ = fs::write(path, json);
            }
        }
    }
}
