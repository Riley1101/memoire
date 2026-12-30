//! The library on disk: the writings under the content directory, their
//! binders and folders.

use crate::disk;
use crate::error::FileError;
use std::cmp::Ordering;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use web_time::SystemTime;

pub const DEFAULT_EXTENSION: &str = "md";
const MAX_READ_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WritingFile {
    pub path: PathBuf,
    pub name: String,
    pub last_modified: u64,
    pub folder: Option<String>,
}

impl WritingFile {
    fn new(path: PathBuf, modified: Option<SystemTime>, relative_dir: &[String]) -> Self {
        let base_name = path.file_name().and_then(OsStr::to_str).unwrap_or_default();
        let name = if relative_dir.is_empty() {
            base_name.to_string()
        } else {
            format!("{}/{base_name}", relative_dir.join("/"))
        };
        let last_modified = modified
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        Self {
            path,
            name,
            last_modified,
            folder: relative_dir.first().cloned(),
        }
    }

    pub fn read_content(&self) -> Result<String, FileError> {
        let size = disk::metadata(&self.path)?.len();
        if size > MAX_READ_BYTES {
            return Err(FileError::TooLarge {
                size,
                limit: MAX_READ_BYTES,
            });
        }
        Ok(disk::read_to_string(&self.path)?)
    }
}

pub fn resolve_in(directory: &Path, relative: &str) -> Result<PathBuf, FileError> {
    let invalid = || FileError::InvalidPath(relative.to_string());
    let trimmed = relative.trim();
    if trimmed.is_empty() {
        return Err(invalid());
    }
    let mut resolved = directory.to_path_buf();
    for component in Path::new(trimmed).components() {
        match component {
            Component::Normal(part) => resolved.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(invalid());
            }
        }
    }
    if resolved == directory {
        return Err(invalid());
    }
    Ok(resolved)
}

fn visible_name(path: &Path) -> Option<&str> {
    path.file_name()
        .and_then(OsStr::to_str)
        .filter(|name| !name.starts_with('.'))
}

fn scan(
    current: &Path,
    relative_dir: &mut Vec<String>,
    found: &mut Vec<WritingFile>,
) -> Result<(), FileError> {
    for entry in disk::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let metadata = entry.metadata()?;
        if metadata.is_dir() {
            let Some(name) = visible_name(&path) else {
                continue;
            };
            relative_dir.push(name.to_string());
            scan(&path, relative_dir, found)?;
            relative_dir.pop();
        } else if disk::is_file(&path)
            && path.extension().and_then(OsStr::to_str) == Some(DEFAULT_EXTENSION)
        {
            found.push(WritingFile::new(
                path,
                metadata.modified().ok(),
                relative_dir,
            ));
        }
    }
    Ok(())
}

pub fn discover_files(directory: &Path) -> Result<Vec<WritingFile>, FileError> {
    let mut files = Vec::new();
    scan(directory, &mut Vec::new(), &mut files)?;
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

pub fn recent_writings(directory: &Path) -> Result<Vec<WritingFile>, FileError> {
    let mut files = Vec::new();
    scan(directory, &mut Vec::new(), &mut files)?;
    files.retain(|file| !crate::codex::is_codex_name(&file.name));
    files.sort_by_key(|file| std::cmp::Reverse(file.last_modified));
    Ok(files)
}

pub fn first_free(stem: &str, mut taken: impl FnMut(&str) -> bool) -> String {
    if !taken(stem) {
        return stem.to_string();
    }
    (2u32..)
        .map(|n| format!("{stem} {n}"))
        .find(|candidate| !taken(candidate))
        .expect("an unbounded range always has a free name")
}

pub fn conflict_name(relative: &str, service: &str, mut taken: impl FnMut(&str) -> bool) -> String {
    let (dir, file) = match relative.rsplit_once('/') {
        Some((dir, file)) => (format!("{dir}/"), file),
        None => (String::new(), relative),
    };
    let (stem, extension) = match file.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (file, String::new()),
    };
    let named = |stem: &str| format!("{dir}{stem}{extension}");
    named(&first_free(
        &format!("{stem} ({service} conflict)"),
        |stem| taken(&named(stem)),
    ))
}

pub fn pretty_title(name: &str) -> String {
    name.strip_suffix(".md").unwrap_or(name).replace('/', " › ")
}

pub fn create_folder(directory: &Path, relative_path: &str) -> Result<(), FileError> {
    disk::create_dir_all(resolve_in(directory, relative_path)?)?;
    Ok(())
}

pub fn list_folders(directory: &Path) -> Result<Vec<String>, FileError> {
    let mut folders = Vec::new();
    collect_folders(directory, &mut Vec::new(), &mut folders)?;
    folders.sort();
    Ok(folders)
}

