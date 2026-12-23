//! Memoire's backend, with no UI framework in it.
//!
//! Writings on disk, their version history, the codex, search, export, sync
//! and the AI services all live here, so the Tauri app and the GPUI app run the
//! same code. A UI owns an `Arc<AppState>` and hears about background work
//! (indexing, chat streams) through the [`EventSink`] it supplies.

pub mod chunker;
pub mod codex;
pub mod config;
pub mod disk;
#[cfg(feature = "desktop")]
pub mod dropbox;
pub mod error;
pub mod export;
pub mod fs;
#[cfg(feature = "desktop")]
pub mod git;
pub mod images;
pub mod import;
#[cfg(feature = "desktop")]
pub mod indexer;
#[cfg(feature = "desktop")]
pub mod memory;
#[cfg(feature = "pdf")]
pub mod pdf;
pub mod prompts;
#[cfg(feature = "desktop")]
pub mod providers;
pub mod responses;
pub mod rtf;
pub mod search;
pub mod trash;
pub mod undotree;
pub mod utils;
#[cfg(feature = "desktop")]
pub mod workers;

#[cfg(feature = "desktop")]
mod app_state;
#[cfg(feature = "desktop")]
pub use app_state::*;

use config::AppConfig;
use serde::Serialize;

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
