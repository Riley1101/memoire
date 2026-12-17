//! What the Svelte app keeps in the webview's `localStorage`: the theme and
//! reading style, panel widths, the daily word log, goals, binder colours, the
//! last writing. Kept here key for key, with the same JSON values, so each
//! ported screen reads exactly what its Svelte counterpart read.
//!
//! The Tauri app's `localStorage` is imported whenever it is newer, so moving
//! to this app keeps every setting and the writing history.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gpui::Global;

/// The Tauri app's identifier; WebKit files its storage under it.
const TAURI_IDENTIFIER: &str = "com.memoire.app";

#[derive(Clone, Debug, Default)]
pub struct Store {
    values: BTreeMap<String, String>,
    path: Option<PathBuf>,
}

impl Global for Store {}

impl Store {
    /// The saved values, or the Tauri app's when it saved more recently: while
    /// both apps are in use, whichever ran last wins.
    pub fn load() -> Self {
        let Some(home) = dirs::home_dir() else {
            return Self::default();
        };
        let path = home.join(".memorie/ui-state.json");
        let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let tauri = tauri_local_storage_path();
        let tauri_newer = match (tauri.as_deref().and_then(modified), modified(&path)) {
            (Some(theirs), Some(ours)) => theirs > ours,
            (Some(_), None) => true,
            _ => false,
        };
        if tauri_newer && let Some(values) = tauri.as_deref().and_then(read_tauri) {
            let store = Self {
                values,
                path: Some(path),
            };
            store.save();
            return store;
        }
        let values = std::fs::read_to_string(&path)
            .ok()
            .and_then(|json| {
                serde_json::from_str(&json)
                    .map_err(|e| eprintln!("ui-state.json is unreadable, starting fresh: {e}"))
                    .ok()
            })
            .unwrap_or_default();
        Self {
            values,
            path: Some(path),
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

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            // Written aside and renamed, so a crash can't leave half a file.
            let tmp = path.with_extension("json.tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(&self.values)?)?;
            std::fs::rename(&tmp, path)
        };
        if let Err(e) = write() {
            eprintln!("Couldn't save {}: {e}", path.display());
        }
    }
}

/// The Tauri app's `localStorage`, read from WebKit's database.
fn read_tauri(db: &Path) -> Option<BTreeMap<String, String>> {
    read_local_storage(db)
        .map_err(|e| eprintln!("Couldn't import settings from {}: {e}", db.display()))
        .ok()
}

fn tauri_local_storage_path() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        // WebKit nests it under per-origin salted directories.
        let root = dirs::home_dir()?
            .join("Library/WebKit")
            .join(TAURI_IDENTIFIER);
        find_file(&root, &|name| {
            name == "localstorage.sqlite3" || name.ends_with(".localstorage")
        })
    } else {
        // WebKitGTK; the packaged app's origin is tauri://localhost.
        let path = dirs::data_dir()?
            .join(TAURI_IDENTIFIER)
            .join("localstorage/tauri_localhost_0.localstorage");
        path.exists().then_some(path)
    }
}

fn find_file(dir: &Path, matches: &dyn Fn(&str) -> bool) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_file(&path, matches) {
                return Some(found);
            }
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(matches)
        {
            return Some(path);
        }
    }
    None
}

/// WebKit's `ItemTable`: one row per key, the value as UTF-16.
fn read_local_storage(db: &Path) -> rusqlite::Result<BTreeMap<String, String>> {
    let conn =
        rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut stmt = conn.prepare("SELECT key, value FROM ItemTable")?;
    let rows = stmt.query_map([], |row| {
        let key: String = row.get(0)?;
        let value = match row.get_ref(1)? {
            rusqlite::types::ValueRef::Blob(bytes) => utf16(bytes),
            rusqlite::types::ValueRef::Text(text) => String::from_utf8_lossy(text).into_owned(),
            _ => String::new(),
        };
        Ok((key, value))
    })?;
    rows.collect()
}

fn utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_webkit_local_storage() {
        let dir = std::env::temp_dir().join(format!("memoire-store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("tauri_localhost_0.localstorage");
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "CREATE TABLE ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB NOT NULL ON CONFLICT FAIL)",
            [],
        )
        .unwrap();
        let value: Vec<u8> = "{\"spellcheck\":true,\"café\":\"✓\"}"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        conn.execute("INSERT INTO ItemTable VALUES ('writing', ?1)", [value])
            .unwrap();
        drop(conn);

        let values = read_local_storage(&db).unwrap();
        assert_eq!(values["writing"], "{\"spellcheck\":true,\"café\":\"✓\"}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
