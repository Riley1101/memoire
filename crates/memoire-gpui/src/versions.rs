//! The writings' version history: an `UndoTree`, kept in the folder 0.3 used.
//! What the writer does on purpose is recorded as a version; autosaves share
//! one (`memoire_core::undotree`).

use gpui::Global;
use memoire_core::undotree::{HistorySummary, UndoTree};
use std::path::Path;

pub struct Versions(UndoTree);

impl Global for Versions {}

impl Versions {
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

    pub fn dir(&self) -> Option<std::path::PathBuf> {
        self.0.dir().map(Path::to_path_buf)
    }

    pub fn current(&mut self, name: &str) -> Option<String> {
        self.0.current_content(name)
    }

    pub fn record(&mut self, name: &str, content: &str) {
        self.0.add_change(name, content);
        self.persist();
    }

    pub fn autosave(&mut self, name: &str, content: &str) {
        self.0.autosave(name, content);
        self.persist();
    }

    pub fn seal(&mut self, name: &str) {
        self.0.seal(name);
    }

    pub fn catch_up(&mut self, name: &str, on_disk: &str) {
        self.0.catch_up(name, on_disk);
        self.persist();
    }

    pub fn summary(&mut self, name: &str) -> Option<HistorySummary> {
        self.0.get_history(name).map(HistorySummary::from)
    }

    pub fn goto(&mut self, name: &str, id: usize) -> Option<String> {
        let text = self.0.goto_version(name, id)?;
        self.persist();
        Some(text)
    }

    pub fn step(&mut self, name: &str, forward: bool) -> Option<String> {
        let text = if forward {
            self.0.redo_latest_branch(name)
        } else {
            self.0.undo(name)
        }?;
        self.persist();
        Some(text)
    }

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
