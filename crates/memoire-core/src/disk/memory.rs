//! The browser's disk: folders and files in memory, with `std::fs`'s calls
//! and its errors, so code written for a real disk runs on it unchanged.
//!
//! Everything a call changes is noted, by path, until the web build takes
//! the changes to keep them ([`take_changes`]). A path noted and then gone
//! is a deletion; one still there is its current contents, so a file written
//! ten times between two saves is kept once.
//!
//! A page has one thread, so the disk is that thread's.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{Error, ErrorKind, Result};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use web_time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
enum Node {
    Dir {
        modified: SystemTime,
    },
    File {
        bytes: Rc<[u8]>,
        modified: SystemTime,
    },
}

impl Node {
    fn metadata(&self) -> Metadata {
        match self {
            Node::Dir { modified } => Metadata {
                dir: true,
                len: 0,
                modified: *modified,
            },
            Node::File { bytes, modified } => Metadata {
                dir: false,
                len: bytes.len() as u64,
                modified: *modified,
            },
        }
    }
}

#[derive(Default)]
struct Disk {
    /// Every folder and file but the root, which is always there.
    nodes: BTreeMap<PathBuf, Node>,
    /// Paths changed since the changes were last taken.
    changed: BTreeSet<PathBuf>,
    on_change: Option<Rc<dyn Fn()>>,
}

thread_local! {
    static DISK: RefCell<Disk> = RefCell::default();
}

/// One path's state, to keep: `None` when it was deleted.
pub struct Change {
    pub path: String,
    pub entry: Option<Entry>,
}

/// A folder or file as it is kept: `bytes` is `None` for a folder.
pub struct Entry {
    pub bytes: Option<Vec<u8>>,
    /// Milliseconds since 1970.
    pub modified: f64,
}

/// Fills the disk with what was kept, before anything reads it. A file's
/// folders needn't be listed: they are made with it.
pub fn mount(entries: impl IntoIterator<Item = (String, Entry)>) {
    DISK.with_borrow_mut(|disk| {
        for (path, entry) in entries {
            let path = normal(Path::new(&path));
            if path == Path::new("/") {
                continue;
            }
            let modified = UNIX_EPOCH + Duration::from_millis(entry.modified.max(0.) as u64);
            for parent in path.ancestors().skip(1) {
                if parent != Path::new("/") {
                    disk.nodes
                        .entry(parent.to_path_buf())
                        .or_insert(Node::Dir { modified });
                }
            }
            let node = match entry.bytes {
                Some(bytes) => Node::File {
                    bytes: bytes.into(),
                    modified,
                },
                None => Node::Dir { modified },
            };
            disk.nodes.insert(path, node);
        }
    });
}

/// Called when a change gives the disk something new to keep: not again for
/// a path already waiting, whose latest state is what will be taken. Called
/// with the disk free to read.
pub fn on_change(notify: impl Fn() + 'static) {
    DISK.with_borrow_mut(|disk| disk.on_change = Some(Rc::new(notify)));
}

/// What changed since the last time, each path once, parents before children.
pub fn take_changes() -> Vec<Change> {
    DISK.with_borrow_mut(|disk| {
        std::mem::take(&mut disk.changed)
            .into_iter()
            .map(|path| {
                let entry = disk.nodes.get(&path).map(|node| match node {
                    Node::Dir { modified } => Entry {
                        bytes: None,
                        modified: millis(*modified),
                    },
                    Node::File { bytes, modified } => Entry {
                        bytes: Some(bytes.to_vec()),
                        modified: millis(*modified),
                    },
                });
                Change {
                    path: slashed(&path),
                    entry,
                }
            })
            .collect()
    })
}

/// Paths whose changes couldn't be kept: taken again with the next changes.
/// Not news by themselves, or a disk that won't take them would be asked
/// again and again.
pub fn not_kept(paths: impl IntoIterator<Item = String>) {
    DISK.with_borrow_mut(|disk| {
        disk.changed
            .extend(paths.into_iter().map(|path| normal(Path::new(&path))))
    });
}

