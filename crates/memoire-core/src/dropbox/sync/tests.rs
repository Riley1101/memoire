use super::*;
use crate::library_data::LibraryData;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::fs;
use std::future::Future;
use std::task::{Context, Poll, Waker};
use tempfile::{TempDir, tempdir};

fn on_disk(files: &[(&str, &str)]) -> HashMap<String, (PathBuf, String)> {
    files
        .iter()
        .map(|(name, hash)| (name.to_string(), (PathBuf::from(name), hash.to_string())))
        .collect()
}

fn synced(count: usize) -> (HashMap<String, (String, String)>, HashMap<String, String>) {
    (0..count)
        .map(|n| (format!("{n}.md"), format!("hash {n}")))
        .map(|(name, hash)| {
            (
                (name.clone(), (format!("/{name}"), hash.clone())),
                (name, hash),
            )
        })
        .unzip()
}

#[test]
fn content_hash_matches_dropbox_reference() {
    let expected = hex::encode(Sha256::digest(Sha256::digest(b"hello")));
    assert_eq!(content_hash(b"hello"), expected);
}

#[test]
fn content_hash_blocks_are_concatenated() {
    let bytes = vec![7u8; HASH_BLOCK + 10];
    let mut concatenated = Vec::new();
    concatenated.extend_from_slice(&Sha256::digest(&bytes[..HASH_BLOCK]));
    concatenated.extend_from_slice(&Sha256::digest(&bytes[HASH_BLOCK..]));

    assert_eq!(
        content_hash(&bytes),
        hex::encode(Sha256::digest(&concatenated))
    );
}

#[test]
fn classify_uses_last_sync_to_tell_which_side_moved() {
    assert_eq!(classify(Some("a"), Some("a"), None), Change::InSync);
    assert_eq!(classify(Some("a"), None, None), Change::LocalNew);
    assert_eq!(classify(None, Some("a"), None), Change::RemoteNew);
    assert_eq!(
        classify(Some("b"), Some("a"), Some("a")),
        Change::LocalModified
    );
    assert_eq!(
        classify(Some("a"), Some("b"), Some("a")),
        Change::RemoteModified
    );
}

#[test]
fn classify_detects_deletes_only_when_other_side_is_unchanged() {
    assert_eq!(classify(None, Some("a"), Some("a")), Change::LocalDeleted);
    assert_eq!(classify(Some("a"), None, Some("a")), Change::RemoteDeleted);
    assert_eq!(classify(None, Some("b"), Some("a")), Change::RemoteNew);
    assert_eq!(classify(Some("b"), None, Some("a")), Change::LocalNew);
}

#[test]
fn classify_flags_both_sides_changed_as_conflict() {
    assert_eq!(classify(Some("b"), Some("c"), Some("a")), Change::Conflict);
    assert_eq!(classify(Some("b"), Some("c"), None), Change::Conflict);
}

#[test]
fn an_empty_library_deletes_nothing_from_dropbox() {
    let (remote, base) = synced(1);
    let missing = Missing::find(&on_disk(&[]), &remote, &base);
    assert_eq!(missing.held, ["0.md"]);
    assert!(missing.deleted.is_empty());
}

#[test]
fn a_library_begun_again_deletes_nothing_from_dropbox() {
    let (remote, base) = synced(3);
    let missing = Missing::find(&on_disk(&[("Welcome.md", "new")]), &remote, &base);
    assert_eq!(missing.held.len(), 3);
    assert!(missing.deleted.is_empty());
}

#[test]
fn most_of_a_library_going_at_once_is_held() {
    let (remote, base) = synced(20);
    let left: Vec<_> = (0..9)
        .map(|n| (format!("{n}.md"), format!("hash {n}")))
        .collect();
    let left: Vec<_> = left.iter().map(|(n, h)| (n.as_str(), h.as_str())).collect();
    let missing = Missing::find(&on_disk(&left), &remote, &base);
    assert_eq!(missing.held.len(), 11);
    assert!(missing.deleted.is_empty());
}

#[test]
fn a_few_deleted_writings_are_deleted_from_dropbox() {
    let (remote, base) = synced(3);
    let missing = Missing::find(&on_disk(&[("0.md", "hash 0")]), &remote, &base);
    assert_eq!(missing.deleted, ["1.md", "2.md"]);
    assert!(missing.held.is_empty());
}

