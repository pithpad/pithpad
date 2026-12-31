//! The person's choices, in `settings.json` next to the notes. Missing or
//! unreadable settings fall back to the defaults; nothing here is precious.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use pithpad_ai::{model_by_id, ModelSpec, MINILM, QWEN25_05B};
use serde::{Deserialize, Serialize};

/// Must match `identifier` in tauri.conf.json: Tauri's app data folder is
/// the platform data folder joined with it.
const IDENTIFIER: &str = "dev.pithpad.app";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub writing_model: String,
    pub search_model: String,
    /// CPU threads for the models; `None` picks half the CPUs, at most 8.
    /// Read once at startup.
    pub threads: Option<usize>,
    /// Load the writing model when it is first used (the app opens at
    /// once), rather than at startup.
    pub load_on_first_use: bool,
    /// Drop the AI models from memory after a few idle minutes.
    pub free_when_idle: bool,
    /// The last measured writing speed, for the settings page.
    pub last_speed: Option<Speed>,
    /// How much the whole window is zoomed: 1.0 is 100%.
    pub zoom: f64,
    /// The global shortcut that opens quick capture, as Tauri spells it
    /// ("CommandOrControl+Shift+Space"); empty turns it off.
    pub capture_shortcut: String,
    /// Keep running in the tray when the main window is closed, so the
    /// shortcut keeps working.
    pub keep_running: bool,
}

/// The quick capture shortcut a new install starts with.
pub const DEFAULT_CAPTURE_SHORTCUT: &str = "CommandOrControl+Shift+Space";

/// The zoom range, as browsers allow it.
pub const ZOOM_MIN: f64 = 0.5;
pub const ZOOM_MAX: f64 = 2.0;

/// A zoom level inside the range, rounded to whole percent. Anything that
/// isn't a number becomes 100%.
pub fn clamp_zoom(level: f64) -> f64 {
    if !level.is_finite() {
        return 1.0;
    }
    (level.clamp(ZOOM_MIN, ZOOM_MAX) * 100.0).round() / 100.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Speed {
    pub model: String,
    pub tokens_per_second: f64,
    pub threads: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            writing_model: QWEN25_05B.id.into(),
            search_model: MINILM.id.into(),
            threads: None,
            load_on_first_use: true,
            free_when_idle: true,
            last_speed: None,
            zoom: 1.0,
            capture_shortcut: DEFAULT_CAPTURE_SHORTCUT.into(),
            keep_running: true,
        }
    }
}

impl Settings {
    pub fn writing_spec(&self) -> ModelSpec {
        model_by_id(&self.writing_model)
            .filter(ModelSpec::is_writer)
            .unwrap_or(QWEN25_05B)
    }

    pub fn search_spec(&self) -> ModelSpec {
        model_by_id(&self.search_model)
            .filter(|m| m.embed_spec().is_some())
            .unwrap_or(MINILM)
    }
}

/// AI models leave memory after this long unused, unless the person turned
/// that off.
pub const IDLE_UNLOAD: Duration = Duration::from_secs(5 * 60);

/// How long a model may sit unused in memory (`None`: no limit).
pub fn idle_limit(app: &tauri::AppHandle) -> Option<Duration> {
    use tauri::Manager;
    match app.try_state::<SettingsStore>() {
        Some(s) => s.get().free_when_idle.then_some(IDLE_UNLOAD),
        None => Some(IDLE_UNLOAD),
    }
}

/// The app's data folder, the same one Tauri's `app_data_dir` returns.
pub fn data_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join(IDENTIFIER))
}

/// The app was called NoteAI before 0.2 and kept its notes and models under
/// `dev.noteai.app`. Moves that folder to the new place once, before anything
/// opens it, so an upgrade keeps everything. Does nothing if the new folder
/// already exists.
pub fn move_old_data() {
    let Some(base) = dirs::data_dir() else { return };
    let (old, new) = (base.join("dev.noteai.app"), base.join(IDENTIFIER));
    if old.is_dir() && !new.exists() {
        if let Err(e) = std::fs::rename(&old, &new) {
            eprintln!(
                "pithpad: couldn't move {} to {}: {e}",
                old.display(),
                new.display()
            );
        }
    }
}

/// Settings, kept in memory and written through to disk on every change.
pub struct SettingsStore {
    path: PathBuf,
    current: Mutex<Settings>,
}

impl SettingsStore {
    pub fn open(dir: &Path) -> Self {
        let path = dir.join("settings.json");
        Self {
            current: Mutex::new(read(&path)),
            path,
        }
    }

    pub fn get(&self) -> Settings {
        self.current.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Applies `change` and saves. Returns the new settings.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
        let mut s = self
            .current
            .lock()
            .map_err(|_| "settings are unavailable")?;
        change(&mut s);
        let json = serde_json::to_string_pretty(&*s).map_err(|e| e.to_string())?;
        // Write then rename, so a crash never leaves half a file.
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, json)
            .and_then(|_| std::fs::rename(&tmp, &self.path))
            .map_err(|e| format!("couldn't save settings: {e}"))?;
        Ok(s.clone())
    }
}

/// Reads settings from `path`; defaults when absent or unreadable.
pub fn read(path: &Path) -> Settings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn zoom_stays_in_range() {
        assert_eq!(super::clamp_zoom(1.1), 1.1);
        assert_eq!(super::clamp_zoom(0.1), super::ZOOM_MIN);
        assert_eq!(super::clamp_zoom(9.0), super::ZOOM_MAX);
        assert_eq!(super::clamp_zoom(f64::NAN), 1.0);
        assert_eq!(super::clamp_zoom(1.234_9), 1.23);
    }

    use super::*;

    #[test]
    fn missing_or_partial_files_use_defaults() {
        let dir = std::env::temp_dir().join(format!("pithpad-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = SettingsStore::open(&dir);
        assert_eq!(store.get(), Settings::default());

        std::fs::write(
            dir.join("settings.json"),
            r#"{"threads": 4, "search_model": "nope"}"#,
        )
        .unwrap();
        let s = SettingsStore::open(&dir).get();
        assert_eq!(s.threads, Some(4));
        assert_eq!(s.search_spec().id, MINILM.id, "unknown model falls back");
        assert!(s.free_when_idle);

        let store = SettingsStore::open(&dir);
        store
            .update(|s| s.writing_model = pithpad_ai::QWEN25_15B.id.into())
            .unwrap();
        assert_eq!(
            read(&dir.join("settings.json")).writing_spec().id,
            pithpad_ai::QWEN25_15B.id
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
