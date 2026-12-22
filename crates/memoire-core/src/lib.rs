//! Memoire's backend, with no UI framework in it.
//!
//! Writings on disk, their version history, the codex, search, export, sync
//! and the AI services all live here, so the Tauri app and the GPUI app run the
//! same code. A UI owns an `Arc<AppState>` and hears about background work
//! (indexing, chat streams) through the [`EventSink`] it supplies.

pub mod chunker;
pub mod codex;
pub mod config;
pub mod dropbox;
pub mod error;
pub mod export;
pub mod fs;
pub mod git;
pub mod images;
pub mod import;
pub mod indexer;
pub mod memory;
pub mod pdf;
pub mod prompts;
pub mod providers;
pub mod responses;
pub mod rtf;
pub mod search;
pub mod trash;
pub mod undotree;
pub mod utils;
pub mod workers;

use config::{AppConfig, SyncProvider};
use fs::File;
use memory::Memory;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;
use undotree::UndoTree;
use workers::LlmEventService;

/// Where background work reports to the UI: index progress, chat streams.
/// Event names and payloads are the ones the Tauri frontend listens for.
pub trait EventSink: Send + Sync + 'static {
    fn emit(&self, event: &str, payload: serde_json::Value);
}

impl dyn EventSink {
    /// Emits any serializable payload. A payload that can't be represented as
    /// JSON is a programming error, so it is logged rather than sent half-made.
    pub fn send<T: Serialize + ?Sized>(&self, event: &str, payload: &T) {
        match serde_json::to_value(payload) {
            Ok(value) => self.emit(event, value),
            Err(e) => eprintln!("Could not serialize the '{event}' event: {e}"),
        }
    }
}

pub struct AppState {
    pub config: Mutex<AppConfig>,
    pub undotree: Mutex<UndoTree>,
    pub memory: Memory,
    pub indexer: indexer::Indexer,
    pub workers: LlmEventService,
    pub events: Arc<dyn EventSink>,
    /// Background passes start from file-watcher threads, outside any runtime.
    runtime: tokio::runtime::Handle,
}

/// Everything startup needs that can fail before there is a window to report
/// the failure in.
pub struct Startup {
    config: AppConfig,
    undo_tree: UndoTree,
    memory: Memory,
    manifest: PathBuf,
}

/// Reads `~/.memorie/config.yaml`, writing the default one first if there
/// isn't one yet (a first launch), and makes the library and history folders
/// it names. The error is a message fit to show the user.
pub fn load_config() -> Result<AppConfig, String> {
    let app_dir = utils::get_app_dir()
        .map_err(|e| format!("Could not find your application data folder: {e}"))?;
    let config_path = app_dir.join("config.yaml");
    let config_path_str = config_path.to_str().ok_or_else(|| {
        format!(
            "The config path {} is not valid UTF-8.",
            config_path.display()
        )
    })?;
    AppConfig::init_default_config(config_path_str)
        .map_err(|e| format!("Could not create {}: {e}", config_path.display()))?;
    AppConfig::load(config_path_str)
        .map_err(|e| format!("Could not read {}: {e}", config_path.display()))
}

/// Loads the config, version history and note database. Returns a message fit
/// to show the user rather than panicking: a corrupt config or database used
/// to kill the process with no window and no explanation.
pub async fn load_startup() -> Result<Startup, String> {
    let config = load_config()?;
    let app_dir = utils::get_app_dir()
        .map_err(|e| format!("Could not find your application data folder: {e}"))?;

    let memory = Memory::new()
        .await
        .map_err(|e| format!("Could not open the note database: {e}"))?;

    // History is the one piece we can do without: carry on, saying so.
    let undo_tree = UndoTree::load(&config.undotree_dir).unwrap_or_else(|e| {
        eprintln!(
            "Could not open version history at {}: {e}. History will not be kept this session.",
            config.undotree_dir.display()
        );
        UndoTree::new()
    });

    Ok(Startup {
        config,
        undo_tree,
        memory,
        manifest: app_dir.join("db/index-manifest.json"),
    })
}