fn millis(time: SystemTime) -> f64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0., |d| d.as_millis() as f64)
}

/// The path made absolute and plain: no `.`, no `..`, no trailing slash.
/// A relative path is taken from the root, there being no other directory.
fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for component in path.components() {
        match component {
            Component::Normal(name) => out.push(name),
            Component::ParentDir => {
                out.pop();
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    out
}

/// A [`normal`] path written with `/`, as the browser keeps it, on any
/// platform (Windows would write `\`; the tests run there too).
fn slashed(path: &Path) -> String {
    let names: Vec<_> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy()),
            _ => None,
        })
        .collect();
    format!("/{}", names.join("/"))
}

fn not_found(path: &Path) -> Error {
    Error::new(
        ErrorKind::NotFound,
        format!("{}: no such file or folder", path.display()),
    )
}

/// Reads or changes the disk; a change says so once the disk is free.
fn with<T>(change: impl FnOnce(&mut Disk) -> Result<T>) -> Result<T> {
    let (result, notify) = DISK.with_borrow_mut(|disk| {
        let before = disk.changed.len();
        let result = change(disk);
        let notify = (disk.changed.len() != before)
            .then(|| disk.on_change.clone())
            .flatten();
        (result, notify)
    });
    if let Some(notify) = notify {
        notify();
    }
    result
}

impl Disk {
    fn node(&self, path: &Path) -> Option<Node> {
        if path == Path::new("/") {
            return Some(Node::Dir {
                modified: UNIX_EPOCH,
            });
        }
        self.nodes.get(path).cloned()
    }

    fn is_dir(&self, path: &Path) -> bool {
        matches!(self.node(path), Some(Node::Dir { .. }))
    }

    /// The parent must be a folder, as on a real disk.
    fn parent_is_dir(&self, path: &Path) -> Result<()> {
        match path.parent() {
            Some(parent) if self.is_dir(parent) => Ok(()),
            Some(parent) => Err(not_found(parent)),
            None => Err(Error::new(
                ErrorKind::InvalidInput,
                "the root has no parent",
            )),
        }
    }

    fn put(&mut self, path: PathBuf, node: Node) {
        self.changed.insert(path.clone());
        self.nodes.insert(path, node);
    }

    /// `path` and everything under it.
    fn subtree(&self, path: &Path) -> Vec<PathBuf> {
        self.nodes
            .range(path.to_path_buf()..)
            .take_while(|(p, _)| p.starts_with(path))
            .map(|(p, _)| p.clone())
            .collect()
    }

    fn children(&self, path: &Path) -> Vec<(PathBuf, Node)> {
        self.nodes
            .range(path.to_path_buf()..)
            .skip_while(|(p, _)| p.as_path() == path)
            .take_while(|(p, _)| p.starts_with(path))
            .filter(|(p, _)| p.parent() == Some(path))
            .map(|(p, n)| (p.clone(), n.clone()))
            .collect()
    }

    fn remove(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            self.nodes.remove(&path);
            self.changed.insert(path);
        }
    }
}

pub fn exists(path: impl AsRef<Path>) -> bool {
    let path = normal(path.as_ref());
    DISK.with_borrow(|disk| disk.node(&path).is_some())
}

pub fn is_dir(path: impl AsRef<Path>) -> bool {
    let path = normal(path.as_ref());
    DISK.with_borrow(|disk| disk.is_dir(&path))
}

pub fn is_file(path: impl AsRef<Path>) -> bool {
    let path = normal(path.as_ref());
    DISK.with_borrow(|disk| matches!(disk.node(&path), Some(Node::File { .. })))
}

