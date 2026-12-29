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
//!
//! A library that keeps its own data (`memoire_core::library_data`) has its notes
//! there instead, a file for each writing, and [`NoteStore`] is whichever of the
//! two is in use. `notes.db` is then left as it was, for older versions, but for
//! a table (`copied`) of what each library has taken from it. A row that is new or
//! has changed since, as after going back to an older version for a while, is
//! copied again ([`AppNotes::copy_into`]): its notes join those there, and what
//! was said is taken only where nothing is.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use memoire_core::library_data::{LibraryData, digest, merge};
use memoire_core::trash::TRASH_DIR;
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

const NOTES: &str = "notes";
const TALK: &str = "talk";

pub enum NoteStore {
    App(AppNotes),
    Library(LibraryNotes),
}

impl NoteStore {
    pub fn open(path: &Path) -> Result<Self, AiError> {
        AppNotes::open(path).map(Self::App)
    }

    pub fn in_memory() -> Result<Self, AiError> {
        AppNotes::in_memory().map(Self::App)
    }

    pub fn in_library(data: LibraryData) -> Self {
        Self::Library(LibraryNotes(data))
    }

    pub fn default_path() -> Option<PathBuf> {
        memoire_core::paths::config_path()
            .ok()
            .and_then(|config| Some(config.parent()?.join("notes.db")))
    }

    pub fn load(&self, writing: &str) -> Result<SavedNotes, AiError> {
        match self {
            Self::App(store) => store.load(writing),
            Self::Library(store) => Ok(store.part(writing, NOTES)?.unwrap_or_default()),
        }
    }

    pub fn save(&self, writing: &str, notes: &SavedNotes) -> Result<(), AiError> {
        match self {
            Self::App(store) => store.save(writing, notes),
            Self::Library(store) => {
                let kept = (*notes != SavedNotes::default()).then_some(notes);
                store.set_part(writing, NOTES, kept)
            }
        }
    }

    pub fn load_talk<T: DeserializeOwned>(&self, writing: &str) -> Result<Option<T>, AiError> {
        match self {
            Self::App(store) => store.load_talk(writing),
            Self::Library(store) => store.part(writing, TALK),
        }
    }

    pub fn save_talk<T: Serialize>(&self, writing: &str, talk: Option<&T>) -> Result<(), AiError> {
        match self {
            Self::App(store) => store.save_talk(writing, talk),
            Self::Library(store) => store.set_part(writing, TALK, talk),
        }
    }

    pub fn keep_trashed(&self, keep: impl Fn(&str) -> bool) -> Result<(), AiError> {
        match self {
            Self::App(store) => {
                store.retain(|name| match name.split('/').collect::<Vec<_>>()[..] {
                    [TRASH_DIR, id, ..] => keep(id),
                    _ => true,
                })
            }
            Self::Library(LibraryNotes(data)) => {
                for id in data.trashed_notes().map_err(unkept)? {
                    if !keep(&id) {
                        data.forget_trashed(&id).map_err(unkept)?;
                    }
                }
                Ok(())
            }
        }
    }

    pub fn rename(&self, from: &str, to: &str, folder: bool) -> Result<(), AiError> {
        match self {
            Self::App(store) => store.rename(from, to, folder),
            Self::Library(LibraryNotes(data)) => data.move_notes(from, to, folder).map_err(unkept),
        }
    }
}

fn unkept(error: impl std::fmt::Display) -> AiError {
    AiError::Agent(error.to_string())
}

pub struct LibraryNotes(LibraryData);

impl LibraryNotes {
    fn part<T: DeserializeOwned>(&self, writing: &str, part: &str) -> Result<Option<T>, AiError> {
        self.0
            .read(&LibraryData::notes_name(writing))
            .map_err(unkept)?
            .remove(part)
            .map(|value| serde_json::from_value(value).map_err(unkept))
            .transpose()
    }

    fn set_part<T: Serialize>(
        &self,
        writing: &str,
        part: &str,
        value: Option<&T>,
    ) -> Result<(), AiError> {
        let value = value
            .map(serde_json::to_value)
            .transpose()
            .map_err(unkept)?;
        self.0
            .change(&LibraryData::notes_name(writing), |object| {
                match value {
                    Some(value) => object.insert(part.to_string(), value),
                    None => object.remove(part),
                };
            })
            .map_err(unkept)
    }
}

pub struct Uncopied {
    table: &'static str,
    writing: String,
    json: String,
}

pub struct AppNotes {
    conn: Connection,
}

impl AppNotes {
    pub fn uncopied(&self, data: &LibraryData) -> Result<Vec<Uncopied>, AiError> {
        let mut copied = HashSet::new();
        for id in data.ids() {
            let mut rows = self
                .conn
                .prepare("SELECT place, writing, digest FROM copied WHERE library = ?1")?;
            let rows = rows.query_map([id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                copied.insert(row?);
            }
        }
        let mut found = Vec::new();
        for (table, column) in [("notes", "notes"), ("talks", "talk")] {
            let mut rows = self
                .conn
                .prepare(&format!("SELECT writing, {column} FROM {table}"))?;
            let rows = rows.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (writing, json) = row?;
                let known = (table.to_string(), writing.clone(), digest(&json));
                if !copied.contains(&known) {
                    found.push(Uncopied {
                        table,
                        writing,
                        json,
                    });
                }
            }
        }
        Ok(found)
    }

