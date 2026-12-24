//! What the Svelte app keeps in the webview's `localStorage`: the theme and
//! reading style, panel widths, the daily word log, goals, binder colours, the
//! last writing. Kept here key for key, with the same JSON values, so each
//! ported screen reads exactly what its Svelte counterpart read.
//!
//! Where the values are kept is the host's: on the desktop a file beside the
//! library (`desktop.rs`), in the browser the page's own storage.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::Global;

#[cfg(feature = "desktop")]
mod desktop;

/// Keeps the values wherever the host keeps them, after every change.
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

impl Store {
    /// `values` as the host last kept them, handed back to `persist` after
    /// every change.
    pub fn new(values: BTreeMap<String, String>, persist: Persist) -> Self {
        Self {
            values,
            persist: Some(persist),
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        self.values.insert(key.to_string(), value.into());
        self.save();
    }

    /// The JSON object stored under `key` (`writing`, `export`), or an empty
    /// one when there is none or it can't be read.
    pub fn object(&self, key: &str) -> serde_json::Map<String, serde_json::Value> {
        self.get(key)
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
            .and_then(|value| match value {
                serde_json::Value::Object(map) => Some(map),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// Sets one entry of the JSON object under `key`, keeping every other
    /// entry as it was: the Svelte app keeps more there than this app reads.
    pub fn set_in(&mut self, key: &str, entry: &str, value: serde_json::Value) {
        let mut object = self.object(key);
        object.insert(entry.to_string(), value);
        self.set(key, serde_json::Value::Object(object).to_string());
    }

    /// A true-or-false preference in the `writing` object, `default` when unset.
    pub fn writing_flag(&self, entry: &str, default: bool) -> bool {
        self.object("writing")
            .get(entry)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(default)
    }

    /// Whether the app offers to make screenplays. Off until asked for in
    /// Settings; a writing that already is one opens as one either way.
    pub fn screenplays(&self) -> bool {
        self.writing_flag("screenplay", false)
    }

    fn save(&self) {
        if let Some(persist) = &self.persist {
            persist(&self.values);
        }
    }
}
