//! Persisted app state: which collections exist, which environment is active
//! in each, and the request settings.
//!
//! Stored as JSON in the platform config dir (`~/.config/api-man/workspaces.json`
//! on Linux), in the same shape the Electron version used, so recents and
//! settings carry over.

use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::model::RequestSettings;

const MAX_WORKSPACES: usize = 20;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkspaceRef {
    pub root_dir: String,
    pub name: String,
    /// Epoch milliseconds of the last time this workspace was opened.
    pub opened_at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppState {
    pub workspaces: Vec<WorkspaceRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_dir: Option<String>,
    /// Selected environment name, per workspace directory.
    pub active_env: IndexMap<String, String>,
    pub settings: RequestSettings,
    pub profiles: IndexMap<String, crate::security::Profile>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl AppState {
    /// The default location of the state file.
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("api-man").join("workspaces.json"))
    }

    /// Loads from `path`; a missing or corrupt file gives a clean state rather
    /// than refusing to start.
    pub fn load_from(path: &Path) -> AppState {
        let mut state: Self = std::fs::read_to_string(path).ok()
            .and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        state.settings.validate_tls = true;
        state.settings.allowed_files.clear();
        state
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Could not save settings: {e}"))?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        crate::store::write_private(path, &format!("{text}\n")).map_err(|e| format!("Could not save settings: {e}"))
    }

    /// Moves `root` to the top of the recents and makes it active.
    pub fn remember(&mut self, root: &Path, name: &str) {
        let root = root.to_string_lossy().into_owned();
        self.workspaces.retain(|w| w.root_dir != root);
        self.workspaces.insert(0, WorkspaceRef { root_dir: root.clone(), name: name.to_string(), opened_at: now_ms() });
        self.workspaces.truncate(MAX_WORKSPACES);
        self.active_dir = Some(root);
    }

    pub fn forget(&mut self, root: &str) {
        self.workspaces.retain(|w| w.root_dir != root);
        self.active_env.shift_remove(root);
        self.profiles.retain(|key, _| serde_json::from_str::<(String, Option<String>)>(key)
            .is_ok_and(|(path, _)| path != root));
        if self.active_dir.as_deref() == Some(root) {
            self.active_dir = None;
        }
    }

    pub fn env_for(&self, root: &Path) -> Option<&str> {
        self.active_env.get(root.to_string_lossy().as_ref()).map(String::as_str)
    }

    pub fn set_env(&mut self, root: &Path, name: &str) {
        self.active_env.insert(root.to_string_lossy().into_owned(), name.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_electron_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspaces.json");
        std::fs::write(
            &path,
            r#"{"workspaces":[{"rootDir":"/a","name":"A","openedAt":1}],"activeDir":"/a","activeEnv":{"/a":"dev"},"settings":{"timeoutMs":5000,"followRedirects":false,"maxRedirects":3,"validateTls":true}}"#,
        )
        .unwrap();
        let state = AppState::load_from(&path);
        assert_eq!(state.workspaces[0].name, "A");
        assert_eq!(state.env_for(Path::new("/a")), Some("dev"));
        assert_eq!(state.settings.timeout_ms, 5000);
        assert!(!state.settings.follow_redirects);
        assert!(state.settings.cookie_jar, "new settings default on");
    }

    #[test]
    fn legacy_destination_lists_are_ignored_without_losing_profile_settings() {
        let state: AppState = serde_json::from_str(r#"{
            "profiles": {"local": {
                "origins": ["https://old.example"],
                "protected": true,
                "settings": {"timeoutMs": 5000}
            }}
        }"#).unwrap();
        let profile = &state.profiles["local"];
        assert!(profile.protected);
        assert_eq!(profile.settings.timeout_ms, 5000);
        assert!(serde_json::to_value(profile).unwrap().get("origins").is_none());
    }

    #[test]
    fn remembers_most_recent_first_and_forgets() {
        let mut state = AppState::default();
        state.remember(Path::new("/a"), "A");
        state.remember(Path::new("/b"), "B");
        state.remember(Path::new("/a"), "A");
        assert_eq!(state.workspaces.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
        assert_eq!(state.active_dir.as_deref(), Some("/a"));
        state.forget("/a");
        assert_eq!(state.workspaces.len(), 1);
        assert_eq!(state.active_dir, None);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/state.json");
        state.save_to(&path).unwrap();
        assert_eq!(AppState::load_from(&path), state);
        assert_eq!(AppState::load_from(&dir.path().join("missing.json")), AppState::default());
    }
}
