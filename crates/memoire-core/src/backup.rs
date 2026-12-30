//! Backups: one dated zip of everything that can't be made again, kept beside
//! the app's own files or in a folder the writer picked.
//!
//! ```text
//! Memoire 2026-12-29 143205 daily.zip
//!   manifest.json    which format, which version, when each file was changed
//!   content/         the library, with its trash
//!   history/         every version of every writing
//!   notes.db  usage.db  ui-state.json  config.yaml
//! ```
//!
//! Left out: `ai.db`, which is rebuilt from the writings; logs; the sign-ins;
//! the library's `.git`; and `dropbox_sync.json`, since an old one would have
//! the next sync take newer files for deleted ones. A linked folder isn't part
//! of the library and isn't followed.
//!
//! A backup is written under another name, read back whole, and only then given
//! its own. [`prune`] keeps the last daily ones and one a week before that, a
//! few from before imports and restores, and all the writer made.
//!
//! A restore is asked for ([`ask_to_restore`]) and done when the app next
//! starts ([`finish_restore`]), before anything is open. What is here is backed
//! up first. The backup is unpacked beside what it replaces, then the two change
//! places by renaming, so a restore that fails puts everything back. The place
//! of the library, the history and the backups stays as it is on this computer,
//! and so do the library's `.git` and what AI has cost, if there is any.

use crate::config::AppConfig;
use crate::error::BackupError;
use crate::library::discover_files;
use chrono::{Datelike, Duration, NaiveDateTime};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration as Span, SystemTime, UNIX_EPOCH};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

const FORMAT: u32 = 1;
const MANIFEST: &str = "manifest.json";
const PREFIX: &str = "Memoire ";
const STAMP: &str = "%Y-%m-%d %H%M%S";
const PENDING: &str = "restore.json";
const STAGED: &str = ".restoring";
const ASIDE: &str = ".replaced";

const CONTENT: &str = "content";
const HISTORY: &str = "history";
const CONFIG: &str = "config.yaml";
const USAGE: &str = "usage.db";
const DATABASES: [&str; 2] = ["notes.db", USAGE];
const FILES: [&str; 2] = ["ui-state.json", CONFIG];
const FORGOTTEN: [&str; 2] = ["ai.db", "dropbox_sync.json"];
const SIDECARS: [&str; 3] = ["-wal", "-shm", "-journal"];

const DAYS_KEPT: usize = 7;
const WEEKS_KEPT: usize = 4;
const BEFORE_KEPT: usize = 3;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Daily,
    Manual,
    BeforeImport,
    BeforeRestore,
}

impl Kind {
    const ALL: [Self; 4] = [
        Self::Daily,
        Self::Manual,
        Self::BeforeImport,
        Self::BeforeRestore,
    ];

    fn tag(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Manual => "manual",
            Self::BeforeImport => "before import",
            Self::BeforeRestore => "before restore",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    pub path: PathBuf,
    pub made: NaiveDateTime,
    pub kind: Kind,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct Places {
    app: PathBuf,
    content: PathBuf,
    history: PathBuf,
    picked: Option<PathBuf>,
}

impl Places {
    pub fn new(app: &Path, config: &AppConfig) -> Self {
        Self {
            app: app.to_path_buf(),
            content: config.content_directory.clone(),
            history: config.undotree_dir.clone(),
            picked: config.backup_dir.clone(),
        }
    }

    fn default_folder(&self) -> PathBuf {
        self.app.join("backups")
    }

    pub fn folder(&self) -> PathBuf {
        self.picked
            .clone()
            .filter(|picked| picked.is_dir())
            .unwrap_or_else(|| self.default_folder())
    }

    pub fn can_hold(&self, folder: &Path) -> bool {
        let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let folder = real(folder);
        !folder.starts_with(real(&self.content)) && !folder.starts_with(real(&self.history))
    }

    pub fn list(&self) -> Vec<Backup> {
        let folders: HashSet<PathBuf> = [self.folder(), self.default_folder()].into();
        let mut backups: Vec<Backup> = folders.iter().flat_map(|folder| list_in(folder)).collect();
        backups.sort_by(|a, b| b.made.cmp(&a.made).then_with(|| b.path.cmp(&a.path)));
        backups
    }
}

fn file_name(made: NaiveDateTime, kind: Kind) -> String {
    format!("{PREFIX}{} {}.zip", made.format(STAMP), kind.tag())
}

fn parse_name(name: &str) -> Option<(NaiveDateTime, Kind)> {
    let rest = name.strip_prefix(PREFIX)?.strip_suffix(".zip")?;
    let (stamp, tag) = rest.split_at_checked("2026-12-29 143205".len())?;
    let made = NaiveDateTime::parse_from_str(stamp, STAMP).ok()?;
    let kind = Kind::ALL
        .into_iter()
        .find(|kind| tag.strip_prefix(' ') == Some(kind.tag()))?;
    Some((made, kind))
}

fn list_in(folder: &Path) -> Vec<Backup> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let (made, kind) = parse_name(entry.file_name().to_str()?)?;
            let size = entry.metadata().ok().filter(fs::Metadata::is_file)?.len();
            Some(Backup {
                path: entry.path(),
                made,
                kind,
                size,
            })
        })
        .collect()
}