pub fn read(path: impl AsRef<Path>) -> Result<Vec<u8>> {
    let path = normal(path.as_ref());
    DISK.with_borrow(|disk| match disk.node(&path) {
        Some(Node::File { bytes, .. }) => Ok(bytes.to_vec()),
        Some(Node::Dir { .. }) => Err(Error::new(
            ErrorKind::IsADirectory,
            format!("{} is a folder", path.display()),
        )),
        None => Err(not_found(&path)),
    })
}

pub fn read_to_string(path: impl AsRef<Path>) -> Result<String> {
    String::from_utf8(read(path)?).map_err(|e| Error::new(ErrorKind::InvalidData, e))
}

pub fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> Result<()> {
    let path = normal(path.as_ref());
    with(|disk| {
        disk.parent_is_dir(&path)?;
        if disk.is_dir(&path) {
            return Err(Error::new(
                ErrorKind::IsADirectory,
                format!("{} is a folder", path.display()),
            ));
        }
        disk.put(
            path,
            Node::File {
                bytes: contents.as_ref().into(),
                modified: SystemTime::now(),
            },
        );
        Ok(())
    })
}

/// Every write here is whole or not at all.
pub fn write_atomic(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    write(path, contents)
}

/// A new file: an error, not an overwrite, if one is already there.
pub fn write_new(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    if exists(path) {
        return Err(Error::new(
            ErrorKind::AlreadyExists,
            format!("{} already exists", path.display()),
        ));
    }
    write(path, contents)
}

pub fn create_dir(path: impl AsRef<Path>) -> Result<()> {
    let path = normal(path.as_ref());
    with(|disk| {
        if disk.node(&path).is_some() {
            return Err(Error::new(
                ErrorKind::AlreadyExists,
                format!("{} already exists", path.display()),
            ));
        }
        disk.parent_is_dir(&path)?;
        disk.put(
            path,
            Node::Dir {
                modified: SystemTime::now(),
            },
        );
        Ok(())
    })
}

pub fn create_dir_all(path: impl AsRef<Path>) -> Result<()> {
    let path = normal(path.as_ref());
    with(|disk| {
        let mut missing: Vec<&Path> = Vec::new();
        for ancestor in path.ancestors() {
            match disk.node(ancestor) {
                Some(Node::Dir { .. }) => break,
                Some(Node::File { .. }) => {
                    return Err(Error::new(
                        ErrorKind::AlreadyExists,
                        format!("{} is a file", ancestor.display()),
                    ));
                }
                None => missing.push(ancestor),
            }
        }
        let modified = SystemTime::now();
        for dir in missing.into_iter().rev() {
            disk.put(dir.to_path_buf(), Node::Dir { modified });
        }
        Ok(())
    })
}

pub fn remove_file(path: impl AsRef<Path>) -> Result<()> {
    let path = normal(path.as_ref());
    with(|disk| match disk.node(&path) {
        Some(Node::File { .. }) => {
            disk.remove(vec![path]);
            Ok(())
        }
        Some(Node::Dir { .. }) => Err(Error::new(
            ErrorKind::IsADirectory,
            format!("{} is a folder", path.display()),
        )),
        None => Err(not_found(&path)),
    })
}

pub fn remove_dir(path: impl AsRef<Path>) -> Result<()> {
    let path = normal(path.as_ref());
    with(|disk| match disk.node(&path) {
        Some(Node::Dir { .. }) if path != Path::new("/") => {
            if !disk.children(&path).is_empty() {
                return Err(Error::new(
                    ErrorKind::DirectoryNotEmpty,
                    format!("{} isn't empty", path.display()),
                ));
            }
            disk.remove(vec![path]);
            Ok(())
        }
        Some(_) => Err(Error::new(
            ErrorKind::NotADirectory,
            format!("{} isn't a folder", path.display()),
        )),
        None => Err(not_found(&path)),
    })
}

pub fn remove_dir_all(path: impl AsRef<Path>) -> Result<()> {
    let path = normal(path.as_ref());
    with(|disk| match disk.node(&path) {
        Some(Node::Dir { .. }) if path != Path::new("/") => {
            let gone = disk.subtree(&path);
            disk.remove(gone);
            Ok(())
        }
        Some(_) => Err(Error::new(
            ErrorKind::NotADirectory,
            format!("{} isn't a folder", path.display()),
        )),
        None => Err(not_found(&path)),
    })
}