    pub fn copy_into(&self, data: &LibraryData, rows: Vec<Uncopied>) -> Result<(), AiError> {
        for row in rows {
            match serde_json::from_str::<serde_json::Value>(&row.json) {
                Ok(value) => data
                    .change(&LibraryData::notes_name(&row.writing), |object| {
                        if row.table == "notes" {
                            let here = object.remove(NOTES);
                            object.insert(NOTES.into(), merge(NOTES, here, value));
                        } else {
                            object.entry(TALK).or_insert(value);
                        }
                    })
                    .map_err(unkept)?,
                Err(error) => eprintln!(
                    "What notes.db has on {} can't be read, and stays there: {error}",
                    row.writing
                ),
            }
            self.conn.execute(
                "INSERT OR REPLACE INTO copied (library, place, writing, digest)
                 VALUES (?1, ?2, ?3, ?4)",
                params![data.id(), row.table, row.writing, digest(&row.json)],
            )?;
        }
        Ok(())
    }

    pub fn open(path: &Path) -> Result<Self, AiError> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_millis(500))?;
        Self::with(conn)
    }

    pub fn in_memory() -> Result<Self, AiError> {
        Self::with(Connection::open_in_memory()?)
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
             );
             CREATE TABLE IF NOT EXISTS copied (
                 library TEXT NOT NULL,
                 place TEXT NOT NULL,
                 writing TEXT NOT NULL,
                 digest TEXT NOT NULL,
                 PRIMARY KEY (library, place, writing)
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

    fn both(check: impl Fn(NoteStore)) {
        check(NoteStore::in_memory().unwrap());
        let dir = tempfile::tempdir().unwrap();
        check(NoteStore::in_library(
            LibraryData::create(dir.path()).unwrap(),
        ));
    }

    #[test]
    fn notes_follow_a_rename() {
        both(follow_a_rename);
    }

    fn follow_a_rename(store: NoteStore) {
        store.save("Novel/One.md", &notes("1")).unwrap();
        store.save("Novella/One.md", &notes("2")).unwrap();
        store.rename("Novel", "Book", true).unwrap();
        assert_eq!(store.load("Book/One.md").unwrap(), notes("1"));
        assert_eq!(store.load("Novella/One.md").unwrap(), notes("2"));
        store.rename("Book/One.md", "Two.md", false).unwrap();
        assert_eq!(store.load("Two.md").unwrap(), notes("1"));
        assert_eq!(store.load("Book/One.md").unwrap(), SavedNotes::default());
        store.rename("Two.md", ".trash/7/Two.md", false).unwrap();
        store.keep_trashed(|id| id == "7").unwrap();
        assert_eq!(store.load(".trash/7/Two.md").unwrap(), notes("1"));
        store.keep_trashed(|_| false).unwrap();
        assert_eq!(
            store.load(".trash/7/Two.md").unwrap(),
            SavedNotes::default()
        );
        assert_eq!(store.load("Novella/One.md").unwrap(), notes("2"));
    }

    #[test]
    fn a_talk_is_kept_beside_the_notes_and_goes_where_they_go() {
        both(keep_a_talk);
    }

    fn keep_a_talk(store: NoteStore) {
        let talk = |name: &str| store.load_talk::<Vec<String>>(name).unwrap();
        assert_eq!(talk("Novel/One.md"), None);
        let said = vec!["Why?".to_string()];
        store.save_talk("Novel/One.md", Some(&said)).unwrap();
        store.rename("Novel", "Book", true).unwrap();
        assert_eq!(talk("Book/One.md"), Some(said));
        store.save_talk::<Vec<String>>("Book/One.md", None).unwrap();
        assert_eq!(talk("Book/One.md"), None);
    }

    #[test]
    fn a_library_takes_the_apps_notes_once_and_again_when_they_change() {
        let dir = tempfile::tempdir().unwrap();
        let data = LibraryData::create(dir.path()).unwrap();
        let app = AppNotes::in_memory().unwrap();
        app.save("One.md", &notes("Old?")).unwrap();
        app.save_talk("One.md", Some(&"old")).unwrap();
        app.save_talk("Two.md", Some(&"two")).unwrap();
        let library = NoteStore::in_library(data.clone());
        library.save("One.md", &notes("Here?")).unwrap();
        library.save_talk("One.md", Some(&"here")).unwrap();
        let copy = || {
            let rows = app.uncopied(&data).unwrap();
            let count = rows.len();
            app.copy_into(&data, rows).unwrap();
            count
        };
        let questions = |name: &str| -> Vec<Remark> {
            let saved = library.load(name).unwrap();
            saved.open.into_iter().map(|note| note.remark).collect()
        };
        let asked = |text: &str| Remark::Question(text.into());

        assert_eq!(copy(), 3);
        assert_eq!(questions("One.md"), [asked("Here?"), asked("Old?")]);
        assert_eq!(library.load("One.md").unwrap().skipped.len(), 1);
        let talk = |name: &str| library.load_talk::<String>(name).unwrap().unwrap();
        assert_eq!(
            (talk("One.md"), talk("Two.md")),
            ("here".into(), "two".into())
        );

        library.save("One.md", &SavedNotes::default()).unwrap();
        assert_eq!(copy(), 0);
        assert!(questions("One.md").is_empty());
        app.save("One.md", &notes("New?")).unwrap();
        assert_eq!(copy(), 1);
        assert_eq!(questions("One.md"), [asked("New?")]);
        assert_eq!(app.load("One.md").unwrap(), notes("New?"));

        app.conn
            .execute("INSERT INTO notes VALUES ('Bad.md', '{')", [])
            .unwrap();
        assert_eq!((copy(), copy()), (1, 0));
    }
}
