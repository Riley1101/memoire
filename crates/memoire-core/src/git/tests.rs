use super::*;
use std::fs;
use std::path::PathBuf;
use tempfile::{TempDir, tempdir};

const AUTHOR: Author = Author {
    name: "Writer",
    email: "writer@example.com",
};

struct Setup {
    _root: TempDir,
    here: PathBuf,
    there: PathBuf,
}

fn setup() -> Setup {
    let root = tempdir().unwrap();
    let remote = root.path().join("remote.git");
    let mut options = git2::RepositoryInitOptions::new();
    options.bare(true).initial_head("main");
    Repository::init_opts(&remote, &options).unwrap();
    let library = |name: &str| {
        let dir = root.path().join(name);
        fs::create_dir(&dir).unwrap();
        let repo = ensure_repo(&dir).unwrap();
        repo.set_head("refs/heads/main").unwrap();
        repo.remote("origin", remote.to_str().unwrap()).unwrap();
        dir
    };
    Setup {
        here: library("here"),
        there: library("there"),
        _root: root,
    }
}

fn write(dir: &Path, name: &str, text: &str) {
    fs::write(dir.join(name), text).unwrap();
}

fn read(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(name)).unwrap()
}

fn push(dir: &Path) -> Result<(), GitError> {
    commit_and_push(dir, "Update", "", AUTHOR)
}

fn import(dir: &Path) -> PullResult {
    pull(dir, "", AUTHOR).unwrap()
}

#[test]
fn a_first_import_keeps_the_writing_already_here() {
    let Setup { here, there, _root } = setup();
    write(&there, "One.md", "theirs");
    write(&there, "Two.md", "two");
    push(&there).unwrap();
    write(&here, "One.md", "mine");
    let result = import(&here);
    assert_eq!(result.conflicts, 1);
    assert_eq!(read(&here, "One.md"), "mine");
    assert_eq!(read(&here, "One (GitHub conflict).md"), "theirs");
    assert_eq!(read(&here, "Two.md"), "two");
    assert!(!here.join(".gitignore (GitHub conflict)").exists());
    assert!(read(&here, ".gitignore").contains(".trash/"));
    push(&here).unwrap();
}

#[test]
fn an_import_keeps_edits_that_were_never_published() {
    let Setup { here, there, _root } = setup();
    write(&there, "One.md", "first");
    push(&there).unwrap();
    import(&here);
    write(&there, "One.md", "theirs");
    push(&there).unwrap();
    write(&here, "One.md", "mine");
    assert_eq!(import(&here).conflicts, 1);
    assert_eq!(read(&here, "One.md"), "mine");
    assert_eq!(read(&here, "One (GitHub conflict).md"), "theirs");
}

#[test]
fn a_push_behind_github_is_put_right_by_an_import() {
    let Setup { here, there, _root } = setup();
    write(&there, "One.md", "one");
    push(&there).unwrap();
    import(&here);
    write(&there, "Two.md", "two");
    push(&there).unwrap();
    write(&here, "Three.md", "three");
    assert!(matches!(push(&here), Err(GitError::RemoteAhead)));
    assert_eq!(
        import(&here),
        PullResult {
            merged: true,
            conflicts: 0
        }
    );
    push(&here).unwrap();
    import(&there);
    assert_eq!(read(&there, "Three.md"), "three");
    assert_eq!(read(&here, "Two.md"), "two");
}

#[test]
fn a_second_conflict_leaves_the_first_copy_alone() {
    let Setup { here, there, _root } = setup();
    write(&there, "One.md", "first");
    push(&there).unwrap();
    import(&here);
    for (theirs, mine) in [("theirs 1", "mine 1"), ("theirs 2", "mine 2")] {
        write(&there, "One.md", theirs);
        push(&there).unwrap();
        write(&here, "One.md", mine);
        assert_eq!(import(&here).conflicts, 1);
        push(&here).unwrap();
        import(&there);
    }
    assert_eq!(read(&here, "One (GitHub conflict).md"), "theirs 1");
    assert_eq!(read(&here, "One (GitHub conflict) 2.md"), "theirs 2");
}

#[test]
fn a_writing_deleted_on_one_side_and_edited_on_the_other_stays() {
    let Setup { here, there, _root } = setup();
    write(&there, "One.md", "one");
    write(&there, "Two.md", "two");
    push(&there).unwrap();
    import(&here);
    fs::remove_file(there.join("One.md")).unwrap();
    write(&there, "Two.md", "two, edited");
    push(&there).unwrap();
    write(&here, "One.md", "one, edited");
    fs::remove_file(here.join("Two.md")).unwrap();
    import(&here);
    assert_eq!(read(&here, "One.md"), "one, edited");
    assert_eq!(read(&here, "Two.md"), "two, edited");
}

#[test]
fn a_deleted_writing_is_deleted_on_github() {
    let Setup { here, there, _root } = setup();
    write(&there, "One.md", "one");
    write(&there, "Two.md", "two");
    push(&there).unwrap();
    import(&here);
    fs::remove_file(there.join("One.md")).unwrap();
    push(&there).unwrap();
    import(&here);
    assert!(!here.join("One.md").exists());
    assert!(here.join("Two.md").exists());
}

