//! Small saved state: the theme and
//! reading style, panel widths, the daily word log, goals, binder colours, the
//! last place. The keys and JSON values are those 0.3 kept
//! in its browser storage, so they carry over.
//!
//! Where the values are kept is the host's: on the desktop a file beside the
//! library (`desktop.rs`), in the browser the page's own storage.
//!
//! The writer's own words, goals and tally, and what the codex was told to
//! leave alone, are the library's ([`OWNED`]). Once a library keeps its own data
//! ([`Store::attach`], `memoire_core::library_data`) they are read and written
//! there under the same keys, and the values here are left for older versions.
//! `copied` holds the digest of each value a library has taken, so one that an
//! older version changes since is brought in again.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::Global;
use memoire_core::library_data::{self, DICTIONARY, GOALS, LibraryData, Object};
use serde_json::Value;

#[cfg(feature = "desktop")]
mod desktop;

pub type Persist = Rc<dyn Fn(&BTreeMap<String, String>)>;

struct Owned {
    key: &'static str,
    entry: Option<&'static str>,
    file: &'static str,
    part: &'static str,
}

const fn owned(
    key: &'static str,
    entry: Option<&'static str>,
    file: &'static str,
    part: &'static str,
) -> Owned {
    Owned {
        key,
        entry,
        file,
        part,
    }
}

const OWNED: [Owned; 7] = [
    owned(key::CODEX_IGNORED, None, DICTIONARY, "ignoredNames"),
    owned(key::BOOK_DISMISSED, None, DICTIONARY, "dismissedFacts"),
    owned(
        key::WRITING,
        Some("personalDictionary"),
        DICTIONARY,
        "words",
    ),
    owned(key::WRITING, Some("dailyGoal"), GOALS, "daily"),
    owned(key::WRITING, Some("sceneGoals"), GOALS, "scenes"),
    owned(key::WRITING, Some("projectGoals"), GOALS, "projects"),
    owned(key::WRITING, Some("log"), GOALS, library_data::LOG),
];

const COPIED: &str = "copied";

#[derive(Clone)]
struct Library {
    data: LibraryData,
    files: BTreeMap<&'static str, Object>,
}

impl Library {
    fn new(data: LibraryData) -> Self {
        let mut library = Self {
            data,
            files: BTreeMap::new(),
        };
        library.reread();
        library
    }

    fn reread(&mut self) {
        for file in [DICTIONARY, GOALS] {
            match self.data.read(file) {
                Ok(object) => {
                    self.files.insert(file, object);
                }
                Err(error) => eprintln!("Couldn't read the library's {file}: {error}"),
            }
        }
    }

    fn get(&self, owned: &Owned) -> Option<&Value> {
        self.files.get(owned.file)?.get(owned.part)
    }

    fn set(&mut self, owned: &Owned, value: Value) {
        let object = self.files.entry(owned.file).or_default();
        object.insert(owned.part.to_string(), value.clone());
        let saved = self.data.change(owned.file, |object| {
            object.insert(owned.part.to_string(), value);
        });
        if let Err(error) = saved {
            eprintln!("Couldn't save the library's {}: {error}", owned.file);
        }
    }
}

pub struct Uncopied {
    owned: &'static Owned,
    value: Value,
    digest: String,
}

#[derive(Clone, Default)]
pub struct Store {
    values: BTreeMap<String, String>,
    library: Option<Library>,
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

fn whole(key: &str) -> Option<&'static Owned> {
    OWNED
        .iter()
        .find(|owned| owned.key == key && owned.entry.is_none())
}

