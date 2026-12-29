//! What belongs to the writer but isn't writing, kept inside the library so it
//! goes where the library goes.
//!
//! ```text
//! .memoire/
//!   version.json       { "version": 1, "id": "…", "syncNotes": false }
//!   dictionary.json    { "words": […], "ignoredNames": […], "dismissedFacts": {scope: […]} }
//!   goals.json         { "daily": n, "scenes": {writing: n}, "projects": {binder: n}, "log": {day: n} }
//!   notes/
//!     Novel/One.md.json  { "notes": {…}, "talk": {…} }
//! ```
//!
//! `version.json` is written last and is what says the folder is in use; without
//! it the app keeps these things in its own folder, as versions before 0.4.3 do.
//! `id` tells one library from another, so each computer knows what it has
//! already copied in ([`digest`] of each part).
//!
//! Every file is one JSON object with a `version`. A change reads the file again
//! and replaces only its own part, so what a newer app added stays. A file or a
//! folder from a newer version is read and never written. One that can't be read
//! is moved aside as `.damaged` before a new one is begun, and a file with
//! nothing left in it is removed.
//!
//! Notes sit at the path of their writing, so they move with it. A name too long
//! to add `.json` to is cut short and told apart by a hash.
//!
//! [`merge`] brings two copies of a part together: lists hold everything in
//! either, and where both have a number the one already here stays, except for
//! the words written in a day, where the larger is kept.
//!
//! A sync has more to go on ([`merge_files`]): the file as both sides last had it.
//! What one side took out goes, what either added stays, and the words both wrote
//! in a day are added up. A note is the same note wherever in the page it has
//! moved to. A conversation can't be mixed, so if both went on with it the one
//! here stays. Two libraries begun apart become one: the smaller `id` wins, and
//! `formerly` holds the other, so nothing is copied in twice.
//!
//! Notes are private, so they sync only if the writer says so (`syncNotes`), and
//! where that isn't clear they don't.

use crate::disk;
use crate::library::resolve_in;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::io;
use std::path::{Path, PathBuf};

pub const DIR: &str = ".memoire";
pub const ABOUT_PATH: &str = ".memoire/version.json";
pub const NOTES_PATH: &str = ".memoire/notes";
pub const NOTES: &str = "notes";
pub const DICTIONARY: &str = "dictionary.json";
pub const GOALS: &str = "goals.json";
pub const LOG: &str = "log";

const ABOUT: &str = "version.json";
const FORMERLY: &str = "formerly";
const SYNC_NOTES: &str = "syncNotes";
const TALK: &str = "talk";
const VERSION_KEY: &str = "version";
const VERSION: u64 = 1;
const LONGEST_NAME: usize = 255;

pub type Object = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryData {
    dir: PathBuf,
    id: String,
    formerly: Vec<String>,
    writable: bool,
}

fn read_object(path: &Path) -> io::Result<Option<Object>> {
    match disk::read_to_string(path) {
        Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn write_object(path: &Path, object: &Object) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        disk::create_dir_all(parent)?;
    }
    let mut text = serde_json::to_string_pretty(object)?;
    text.push('\n');
    disk::write_atomic(path, text)
}

fn version(object: &Object) -> u64 {
    object
        .get(VERSION_KEY)
        .and_then(Value::as_u64)
        .unwrap_or(VERSION)
}

fn newer() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "It was saved by a newer Memoire. Update to change it.",
    )
}

fn about(content_dir: &Path) -> Option<Object> {
    let path = content_dir.join(DIR).join(ABOUT);
    read_object(&path).unwrap_or_else(|error| {
        eprintln!("Couldn't read {}: {error}", path.display());
        None
    })
}

pub fn syncs_notes(content_dir: &Path) -> bool {
    about(content_dir).is_some_and(|about| says_sync(&about))
}

fn says_sync(about: &Object) -> bool {
    about.get(SYNC_NOTES).and_then(Value::as_bool) == Some(true)
}

pub fn says_sync_notes(about: &str) -> bool {
    serde_json::from_str(about).is_ok_and(|about| says_sync(&about))
}

