//! Persisted user settings.

use std::path::PathBuf;
use std::sync::Arc;

use clipforge_i18n::LanguagePreference;
use serde::{Deserialize, Serialize};
use tracing::warn;

/// Everything the user can change in the Settings page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub language: LanguagePreference,
    /// Texts snap to photo and video edges on the timeline (#7). On by default.
    #[serde(default = "default_true")]
    pub snap_texts: bool,
    /// ElevenLabs music model last chosen in "Generate music" (#18). The API
    /// key itself lives in the OS keychain, never here (ADR-0019).
    #[serde(default = "default_music_model")]
    pub music_model: String,
}

fn default_music_model() -> String {
    clipforge_online::Model::default().id().to_owned()
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: LanguagePreference::default(),
            snap_texts: true,
            music_model: default_music_model(),
        }
    }
}

/// Loads and saves [`Settings`] as JSON at a fixed path.
#[derive(Clone, Debug)]
pub(crate) struct SettingsStore {
    path: Arc<PathBuf>,
}

impl SettingsStore {
    pub(crate) fn new(path: PathBuf) -> Self {
        SettingsStore {
            path: Arc::new(path),
        }
    }

    /// Reads settings. A missing or unreadable file yields defaults, so a
    /// corrupt settings file can never prevent the app from starting.
    pub(crate) fn load(&self) -> Settings {
        match std::fs::read(&*self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                warn!(path = %self.path.display(), error = %e, "settings file unreadable, using defaults");
                Settings::default()
            }),
            Err(_) => Settings::default(),
        }
    }

    /// Writes atomically (temp file + rename) so a crash mid-write leaves the
    /// previous settings intact.
    pub(crate) fn save(&self, settings: &Settings) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(settings)?)?;
        std::fs::rename(&tmp, &*self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipforge_i18n::Language;

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path().join("nested").join("settings.json"));
        assert_eq!(store.load(), Settings::default());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path().join("nested").join("settings.json"));
        let s = Settings {
            language: LanguagePreference::Fixed(Language::German),
            snap_texts: true,
            music_model: "music_v1".into(),
        };
        store.save(&s).unwrap();
        assert_eq!(store.load(), s);
        assert!(!dir.path().join("nested").join("settings.json.tmp").exists());
    }

    #[test]
    fn corrupt_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, b"{ not json").unwrap();
        assert_eq!(SettingsStore::new(path).load(), Settings::default());
    }

    #[test]
    fn unknown_fields_are_ignored_and_missing_fields_defaulted() {
        let s: Settings = serde_json::from_str(r#"{"future_option": 1}"#).unwrap();
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn snapping_is_on_by_default() {
        assert!(Settings::default().snap_texts);
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path().join("settings.json"));
        assert!(store.load().snap_texts);
    }

    #[test]
    fn old_settings_files_get_snapping_on() {
        let s: Settings = serde_json::from_str(r#"{"language":"system"}"#).unwrap();
        assert!(s.snap_texts);
    }

    #[test]
    fn snapping_off_survives_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path().join("settings.json"));
        let s = Settings {
            snap_texts: false,
            ..Settings::default()
        };
        store.save(&s).unwrap();
        assert!(!store.load().snap_texts);
    }

    #[test]
    fn music_model_defaults_to_the_newest_and_no_key_is_stored() {
        let s: Settings = serde_json::from_str(r#"{"language":"system"}"#).unwrap();
        assert_eq!(s.music_model, "music_v2_5");
        let json = serde_json::to_string(&Settings::default()).unwrap();
        assert!(
            !json.contains("key"),
            "settings must not hold the API key: {json}"
        );
    }
}