impl Store {
    pub fn new(values: BTreeMap<String, String>, persist: Persist) -> Self {
        Self {
            values,
            library: None,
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

    pub fn library_data(&self) -> Option<&LibraryData> {
        self.library.as_ref().map(|library| &library.data)
    }

    pub fn attach(&mut self, data: LibraryData) {
        self.library = Some(Library::new(data));
    }

    pub fn reread_library(&mut self) {
        if let Some(library) = &mut self.library {
            library.reread();
        }
    }

    pub fn uncopied(&self, data: &LibraryData) -> Vec<Uncopied> {
        let copied = self.kept_object(COPIED);
        OWNED
            .iter()
            .filter_map(|owned| {
                let value = match owned.entry {
                    Some(entry) => self.kept_object(owned.key).remove(entry)?,
                    None => self.kept(owned.key)?,
                };
                let digest = library_data::digest(&value.to_string());
                let known = data.ids().any(|id| {
                    copied.get(id).and_then(|c| c.get(owned.part)?.as_str()) == Some(&digest)
                });
                (!known).then_some(Uncopied {
                    owned,
                    value,
                    digest,
                })
            })
            .collect()
    }

    pub fn copy_into(&mut self, data: &LibraryData, parts: Vec<Uncopied>) -> std::io::Result<()> {
        let mut copied = self.kept_object(COPIED);
        let mut known = match copied.remove(data.id()) {
            Some(Value::Object(known)) => known,
            _ => Object::new(),
        };
        for Uncopied {
            owned,
            value,
            digest,
        } in parts
        {
            data.change(owned.file, |object| {
                let here = object.remove(owned.part);
                let both = library_data::merge(owned.part, here, value);
                object.insert(owned.part.to_string(), both);
            })?;
            known.insert(owned.part.to_string(), digest.into());
        }
        copied.insert(data.id().to_string(), known.into());
        self.set(COPIED, Value::Object(copied).to_string());
        Ok(())
    }

    fn kept(&self, key: &str) -> Option<Value> {
        serde_json::from_str(self.get(key)?).ok()
    }

    fn kept_object(&self, key: &str) -> Object {
        match self.kept(key) {
            Some(Value::Object(object)) => object,
            _ => Object::new(),
        }
    }

    pub fn value(&self, key: &str) -> Option<Value> {
        match (&self.library, whole(key)) {
            (Some(library), Some(owned)) => library.get(owned).cloned(),
            _ => self.kept(key),
        }
    }

    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        if let (Some(library), Some(owned)) = (&mut self.library, whole(key)) {
            match serde_json::from_str(&value) {
                Ok(value) => library.set(owned, value),
                Err(error) => eprintln!("Couldn't save {key}: {error}"),
            }
            return;
        }
        self.values.insert(key.to_string(), value);
        self.save();
    }

    pub fn object(&self, key: &str) -> Object {
        let mut object = match self.value(key) {
            Some(Value::Object(object)) => object,
            _ => Object::new(),
        };
        if let Some(library) = &self.library {
            for owned in OWNED.iter().filter(|owned| owned.key == key) {
                let Some(entry) = owned.entry else { continue };
                object.remove(entry);
                if let Some(value) = library.get(owned) {
                    object.insert(entry.to_string(), value.clone());
                }
            }
        }
        object
    }

    pub fn set_in(&mut self, key: &str, entry: &str, value: Value) {
        let owned = OWNED
            .iter()
            .find(|owned| owned.key == key && owned.entry == Some(entry));
        if let (Some(library), Some(owned)) = (&mut self.library, owned) {
            library.set(owned, value);
            return;
        }
        let mut object = if whole(key).is_some() {
            self.object(key)
        } else {
            self.kept_object(key)
        };
        object.insert(entry.to_string(), value);
        self.set(key, Value::Object(object).to_string());
    }

    pub fn rename_in(&mut self, key: &str, from: &str, to: &str) {
        let mut object = self.object(key);
        if let Some(value) = object.remove(from) {
            object.insert(to.to_string(), value);
            self.set(key, Value::Object(object).to_string());
        }
    }

    pub fn writing_flag(&self, entry: &str, default: bool) -> bool {
        self.object(key::WRITING)
            .get(entry)
            .and_then(Value::as_bool)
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn before() -> Store {
        let mut store = Store::default();
        store.set(key::CODEX_IGNORED, r#"["Bob"]"#);
        store.set_in(key::WRITING, "personalDictionary", json!(["zed"]));
        store.set_in(key::WRITING, "log", json!({"2026-12-29": 40}));
        store.set_in(key::WRITING, "spellcheck", json!(false));
        store
    }

    fn join(store: &mut Store, data: &LibraryData) -> usize {
        let parts = store.uncopied(data);
        let count = parts.len();
        store.copy_into(data, parts).unwrap();
        store.attach(data.clone());
        count
    }

    #[test]
    fn a_library_takes_over_what_is_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let data = LibraryData::create(dir.path()).unwrap();
        let mut store = before();
        let kept = store.values.clone();
        assert_eq!(join(&mut store, &data), 3);
        assert_eq!(store.value(key::CODEX_IGNORED), Some(json!(["Bob"])));
        assert!(!store.writing_flag("spellcheck", true));

        store.set(key::CODEX_IGNORED, r#"["Bob","Ann"]"#);
        store.set_in(key::WRITING, "dailyGoal", json!(500));
        store.set_in(key::WRITING, "spellcheck", json!(true));
        store.set_in(key::BOOK_DISMISSED, "Novel", json!(["Tense: Past"]));
        store.set_in(key::BOOK_DISMISSED, "Book", json!(["Tense: Past"]));
        assert_eq!(store.object(key::BOOK_DISMISSED).len(), 2);
        assert_eq!(store.object(key::WRITING)["dailyGoal"], json!(500));
        assert_eq!(store.object(key::WRITING)["log"], json!({"2026-12-29": 40}));

        assert_eq!(store.values[key::CODEX_IGNORED], kept[key::CODEX_IGNORED]);
        let writing = store.kept_object(key::WRITING);
        assert_eq!(writing.get("dailyGoal"), None);
        assert_eq!(writing["personalDictionary"], json!(["zed"]));
        assert_eq!(writing["spellcheck"], json!(true));

        let mut again = before();
        again.attach(data);
        assert_eq!(again.value(key::CODEX_IGNORED), Some(json!(["Bob", "Ann"])));
        assert_eq!(again.object(key::WRITING)["dailyGoal"], json!(500));
    }

    #[test]
    fn what_an_older_version_changed_since_is_brought_in() {
        let dir = tempfile::tempdir().unwrap();
        let data = LibraryData::create(dir.path()).unwrap();
        let mut store = before();
        join(&mut store, &data);
        assert_eq!(join(&mut store, &data), 0);

        let mut older = Store::new(store.values.clone(), Rc::new(|_| {}));
        older.set_in(key::WRITING, "personalDictionary", json!(["yak", "zed"]));
        store.set_in(key::WRITING, "personalDictionary", json!(["ant", "zed"]));
        assert_eq!(join(&mut older, &data), 1);
        assert_eq!(
            older.object(key::WRITING)["personalDictionary"],
            json!(["ant", "zed", "yak"])
        );
    }

    #[test]
    fn a_second_computer_adds_what_it_has() {
        let dir = tempfile::tempdir().unwrap();
        let data = LibraryData::create(dir.path()).unwrap();
        join(&mut before(), &data);
        let mut second = Store::default();
        second.set(key::CODEX_IGNORED, r#"["Cat"]"#);
        second.set_in(key::WRITING, "log", json!({"2026-12-29": 90}));
        assert_eq!(join(&mut second, &data), 2);
        assert_eq!(
            second.value(key::CODEX_IGNORED),
            Some(json!(["Bob", "Cat"]))
        );
        assert_eq!(
            second.object(key::WRITING)["log"],
            json!({"2026-12-29": 90})
        );
    }
}
