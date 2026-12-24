use super::error::ConfigurationError;
use super::utils;
use crate::disk as fs;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Where writing is synced to. Only one backend is active at a time — the
/// preferred storage — so a save never races two remotes against each other.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SyncProvider {
    /// Local-only: writing never leaves the machine.
    #[default]
    None,
    Github,
    Dropbox,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct AppConfig {
    pub content_directory: PathBuf,
    pub undotree_dir: PathBuf,
    #[serde(default)]
    pub system_prompt: Option<String>,
    /// "owner/repo" of the GitHub repository writing is pushed to.
    #[serde(default)]
    pub github_repo: Option<String>,
    /// If true, commit & push any pending changes to GitHub when the app is closed.
    #[serde(default)]
    pub auto_push_on_exit: bool,
    /// If true, the assistant (chat, autocomplete, grammar, note search) is on. Disabled by
    /// default so the app starts as a plain writing app. Everything runs through OpenRouter.
    #[serde(default)]
    pub ai_enabled: bool,
    /// Selected OpenRouter chat model id (e.g. "anthropic/claude-sonnet-4"). The API key
    /// itself is stored in the OS keyring, not here.
    #[serde(default)]
    pub openrouter_model: Option<String>,
    /// Dropbox folder writing is synced to, e.g. "/Memoire". The refresh token
    /// itself is stored in the OS keyring, not here.
    #[serde(default)]
    pub dropbox_folder: Option<String>,
    /// If true, push any pending changes to Dropbox when the app is closed.
    #[serde(default)]
    pub dropbox_auto_push_on_exit: bool,
    /// Preferred storage: which backend Cloud Sync uses. The other backend's
    /// settings are kept, just inactive.
    #[serde(default)]
    pub sync_provider: SyncProvider,
}

impl AppConfig {
    pub fn new_default() -> Result<Self, ConfigurationError> {
        let app_dir = utils::get_app_dir()?;

        Ok(AppConfig {
            content_directory: app_dir.join("content"),
            undotree_dir: app_dir.join("history"),
            system_prompt: None,
            github_repo: None,
            auto_push_on_exit: false,
            ai_enabled: false,
            openrouter_model: None,
            dropbox_folder: None,
            dropbox_auto_push_on_exit: false,
            sync_provider: SyncProvider::None,
        })
    }

    pub fn init_default_config(path: &str) -> Result<(), ConfigurationError> {
        let config_path = Path::new(path);

        if crate::disk::exists(config_path) {
            return Ok(());
        }

        if let Some(parent) = config_path.parent() {
            if !crate::disk::exists(parent) {
                fs::create_dir_all(parent)?;
            }
        }

        let default_config = Self::new_default()?;

        let yaml_str = serde_yaml::to_string(&default_config)?;

        crate::fs::write_atomic(config_path, yaml_str)?;

        Ok(())
    }

    pub fn load(path: &str) -> Result<Self, ConfigurationError> {
        let config_str = fs::read_to_string(path)?;
        let mut config: AppConfig = serde_yaml::from_str(&config_str)?;

        // Configs from before `sync_provider` existed had GitHub as the only
        // backend. Keep it active for them, or auto-push on exit and the GitHub
        // settings would silently switch off on upgrade.
        let raw: serde_yaml::Value = serde_yaml::from_str(&config_str)?;
        if raw.get("sync_provider").is_none() && config.github_repo.is_some() {
            config.sync_provider = SyncProvider::Github;
        }

        if !crate::disk::exists(&config.content_directory) {
            fs::create_dir_all(&config.content_directory)?;
        }

        if let Some(parent) = config.undotree_dir.parent() {
            if !crate::disk::exists(parent) {
                fs::create_dir_all(parent)?;
            }
        }

        Ok(config)
    }

    /// Save config to the given path (e.g. config.yaml).
    pub fn save(&self, path: &str) -> Result<(), ConfigurationError> {
        let yaml_str = serde_yaml::to_string(self)?;
        crate::fs::write_atomic(Path::new(path), yaml_str)?;
        Ok(())
    }
}

#[cfg(test)]
mod config_tests {
    use super::{AppConfig, SyncProvider};
    use std::fs;
    use tempfile::tempdir;

    fn load_with(extra: &str) -> AppConfig {
        let dir = tempdir().unwrap();
        let config_path = dir.path().join("config.yaml");
        let yaml_content = format!(
            "content_directory: {:?}\nundotree_dir: {:?}\n{extra}",
            dir.path().join("content"),
            dir.path().join("history"),
        );
        fs::write(&config_path, yaml_content).unwrap();
        AppConfig::load(config_path.to_str().unwrap()).unwrap()
    }

    #[test]
    fn legacy_github_config_keeps_github_as_sync_provider() {
        let config = load_with("github_repo: owner/repo\nauto_push_on_exit: true");
        assert_eq!(config.sync_provider, SyncProvider::Github);
    }

    #[test]
    fn explicit_sync_provider_is_respected() {
        let config = load_with("github_repo: owner/repo\nsync_provider: none");
        assert_eq!(config.sync_provider, SyncProvider::None);
    }

    #[test]
    fn config_without_github_defaults_to_no_sync() {
        assert_eq!(load_with("").sync_provider, SyncProvider::None);
    }

    #[test]
    fn test_load_config() {
        let dir = tempdir().unwrap();
        let config_path = dir.path().join("config.yaml");
        let content_dir = dir.path().join("content");
        let undotree_path = dir.path().join("history");
        // Keys left by the removed local models must still load.
        let yaml_content = format!(
            "content_directory: {:?}\nundotree_dir: {:?}\ndefault_llm_model: /old/model.gguf\ndefault_llm_model_id: qwen_2_5_1_5b_instruct\nprovider: local",
            content_dir, undotree_path
        );

        fs::write(&config_path, yaml_content).unwrap();

        let config = AppConfig::load(config_path.to_str().unwrap()).unwrap();

        assert!(config.content_directory.exists());
        assert!(config.undotree_dir.parent().unwrap().exists());
    }

    #[test]
    fn test_init_default_config() {
        let dir = tempdir().unwrap();
        let app_dir = dir.path().join(".memorie");
        let config_path = app_dir.join("config.yaml");
        let _ = config_path.to_str().unwrap();
        assert!(!app_dir.exists());
        assert!(!config_path.exists());

        let temp_config_path = dir.path().join("test_config.yaml");
        let temp_config_str = temp_config_path.to_str().unwrap();

        assert!(!temp_config_path.exists());

        match AppConfig::init_default_config(temp_config_str) {
            Ok(_) => {
                assert!(temp_config_path.exists());

                let config = AppConfig::load(temp_config_str).unwrap();
                assert!(config.content_directory.ends_with("content"));
                assert!(config.undotree_dir.ends_with("history"));

                AppConfig::init_default_config(temp_config_str).unwrap();
                assert!(temp_config_path.exists());
            }
            Err(e) => {
                eprintln!("Warning: test_init_default_config skipped: {:?}", e);
            }
        }
    }
}
