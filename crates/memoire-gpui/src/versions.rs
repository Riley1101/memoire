//! The writings' version history: an `UndoTree` read and written the way
//! `memoire_core::AppState` does it, in the folder 0.3 used.
//!
//! Not `AppState` itself: that brings the note database, the indexer and a
//! tokio runtime, and the editor only needs the history.

use gpui::Global;
use memoire_core::undotree::{HistorySummary, UndoTree};
use std::path::Path;

pub struct Versions(UndoTree);

impl Global for Versions {}

impl Versions {
    /// The history in `dir`. Without one, versions are kept for this session
    /// only.
    pub fn load(dir: Option<&Path>) -> Self {
        let tree = dir.map_or_else(UndoTree::new, |dir| {
            UndoTree::load(dir).unwrap_or_else(|error| {
                eprintln!(
                    "memoire-gpui: can't open version history at {}: {error}",
                    dir.display()
                );
                UndoTree::new()
            })
        });
        Self(tree)
    }

    /// The folder the history is kept in; `None` for one kept in memory.
    pub fn dir(&self) -> Option<std::path::PathBuf> {
        self.0.dir().map(Path::to_path_buf)
    }

    /// `read_writing`: the current version wins over the file, since a
    /// restored version is only written to the file at the next save.
    pub fn current(&mut self, name: &str) -> Option<String> {
        self.0.current_content(name)
    }

    /// `save_writing`'s second half: the saved text becomes a new version.
    pub fn record(&mut self, name: &str, content: &str) {
        self.0.add_change(name, content);
        self.persist();
    }

    pub fn summary(&mut self, name: &str) -> Option<HistorySummary> {
        self.0.get_history(name).map(HistorySummary::from)
    }

    /// Makes version `id` the current one and returns its text.
    pub fn goto(&mut self, name: &str, id: usize) -> Option<String> {
        let text = self.0.goto_version(name, id)?;
        self.persist();
        Some(text)
    }

    /// Makes the version before the current one current, or with
    /// `forward` the one after it (the newest branch), and returns its text.
    pub fn step(&mut self, name: &str, forward: bool) -> Option<String> {
        let text = if forward {
            self.0.redo_latest_branch(name)
        } else {
            self.0.undo(name)
        }?;
        self.persist();
        Some(text)
    }

    /// Any other change to the history (the trash moving a writing's
    /// versions with it), saved straight away.
    pub fn update(&mut self, change: impl FnOnce(&mut UndoTree)) {
        change(&mut self.0);
        self.persist();
    }

    fn persist(&mut self) {
        if let Err(error) = self.0.save() {
            eprintln!("memoire-gpui: can't save version history: {error}");
        }
    }
}
