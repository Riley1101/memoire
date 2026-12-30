use super::*;
use std::io::Write;
use tempfile::{TempDir, tempdir};

struct Library {
    _root: TempDir,
    places: Places,
}

fn library() -> Library {
    let root = tempdir().unwrap();
    let app = root.path().join("app");
    let config = AppConfig::in_dir(&app);
    config.save(&app.join(CONFIG)).unwrap();
    fs::create_dir_all(&config.content_directory).unwrap();
    fs::create_dir_all(&config.undotree_dir).unwrap();
    Library {
        places: Places::new(&app, &config),
        _root: root,
    }
}

fn at(stamp: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(stamp, STAMP).unwrap()
}

fn noon() -> NaiveDateTime {
    at("2026-12-29 120000")
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

fn notes(path: &Path, note: &str) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE IF NOT EXISTS notes (note TEXT);")
        .unwrap();
    conn.execute("DELETE FROM notes", []).unwrap();
    conn.execute("INSERT INTO notes VALUES (?1)", [note])
        .unwrap();
    conn
}

fn restore_now(places: &Places, backup: &Backup) -> Result<(), BackupError> {
    ask_to_restore(places, &backup.path)?;
    finish_restore(places, noon()).unwrap()
}

#[test]
fn a_restore_brings_back_what_was_backed_up() {
    let Library { places, _root } = library();
    let (app, content) = (&places.app, &places.content);
    write(&content.join("Novel/One.md"), "one");
    fs::create_dir_all(content.join("Empty binder")).unwrap();
    write(&content.join(".trash/1/payload/Old.md"), "old");
    write(&content.join(".git/HEAD"), "then");
    write(&places.history.join("index.json"), "{}");
    write(&app.join("ui-state.json"), "then");
    let old = UNIX_EPOCH + Span::from_secs(1_700_000_000);
    File::options()
        .write(true)
        .open(content.join("Novel/One.md"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    let open = notes(&app.join("notes.db"), "then");
    let backup = make(&places, Kind::Manual, noon()).unwrap();

    open.execute("UPDATE notes SET note = 'now'", []).unwrap();
    drop(open);
    write(&content.join("Novel/One.md"), "ruined");
    write(&content.join("New.md"), "new");
    write(&content.join(".git/HEAD"), "now");
    fs::remove_dir_all(content.join(".trash")).unwrap();
    fs::remove_dir(content.join("Empty binder")).unwrap();
    write(&app.join("ui-state.json"), "now");
    write(&app.join("dropbox_sync.json"), "{}");
    write(&app.join("ai.db"), "index");
    write(&app.join("usage.db"), "costs");
    restore_now(&places, &backup).unwrap();

    assert_eq!(read(&content.join("Novel/One.md")), "one");
    let modified = fs::metadata(content.join("Novel/One.md")).unwrap();
    assert_eq!(modified.modified().unwrap(), old);
    assert_eq!(read(&content.join(".trash/1/payload/Old.md")), "old");
    assert!(content.join("Empty binder").is_dir());
    assert!(!content.join("New.md").exists());
    assert_eq!(read(&content.join(".git/HEAD")), "now");
    assert_eq!(read(&app.join("ui-state.json")), "then");
    assert_eq!(read(&app.join("usage.db")), "costs");
    assert!(!app.join("dropbox_sync.json").exists());
    assert!(!app.join("ai.db").exists());
    assert!(!app.join(PENDING).exists());
    let note: String = rusqlite::Connection::open(app.join("notes.db"))
        .unwrap()
        .query_row("SELECT note FROM notes", [], |row| row.get(0))
        .unwrap();
    assert_eq!(note, "then");
    for root in [app, content, &places.history] {
        let left = fs::read_dir(root).unwrap().flatten().any(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with(STAGED) || name.starts_with(ASIDE)
        });
        assert!(!left);
    }

    let kept = places
        .list()
        .into_iter()
        .find(|backup| backup.kind == Kind::BeforeRestore)
        .unwrap();
    restore_now(&places, &kept).unwrap();
    assert_eq!(read(&content.join("New.md")), "new");
}

#[test]
fn a_restore_leaves_folders_where_this_computer_has_them() {
    let Library { places, _root } = library();
    write(&places.content.join("One.md"), "one");
    let backup = make(&places, Kind::Manual, noon()).unwrap();
    let elsewhere = library();
    restore_now(&elsewhere.places, &backup).unwrap();
    let config = AppConfig::load(&elsewhere.places.app.join(CONFIG)).unwrap();
    assert_eq!(config.content_directory, elsewhere.places.content);
    assert_eq!(config.undotree_dir, elsewhere.places.history);
    assert_eq!(read(&elsewhere.places.content.join("One.md")), "one");
}

#[test]
fn a_restore_that_fails_halfway_puts_everything_back() {
    let Library { places, _root } = library();
    write(&places.content.join("One.md"), "then");
    let backup = make(&places, Kind::Manual, noon()).unwrap();
    write(&places.content.join("One.md"), "now");
    write(&places.content.join("Two.md"), "two");
    stage(&places, &backup.path).unwrap();
    let mut swap = Swap::default();
    swap.replace_all(&places.content).unwrap();
    assert_eq!(read(&places.content.join("One.md")), "then");
    swap.undo().unwrap();
    assert_eq!(read(&places.content.join("One.md")), "now");
    assert_eq!(read(&places.content.join("Two.md")), "two");
}

#[test]
fn a_damaged_backup_changes_nothing() {
    let Library { places, _root } = library();
    write(
        &places.content.join("One.md"),
        &"a long line of words ".repeat(200),
    );
    let backup = make(&places, Kind::Manual, noon()).unwrap();
    let mut bytes = fs::read(&backup.path).unwrap();
    for byte in &mut bytes[60..75] {
        *byte ^= 0xff;
    }
    fs::write(&backup.path, bytes).unwrap();
    write(&places.content.join("One.md"), "now");
    assert!(ask_to_restore(&places, &backup.path).is_err());
    assert!(finish_restore(&places, noon()).is_none());
    assert_eq!(read(&places.content.join("One.md")), "now");
}

#[test]
fn other_zips_and_newer_backups_are_refused() {
    let Library { places, _root } = library();
    let zip_with = |name: &str, entries: &[(&str, &str)]| {
        let path = places.app.join(name);
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        for (name, text) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        path
    };
    let other = zip_with("other.zip", &[("a.txt", "a")]);
    assert!(matches!(check(&other), Err(BackupError::NotBackup)));
    let newer = zip_with("newer.zip", &[(MANIFEST, r#"{"format":2}"#)]);
    assert!(matches!(check(&newer), Err(BackupError::Newer)));

    let manifest = r#"{"format":1,"app":"","made":"","modified":{}}"#;
    write(&places.content.join("One.md"), "one");
    for name in ["content/../../out.md", "content/.git/hooks/post-commit"] {
        let sly = zip_with("sly.zip", &[(MANIFEST, manifest), (name, "x")]);
        assert!(restore(&places, &sly).is_err());
        assert_eq!(read(&places.content.join("One.md")), "one");
    }
    assert!(!places.app.join("out.md").exists());
}

#[test]
fn a_damaged_database_is_still_backed_up() {
    let Library { places, _root } = library();
    write(&places.content.join("One.md"), "one");
    write(&places.app.join("notes.db"), "not a database");
    let backup = make(&places, Kind::Manual, noon()).unwrap();
    let (mut zip, _) = open(&backup.path).unwrap();
    let text = io::read_to_string(zip.by_name("notes.db").unwrap()).unwrap();
    assert_eq!(text, "not a database");
}

#[test]
fn a_daily_backup_is_due_once_a_day_and_never_for_an_empty_library() {
    let Library { places, _root } = library();
    assert!(!is_due(&places, noon()));
    write(&places.content.join("One.md"), "one");
    assert!(is_due(&places, noon()));
    make(&places, Kind::Manual, noon()).unwrap();
    assert!(is_due(&places, noon()));
    make(&places, Kind::Daily, noon()).unwrap();
    assert!(!is_due(&places, noon()));
    assert!(is_due(&places, at("2026-12-30 000100")));
}

#[test]
fn two_backups_in_one_second_are_both_kept() {
    let Library { places, _root } = library();
    write(&places.content.join("One.md"), "one");
    make(&places, Kind::Manual, noon()).unwrap();
    make(&places, Kind::Manual, noon()).unwrap();
    assert_eq!(places.list().len(), 2);
}

#[test]
fn old_backups_thin_out_to_one_a_week() {
    let mut kept: Vec<Backup> = Vec::new();
    let backup = |made, kind| Backup {
        path: PathBuf::from(file_name(made, kind)),
        made,
        kind,
        size: 0,
    };
    kept.push(backup(at("2020-01-01 120000"), Kind::Manual));
    for day in 0..90 {
        let made = at("2026-10-01 120000") + Duration::days(day);
        kept.push(backup(made, Kind::Daily));
        kept.push(backup(made, Kind::BeforeImport));
        let gone = outdated(kept.clone());
        kept.retain(|backup| !gone.contains(backup));
    }
    let count = |kind| kept.iter().filter(|backup| backup.kind == kind).count();
    assert_eq!(count(Kind::Manual), 1);
    assert_eq!(count(Kind::BeforeImport), BEFORE_KEPT);
    assert_eq!(count(Kind::Daily), DAYS_KEPT + WEEKS_KEPT);
    let oldest = kept
        .iter()
        .filter(|backup| backup.kind == Kind::Daily)
        .map(|backup| backup.made)
        .min();
    assert!(oldest.unwrap() < at("2026-12-08 120000"));
}

#[test]
fn only_backups_are_listed() {
    let made = noon();
    for kind in Kind::ALL {
        assert_eq!(parse_name(&file_name(made, kind)), Some((made, kind)));
    }
    assert_eq!(parse_name("Memoire notes.zip"), None);
    assert_eq!(parse_name("Memoire 2026-12-29 120000 daily (1).zip"), None);
    assert_eq!(parse_name("Memoire ééééééééééééééé.zip"), None);
}

#[test]
fn backups_cant_be_kept_inside_the_library() {
    let Library { places, _root } = library();
    let inside = places.content.join("Backups");
    fs::create_dir(&inside).unwrap();
    assert!(!places.can_hold(&inside));
    assert!(places.can_hold(&places.app));
}

#[test]
fn a_missing_folder_falls_back_to_the_usual_one() {
    let Library { mut places, _root } = library();
    places.picked = Some(places.app.join("unplugged"));
    write(&places.content.join("One.md"), "one");
    let backup = make(&places, Kind::Daily, noon()).unwrap();
    assert!(backup.path.starts_with(places.app.join("backups")));
}
