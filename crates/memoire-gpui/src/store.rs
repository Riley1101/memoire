//! Small saved state: the theme and
//! reading style, panel widths, the daily word log, goals, binder colours, the
//! last place. The keys and JSON values are those 0.3 kept
//! in its browser storage, so they carry over.
//!
//! Where the values are kept is the host's: on the desktop a file beside the
//! library (`desktop.rs`), in the browser the page's own storage.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::Global;

#[cfg(feature = "desktop")]
mod desktop;

pub type Persist = Rc<dyn Fn(&BTreeMap<String, String>)>;

#[derive(Clone, Default)]
pub struct Store {
    values: BTreeMap<String, String>,
    persist: Option<Persist>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("values", &self.values)
            .finish_non_exhaustive()
    }
}

impl Global for Store {}

pub mod key {
    pub const THEME: &str = "theme";
    pub const THEME_PALETTE: &str = "themePalette";
    pub const STYLE_FLAVOUR: &str = "styleFlavour";
    pub const DENSITY: &str = "density";
    pub const PAGE_WIDTH: &str = "pageWidth";
    pub const FONT_SIZE: &str = "fontSize";
    pub const COMPANION_SIZE: &str = "companionSize";
    pub const LIBRARY_OPEN: &str = "libraryOpen";
    pub const OUTLINE_OPEN: &str = "outlineOpen";
    pub const SCENE_WIDTH: &str = "sceneWidth";
    pub const LAST_PLACE: &str = "lastPlace";
    pub const LAST_WRITING: &str = "lastWriting";
    pub const CODEX_IGNORED: &str = "codexIgnored";
    pub const BOOK_DISMISSED: &str = "bookDismissed";
    pub const WRITING: &str = "writing";
    pub const CARDS: &str = "cards";
    pub const BOOK_PLACES: &str = "bookPlaces";
}

impl Store {
    pub fn new(values: BTreeMap<String, String>, persist: Persist) -> Self {
        Self {
            values,
            persist: Some(persist),
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    pub fn flag(&self, key: &str) -> bool {
        self.get(key) == Some("true")
    }

    pub fn set_flag(&mut self, key: &str, on: bool) {
        self.set(key, on.to_string());
    }

    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        self.values.insert(key.to_string(), value.into());
        self.save();
    }

    pub fn object(&self, key: &str) -> serde_json::Map<String, serde_json::Value> {
        self.get(key)
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
            .and_then(|value| match value {
                serde_json::Value::Object(map) => Some(map),
                _ => None,
            })
            .unwrap_or_default()
    }

    pub fn set_in(&mut self, key: &str, entry: &str, value: serde_json::Value) {
        let mut object = self.object(key);
        object.insert(entry.to_string(), value);
        self.set(key, serde_json::Value::Object(object).to_string());
    }

    pub fn rename_in(&mut self, key: &str, from: &str, to: &str) {
        let mut object = self.object(key);
        if let Some(value) = object.remove(from) {
            object.insert(to.to_string(), value);
            self.set(key, serde_json::Value::Object(object).to_string());
        }
    }

    pub fn writing_flag(&self, entry: &str, default: bool) -> bool {
        self.object(key::WRITING)
            .get(entry)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(default)
    }

    pub fn screenplays(&self) -> bool {
        self.writing_flag("screenplay", false)
    }

    fn save(&self) {
        if let Some(persist) = &self.persist {
            persist(&self.values);
        }
    }
}