pub fn is_due(places: &Places, now: NaiveDateTime) -> bool {
    let done = places
        .list()
        .iter()
        .any(|backup| backup.kind == Kind::Daily && backup.made.date() == now.date());
    !done && has_writings(places)
}

pub fn has_writings(places: &Places) -> bool {
    discover_files(&places.content).is_ok_and(|files| !files.is_empty())
}

#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    format: u32,
    app: String,
    made: String,
    modified: BTreeMap<String, u64>,
}

fn is_left_out(name: &str) -> bool {
    name == ".git"
        || name == ".DS_Store"
        || name.starts_with(STAGED)
        || name.starts_with(ASIDE)
        || (name.starts_with('.') && name.ends_with(".tmp"))
}

struct Found {
    name: String,
    path: PathBuf,
    folder: bool,
}

fn walk(dir: &Path, name: &str, found: &mut Vec<Found>) -> Result<(), BackupError> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            return Err(BackupError::Name(path));
        };
        if is_left_out(file_name) {
            continue;
        }
        let name = format!("{name}/{file_name}");
        let folder = entry.file_type()?.is_dir();
        if folder {
            walk(&path, &name, found)?;
        } else if !path.is_file() {
            continue;
        }
        found.push(Found { name, path, folder });
    }
    Ok(())
}

fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

fn copy_database(from: &Path, to: &Path) -> Result<(), BackupError> {
    let copied = rusqlite::Connection::open(from).and_then(|conn| {
        conn.busy_timeout(Span::from_secs(5))?;
        conn.execute("VACUUM INTO ?1", [to.to_string_lossy()])
    });
    if let Err(error) = copied {
        eprintln!(
            "{} is backed up as it is, since it can't be read: {error}",
            from.display()
        );
        let _ = fs::remove_file(to);
        fs::copy(from, to)?;
    }
    Ok(())
}

