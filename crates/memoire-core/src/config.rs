use crate::error::ConfigError;
use crate::{disk, paths};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SyncProvider {
    #[default]
    None,
    Github,
    Dropbox,
}

#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AiProvider {
    #[default]
    OpenRouter,
    Claude,
    Codex,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct AppConfig {
    pub content_directory: PathBuf,
    pub undotree_dir: PathBuf,
    #[serde(default)]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub github_repo: Option<String>,
    #[serde(default)]
    pub auto_push_on_exit: bool,
    #[serde(default)]
    pub ai_enabled: bool,
    #[serde(default)]
    pub openrouter_model: Option<String>,
    #[serde(default)]
    pub ai_provider: Option<AiProvider>,
    #[serde(default)]
    pub claude_model: Option<String>,
    #[serde(default)]
    pub codex_model: Option<String>,
    #[serde(default)]
    pub dropbox_folder: Option<String>,
    #[serde(default)]
    pub dropbox_auto_push_on_exit: bool,
    #[serde(default)]
    pub sync_provider: SyncProvider,
    #[serde(default)]
    pub backup_dir: Option<PathBuf>,
}

impl AppConfig {
    pub fn in_dir(app_dir: &Path) -> Self {
        Self {
            content_directory: app_dir.join("content"),
            undotree_dir: app_dir.join("history"),
            system_prompt: None,
            github_repo: None,
            auto_push_on_exit: false,
            ai_enabled: false,
            openrouter_model: None,
            ai_provider: None,
            claude_model: None,
            codex_model: None,
            dropbox_folder: None,
            dropbox_auto_push_on_exit: false,
            sync_provider: SyncProvider::None,
            backup_dir: None,
        }
    }

    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let raw: serde_yaml::Value = serde_yaml::from_str(&disk::read_to_string(path)?)?;
        let names_provider = raw.get("sync_provider").is_some();
        let mut config: Self = serde_yaml::from_value(raw)?;
        if !names_provider && config.github_repo.is_some() {
            config.sync_provider = SyncProvider::Github;
        }
        Ok(config)
    }

    pub fn load_or_create() -> Result<Self, ConfigError> {
        let path = paths::config_path()?;
        if !disk::exists(&path) {
            Self::in_dir(&paths::app_dir()?).save(&path)?;
        }
        let config = Self::load(&path)?;
        disk::create_dir_all(&config.content_directory)?;
        if let Some(parent) = config.undotree_dir.parent() {
            disk::create_dir_all(parent)?;
        }
        Ok(config)
    }

    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent() {
            disk::create_dir_all(parent)?;
        }
        disk::write_atomic(path, serde_yaml::to_string(self)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn load_with(extra: &str) -> AppConfig {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let yaml = format!("content_directory: /content\nundotree_dir: /history\n{extra}");
        std::fs::write(&path, yaml).unwrap();
        AppConfig::load(&path).unwrap()
    }

    #[test]
    fn a_config_from_before_sync_providers_keeps_github_on() {
        let config = load_with("github_repo: owner/repo\n");
        assert_eq!(config.sync_provider, SyncProvider::Github);
    }

    #[test]
    fn an_explicit_sync_provider_is_respected() {
        let config = load_with("github_repo: owner/repo\nsync_provider: dropbox\n");
        assert_eq!(config.sync_provider, SyncProvider::Dropbox);
    }

    #[test]
    fn a_config_without_github_has_no_sync() {
        assert_eq!(load_with("").sync_provider, SyncProvider::None);
    }

    #[test]
    fn defaults_survive_a_save_and_load() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("nested/config.yaml");
        let config = AppConfig::in_dir(dir.path());
        config.save(&path).unwrap();
        let loaded = AppConfig::load(&path).unwrap();
        assert_eq!(loaded.content_directory, dir.path().join("content"));
        assert_eq!(loaded.undotree_dir, dir.path().join("history"));
        assert!(!loaded.ai_enabled);
        assert_eq!(loaded.ai_provider, None);
    }

    #[test]
    fn a_missing_or_malformed_file_is_an_error() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        assert!(matches!(AppConfig::load(&path), Err(ConfigError::Io(_))));
        std::fs::write(&path, "content_directory: [").unwrap();
        assert!(matches!(AppConfig::load(&path), Err(ConfigError::Yaml(_))));
    }
}