#[test]
fn notes_arent_published_and_the_rest_of_the_librarys_data_is() {
    let Setup { here, there, _root } = setup();
    write(&here, "One.md", "one");
    let data = library_data::LibraryData::create(&here).unwrap();
    for name in [
        "goals.json".into(),
        library_data::LibraryData::notes_name("One.md"),
    ] {
        data.change(&name, |o| {
            o.insert("it".into(), 1.into());
        })
        .unwrap();
    }
    push(&here).unwrap();
    import(&there);
    assert!(there.join(".memoire/goals.json").exists());
    assert!(!there.join(".memoire/notes").exists());
    let arrived = library_data::LibraryData::open(&there).unwrap();
    assert_eq!(arrived.id(), data.id());
}

#[test]
fn publishing_with_nothing_new_makes_no_commit() {
    let Setup { here, _root, .. } = setup();
    write(&here, "One.md", "one");
    push(&here).unwrap();
    let head = || {
        let repo = Repository::open(&here).unwrap();
        repo.head().unwrap().target()
    };
    let before = head();
    push(&here).unwrap();
    assert_eq!(head(), before);
}

use library_data::LibraryData;

fn set(dir: &Path, name: &str, key: &str, value: serde_json::Value) {
    let data = LibraryData::open(dir).unwrap();
    data.change(name, |object| {
        object.insert(key.into(), value);
    })
    .unwrap();
}

fn get(dir: &Path, name: &str, key: &str) -> serde_json::Value {
    LibraryData::open(dir).unwrap().read(name).unwrap()[key].clone()
}

fn sharing() -> Setup {
    let setup = setup();
    write(&setup.here, "One.md", "one");
    LibraryData::create(&setup.here).unwrap();
    push(&setup.here).unwrap();
    import(&setup.there);
    setup
}

fn note() -> String {
    LibraryData::notes_name("One.md")
}

#[test]
fn goals_changed_on_both_sides_are_brought_together() {
    let Setup { here, there, _root } = sharing();
    for (dir, words, day) in [(&here, 30, "Mon"), (&there, 50, "Tue")] {
        set(
            dir,
            "goals.json",
            "log",
            serde_json::json!({"Sun": words, day: 1}),
        );
    }
    push(&there).unwrap();
    assert_eq!(import(&here).conflicts, 0);
    assert_eq!(
        get(&here, "goals.json", "log"),
        serde_json::json!({"Sun": 50, "Mon": 1, "Tue": 1})
    );
    push(&here).unwrap();
    import(&there);
    set(&here, "goals.json", "log", serde_json::json!({"Sun": 60}));
    set(&there, "goals.json", "log", serde_json::json!({"Sun": 70}));
    push(&there).unwrap();
    import(&here);
    assert_eq!(get(&here, "goals.json", "log")["Sun"], 80);
    let files = library_data::files(&here, true).unwrap();
    assert_eq!(files.len(), 2);
}

#[test]
fn turning_note_sync_on_keeps_the_notes_of_both_computers() {
    let Setup { here, there, _root } = sharing();
    set(&here, &note(), "words", serde_json::json!(["here"]));
    set(&there, &note(), "words", serde_json::json!(["there"]));
    LibraryData::open(&there)
        .unwrap()
        .set_syncs_notes(true)
        .unwrap();
    push(&there).unwrap();
    assert_eq!(import(&here).conflicts, 0);
    assert_eq!(
        get(&here, &note(), "words"),
        serde_json::json!(["here", "there"])
    );
    assert!(!read(&here, ".gitignore").contains("notes"));
}

#[test]
fn turning_note_sync_off_takes_notes_off_github_and_leaves_them_here() {
    let Setup { here, there, _root } = sharing();
    LibraryData::open(&there)
        .unwrap()
        .set_syncs_notes(true)
        .unwrap();
    set(&there, &note(), "words", serde_json::json!(["said"]));
    push(&there).unwrap();
    import(&here);
    set(&here, &note(), "words", serde_json::json!(["said", "here"]));

    LibraryData::open(&there)
        .unwrap()
        .set_syncs_notes(false)
        .unwrap();
    push(&there).unwrap();
    assert_eq!(get(&there, &note(), "words"), serde_json::json!(["said"]));
    import(&here);
    assert_eq!(
        get(&here, &note(), "words"),
        serde_json::json!(["said", "here"])
    );
    push(&here).unwrap();
    let repo = Repository::open(&here).unwrap();
    let tree = repo.head().unwrap().peel_to_tree().unwrap();
    assert!(tree.get_path(Path::new(library_data::NOTES_PATH)).is_err());
    assert!(read(&here, ".gitignore").contains(".memoire/notes/"));
}

#[test]
fn a_library_whose_data_went_missing_gets_it_back() {
    let Setup { here, there, _root } = sharing();
    set(&here, "goals.json", "daily", 500.into());
    push(&here).unwrap();
    fs::remove_dir_all(here.join(library_data::DIR)).unwrap();
    push(&here).unwrap();
    assert_eq!(get(&here, "goals.json", "daily"), 500);
    import(&there);
    assert_eq!(get(&there, "goals.json", "daily"), 500);
}