impl AppState {
    /// Builds the state, tidies the trash and starts watching the content
    /// directory so the note index follows changes on disk. Must be called
    /// inside a tokio runtime; the UI asks for the first index pass itself.
    pub fn start(mut startup: Startup, events: Arc<dyn EventSink>) -> Arc<AppState> {
        let content_dir = startup.config.content_directory.clone();
        match trash::purge_expired(&content_dir) {
            Ok(gone) if !gone.is_empty() => {
                // Their version history goes with them.
                for entry in &gone {
                    trash::forget_history(&entry.id, &mut startup.undo_tree);
                }
                if let Err(e) = startup.undo_tree.save() {
                    eprintln!("Could not save version history: {e}");
                }
                println!(
                    "Removed {} item(s) from the trash after {} days.",
                    gone.len(),
                    trash::RETENTION_DAYS
                );
            }
            Err(e) => eprintln!("Could not tidy the trash: {e}"),
            _ => {}
        }
        let state = Arc::new_cyclic(|weak| AppState {
            config: Mutex::new(startup.config),
            undotree: Mutex::new(startup.undo_tree),
            memory: startup.memory,
            indexer: indexer::Indexer::new(startup.manifest),
            workers: LlmEventService::new(weak.clone()),
            events,
            runtime: tokio::runtime::Handle::current(),
        });

        if let Err(e) = state.indexer.watch(&state, &content_dir) {
            eprintln!("Could not watch {} for changes: {e}", content_dir.display());
        }
        state
    }

    /// The writing as the app should show it: the version history wins when it
    /// has content for this name (a restored version the file doesn't have
    /// yet), otherwise the file on disk. `None` when neither exists.
    pub async fn read_writing(&self, name: &str) -> Result<Option<String>, String> {
        if let Some(content) = self.undotree.lock().await.current_content(name) {
            return Ok(Some(content));
        }
        let file = self.writing_file(name).await?;
        if !file.path.exists() {
            return Ok(None);
        }
        file.read_content().map(Some).map_err(|e| e.to_string())
    }

    /// Writes a writing and records the new version. Every editor saves through
    /// here, so a save means the same thing whichever made it: one file write,
    /// one version in the undo tree, one file-watcher event for the indexer.
    pub async fn save_writing(&self, name: &str, content: &str) -> Result<File, String> {
        let file = self.writing_file(name).await?;
        let result = fs::update_file(&file, content).map_err(|e| e.to_string());

        let mut undo_tree = self.undotree.lock().await;
        undo_tree.add_change(&file.name, content);
        undo_tree
            .save()
            .unwrap_or_else(|e| eprintln!("Failed to save undo tree: {}", e));
        result
    }

    /// The file a writing name refers to, inside the content directory.
    async fn writing_file(&self, name: &str) -> Result<File, String> {
        let path = {
            let config = self.config.lock().await;
            fs::resolve_in(&config.content_directory, name).map_err(|e| e.to_string())?
        };
        let last_modified = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Ok(File {
            path,
            name: name.to_string(),
            last_modified,
            folder: name.split_once('/').map(|(dir, _)| dir.to_string()),
        })
    }

    /// Pushes writing to the preferred remote when auto-push on exit is turned
    /// on. The UI runs this when the main window closes and before an update is
    /// installed, after writing out any unsaved text.
    pub async fn sync_on_exit(&self) {
        // Only the preferred storage pushes on exit, so closing
        // the app never fans the same writing out to two remotes.
        let (should_push, content_dir, dropbox_folder) = {
            let config = self.config.lock().await;
            let provider = config.sync_provider.clone();
            (
                provider == SyncProvider::Github
                    && config.auto_push_on_exit
                    && config.github_repo.is_some(),
                config.content_directory.clone(),
                (provider == SyncProvider::Dropbox && config.dropbox_auto_push_on_exit)
                    .then(|| config.dropbox_folder.clone())
                    .flatten(),
            )
        };

        if should_push {
            if let Ok(Some(token)) = git::load_token() {
                if let Ok(user) = git::fetch_github_user(&token).await {
                    let author_name = user.name.unwrap_or_else(|| user.login.clone());
                    let author_email = format!("{}@users.noreply.github.com", user.login);
                    let message = format!(
                        "Auto-sync on exit — {}",
                        chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
                    );
                    let _ = git::commit_and_push(
                        &content_dir,
                        &message,
                        &token,
                        &author_name,
                        &author_email,
                    );
                }
            }
        }

        if let Some(folder) = dropbox_folder {
            if let Err(e) = dropbox::push(&content_dir, &folder).await {
                eprintln!("Dropbox auto-push on exit failed: {e}");
            }
        }
    }
}
