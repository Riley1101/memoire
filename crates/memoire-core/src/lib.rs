//! Memoire's backend, with no UI framework in it.
//!
//! Writings on disk, their version history, the codex, search, import,
//! export and sync all live here, so a UI only draws them.

pub mod codex;
pub mod config;
pub mod disk;
#[cfg(feature = "desktop")]
pub mod dropbox;
pub mod error;
pub mod export;
#[cfg(feature = "desktop")]
pub mod git;
pub mod images;
pub mod import;
pub mod library;
pub mod name;
pub mod paths;
#[cfg(feature = "pdf")]
pub mod pdf;
pub mod prompts;
#[cfg(feature = "desktop")]
pub mod providers;
pub mod responses;
pub mod rtf;
pub mod search;
#[cfg(feature = "desktop")]
mod secret;
pub mod trash;
pub mod undotree;
pub mod url;