pub fn is_data(relative: &str) -> bool {
    relative
        .strip_prefix(DIR)
        .is_some_and(|rest| rest.starts_with('/') && rest.ends_with(".json"))
}

pub fn is_note(relative: &str) -> bool {
    relative
        .strip_prefix(NOTES_PATH)
        .is_some_and(|rest| rest.starts_with('/'))
}

pub fn files(content_dir: &Path, notes: bool) -> io::Result<Vec<(String, PathBuf)>> {
    let mut found = Vec::new();
    let mut folders = vec![(DIR.to_string(), content_dir.join(DIR))];
    while let Some((name, folder)) = folders.pop() {
        if !disk::is_dir(&folder) || (name == NOTES_PATH && !notes) {
            continue;
        }
        for entry in disk::read_dir(folder)? {
            let entry = entry?;
            let name = format!("{name}/{}", entry.file_name().to_string_lossy());
            if entry.file_type()?.is_dir() {
                folders.push((name, entry.path()));
            } else if is_data(&name) {
                found.push((name, entry.path()));
            }
        }
    }
    Ok(found)
}

impl LibraryData {
    pub fn open(content_dir: &Path) -> Option<Self> {
        let about = about(content_dir)?;
        Some(Self {
            dir: content_dir.join(DIR),
            id: about.get("id")?.as_str()?.to_string(),
            formerly: about
                .get(FORMERLY)
                .and_then(|ids| serde_json::from_value(ids.clone()).ok())
                .unwrap_or_default(),
            writable: version(&about) <= VERSION,
        })
    }

    pub fn create(content_dir: &Path) -> io::Result<Self> {
        if let Some(data) = Self::open(content_dir) {
            return Ok(data);
        }
        let id = uuid::Uuid::new_v4().to_string();
        let mut about = Object::new();
        about.insert(VERSION_KEY.into(), VERSION.into());
        about.insert("id".into(), id.clone().into());
        let dir = content_dir.join(DIR);
        write_object(&dir.join(ABOUT), &about)?;
        Ok(Self {
            dir,
            id,
            formerly: Vec::new(),
            writable: true,
        })
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        std::iter::once(&self.id)
            .chain(&self.formerly)
            .map(String::as_str)
    }

    pub fn syncs_notes(&self) -> bool {
        self.read(ABOUT).is_ok_and(|about| says_sync(&about))
    }