/// A file or a folder and all in it, to a new name. Over a file, or an
/// empty folder, it replaces it, as on Unix.
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
    let (from, to) = (normal(from.as_ref()), normal(to.as_ref()));
    with(|disk| {
        let Some(node) = disk.node(&from) else {
            return Err(not_found(&from));
        };
        if from == to {
            return Ok(());
        }
        if to.starts_with(&from) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!("can't move {} into itself", from.display()),
            ));
        }
        disk.parent_is_dir(&to)?;
        match (&node, disk.node(&to)) {
            (_, None) => {}
            (Node::File { .. }, Some(Node::File { .. })) => {}
            (Node::Dir { .. }, Some(Node::Dir { .. })) if disk.children(&to).is_empty() => {}
            _ => {
                return Err(Error::new(
                    ErrorKind::AlreadyExists,
                    format!("{} is in the way", to.display()),
                ));
            }
        }
        let moving = disk.subtree(&from);
        let nodes: Vec<(PathBuf, Node)> = moving
            .iter()
            .map(|p| (p.clone(), disk.nodes[p].clone()))
            .collect();
        disk.remove(moving);
        for (path, node) in nodes {
            let relative = path.strip_prefix(&from).expect("under the folder moved");
            let path = if relative.as_os_str().is_empty() {
                to.clone()
            } else {
                to.join(relative)
            };
            disk.put(path, node);
        }
        Ok(())
    })
}

pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<u64> {
    let bytes = read(from)?;
    let len = bytes.len() as u64;
    write(to, bytes)?;
    Ok(len)
}

pub fn canonicalize(path: impl AsRef<Path>) -> Result<PathBuf> {
    let path = normal(path.as_ref());
    if exists(&path) {
        Ok(path)
    } else {
        Err(not_found(&path))
    }
}

pub fn metadata(path: impl AsRef<Path>) -> Result<Metadata> {
    let path = normal(path.as_ref());
    DISK.with_borrow(|disk| {
        disk.node(&path)
            .map(|node| node.metadata())
            .ok_or_else(|| not_found(&path))
    })
}

/// A folder's entries, in name order.
pub fn read_dir(path: impl AsRef<Path>) -> Result<ReadDir> {
    let path = normal(path.as_ref());
    DISK.with_borrow(|disk| match disk.node(&path) {
        Some(Node::Dir { .. }) => Ok(ReadDir(
            disk.children(&path)
                .into_iter()
                .map(|(path, node)| {
                    Ok(DirEntry {
                        metadata: node.metadata(),
                        path,
                    })
                })
                .collect::<Vec<_>>()
                .into_iter(),
        )),
        Some(Node::File { .. }) => Err(Error::new(
            ErrorKind::NotADirectory,
            format!("{} isn't a folder", path.display()),
        )),
        None => Err(not_found(&path)),
    })
}

pub struct ReadDir(std::vec::IntoIter<Result<DirEntry>>);

impl Iterator for ReadDir {
    type Item = Result<DirEntry>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next()
    }
}

pub struct DirEntry {
    path: PathBuf,
    metadata: Metadata,
}

impl DirEntry {
    pub fn path(&self) -> PathBuf {
        self.path.clone()
    }

    pub fn file_name(&self) -> OsString {
        self.path.file_name().unwrap_or_default().to_os_string()
    }

    pub fn file_type(&self) -> Result<FileType> {
        Ok(FileType {
            dir: self.metadata.dir,
        })
    }

    pub fn metadata(&self) -> Result<Metadata> {
        Ok(self.metadata.clone())
    }
}

#[derive(Clone)]
pub struct Metadata {
    dir: bool,
    len: u64,
    modified: SystemTime,
}

