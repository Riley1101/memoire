//! The notes left open on each writing, kept so they are still there after a
//! restart.
//!
//! They have a file of their own, `notes.db`, beside the library index: the
//! index can be thrown away and rebuilt from the writings, and these can't. A
//! note is found again by the words it is about, nearest to where they were.
//! Fixes the writer turned down are remembered too, so the next proofread
//! doesn't bring them back, and so are the notes on what the writer meant to
//! write (`meant`: the words and the note), so no reader raises them again.
//! `reading` says which reading left a note, so the notes of one stay together;
//! the ones kept before there was such a thing have none.
//!
//! What was said about each writing is kept here too, as the panel hands it
//! over, and goes wherever the notes go.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::AiError;
use crate::event::{MarginNote, MechanicalFix};

const TABLES: [&str; 2] = ["notes", "talks"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Remark {
    Note(MarginNote),
    Fix(MechanicalFix),
    Question(String),
    Overall(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedNote {
    pub remark: Remark,
    pub words: String,
    pub block: usize,
    pub offset: usize,
    #[serde(default)]
    pub reading: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedNotes {
    pub open: Vec<SavedNote>,
    pub skipped: Vec<(String, String)>,
    pub meant: Vec<(String, String)>,
}

pub struct NoteStore {
    conn: Connection,
}

impl NoteStore {
    pub fn open(path: &Path) -> Result<Self, AiError> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_millis(500))?;
        Self::with(conn)
    }

    pub fn in_memory() -> Result<Self, AiError> {
        Self::with(Connection::open_in_memory()?)
    }

    pub fn default_path() -> Option<PathBuf> {
        memoire_core::paths::config_path()
            .ok()
            .and_then(|config| Some(config.parent()?.join("notes.db")))
    }

    fn with(conn: Connection) -> Result<Self, AiError> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS notes (
                 writing TEXT PRIMARY KEY,
                 notes TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS talks (
                 writing TEXT PRIMARY KEY,
                 talk TEXT NOT NULL
             );",
        )?;
        Ok(Self { conn })
    }

    pub fn load(&self, writing: &str) -> Result<SavedNotes, AiError> {
        let saved: Option<String> = self
            .conn
            .query_row(
                "SELECT notes FROM notes WHERE writing = ?1",
                [writing],
                |row| row.get(0),
            )
            .optional()?;
        match saved {
            Some(json) => serde_json::from_str(&json).map_err(|e| AiError::Agent(e.to_string())),
            None => Ok(SavedNotes::default()),
        }
    }

    pub fn save(&self, writing: &str, notes: &SavedNotes) -> Result<(), AiError> {
        if *notes == SavedNotes::default() {
            self.conn
                .execute("DELETE FROM notes WHERE writing = ?1", [writing])?;
            return Ok(());
        }
        let json = serde_json::to_string(notes).map_err(|e| AiError::Agent(e.to_string()))?;
        self.conn.execute(
            "INSERT INTO notes (writing, notes) VALUES (?1, ?2)
             ON CONFLICT (writing) DO UPDATE SET notes = excluded.notes",
            params![writing, json],
        )?;
        Ok(())
    }

    pub fn load_talk<T: DeserializeOwned>(&self, writing: &str) -> Result<Option<T>, AiError> {
        let saved: Option<String> = self
            .conn
            .query_row(
                "SELECT talk FROM talks WHERE writing = ?1",
                [writing],
                |row| row.get(0),
            )
            .optional()?;
        saved
            .map(|json| serde_json::from_str(&json).map_err(|e| AiError::Agent(e.to_string())))
            .transpose()
    }

    pub fn save_talk<T: Serialize>(&self, writing: &str, talk: Option<&T>) -> Result<(), AiError> {
        let Some(talk) = talk else {
            self.conn
                .execute("DELETE FROM talks WHERE writing = ?1", [writing])?;
            return Ok(());
        };
        let json = serde_json::to_string(talk).map_err(|e| AiError::Agent(e.to_string()))?;
        self.conn.execute(
            "INSERT INTO talks (writing, talk) VALUES (?1, ?2)
             ON CONFLICT (writing) DO UPDATE SET talk = excluded.talk",
            params![writing, json],
        )?;
        Ok(())
    }

    pub fn retain(&self, keep: impl Fn(&str) -> bool) -> Result<(), AiError> {
        for table in TABLES {
            let mut names = self.conn.prepare(&format!("SELECT writing FROM {table}"))?;
            let names = names
                .query_map([], |row| row.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            for name in names.iter().filter(|name| !keep(name)) {
                self.conn
                    .execute(&format!("DELETE FROM {table} WHERE writing = ?1"), [name])?;
            }
        }
        Ok(())
    }

    pub fn rename(&self, from: &str, to: &str, folder: bool) -> Result<(), AiError> {
        for table in TABLES {
            if folder {
                let (from, to) = (format!("{from}/"), format!("{to}/"));
                self.conn.execute(
                    &format!(
                        "UPDATE OR REPLACE {table}
                         SET writing = ?2 || substr(writing, length(?1) + 1)
                         WHERE substr(writing, 1, length(?1)) = ?1"
                    ),
                    params![from, to],
                )?;
            } else {
                self.conn.execute(
                    &format!("UPDATE OR REPLACE {table} SET writing = ?2 WHERE writing = ?1"),
                    params![from, to],
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes(text: &str) -> SavedNotes {
        SavedNotes {
            open: vec![SavedNote {
                remark: Remark::Question(text.into()),
                words: String::new(),
                block: 1,
                offset: 0,
                reading: 0,
            }],
            skipped: vec![("a".into(), "b".into())],
            meant: Vec::new(),
        }
    }

    #[test]
    fn notes_come_back_and_an_empty_page_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.db");
        NoteStore::open(&path)
            .unwrap()
            .save("One.md", &notes("Why?"))
            .unwrap();
        let store = NoteStore::open(&path).unwrap();
        assert_eq!(store.load("One.md").unwrap(), notes("Why?"));
        assert_eq!(store.load("Two.md").unwrap(), SavedNotes::default());
        store.save("One.md", &SavedNotes::default()).unwrap();
        assert_eq!(store.load("One.md").unwrap(), SavedNotes::default());
    }

    #[test]
    fn notes_follow_a_rename() {
        let store = NoteStore::in_memory().unwrap();
        store.save("Novel/One.md", &notes("1")).unwrap();
        store.save("Novella/One.md", &notes("2")).unwrap();
        store.rename("Novel", "Book", true).unwrap();
        assert_eq!(store.load("Book/One.md").unwrap(), notes("1"));
        assert_eq!(store.load("Novella/One.md").unwrap(), notes("2"));
        store.rename("Book/One.md", "Two.md", false).unwrap();
        assert_eq!(store.load("Two.md").unwrap(), notes("1"));
        assert_eq!(store.load("Book/One.md").unwrap(), SavedNotes::default());
        store.retain(|name| name != "Two.md").unwrap();
        assert_eq!(store.load("Two.md").unwrap(), SavedNotes::default());
        assert_eq!(store.load("Novella/One.md").unwrap(), notes("2"));
    }

    #[test]
    fn a_talk_is_kept_beside_the_notes_and_goes_where_they_go() {
        let store = NoteStore::in_memory().unwrap();
        let talk = |name: &str| store.load_talk::<Vec<String>>(name).unwrap();
        assert_eq!(talk("Novel/One.md"), None);
        let said = vec!["Why?".to_string()];
        store.save_talk("Novel/One.md", Some(&said)).unwrap();
        store.rename("Novel", "Book", true).unwrap();
        assert_eq!(talk("Book/One.md"), Some(said));
        store.save_talk::<Vec<String>>("Book/One.md", None).unwrap();
        assert_eq!(talk("Book/One.md"), None);
    }
}
