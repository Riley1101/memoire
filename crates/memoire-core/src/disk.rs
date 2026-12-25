//! The disk: where the library, its history and its pictures are kept.
//!
//! On the desktop it is the real one, `std::fs` itself, with three helpers in
//! the same spelling ([`exists`], [`is_dir`], [`is_file`]) for what `Path`
//! asks the disk directly, and the two ways the app writes a file whole
//! ([`write_atomic`], [`write_new`]).
//!
//! A browser has no disk, so there it is a tree of folders and files kept in
//! memory, with the same calls. The web build fills it from IndexedDB before
//! the app starts ([`mount`]) and writes back what changed ([`take_changes`]),
//! told when there is something to write by [`on_change`].
//!
//! Code that runs in both reads and writes through here, never `std::fs`, and
//! asks `disk::exists(&path)`, never `path.exists()`.

#[cfg(not(target_family = "wasm"))]
pub use std::fs::{
    DirEntry, Metadata, canonicalize, copy, create_dir, create_dir_all, metadata, read, read_dir,
    read_to_string, remove_dir, remove_dir_all, remove_file, rename, write,
};

#[cfg(not(target_family = "wasm"))]
mod real {
    use std::io::Write;
    use std::path::{Path, PathBuf};

    pub fn exists(path: impl AsRef<Path>) -> bool {
        path.as_ref().exists()
    }

    pub fn is_dir(path: impl AsRef<Path>) -> bool {
        path.as_ref().is_dir()
    }

    pub fn is_file(path: impl AsRef<Path>) -> bool {
        path.as_ref().is_file()
    }

    pub fn write_atomic(path: &Path, contents: impl AsRef<[u8]>) -> std::io::Result<()> {
        let resolved = std::fs::canonicalize(path).ok();
        let path = resolved.as_deref().unwrap_or(path);
        let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
        let name = path
            .file_name()
            .ok_or_else(|| std::io::Error::other("no file name to write to"))?;
        let mut tmp_name = std::ffi::OsString::from(".");
        tmp_name.push(name);
        tmp_name.push(format!(".{}.tmp", std::process::id()));
        let tmp = dir.map_or_else(|| PathBuf::from(&tmp_name), |d| d.join(&tmp_name));
        let written = (|| {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(contents.as_ref())?;
            file.sync_all()?;
            std::fs::rename(&tmp, path)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        written
    }

    pub fn write_new(path: &Path, contents: impl AsRef<[u8]>) -> std::io::Result<()> {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?
            .write_all(contents.as_ref())
    }
}

#[cfg(not(target_family = "wasm"))]
pub use real::*;

#[cfg(any(target_family = "wasm", test))]
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
mod memory;

#[cfg(target_family = "wasm")]
pub use memory::*;

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::write_atomic;
    use std::fs;

    #[test]
    fn write_atomic_replaces_the_file_and_leaves_nothing_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        write_atomic(&path, "first").unwrap();
        write_atomic(&path, "second").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["a.md"]);
    }

    #[cfg(unix)]
    #[test]
    fn write_atomic_writes_through_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real.md");
        let link = dir.path().join("link.md");
        fs::write(&target, "old").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        write_atomic(&link, "new").unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
    }
}