#[test]
fn a_renamed_binder_isnt_missing() {
    let (remote, base) = synced(2);
    let local = on_disk(&[("Book/0.md", "hash 0"), ("Book/1.md", "hash 1")]);
    let missing = Missing::find(&local, &remote, &base);
    assert_eq!(missing.deleted, ["0.md", "1.md"]);
    assert!(missing.held.is_empty());
}

#[derive(Default)]
struct Fake(RefCell<HashMap<String, Vec<u8>>>);

impl Remote for Fake {
    async fn list(&self) -> Result<Listing, DropboxError> {
        let files = self.0.borrow();
        let listed = files
            .iter()
            .map(|(name, bytes)| (name.clone(), (format!("/{name}"), content_hash(bytes))));
        Ok(listed.collect())
    }

    async fn upload(&self, relative: &str, contents: Vec<u8>) -> Result<(), DropboxError> {
        self.0.borrow_mut().insert(relative.to_string(), contents);
        Ok(())
    }

    async fn download(&self, path: &str) -> Result<Vec<u8>, DropboxError> {
        Ok(self.0.borrow()[&path[1..]].clone())
    }

    async fn delete(&self, path: &str) -> Result<(), DropboxError> {
        self.0.borrow_mut().remove(&path[1..]).unwrap();
        Ok(())
    }
}

impl Fake {
    fn has(&self, name: &str) -> bool {
        self.0.borrow().contains_key(name)
    }
}

fn now<T>(work: impl Future<Output = Result<T, DropboxError>>) -> T {
    let mut work = std::pin::pin!(work);
    match work.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(done) => done.unwrap(),
        Poll::Pending => panic!("the fake never waits"),
    }
}

struct Computer {
    base: Base,
    dir: TempDir,
}

impl Computer {
    fn new() -> Self {
        Self {
            base: Base::default(),
            dir: tempdir().unwrap(),
        }
    }

    fn dir(&self) -> &Path {
        self.dir.path()
    }

    fn push(&mut self, dropbox: &Fake) -> SyncResult {
        let dir = self.dir().to_path_buf();
        now(push(&dir, dropbox, &mut self.base))
    }

    fn pull(&mut self, dropbox: &Fake) -> SyncResult {
        let dir = self.dir().to_path_buf();
        now(pull(&dir, dropbox, &mut self.base))
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.dir().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.dir().join(name)).unwrap()
    }

    fn data(&self) -> LibraryData {
        LibraryData::open(self.dir()).unwrap()
    }

    fn set(&self, name: &str, key: &str, value: Value) {
        self.data()
            .change(name, |object| {
                object.insert(key.into(), value);
            })
            .unwrap();
    }

    fn get(&self, name: &str, key: &str) -> Value {
        self.data().read(name).unwrap()[key].clone()
    }
}

fn sharing() -> (Computer, Computer, Fake) {
    let (mut a, mut b, dropbox) = (Computer::new(), Computer::new(), Fake::default());
    a.write("One.md", "one");
    a.write("Two.md", "two");
    LibraryData::create(a.dir()).unwrap();
    a.push(&dropbox);
    b.pull(&dropbox);
    (a, b, dropbox)
}

fn note() -> String {
    LibraryData::notes_name("One.md")
}

#[test]
fn writings_go_across_and_deleted_ones_to_the_trash() {
    let (mut a, mut b, dropbox) = sharing();
    assert_eq!(b.read("One.md"), "one");
    fs::remove_file(a.dir().join("One.md")).unwrap();
    assert_eq!(a.push(&dropbox).deleted, 1);
    assert_eq!(b.pull(&dropbox).deleted, 1);
    assert!(!b.dir().join("One.md").exists());
    assert_eq!(crate::trash::list(b.dir()).unwrap().len(), 1);
}

#[test]
fn both_versions_of_a_writing_are_kept_each_time() {
    let (mut a, mut b, dropbox) = sharing();
    for n in ["1", "2"] {
        a.write("One.md", &format!("a{n}"));
        b.write("One.md", &format!("b{n}"));
        a.push(&dropbox);
        assert_eq!(b.push(&dropbox).conflicts, 1);
        assert_eq!(b.pull(&dropbox).conflicts, 1);
        b.push(&dropbox);
        a.pull(&dropbox);
    }
    assert_eq!(b.read("One.md"), "b2");
    assert_eq!(b.read("One (Dropbox conflict).md"), "a1");
    assert_eq!(b.read("One (Dropbox conflict) 2.md"), "a2");
}