fn collect_folders(
    current: &Path,
    relative_dir: &mut Vec<String>,
    out: &mut Vec<String>,
) -> Result<(), FileError> {
    for entry in disk::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.metadata()?.is_dir() {
            continue;
        }
        let Some(name) = visible_name(&path) else {
            continue;
        };
        relative_dir.push(name.to_string());
        let folder = relative_dir.join("/");
        if !crate::codex::is_codex_folder(&folder) && !crate::images::is_images_folder(&folder) {
            out.push(folder);
            collect_folders(&path, relative_dir, out)?;
        }
        relative_dir.pop();
    }
    Ok(())
}

pub fn list_binders(directory: &Path) -> Result<Vec<String>, FileError> {
    let mut binders = Vec::new();
    for entry in disk::read_dir(directory)? {
        let path = entry?.path();
        if !disk::is_dir(&path) {
            continue;
        }
        if let Some(name) = visible_name(&path)
            .filter(|&name| name != crate::codex::CODEX_DIR && name != crate::images::IMAGES_DIR)
        {
            binders.push(name.to_string());
        }
    }
    binders.sort();
    Ok(binders)
}

pub fn rename_folder(directory: &Path, old_path: &str, new_path: &str) -> Result<(), FileError> {
    disk::rename(
        resolve_in(directory, old_path)?,
        resolve_in(directory, new_path)?,
    )?;
    Ok(())
}

pub const ORDER_STEP: usize = 10;

pub fn order_key(n: usize) -> String {
    format!("{n:04}")
}

pub fn compare_places(a: (Option<&str>, &str), b: (Option<&str>, &str)) -> Ordering {
    let key = |order: Option<&str>| order.map(|k| format!("{:0>4}", k.trim()));
    match (key(a.0), key(b.0)) {
        (Some(x), Some(y)) if x != y => x.cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        _ => crate::import::natural_cmp(a.1, b.1),
    }
}

const PART_ORDER_FILE: &str = ".order.json";

fn part_order_path(directory: &Path, binder: &str) -> Result<PathBuf, FileError> {
    Ok(resolve_in(directory, binder)?.join(PART_ORDER_FILE))
}