    pub fn set_syncs_notes(&self, on: bool) -> io::Result<()> {
        self.change(ABOUT, |about| {
            about.insert(SYNC_NOTES.into(), on.into());
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn is_writable(&self) -> bool {
        self.writable
    }

    pub fn read(&self, name: &str) -> io::Result<Object> {
        Ok(read_object(&self.dir.join(name))?.unwrap_or_default())
    }

    pub fn change(&self, name: &str, change: impl FnOnce(&mut Object)) -> io::Result<()> {
        if !self.writable {
            return Err(newer());
        }
        let path = self.dir.join(name);
        let (was, there) = match read_object(&path) {
            Ok(object) => (object.clone().unwrap_or_default(), object.is_some()),
            Err(error) if error.kind() == io::ErrorKind::InvalidData || is_syntax(&error) => {
                self.set_aside(&path)?;
                (Object::new(), false)
            }
            Err(error) => return Err(error),
        };
        if version(&was) > VERSION {
            return Err(newer());
        }
        let mut now = was.clone();
        change(&mut now);
        now.remove(VERSION_KEY);
        if now.is_empty() {
            return if there {
                disk::remove_file(&path)
            } else {
                Ok(())
            };
        }
        now.insert(VERSION_KEY.into(), VERSION.into());
        if now == was {
            return Ok(());
        }
        write_object(&path, &now)
    }

    fn set_aside(&self, path: &Path) -> io::Result<()> {
        let named = |stem: &str| {
            let mut name = path.as_os_str().to_owned();
            name.push(format!(".{stem}"));
            PathBuf::from(name)
        };
        let free = crate::library::first_free("damaged", |stem| disk::exists(named(stem)));
        eprintln!(
            "{} can't be read, and is kept as {free}",
            path.strip_prefix(&self.dir).unwrap_or(path).display()
        );
        disk::rename(path, named(&free))
    }

    pub fn notes_name(writing: &str) -> String {
        let (folder, name) = match writing.rsplit_once('/') {
            Some((folder, name)) => (format!("{folder}/"), name),
            None => (String::new(), writing),
        };
        format!("{NOTES}/{folder}{}", notes_file(name))
    }

    fn notes_path(&self, writing: &str, folder: bool) -> io::Result<PathBuf> {
        resolve_in(&self.dir, writing).map_err(io::Error::other)?;
        Ok(self.dir.join(if folder {
            format!("{NOTES}/{writing}")
        } else {
            Self::notes_name(writing)
        }))
    }

    pub fn move_notes(&self, from: &str, to: &str, folder: bool) -> io::Result<()> {
        let (from, to) = (self.notes_path(from, folder)?, self.notes_path(to, folder)?);
        if from == to || !disk::exists(&from) {
            return Ok(());
        }
        if !self.writable {
            return Err(newer());
        }
        move_over(&from, &to)
    }

    pub fn trashed_notes(&self) -> io::Result<Vec<String>> {
        let trash = self.dir.join(NOTES).join(crate::trash::TRASH_DIR);
        if !disk::is_dir(&trash) {
            return Ok(Vec::new());
        }
        disk::read_dir(trash)?
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect()
    }

    pub fn forget_trashed(&self, id: &str) -> io::Result<()> {
        if !self.writable {
            return Err(newer());
        }
        let trash = self.dir.join(NOTES).join(crate::trash::TRASH_DIR);
        disk::remove_dir_all(resolve_in(&trash, id).map_err(io::Error::other)?)
    }
}

fn is_syntax(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(<dyn std::error::Error + Send + Sync>::is::<serde_json::Error>)
}

fn move_over(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        disk::create_dir_all(parent)?;
    }
    let same = || Some(disk::canonicalize(from).ok()? == disk::canonicalize(to).ok()?);
    if !disk::exists(to) || !disk::is_dir(from) || same() == Some(true) {
        return disk::rename(from, to);
    }
    for entry in disk::read_dir(from)? {
        let entry = entry?;
        move_over(&entry.path(), &to.join(entry.file_name()))?;
    }
    disk::remove_dir(from)
}

fn notes_file(name: &str) -> String {
    let whole = format!("{name}.json");
    if whole.len() <= LONGEST_NAME {
        return whole;
    }
    let end = format!("~{}.json", &digest(name)[..16]);
    let mut cut = LONGEST_NAME - end.len();
    while !name.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{end}", &name[..cut])
}

pub fn digest(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

pub fn merge(part: &str, here: Option<Value>, other: Value) -> Value {
    let here = here.filter(|here| !here.is_null());
    bring_together(part, None, here, Some(other)).unwrap_or(Value::Null)
}

fn is_same(a: &Value, b: &Value) -> bool {
    let remark = |note: &Value| note.get("remark").cloned();
    a == b || (remark(a).is_some() && remark(a) == remark(b))
}

fn bring_together(
    part: &str,
    base: Option<&Option<Value>>,
    ours: Option<Value>,
    theirs: Option<Value>,
) -> Option<Value> {
    if ours == theirs || base == Some(&theirs) {
        return ours;
    }
    if base == Some(&ours) {
        return theirs;
    }
    let was = base.and_then(Option::as_ref);
    match (ours, theirs) {
        (Some(only), None) | (None, Some(only)) => Some(only),
        (Some(Value::Object(ours)), Some(Value::Object(mut theirs))) if part != TALK => {
            let was = was.and_then(Value::as_object);
            let mut all = Object::new();
            let mut put = |key: String, ours, theirs| {
                let was = base.map(|_| was.and_then(|was| was.get(&key)).cloned());
                let within = if part == LOG { LOG } else { key.as_str() };
                if let Some(value) = bring_together(within, was.as_ref(), ours, theirs) {
                    all.insert(key, value);
                }
            };
            for (key, value) in ours {
                let other = theirs.remove(&key);
                put(key, Some(value), other);
            }
            for (key, value) in theirs {
                put(key, None, Some(value));
            }
            Some(Value::Object(all))
        }
        (Some(Value::Array(ours)), Some(Value::Array(theirs))) => {
            let was = was.and_then(Value::as_array);
            let has = |list: &[Value], item: &Value| list.iter().any(|other| is_same(other, item));
            let known = |item: &Value| was.is_some_and(|was| has(was, item));
            let new: Vec<Value> = theirs
                .iter()
                .filter(|item| !has(&ours, item) && !known(item))
                .cloned()
                .collect();
            let kept = ours
                .into_iter()
                .filter(|item| has(&theirs, item) || !known(item));
            Some(Value::Array(kept.chain(new).collect()))
        }
        (Some(ours), Some(theirs)) if part == LOG => match (ours.as_i64(), theirs.as_i64()) {
            (Some(here), Some(there)) if base.is_some() => {
                let was = was.and_then(Value::as_i64).unwrap_or(0);
                Some((here + there - was).max(0).into())
            }
            (Some(here), Some(there)) => Some(here.max(there).into()),
            _ => Some(ours),
        },
        (ours, _) => ours,
    }
}

pub fn merge_files(relative: &str, base: Option<&str>, ours: &str, theirs: &str) -> Option<String> {
    let parse = |text: &str| {
        serde_json::from_str::<Object>(text)
            .ok()
            .filter(|object| version(object) <= VERSION)
    };
    let (ours, theirs) = (parse(ours)?, parse(theirs)?);
    let base = base.and_then(parse);
    let known = base.clone().map(|base| Some(Value::Object(base)));
    let merged = bring_together(
        "",
        known.as_ref(),
        Some(Value::Object(ours.clone())),
        Some(Value::Object(theirs.clone())),
    )?;
    let Value::Object(mut merged) = merged else {
        return None;
    };
    if relative == ABOUT_PATH {
        settle_ids(&mut merged, &ours, &theirs);
        if base.is_none() {
            let both = says_sync(&ours) && says_sync(&theirs);
            merged.insert(SYNC_NOTES.into(), both.into());
        }
    }
    let mut text = serde_json::to_string_pretty(&merged).ok()?;
    text.push('\n');
    Some(text)
}

fn settle_ids(merged: &mut Object, ours: &Object, theirs: &Object) {
    let mut ids: Vec<String> = [ours, theirs]
        .into_iter()
        .flat_map(|about| {
            let formerly = about.get(FORMERLY).and_then(Value::as_array);
            about
                .get("id")
                .into_iter()
                .chain(formerly.into_iter().flatten())
        })
        .filter_map(|id| id.as_str().map(String::from))
        .collect();
    ids.sort();
    ids.dedup();
    let chosen = [ours, theirs]
        .into_iter()
        .filter_map(|about| about.get("id")?.as_str())
        .min()
        .map(String::from);
    if let Some(chosen) = chosen {
        ids.retain(|id| *id != chosen);
        merged.insert("id".into(), chosen.into());
        if !ids.is_empty() {
            merged.insert(FORMERLY.into(), ids.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use tempfile::tempdir;

    fn put(data: &LibraryData, name: &str, value: Value) {
        data.change(name, |object| {
            object.insert("it".into(), value);
        })
        .unwrap();
    }

    fn get(data: &LibraryData, name: &str) -> Value {
        data.read(name).unwrap()["it"].clone()
    }

    #[test]
    fn a_library_has_no_data_of_its_own_until_it_is_made() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join(DIR)).unwrap();
        fs::write(dir.path().join(DIR).join(GOALS), "{}").unwrap();
        assert_eq!(LibraryData::open(dir.path()), None);
        let made = LibraryData::create(dir.path()).unwrap();
        assert_eq!(LibraryData::open(dir.path()), Some(made.clone()));
        assert_eq!(LibraryData::create(dir.path()).unwrap(), made);
        assert!(!syncs_notes(dir.path()));
    }

    #[test]
    fn a_change_keeps_what_it_doesnt_know() {
        let dir = tempdir().unwrap();
        let data = LibraryData::create(dir.path()).unwrap();
        let path = dir.path().join(DIR).join(GOALS);
        fs::write(&path, r#"{"version":1,"later":[1]}"#).unwrap();
        put(&data, GOALS, json!(5));
        assert_eq!(data.read(GOALS).unwrap()["later"], json!([1]));
        assert_eq!(get(&data, GOALS), json!(5));
        data.change(GOALS, Map::clear).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn what_a_newer_version_saved_is_read_and_not_written() {
        let dir = tempdir().unwrap();
        let data = LibraryData::create(dir.path()).unwrap();
        let path = dir.path().join(DIR).join(GOALS);
        let text = r#"{"version":2,"it":1}"#;
        fs::write(&path, text).unwrap();
        assert_eq!(get(&data, GOALS), json!(1));
        assert!(data.change(GOALS, Map::clear).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);

        fs::write(
            dir.path().join(DIR).join(ABOUT),
            r#"{"version":2,"id":"a"}"#,
        )
        .unwrap();
        let data = LibraryData::open(dir.path()).unwrap();
        assert!(!data.is_writable());
        assert!(data.change(DICTIONARY, Map::clear).is_err());
    }

    #[test]
    fn a_damaged_file_is_kept_aside() {
        let dir = tempdir().unwrap();
        let data = LibraryData::create(dir.path()).unwrap();
        let path = dir.path().join(DIR).join(GOALS);
        for text in ["{\"it\": <<<<", "[1]"] {
            fs::write(&path, text).unwrap();
            assert!(data.read(GOALS).is_err());
            put(&data, GOALS, json!(2));
            assert_eq!(get(&data, GOALS), json!(2));
        }
        let aside = |end: &str| {
            let name = format!("{GOALS}.damaged{end}");
            fs::read_to_string(dir.path().join(DIR).join(name)).unwrap()
        };
        assert_eq!(aside(""), "{\"it\": <<<<");
        assert_eq!(aside(" 2"), "[1]");
    }

    #[test]
    fn notes_move_with_their_writing() {
        let dir = tempdir().unwrap();
        let data = LibraryData::create(dir.path()).unwrap();
        let name = LibraryData::notes_name;
        put(&data, &name("Novel/One.md"), json!(1));
        put(&data, &name("Novel/Part/Two.md"), json!(2));
        put(&data, &name("Book/Three.md"), json!(3));
        data.move_notes("Novel", "Book", true).unwrap();
        data.move_notes("Nothing.md", "Book/One.md", false).unwrap();
        for (writing, it) in [("One", 1), ("Part/Two", 2), ("Three", 3)] {
            assert_eq!(get(&data, &name(&format!("Book/{writing}.md"))), json!(it));
        }
        data.move_notes("Book", "book", true).unwrap();
        data.move_notes("book/One.md", ".trash/7/One.md", false)
            .unwrap();
        assert_eq!(data.trashed_notes().unwrap(), ["7"]);
        data.forget_trashed("7").unwrap();
        assert!(data.read(&name(".trash/7/One.md")).unwrap().is_empty());
        assert!(data.move_notes("../a.md", "b.md", false).is_err());
    }

    #[test]
    fn long_names_fit_and_stay_apart() {
        let long = "é".repeat(126);
        let (a, b) = (notes_file(&long), notes_file(&format!("{long}e")));
        assert!(a.len() <= LONGEST_NAME && b.len() <= LONGEST_NAME);
        assert_ne!(a, b);
        assert_eq!(notes_file("One.md"), "One.md.json");
    }

    #[test]
    fn two_copies_are_brought_together() {
        let words = merge("words", Some(json!(["a", "b"])), json!(["b", "c"]));
        assert_eq!(words, json!(["a", "b", "c"]));
        let goals = merge(
            "scenes",
            Some(json!({"One.md": 5})),
            json!({"One.md": 9, "Two.md": 7}),
        );
        assert_eq!(goals, json!({"One.md": 5, "Two.md": 7}));
        let log = merge(LOG, Some(json!({"d": 5, "e": 9})), json!({"d": 9, "e": 5}));
        assert_eq!(log, json!({"d": 9, "e": 9}));
        assert_eq!(merge("daily", None, json!(500)), json!(500));
    }

    fn merged(relative: &str, base: Option<Value>, ours: Value, theirs: Value) -> Value {
        let base = base.map(|base| base.to_string());
        let text = merge_files(
            relative,
            base.as_deref(),
            &ours.to_string(),
            &theirs.to_string(),
        );
        serde_json::from_str(&text.unwrap()).unwrap()
    }

    #[test]
    fn a_sync_keeps_what_was_added_and_drops_what_was_taken_out() {
        let both = merged(
            "",
            Some(json!({"words": ["a", "b", "c"], "daily": 5, "log": {"d": 100}})),
            json!({"words": ["a", "b", "x"], "daily": 5, "log": {"d": 150, "e": 10}}),
            json!({"words": ["b", "c", "y"], "daily": 7, "log": {"d": 130, "e": 20}}),
        );
        assert_eq!(both["words"], json!(["b", "x", "y"]));
        assert_eq!(both["daily"], json!(7));
        assert_eq!(both["log"], json!({"d": 180, "e": 30}));
        let begun_apart = merged("", None, json!({"log": {"d": 5}}), json!({"log": {"d": 9}}));
        assert_eq!(begun_apart["log"], json!({"d": 9}));
    }

    #[test]
    fn a_note_that_moved_is_still_one_note() {
        let note = |text: &str, block: u32| json!({"remark": {"question": text}, "block": block});
        let both = merged(
            "",
            Some(json!({"notes": {"open": [note("a", 1), note("b", 2)]}, "talk": {"items": [1]}})),
            json!({"notes": {"open": [note("a", 3), note("b", 4)]}, "talk": {"items": [1, 2]}}),
            json!({"notes": {"open": [note("a", 5), note("c", 6)]}, "talk": {"items": [1, 3]}}),
        );
        assert_eq!(both["notes"]["open"], json!([note("a", 3), note("c", 6)]));
        assert_eq!(both["talk"]["items"], json!([1, 2]));
    }

    #[test]
    fn two_libraries_begun_apart_become_one() {
        let a = json!({"version": 1, "id": "a", "syncNotes": true});
        let b = json!({"version": 1, "id": "b"});
        let here = merged(ABOUT_PATH, None, a.clone(), b.clone());
        assert_eq!(here, merged(ABOUT_PATH, None, b, a.clone()));
        assert_eq!(here["id"], json!("a"));
        assert_eq!(here["formerly"], json!(["b"]));
        assert_eq!(here["syncNotes"], json!(false));
        let off = json!({"version": 1, "id": "a", "syncNotes": false});
        let edited = json!({"version": 1, "id": "a", "syncNotes": true, "later": 1});
        let turned_off = merged(ABOUT_PATH, Some(a), off, edited);
        assert_eq!(turned_off["syncNotes"], json!(false));
    }

    #[test]
    fn a_file_that_cant_be_merged_is_left_to_the_sync() {
        for theirs in ["<<<<", "[]", r#"{"version": 2}"#] {
            assert_eq!(merge_files("", None, "{}", theirs), None);
        }
    }

    #[test]
    fn only_the_librarys_json_is_synced() {
        let dir = tempdir().unwrap();
        let data = LibraryData::create(dir.path()).unwrap();
        put(&data, GOALS, json!(1));
        put(&data, &LibraryData::notes_name("Novel/One.md"), json!(1));
        fs::write(dir.path().join(DIR).join("goals.json.damaged"), "x").unwrap();
        let names = |notes| {
            let found = files(dir.path(), notes).unwrap();
            let mut names: Vec<String> = found.into_iter().map(|(name, _)| name).collect();
            names.sort();
            names
        };
        assert_eq!(names(false), [".memoire/goals.json", ABOUT_PATH]);
        assert_eq!(names(true).len(), 3);
        data.set_syncs_notes(true).unwrap();
        assert!(syncs_notes(dir.path()) && data.syncs_notes());
        assert!(is_note(".memoire/notes/One.md.json") && !is_note(ABOUT_PATH));
    }
}
