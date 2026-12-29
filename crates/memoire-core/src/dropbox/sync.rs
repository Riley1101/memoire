//! What a Dropbox sync moves: the library here, the one there, and what both
//! held after the last sync ([`Base`]) say which side changed each file.
//!
//! Nothing is lost to a sync. What a pull takes away goes to the trash, and a
//! file changed on both sides is saved beside the writer's own under a name
//! nothing has. A push that finds most of the library missing takes it for an
//! accident ([`Missing`]): it leaves those files in Dropbox and forgets it had
//! synced them, so the next pull brings them back. A file that only moved is
//! known by its contents and isn't counted as missing.
//!
//! The library's own data (`library_data`) is merged instead, against the text
//! both sides last had, which `Base` keeps. A push merges the goals and the
//! dictionary too, since they change every day on every computer, but leaves
//! notes to a pull: the app may have them open. `version.json` goes first, since
//! it says whether notes sync at all ([`settle_about`]). When they don't, the ones
//! still in Dropbox are deleted there and nowhere else. If `version.json` is gone
//! from here the data was lost, not deleted, and a pull brings it back.
//!
//! [`Remote`] is Dropbox, or in tests a table of files.

use super::{DropboxFileStatus, SyncResult, normalize_folder};
use crate::error::DropboxError;
use crate::library::{conflict_name, discover_files};
use crate::library_data::{self, ABOUT_PATH, is_data, is_note, merge_files};
use crate::trash::{TrashKind, send_alone_to_trash};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const MANY_MISSING: usize = 10;

const HASH_BLOCK: usize = 4 * 1024 * 1024;

type Local = HashMap<String, (PathBuf, String)>;
type Listing = HashMap<String, (String, String)>;

pub(super) trait Remote {
    async fn list(&self) -> Result<Listing, DropboxError>;
    async fn upload(&self, relative: &str, contents: Vec<u8>) -> Result<(), DropboxError>;
    async fn download(&self, path: &str) -> Result<Vec<u8>, DropboxError>;
    async fn delete(&self, path: &str) -> Result<(), DropboxError>;
}

fn content_hash(bytes: &[u8]) -> String {
    let mut concatenated = Vec::new();
    for block in bytes.chunks(HASH_BLOCK) {
        concatenated.extend_from_slice(&Sha256::digest(block));
    }
    hex::encode(Sha256::digest(&concatenated))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    InSync,
    LocalNew,
    LocalModified,
    RemoteNew,
    RemoteModified,
    LocalDeleted,
    RemoteDeleted,
    Conflict,
}

impl Change {
    pub fn label(self) -> &'static str {
        match self {
            Self::InSync => "in sync",
            Self::LocalNew => "local new",
            Self::LocalModified => "local modified",
            Self::RemoteNew => "remote new",
            Self::RemoteModified => "remote modified",
            Self::LocalDeleted => "local deleted",
            Self::RemoteDeleted => "remote deleted",
            Self::Conflict => "conflict",
        }
    }

    pub fn is_pushed(self) -> bool {
        matches!(
            self,
            Self::LocalNew | Self::LocalModified | Self::LocalDeleted
        )
    }
}