pub fn part_order(directory: &Path, binder: &str) -> Vec<String> {
    part_order_path(directory, binder)
        .ok()
        .and_then(|path| disk::read_to_string(path).ok())
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

pub fn set_part_order(directory: &Path, binder: &str, parts: &[String]) -> Result<(), FileError> {
    let json = serde_json::json!(parts).to_string();
    disk::write_atomic(&part_order_path(directory, binder)?, &json)?;
    Ok(())
}

pub fn part_moved(directory: &Path, from: &str, to: &str) -> Result<(), FileError> {
    let (Some((binder, old)), Some((to_binder, new))) = (from.split_once('/'), to.split_once('/'))
    else {
        return Ok(());
    };
    let parts = part_order(directory, binder);
    let moved: Vec<String> = parts
        .iter()
        .filter_map(|part| match crate::name::after_move(part, old, new) {
            Some(moved) => (binder == to_binder).then_some(moved),
            None => Some(part.clone()),
        })
        .collect();
    if moved != parts {
        set_part_order(directory, binder, &moved)?;
    }
    Ok(())
}

pub fn move_file(directory: &Path, old_name: &str, new_name: &str) -> Result<(), FileError> {
    let old_path = resolve_in(directory, old_name)?;
    let new_path = resolve_in(directory, new_name)?;
    let case_only = old_name != new_name && old_name.to_lowercase() == new_name.to_lowercase();
    if disk::exists(&new_path) && !case_only {
        return Err(FileError::AlreadyExists(new_name.to_string()));
    }
    if let Some(parent) = new_path.parent() {
        disk::create_dir_all(parent)?;
    }
    disk::rename(&old_path, &new_path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn the_order_of_parts_follows_a_renamed_folder() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("Novel")).unwrap();
        assert!(part_order(dir.path(), "Novel").is_empty());
        let parts = ["Two", "Two/A", "Twofold", "One"].map(String::from);
        set_part_order(dir.path(), "Novel", &parts).unwrap();
        part_moved(dir.path(), "Novel/Two", "Novel/Second").unwrap();
        assert_eq!(
            part_order(dir.path(), "Novel"),
            ["Second", "Second/A", "Twofold", "One"]
        );
        part_moved(dir.path(), "Novel/One", "Other/One").unwrap();
        assert_eq!(part_order(dir.path(), "Novel").len(), 3);
        assert_eq!(list_folders(dir.path()).unwrap(), ["Novel"]);
    }

    fn write(root: &Path, name: &str, text: &str) {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn names(files: Vec<WritingFile>) -> Vec<String> {
        files.into_iter().map(|f| f.name).collect()
    }

    #[test]
    fn codex_entries_are_not_writings_binders_or_tree_folders() {
        let dir = tempdir().unwrap();
        for name in [
            "Novel/Scene.md",
            "Novel/Codex/Characters/Aria.md",
            "Codex/Items/Sword.md",
        ] {
            write(dir.path(), name, "text");
        }
        assert_eq!(
            names(recent_writings(dir.path()).unwrap()),
            ["Novel/Scene.md"]
        );
        assert_eq!(list_binders(dir.path()).unwrap(), ["Novel"]);
        assert_eq!(list_folders(dir.path()).unwrap(), ["Novel"]);
        assert_eq!(discover_files(dir.path()).unwrap().len(), 3);
    }

    #[test]
    fn a_nested_writing_moves_within_its_folder() {
        let dir = tempdir().unwrap();
        write(dir.path(), "Novel/Ch 1/Scene.md", "text");
        move_file(dir.path(), "Novel/Ch 1/Scene.md", "Novel/Ch 1/Opening.md").unwrap();
        assert!(dir.path().join("Novel/Ch 1/Opening.md").exists());
        assert!(!dir.path().join("Novel/Ch 1/Scene.md").exists());
    }

    #[test]
    fn a_move_never_overwrites() {
        let dir = tempdir().unwrap();
        write(dir.path(), "a.md", "a");
        write(dir.path(), "b.md", "b");
        assert!(matches!(
            move_file(dir.path(), "a.md", "b.md"),
            Err(FileError::AlreadyExists(_))
        ));
        assert_eq!(fs::read_to_string(dir.path().join("b.md")).unwrap(), "b");
    }

    #[test]
    fn a_case_only_rename_is_allowed() {
        let dir = tempdir().unwrap();
        write(dir.path(), "scene.md", "text");
        move_file(dir.path(), "scene.md", "Scene.md").unwrap();
        assert_eq!(names(discover_files(dir.path()).unwrap()), ["Scene.md"]);
    }

    #[test]
    fn names_outside_the_library_are_refused() {
        let root = Path::new("/library");
        for name in ["", "  ", ".", "../a.md", "a/../../b.md", "/etc/passwd"] {
            assert!(resolve_in(root, name).is_err(), "{name:?}");
        }
        assert_eq!(
            resolve_in(root, "./Novel/Scene.md").unwrap(),
            root.join("Novel/Scene.md")
        );
    }

    #[test]
    fn only_markdown_files_are_discovered_at_any_depth() {
        let dir = tempdir().unwrap();
        write(dir.path(), "top.md", "");
        write(dir.path(), "notes.txt", "");
        write(dir.path(), "Novel/Chapter 1/Scene.md", "");
        write(dir.path(), ".hidden/secret.md", "");

        let files = discover_files(dir.path()).unwrap();
        let scene = files.iter().find(|f| f.name.ends_with("Scene.md")).unwrap();
        assert_eq!(scene.name, "Novel/Chapter 1/Scene.md");
        assert_eq!(scene.folder.as_deref(), Some("Novel"));
        assert_eq!(names(files), ["Novel/Chapter 1/Scene.md", "top.md"]);
    }

    #[test]
    fn a_conflict_copy_sits_beside_the_original_under_a_free_name() {
        assert_eq!(
            conflict_name("Novel/Chapter 1.md", "Dropbox", |_| false),
            "Novel/Chapter 1 (Dropbox conflict).md"
        );
        assert_eq!(
            conflict_name("a.png", "GitHub", |name| name == "a (GitHub conflict).png"),
            "a (GitHub conflict) 2.png"
        );
    }

    #[test]
    fn a_taken_name_is_numbered() {
        let taken = ["Draft", "Draft 2"];
        assert_eq!(first_free("Draft", |name| taken.contains(&name)), "Draft 3");
        assert_eq!(first_free("Notes", |name| taken.contains(&name)), "Notes");
    }

    #[test]
    fn empty_folders_are_listed() {
        let dir = tempdir().unwrap();
        create_folder(dir.path(), "Novel/Chapter 1").unwrap();
        create_folder(dir.path(), "Novel/Chapter 2").unwrap();
        assert_eq!(
            list_folders(dir.path()).unwrap(),
            ["Novel", "Novel/Chapter 1", "Novel/Chapter 2"]
        );
    }

    #[test]
    fn a_folder_is_renamed() {
        let dir = tempdir().unwrap();
        create_folder(dir.path(), "Ideas").unwrap();
        rename_folder(dir.path(), "Ideas", "Drafts").unwrap();
        assert_eq!(list_binders(dir.path()).unwrap(), ["Drafts"]);
    }

    #[test]
    fn a_writing_over_the_size_limit_is_not_read() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("big.md");
        fs::File::create(&path)
            .unwrap()
            .set_len(MAX_READ_BYTES + 1)
            .unwrap();
        let file = WritingFile::new(path, None, &[]);
        assert!(matches!(
            file.read_content(),
            Err(FileError::TooLarge { .. })
        ));
    }

    #[test]
    fn recent_writings_come_newest_first() {
        let dir = tempdir().unwrap();
        let stamp = |name: &str, secs: u64| {
            write(dir.path(), name, "");
            let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
            fs::File::options()
                .write(true)
                .open(dir.path().join(name))
                .unwrap()
                .set_modified(time)
                .unwrap();
        };
        stamp("a.md", 1_000);
        stamp("b.md", 3_000);
        stamp("c.md", 2_000);
        assert_eq!(
            names(recent_writings(dir.path()).unwrap()),
            ["b.md", "c.md", "a.md"]
        );
    }
}