#[test]
fn a_library_that_vanished_comes_back_with_its_data() {
    let (mut a, _, dropbox) = sharing();
    a.set("goals.json", "daily", json!(500));
    a.push(&dropbox);
    for entry in fs::read_dir(a.dir()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            fs::remove_dir_all(path).unwrap();
        } else {
            fs::remove_file(path).unwrap();
        }
    }
    let pushed = a.push(&dropbox);
    assert_eq!((pushed.held, pushed.deleted), (2, 0));
    a.pull(&dropbox);
    assert_eq!(a.read("Two.md"), "two");
    assert_eq!(a.get("goals.json", "daily"), json!(500));
}

#[test]
fn goals_are_brought_together_by_a_push() {
    let (mut a, mut b, dropbox) = sharing();
    a.set("goals.json", "log", json!({"Sun": 100}));
    a.push(&dropbox);
    b.pull(&dropbox);
    a.set("goals.json", "log", json!({"Sun": 130}));
    b.set("goals.json", "log", json!({"Sun": 150}));
    a.push(&dropbox);
    assert_eq!(b.push(&dropbox).conflicts, 0);
    a.pull(&dropbox);
    for computer in [&a, &b] {
        assert_eq!(computer.get("goals.json", "log"), json!({"Sun": 180}));
    }
    let base = std::mem::take(&mut a.base);
    assert!(now(status(a.dir(), &dropbox, base)).is_empty());
}

#[test]
fn notes_stay_here_until_the_writer_syncs_them() {
    let (mut a, mut b, dropbox) = sharing();
    a.set(&note(), "words", json!(["a"]));
    b.set(&note(), "words", json!(["b"]));
    a.push(&dropbox);
    let path = format!(".memoire/{}", note());
    assert!(!dropbox.has(&path));

    a.data().set_syncs_notes(true).unwrap();
    a.push(&dropbox);
    assert!(dropbox.has(&path));
    assert_eq!(b.push(&dropbox).conflicts, 1);
    assert_eq!(b.get(&note(), "words"), json!(["b"]));
    b.pull(&dropbox);
    assert_eq!(b.get(&note(), "words"), json!(["b", "a"]));
    b.push(&dropbox);

    a.data().set_syncs_notes(false).unwrap();
    a.push(&dropbox);
    assert!(!dropbox.has(&path));
    b.push(&dropbox);
    assert!(!dropbox.has(&path));
    b.pull(&dropbox);
    assert_eq!(a.get(&note(), "words"), json!(["a"]));
    assert_eq!(b.get(&note(), "words"), json!(["b", "a"]));
}

#[test]
fn a_settled_note_is_settled_everywhere() {
    let (mut a, mut b, dropbox) = sharing();
    a.data().set_syncs_notes(true).unwrap();
    a.set(&note(), "words", json!(["x", "y"]));
    a.push(&dropbox);
    b.pull(&dropbox);
    a.set(&note(), "words", json!(["y"]));
    b.set(&note(), "words", json!(["x", "y", "z"]));
    a.push(&dropbox);
    b.pull(&dropbox);
    assert_eq!(b.get(&note(), "words"), json!(["y", "z"]));
    b.push(&dropbox);
    a.pull(&dropbox);
    a.data().change(&note(), serde_json::Map::clear).unwrap();
    a.push(&dropbox);
    b.pull(&dropbox);
    assert!(b.data().read(&note()).unwrap().is_empty());
}

#[test]
fn data_from_a_newer_version_stops_the_sync() {
    let (_a, mut b, dropbox) = sharing();
    let newer = json!({"version": 2, "id": "x"}).to_string();
    now(dropbox.upload(ABOUT_PATH, newer.into_bytes()));
    b.data().set_syncs_notes(true).unwrap();
    let mut work = std::pin::pin!(push(b.dir.path(), &dropbox, &mut b.base));
    let done = work.as_mut().poll(&mut Context::from_waker(Waker::noop()));
    assert!(matches!(done, Poll::Ready(Err(DropboxError::Newer))));
}

#[test]
fn what_was_synced_is_remembered_for_that_folder_only() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("sync.json");
    let mut base = Base::load(&path, dir.path(), "Memoire");
    base.synced("One.md", b"one");
    base.synced(ABOUT_PATH, b"{}");
    base.save(&path).unwrap();
    let again = Base::load(&path, dir.path(), "/Memoire/");
    assert_eq!(again.files.len(), 2);
    assert_eq!(again.data[ABOUT_PATH], "{}");
    assert!(Base::load(&path, dir.path(), "Other").files.is_empty());
}