fn classify(local: Option<&str>, remote: Option<&str>, base: Option<&str>) -> Change {
    match (local, remote) {
        (Some(l), Some(r)) if l == r => Change::InSync,
        (Some(l), None) if base == Some(l) => Change::RemoteDeleted,
        (None, Some(r)) if base == Some(r) => Change::LocalDeleted,
        (Some(_), None) => Change::LocalNew,
        (None, Some(_)) => Change::RemoteNew,
        (Some(l), Some(r)) => match base {
            Some(b) if b == r => Change::LocalModified,
            Some(b) if b == l => Change::RemoteModified,
            _ => Change::Conflict,
        },
        (None, None) => Change::InSync,
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Base {
    content_dir: PathBuf,
    folder: String,
    files: HashMap<String, String>,
    #[serde(default)]
    data: HashMap<String, String>,
}

pub(super) fn state_path() -> Result<PathBuf, DropboxError> {
    Ok(crate::paths::app_dir()?.join("dropbox_sync.json"))
}

pub(super) fn clear_sync_state() {
    if let Ok(path) = state_path() {
        let _ = std::fs::remove_file(path);
    }
}

impl Base {
    pub fn load(path: &Path, content_dir: &Path, folder: &str) -> Self {
        let fresh = Self {
            content_dir: content_dir.to_path_buf(),
            folder: normalize_folder(folder),
            ..Self::default()
        };
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .filter(|base| base.content_dir == fresh.content_dir && base.folder == fresh.folder)
            .unwrap_or(fresh)
    }

    pub fn save(&self, path: &Path) -> Result<(), DropboxError> {
        let text = serde_json::to_string(self)
            .map_err(|e| DropboxError::Api(format!("could not record sync state: {e}")))?;
        Ok(crate::disk::write_atomic(path, text)?)
    }

    fn hash(&self, relative: &str) -> Option<&str> {
        self.files.get(relative).map(String::as_str)
    }

    fn synced(&mut self, relative: &str, bytes: &[u8]) {
        self.files.insert(relative.to_string(), content_hash(bytes));
        if is_data(relative) {
            let text = String::from_utf8_lossy(bytes).into_owned();
            self.data.insert(relative.to_string(), text);
        }
    }

    fn forget(&mut self, relative: &str) {
        self.files.remove(relative);
        self.data.remove(relative);
    }

    fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.files.retain(|relative, _| keep(relative));
        self.data.retain(|relative, _| keep(relative));
    }
}

fn local_index(content_dir: &Path, notes: bool) -> Result<Local, DropboxError> {
    let mut index = HashMap::new();
    let mut add = |name: String, path: PathBuf| -> Result<(), DropboxError> {
        let bytes = std::fs::read(&path)?;
        index.insert(name, (path, content_hash(&bytes)));
        Ok(())
    };
    for file in discover_files(content_dir)? {
        add(file.name.clone(), file.path)?;
    }
    for (name, path) in crate::images::list(content_dir)? {
        add(name, path)?;
    }
    for (name, path) in library_data::files(content_dir, notes)? {
        add(name, path)?;
    }
    Ok(index)
}

struct Inputs {
    local: Local,
    remote: Listing,
    stray_notes: Vec<String>,
}

fn inputs(content_dir: &Path, listing: Listing, base: &mut Base) -> Result<Inputs, DropboxError> {
    let notes = library_data::syncs_notes(content_dir);
    let local = local_index(content_dir, notes)?;
    let (strays, remote): (Listing, Listing) = listing
        .into_iter()
        .filter(|(name, _)| {
            is_data(name) || name.ends_with(".md") || crate::images::is_image_name(name)
        })
        .partition(|(name, _)| !notes && is_note(name));
    let lost_data = !local.contains_key(ABOUT_PATH);
    base.retain(|name| {
        (local.contains_key(name) || remote.contains_key(name)) && !(lost_data && is_data(name))
    });
    Ok(Inputs {
        local,
        remote,
        stray_notes: strays.into_values().map(|(path, _)| path).collect(),
    })
}

fn change_of(name: &str, local: &Local, remote: &Listing, base: &Base) -> Change {
    classify(
        local.get(name).map(|(_, hash)| hash.as_str()),
        remote.get(name).map(|(_, hash)| hash.as_str()),
        base.hash(name),
    )
}

pub(super) async fn status(
    content_dir: &Path,
    dropbox: &impl Remote,
    mut base: Base,
) -> Result<Vec<DropboxFileStatus>, DropboxError> {
    let Inputs { local, remote, .. } = inputs(content_dir, dropbox.list().await?, &mut base)?;

    let mut paths: Vec<&String> = local.keys().chain(remote.keys()).collect();
    paths.sort();
    paths.dedup();

    Ok(paths
        .into_iter()
        .filter_map(|relative| {
            let change = change_of(relative, &local, &remote, &base);
            (change != Change::InSync).then(|| DropboxFileStatus {
                path: relative.clone(),
                change,
            })
        })
        .collect())
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Missing {
    deleted: Vec<String>,
    held: Vec<String>,
}

impl Missing {
    fn find(local: &Local, remote: &Listing, base: &HashMap<String, String>) -> Self {
        let here: HashSet<&str> = local.values().map(|(_, hash)| hash.as_str()).collect();
        let (moved, lost): (Vec<_>, Vec<_>) = remote
            .iter()
            .filter(|(relative, (_, hash))| {
                !local.contains_key(*relative)
                    && classify(None, Some(hash), base.get(*relative).map(String::as_str))
                        == Change::LocalDeleted
            })
            .partition(|(name, (_, hash))| is_data(name) || here.contains(hash.as_str()));
        let known = base.keys().filter(|name| !is_data(name)).count();
        let accident = local.keys().all(|name| is_data(name))
            || (lost.len() > 1 && lost.len() == known)
            || (lost.len() >= MANY_MISSING && lost.len() * 2 > known);
        let names = |files: Vec<(&String, _)>| -> Vec<String> {
            let mut names: Vec<String> = files.into_iter().map(|(name, _)| name.clone()).collect();
            names.sort();
            names
        };
        let (mut deleted, lost) = (names(moved), names(lost));
        if accident {
            return Self {
                deleted,
                held: lost,
            };
        }
        deleted.extend(lost);
        Self {
            deleted,
            held: Vec::new(),
        }
    }
}

async fn take(
    content_dir: &Path,
    dropbox: &impl Remote,
    base: &mut Base,
    relative: &str,
    path: &str,
) -> Result<(), DropboxError> {
    let bytes = dropbox.download(path).await?;
    write(&content_dir.join(relative), &bytes)?;
    base.synced(relative, &bytes);
    Ok(())
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), DropboxError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(crate::disk::write_atomic(path, bytes)?)
}

async fn merge(
    content_dir: &Path,
    dropbox: &impl Remote,
    base: &mut Base,
    relative: &str,
    path: &str,
) -> Result<bool, DropboxError> {
    let theirs = dropbox.download(path).await?;
    let file = content_dir.join(relative);
    let ours = std::fs::read_to_string(&file)?;
    let was = base.data.get(relative).map(String::as_str);
    let merged = std::str::from_utf8(&theirs)
        .ok()
        .and_then(|theirs| merge_files(relative, was, &ours, theirs));
    let Some(merged) = merged else {
        return Ok(false);
    };
    if merged != ours {
        write(&file, merged.as_bytes())?;
    }
    base.synced(relative, &theirs);
    Ok(true)
}

async fn settle_about(
    content_dir: &Path,
    dropbox: &impl Remote,
    listing: &Listing,
    base: &mut Base,
) -> Result<(), DropboxError> {
    let Some((path, theirs)) = listing.get(ABOUT_PATH) else {
        return Ok(());
    };
    let ours = match std::fs::read(content_dir.join(ABOUT_PATH)) {
        Ok(bytes) => Some(content_hash(&bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let was = base.hash(ABOUT_PATH).filter(|_| ours.is_some());
    match classify(ours.as_deref(), Some(theirs), was) {
        Change::RemoteNew | Change::RemoteModified => {
            take(content_dir, dropbox, base, ABOUT_PATH, path).await
        }
        Change::Conflict if !merge(content_dir, dropbox, base, ABOUT_PATH, path).await? => {
            Err(DropboxError::Newer)
        }
        _ => Ok(()),
    }
}

pub(super) async fn push(
    content_dir: &Path,
    dropbox: &impl Remote,
    base: &mut Base,
) -> Result<SyncResult, DropboxError> {
    let listing = dropbox.list().await?;
    if content_dir.join(ABOUT_PATH).exists() {
        settle_about(content_dir, dropbox, &listing, base).await?;
    }
    let Inputs {
        local,
        remote,
        stray_notes,
    } = inputs(content_dir, listing, base)?;
    let missing = Missing::find(&local, &remote, &base.files);
    let mut result = SyncResult::default();

    for (relative, (path, _)) in &local {
        let mut change = change_of(relative, &local, &remote, base);
        if change == Change::Conflict
            && is_data(relative)
            && !is_note(relative)
            && merge(content_dir, dropbox, base, relative, &remote[relative].0).await?
        {
            change = Change::LocalModified;
        }
        match change {
            Change::InSync => base.synced(relative, &std::fs::read(path)?),
            Change::LocalNew | Change::LocalModified => {
                let bytes = std::fs::read(path)?;
                dropbox.upload(relative, bytes.clone()).await?;
                base.synced(relative, &bytes);
                result.uploaded += 1;
            }
            Change::Conflict => result.conflicts += 1,
            Change::RemoteNew
            | Change::RemoteModified
            | Change::RemoteDeleted
            | Change::LocalDeleted => {}
        }
    }

    for relative in &missing.held {
        base.forget(relative);
        result.held += 1;
    }
    for relative in &missing.deleted {
        dropbox.delete(&remote[relative].0).await?;
        base.forget(relative);
        result.deleted += 1;
    }
    if local.contains_key(ABOUT_PATH) {
        for path in &stray_notes {
            dropbox.delete(path).await?;
        }
    }
    Ok(result)
}

pub(super) async fn pull(
    content_dir: &Path,
    dropbox: &impl Remote,
    base: &mut Base,
) -> Result<SyncResult, DropboxError> {
    let listing = dropbox.list().await?;
    settle_about(content_dir, dropbox, &listing, base).await?;
    let Inputs { local, remote, .. } = inputs(content_dir, listing, base)?;
    let mut result = SyncResult::default();

    for (relative, (path, _)) in &remote {
        match change_of(relative, &local, &remote, base) {
            Change::InSync => {
                base.synced(relative, &std::fs::read(content_dir.join(relative))?);
            }
            Change::RemoteNew | Change::RemoteModified => {
                take(content_dir, dropbox, base, relative, path).await?;
                result.downloaded += 1;
            }
            Change::Conflict => {
                if is_data(relative) && merge(content_dir, dropbox, base, relative, path).await? {
                    result.downloaded += 1;
                    continue;
                }
                let copy = conflict_name(relative, "Dropbox", |name| {
                    remote.contains_key(name) || content_dir.join(name).exists()
                });
                let bytes = dropbox.download(path).await?;
                write(&content_dir.join(copy), &bytes)?;
                base.synced(relative, &bytes);
                result.conflicts += 1;
            }
            Change::LocalNew
            | Change::LocalModified
            | Change::LocalDeleted
            | Change::RemoteDeleted => {}
        }
    }

    for (relative, (path, _)) in &local {
        if change_of(relative, &local, &remote, base) != Change::RemoteDeleted
            || relative == ABOUT_PATH
        {
            continue;
        }
        if is_data(relative) {
            std::fs::remove_file(path)?;
        } else {
            send_alone_to_trash(content_dir, relative, TrashKind::File)?;
            result.deleted += 1;
        }
        base.forget(relative);
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
