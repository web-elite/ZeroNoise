//! Settings + library persistence in the OS config/data directories.
//! JSON via serde; writes are temp-file + rename so a crash cannot
//! truncate the previous good state.

use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};
use zn_core::MicSettings;
use zn_soundboard::Library;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    pub settings: MicSettings,
    pub mic_enabled: bool,
    pub input_device: Option<String>,
    pub virtual_device: Option<String>,
    pub monitor_device: Option<String>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            settings: MicSettings::default(),
            mic_enabled: true,
            input_device: None,
            virtual_device: None,
            monitor_device: None,
        }
    }
}

pub struct Paths {
    pub settings_file: PathBuf,
    pub library_file: PathBuf,
    pub sounds_dir: PathBuf,
}

impl Paths {
    pub fn discover() -> Self {
        let config = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("ZeroNoise");
        let data = dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("ZeroNoise");
        Self {
            settings_file: config.join("settings.json"),
            library_file: config.join("library.json"),
            sounds_dir: data.join("sounds"),
        }
    }
}

impl AppState {
    pub fn load(paths: &Paths) -> Self {
        let mut state: Self = fs::read_to_string(&paths.settings_file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        state.settings = state.settings.sanitized();
        state
    }

    pub fn save(&self, paths: &Paths) {
        if let Some(parent) = paths.settings_file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let tmp = paths.settings_file.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_string_pretty(self) {
            if fs::write(&tmp, text).is_ok() {
                let _ = fs::rename(&tmp, &paths.settings_file);
            }
        }
    }
}

pub fn load_library(paths: &Paths) -> Library {
    Library::load(&paths.library_file)
}

pub fn save_library(paths: &Paths, library: &Library) {
    let _ = library.save(&paths.library_file);
}