fn create_private(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn write_zip(places: &Places, to: &Path, made: NaiveDateTime) -> Result<(), BackupError> {
    let mut zip = ZipWriter::new(create_private(to)?);
    let options = SimpleFileOptions::default().large_file(true);
    let mut modified = BTreeMap::new();

    let mut found = Vec::new();
    walk(&places.content, CONTENT, &mut found)?;
    walk(&places.history, HISTORY, &mut found)?;
    for Found { name, path, folder } in found {
        if folder {
            zip.add_directory(name, options)?;
            continue;
        }
        let mut file = match File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        if let Ok(time) = file.metadata().and_then(|meta| meta.modified()) {
            modified.insert(name.clone(), millis(time));
        }
        zip.start_file(name, options)?;
        io::copy(&mut file, &mut zip)?;
    }

    for name in DATABASES {
        let from = places.app.join(name);
        if !from.is_file() {
            continue;
        }
        let copy = to.with_extension(format!("{name}.tmp"));
        let _ = fs::remove_file(&copy);
        let added = copy_database(&from, &copy).and_then(|()| {
            zip.start_file(name, options)?;
            io::copy(&mut File::open(&copy)?, &mut zip)?;
            Ok(())
        });
        let _ = fs::remove_file(&copy);
        added?;
    }
    for name in FILES {
        let from = places.app.join(name);
        if from.is_file() {
            zip.start_file(name, options)?;
            io::copy(&mut File::open(from)?, &mut zip)?;
        }
    }

    let manifest = Manifest {
        format: FORMAT,
        app: env!("CARGO_PKG_VERSION").to_string(),
        made: made.format("%Y-%m-%dT%H:%M:%S").to_string(),
        modified,
    };
    zip.start_file(MANIFEST, options)?;
    serde_json::to_writer(&mut zip, &manifest).map_err(io::Error::from)?;
    zip.finish()?.sync_all()?;
    Ok(())
}

fn open(path: &Path) -> Result<(ZipArchive<File>, Manifest), BackupError> {
    let mut zip = ZipArchive::new(File::open(path)?).map_err(|_| BackupError::NotBackup)?;
    let manifest = {
        let file = zip.by_name(MANIFEST).map_err(|_| BackupError::NotBackup)?;
        let raw: serde_json::Value =
            serde_json::from_reader(file).map_err(|_| BackupError::NotBackup)?;
        if raw["format"].as_u64().is_some_and(|f| f > FORMAT.into()) {
            return Err(BackupError::Newer);
        }
        serde_json::from_value(raw).map_err(|_| BackupError::NotBackup)?
    };
    Ok((zip, manifest))
}

pub fn check(path: &Path) -> Result<(), BackupError> {
    let (mut zip, _) = open(path)?;
    for at in 0..zip.len() {
        let mut file = zip.by_index(at).map_err(|_| BackupError::Damaged)?;
        io::copy(&mut file, &mut io::sink()).map_err(|_| BackupError::Damaged)?;
    }
    Ok(())
}

pub fn make(places: &Places, kind: Kind, now: NaiveDateTime) -> Result<Backup, BackupError> {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let folder = places.folder();
    fs::create_dir_all(&folder)?;

    let mut made = now;
    while folder.join(file_name(made, kind)).exists() {
        made += Duration::seconds(1);
    }
    let path = folder.join(file_name(made, kind));
    let unfinished = folder.join(format!(".{}.tmp", file_name(made, kind)));
    let written = write_zip(places, &unfinished, made)
        .and_then(|()| check(&unfinished))
        .and_then(|()| Ok(fs::rename(&unfinished, &path)?));
    if let Err(error) = written {
        let _ = fs::remove_file(&unfinished);
        return Err(error);
    }
    let size = fs::metadata(&path)?.len();
    prune(&folder);
    Ok(Backup {
        path,
        made,
        kind,
        size,
    })
}

fn outdated(mut backups: Vec<Backup>) -> Vec<Backup> {
    backups.sort_by_key(|backup| std::cmp::Reverse(backup.made));
    let (mut days, mut imports, mut restores) = (0, 0, 0);
    let mut weeks = HashSet::new();
    backups.retain(|backup| {
        let over = |count: &mut usize, most: usize| {
            *count += 1;
            *count > most
        };
        match backup.kind {
            Kind::Manual => false,
            Kind::BeforeImport => over(&mut imports, BEFORE_KEPT),
            Kind::BeforeRestore => over(&mut restores, BEFORE_KEPT),
            Kind::Daily => {
                over(&mut days, DAYS_KEPT) && {
                    let week = backup.made.iso_week();
                    weeks.len() >= WEEKS_KEPT || !weeks.insert((week.year(), week.week()))
                }
            }
        }
    });
    backups
}

fn prune(folder: &Path) {
    for backup in outdated(list_in(folder)) {
        if let Err(error) = fs::remove_file(&backup.path) {
            eprintln!(
                "The old backup {} is still there: {error}",
                backup.path.display()
            );
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Pending {
    backup: PathBuf,
    #[serde(default)]
    kept: bool,
}

fn save_pending(places: &Places, pending: &Pending) -> Result<(), BackupError> {
    let json = serde_json::to_vec(pending).map_err(io::Error::from)?;
    crate::disk::write_atomic(&places.app.join(PENDING), json)?;
    Ok(())
}

pub fn ask_to_restore(places: &Places, backup: &Path) -> Result<(), BackupError> {
    check(backup)?;
    save_pending(
        places,
        &Pending {
            backup: backup.to_path_buf(),
            kept: false,
        },
    )
}

pub fn forget_restore(places: &Places) {
    let _ = fs::remove_file(places.app.join(PENDING));
}

pub fn finish_restore(places: &Places, now: NaiveDateTime) -> Option<Result<(), BackupError>> {
    let json = fs::read(places.app.join(PENDING)).ok()?;
    let restored = serde_json::from_slice::<Pending>(&json)
        .map_err(|error| io::Error::from(error).into())
        .and_then(|mut pending| {
            check(&pending.backup)?;
            if !pending.kept {
                make(places, Kind::BeforeRestore, now)?;
                pending.kept = true;
                save_pending(places, &pending)?;
            }
            restore(places, &pending.backup)
        });
    forget_restore(places);
    Some(restored)
}

fn staged_path(places: &Places, name: &str) -> Result<Option<PathBuf>, BackupError> {
    let mut parts = Vec::new();
    for part in Path::new(name).components() {
        match part {
            Component::Normal(part) => match part.to_str() {
                Some(part) if !is_left_out(part) => parts.push(part),
                _ => return Err(BackupError::NotBackup),
            },
            _ => return Err(BackupError::NotBackup),
        }
    }
    let within = |root: &Path, parts: &[&str]| {
        let mut path = root.join(STAGED);
        path.extend(parts);
        path
    };
    Ok(match parts.split_first() {
        Some((&CONTENT, rest)) => Some(within(&places.content, rest)),
        Some((&HISTORY, rest)) => Some(within(&places.history, rest)),
        Some((&name, [])) if DATABASES.contains(&name) || FILES.contains(&name) => {
            Some(within(&places.app, &[name]))
        }
        _ => None,
    })
}

fn stage(places: &Places, backup: &Path) -> Result<(), BackupError> {
    let (mut zip, manifest) = open(backup)?;
    for root in [&places.content, &places.history, &places.app] {
        fs::create_dir_all(root.join(STAGED))?;
    }
    for at in 0..zip.len() {
        let mut from = zip.by_index(at)?;
        let name = from.name()?.into_owned();
        let Some(path) = staged_path(places, &name)? else {
            continue;
        };
        if from.is_dir() {
            fs::create_dir_all(path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut to = File::create(path)?;
        io::copy(&mut from, &mut to)?;
        if let Some(modified) = manifest.modified.get(&name) {
            to.set_modified(UNIX_EPOCH + Span::from_millis(*modified))?;
        }
        to.sync_all()?;
    }

    let staged = places.app.join(STAGED);
    if places.app.join(USAGE).exists() {
        let _ = fs::remove_file(staged.join(USAGE));
    }
    let config = staged.join(CONFIG);
    match AppConfig::load(&config) {
        Ok(theirs) => AppConfig {
            content_directory: places.content.clone(),
            undotree_dir: places.history.clone(),
            backup_dir: places.picked.clone(),
            ..theirs
        }
        .save(&config)
        .map_err(io::Error::other)?,
        Err(_) if config.exists() => fs::remove_file(&config)?,
        Err(_) => {}
    }
    Ok(())
}

#[derive(Default)]
struct Swap {
    moved: Vec<(PathBuf, PathBuf)>,
    asides: Vec<PathBuf>,
}

impl Swap {
    fn put(&mut self, from: PathBuf, to: PathBuf) -> io::Result<()> {
        fs::rename(&from, &to)?;
        self.moved.push((from, to));
        Ok(())
    }

    fn aside(&mut self, root: &Path) -> io::Result<PathBuf> {
        let name = crate::library::first_free(ASIDE, |name| root.join(name).exists());
        let aside = root.join(name);
        fs::create_dir(&aside)?;
        self.asides.push(aside.clone());
        Ok(aside)
    }

    fn bring_in(&mut self, root: &Path) -> io::Result<()> {
        for entry in fs::read_dir(root.join(STAGED))?.collect::<io::Result<Vec<_>>>()? {
            self.put(entry.path(), root.join(entry.file_name()))?;
        }
        Ok(())
    }

    fn replace_all(&mut self, root: &Path) -> io::Result<()> {
        let aside = self.aside(root)?;
        for entry in fs::read_dir(root)?.collect::<io::Result<Vec<_>>>()? {
            let name = entry.file_name();
            let linked_folder = entry.file_type()?.is_symlink() && entry.path().is_dir();
            if !is_left_out(&name.to_string_lossy()) && !linked_folder {
                self.put(entry.path(), aside.join(name))?;
            }
        }
        self.bring_in(root)
    }

    fn replace_files(&mut self, root: &Path) -> io::Result<()> {
        let aside = self.aside(root)?;
        let staged = root.join(STAGED);
        let going = DATABASES
            .into_iter()
            .chain(FILES)
            .filter(|name| staged.join(name).exists())
            .chain(FORGOTTEN);
        for name in going {
            for end in [""].into_iter().chain(SIDECARS) {
                let name = format!("{name}{end}");
                if root.join(&name).exists() {
                    self.put(root.join(&name), aside.join(&name))?;
                }
            }
        }
        self.bring_in(root)
    }

    fn undo(&mut self) -> io::Result<()> {
        while let Some((from, to)) = self.moved.pop() {
            fs::rename(to, from)?;
        }
        Ok(())
    }
}

fn restore(places: &Places, backup: &Path) -> Result<(), BackupError> {
    let roots = [&places.content, &places.history, &places.app];
    let clear_staged = || {
        for root in roots {
            let _ = fs::remove_dir_all(root.join(STAGED));
        }
    };
    clear_staged();
    let mut swap = Swap::default();
    let done = stage(places, backup).and_then(|()| {
        swap.replace_all(&places.content)?;
        swap.replace_all(&places.history)?;
        swap.replace_files(&places.app)?;
        Ok(())
    });
    if done.is_err() {
        swap.undo().map_err(BackupError::Unfinished)?;
    }
    clear_staged();
    for aside in &swap.asides {
        let _ = fs::remove_dir_all(aside);
    }
    done
}

#[cfg(test)]
mod tests;