impl Metadata {
    pub fn is_dir(&self) -> bool {
        self.dir
    }

    pub fn is_file(&self) -> bool {
        !self.dir
    }

    pub fn is_symlink(&self) -> bool {
        false
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn modified(&self) -> Result<SystemTime> {
        Ok(self.modified)
    }

    pub fn file_type(&self) -> FileType {
        FileType { dir: self.dir }
    }
}

#[derive(Clone, Copy)]
pub struct FileType {
    dir: bool,
}

impl FileType {
    pub fn is_dir(&self) -> bool {
        self.dir
    }

    pub fn is_file(&self) -> bool {
        !self.dir
    }

    pub fn is_symlink(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(path: &str) -> Vec<String> {
        read_dir(path)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    fn kept() -> Vec<(String, bool)> {
        take_changes()
            .into_iter()
            .map(|c| (c.path, c.entry.is_some()))
            .collect()
    }

    #[test]
    fn behaves_as_a_disk() {
        // A file needs its folder, as on a real disk.
        assert_eq!(
            write("/lib/Novel/a.md", "x").unwrap_err().kind(),
            ErrorKind::NotFound
        );
        create_dir_all("/lib/Novel").unwrap();
        write("/lib/Novel/a.md", "one").unwrap();
        write("/lib/Novel/b.md", "two").unwrap();
        write("/lib/Novel/./../Novel/c.md", "three").unwrap();
        assert_eq!(read_to_string("/lib/Novel/c.md").unwrap(), "three");
        assert_eq!(names("/lib/Novel"), ["a.md", "b.md", "c.md"]);
        assert_eq!(names("/lib"), ["Novel"], "only the folder's own entries");
        assert!(is_dir("/lib") && is_file("/lib/Novel/a.md") && !exists("/nope"));
        assert_eq!(metadata("/lib/Novel/b.md").unwrap().len(), 3);
        assert!(write_new(Path::new("/lib/Novel/a.md"), "again").is_err());

        // A folder moves with all in it.
        rename("/lib/Novel", "/lib/Book").unwrap();
        assert_eq!(read_to_string("/lib/Book/a.md").unwrap(), "one");
        assert!(!exists("/lib/Novel/a.md"));
        assert_eq!(
            remove_dir("/lib/Book").unwrap_err().kind(),
            ErrorKind::DirectoryNotEmpty
        );
        copy("/lib/Book/a.md", "/lib/a copy.md").unwrap();
        remove_dir_all("/lib/Book").unwrap();
        assert_eq!(names("/lib"), ["a copy.md"]);
    }

    #[test]
    fn keeps_each_change_once_and_mounts_what_was_kept() {
        let told = Rc::new(std::cell::Cell::new(0));
        let count = told.clone();
        on_change(move || count.set(count.get() + 1));
        create_dir_all("/k").unwrap();
        write("/k/a.md", "1").unwrap();
        write("/k/a.md", "2").unwrap();
        write("/k/gone.md", "x").unwrap();
        remove_file("/k/gone.md").unwrap();
        assert_eq!(told.get(), 3, "a path already waiting isn't news");
        assert_eq!(
            kept(),
            [
                ("/k".into(), true),
                ("/k/a.md".into(), true),
                ("/k/gone.md".into(), false)
            ]
        );
        assert!(kept().is_empty(), "taken once");
        not_kept(["/k/a.md".to_string()]);
        assert_eq!(told.get(), 3, "a failed save asks for no save by itself");
        assert_eq!(kept(), [("/k/a.md".into(), true)], "but goes with the next");

        mount([(
            "/m/Novel/a.md".to_string(),
            Entry {
                bytes: Some(b"kept".to_vec()),
                modified: 1000.,
            },
        )]);
        assert!(is_dir("/m/Novel"), "a file's folders come with it");
        assert_eq!(read_to_string("/m/Novel/a.md").unwrap(), "kept");
        assert!(kept().is_empty(), "what was kept isn't kept again");
    }
}
