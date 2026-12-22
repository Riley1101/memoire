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
        let modified = |p: &Path| newest_change(p);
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
            memoire_core::fs::write_atomic(path, serde_json::to_vec_pretty(&self.values)?)
        };
        if let Err(e) = write() {
            eprintln!("Couldn't save {}: {e}", path.display());
        }
    }
}

/// When `path` last changed: a file's own time, or for a folder (WebView2's
/// LevelDB), its newest file's, as a database appends to files in place.
fn newest_change(path: &Path) -> Option<std::time::SystemTime> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_dir() {
        return meta.modified().ok();
    }
    std::fs::read_dir(path)
        .ok()?
        .flatten()
        .filter_map(|entry| entry.metadata().ok()?.modified().ok())
        .max()
}

/// The Tauri app's `localStorage`: WebKit's database, or on Windows
/// WebView2's LevelDB folder.
fn read_tauri(db: &Path) -> Option<BTreeMap<String, String>> {
    #[cfg(windows)]
    let read = read_chromium_local_storage(db);
    #[cfg(not(windows))]
    let read = read_local_storage(db).map_err(|e| e.to_string());
    read.map_err(|e| eprintln!("Couldn't import settings from {}: {e}", db.display()))
        .ok()
}

/// Chromium's `localStorage` (WebView2's, on Windows): a LevelDB whose keys
/// are `_`, the origin, a NUL, then the key; keys and values each start with
/// a byte saying how the rest is written, 0 for UTF-16, 1 for Latin-1. Only
/// the Tauri app's origin is read.
#[cfg(any(windows, test))]
fn read_chromium_local_storage(dir: &Path) -> Result<BTreeMap<String, String>, String> {
    use rusty_leveldb::{DB, LdbIterator, Options};
    // Read from a copy: the Tauri app may be running and hold the lock, and
    // opening a database writes to it.
    let copy = std::env::temp_dir().join(format!("memoire-webview2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&copy);
    std::fs::create_dir_all(&copy).map_err(|e| e.to_string())?;
    let read = (|| {
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
            if entry.file_name() != "LOCK" && entry.path().is_file() {
                std::fs::copy(entry.path(), copy.join(entry.file_name()))
                    .map_err(|e| e.to_string())?;
            }
        }
        let options = Options {
            create_if_missing: false,
            ..Options::default()
        };
        let mut db = DB::open(&copy, options).map_err(|e| e.to_string())?;
        let mut iter = db.new_iter().map_err(|e| e.to_string())?;
        let mut values = BTreeMap::new();
        while let Some((key, value)) = iter.next() {
            let Some(rest) = key.strip_prefix(b"_") else {
                continue;
            };
            let Some(nul) = rest.iter().position(|&b| b == 0) else {
                continue;
            };
            let (origin, key) = (&rest[..nul], &rest[nul + 1..]);
            if !String::from_utf8_lossy(origin).contains("tauri.localhost") {
                continue;
            }
            if let (Some(key), Some(value)) = (chromium_string(key), chromium_string(&value)) {
                values.insert(key, value);
            }
        }
        Ok(values)
    })();
    let _ = std::fs::remove_dir_all(&copy);
    read
}

/// One of Chromium's `localStorage` strings: a format byte, then the text.
#[cfg(any(windows, test))]
fn chromium_string(bytes: &[u8]) -> Option<String> {
    match bytes.split_first()? {
        (0, text) => Some(utf16(text)),
        (1, text) => Some(text.iter().map(|&b| char::from(b)).collect()),
        _ => None,
    }
}

fn tauri_local_storage_path() -> Option<PathBuf> {
    if cfg!(windows) {
        // WebView2, under the app's folder in local app data.
        let path = dirs::data_local_dir()?
            .join(TAURI_IDENTIFIER)
            .join("EBWebView/Default/Local Storage/leveldb");
        path.exists().then_some(path)
    } else if cfg!(target_os = "macos") {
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
#[cfg_attr(windows, allow(dead_code))]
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

    #[test]
    fn reads_webview2_local_storage() {
        let dir = tempfile::tempdir().unwrap();
        let mut db =
            rusty_leveldb::DB::open(dir.path(), rusty_leveldb::Options::default()).unwrap();
        let utf16 = |text: &str| -> Vec<u8> {
            std::iter::once(0)
                .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
                .collect()
        };
        let latin1 = |text: &str| -> Vec<u8> { std::iter::once(1).chain(text.bytes()).collect() };
        let key = |origin: &str, key: Vec<u8>| -> Vec<u8> {
            [b"_", origin.as_bytes(), b"\0", &key].concat()
        };
        db.put(b"META:http://tauri.localhost", b"\x08\x01").unwrap();
        db.put(
            &key("http://tauri.localhost", latin1("writing")),
            &utf16("{\"spellcheck\":true,\"café\":\"✓\"}"),
        )
        .unwrap();
        db.put(
            &key("http://tauri.localhost", latin1("theme")),
            &latin1("dark"),
        )
        .unwrap();
        db.put(
            &key("https://example.com", latin1("theme")),
            &latin1("light"),
        )
        .unwrap();
        db.flush().unwrap();
        db.close().unwrap();
        drop(db);

        let values = read_chromium_local_storage(dir.path()).unwrap();
        assert_eq!(values.len(), 2);
        assert_eq!(values["writing"], "{\"spellcheck\":true,\"café\":\"✓\"}");
        assert_eq!(values["theme"], "dark");
    }
}
