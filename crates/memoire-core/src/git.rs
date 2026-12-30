//! GitHub sync for the content directory: a repository of its own, published
//! to one the writer names.
//!
//! A push never changes the writing here. When GitHub has something this
//! computer doesn't it is refused, and [`pull`] puts that right. A pull first
//! commits what is here, so nothing unpublished can be written over, then
//! brings the two together. A writing changed on both sides in the same place
//! stays as it is here, with GitHub's saved beside it; one deleted on one side
//! and edited on the other is kept.
//!
//! What the library keeps for itself (`library_data`) is merged by what it means,
//! not line by line. Its notes are published only if the writer asks. Turning that
//! off takes them off GitHub, though its history has them, and leaves them on every
//! computer, so a pull reads the setting before it touches a note. If the whole
//! folder is gone from here it is put back rather than deleted everywhere.

use crate::error::GitError;
use crate::library::conflict_name;
use crate::library_data::{self, ABOUT_PATH};
use crate::secret::Secret;
use git2::{
    Commit, Cred, ErrorCode, Index, IndexEntry, IndexTime, ObjectType, Oid, PushOptions,
    RemoteCallbacks, Repository, Signature, Tree, TreeWalkMode, TreeWalkResult,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const GITIGNORE: &str = ".gitignore";

const GITHUB_CLIENT_ID: &str = match option_env!("GIT_CLIENT_ID") {
    Some(id) => id,
    None => "Iv23licYPOLsngZ7NztG",
};

#[derive(Debug)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval: u64,
    pub expires_in: u64,
}

#[derive(Debug)]
pub enum DevicePollResult {
    Pending,
    SlowDown,
    Success { user: GitHubUser },
    Expired,
    Error { message: String },
}

#[derive(Debug, Clone)]
pub struct GitHubUser {
    pub login: String,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitChange {
    Added,
    Deleted,
    Renamed,
    Modified,
}

impl GitChange {
    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
            Self::Modified => "modified",
        }
    }
}

#[derive(Debug)]
pub struct GitFileStatus {
    pub path: String,
    pub change: GitChange,
}

static TOKEN: Secret = Secret::new("github_token");

pub fn load_token() -> Result<Option<String>, GitError> {
    Ok(TOKEN.load()?)
}

pub fn clear_token() -> Result<(), GitError> {
    Ok(TOKEN.clear()?)
}

pub async fn start_device_flow() -> Result<DeviceCode, GitError> {
    let client = reqwest::Client::new();
    let res: serde_json::Value = client
        .post("https://github.com/login/device/code")
        .header("Accept", "application/json")
        .form(&[("client_id", GITHUB_CLIENT_ID), ("scope", "repo")])
        .send()
        .await?
        .json()
        .await?;

    if let Some(err) = res.get("error").and_then(|v| v.as_str()) {
        return Err(GitError::DeviceFlow(err.to_string()));
    }

    Ok(DeviceCode {
        device_code: res["device_code"].as_str().unwrap_or_default().to_string(),
        user_code: res["user_code"].as_str().unwrap_or_default().to_string(),
        verification_uri: res["verification_uri"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        interval: res["interval"].as_u64().unwrap_or(5),
        expires_in: res["expires_in"].as_u64().unwrap_or(900),
    })
}

pub async fn poll_device_flow(device_code: &str) -> Result<DevicePollResult, GitError> {
    let client = reqwest::Client::new();
    let res: serde_json::Value = client
        .post("https://github.com/login/oauth/access_token")
        .header("Accept", "application/json")
        .form(&[
            ("client_id", GITHUB_CLIENT_ID),
            ("device_code", device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ])
        .send()
        .await?
        .json()
        .await?;

    if let Some(token) = res.get("access_token").and_then(|v| v.as_str()) {
        TOKEN.save(token)?;
        let user = fetch_github_user(token).await?;
        return Ok(DevicePollResult::Success { user });
    }

    match res.get("error").and_then(|v| v.as_str()) {
        Some("authorization_pending") => Ok(DevicePollResult::Pending),
        Some("slow_down") => Ok(DevicePollResult::SlowDown),
        Some("expired_token") => Ok(DevicePollResult::Expired),
        Some(other) => Ok(DevicePollResult::Error {
            message: other.to_string(),
        }),
        None => Ok(DevicePollResult::Error {
            message: "Unknown device flow response".to_string(),
        }),
    }
}

pub async fn fetch_github_user(token: &str) -> Result<GitHubUser, GitError> {
    let client = reqwest::Client::new();
    let response = client
        .get("https://api.github.com/user")
        .header("Authorization", format!("Bearer {token}"))
        .header("User-Agent", "memoire-app")
        .send()
        .await?;

    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(GitError::Unauthorized);
    }

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(GitError::GitHubApi(format!("{status}: {body}")));
    }

    let res: serde_json::Value = response.json().await?;

    let login = res["login"].as_str().unwrap_or_default().to_string();
    if login.is_empty() {
        return Err(GitError::GitHubApi("response missing login".to_string()));
    }

    Ok(GitHubUser {
        login,
        name: res["name"].as_str().map(std::string::ToString::to_string),
        avatar_url: res["avatar_url"]
            .as_str()
            .map(std::string::ToString::to_string),
    })
}

pub fn ensure_repo(path: &Path) -> Result<Repository, GitError> {
    let repo = match Repository::open(path) {
        Ok(repo) => repo,
        Err(_) => Repository::init(path)?,
    };
    ensure_gitignore(path, library_data::syncs_notes(path));
    Ok(repo)
}

fn ensure_gitignore(path: &Path, sync_notes: bool) {
    let gitignore = path.join(GITIGNORE);
    let trash = (
        "# Deleted writings, kept locally so they can be restored.",
        format!("{}/", crate::trash::TRASH_DIR),
    );
    let notes = (
        "# The companion's notes and conversations, which are private.",
        format!("{}/", library_data::NOTES_PATH),
    );

    let existing = std::fs::read_to_string(&gitignore).unwrap_or_default();
    let mut next = existing.clone();
    if sync_notes {
        next = existing
            .lines()
            .filter(|line| line.trim() != notes.1 && line.trim() != notes.0)
            .map(|line| format!("{line}\n"))
            .collect();
    }
    for (why, entry) in [Some(trash), (!sync_notes).then_some(notes)]
        .into_iter()
        .flatten()
    {
        if existing.lines().any(|line| line.trim() == entry) {
            continue;
        }
        if !next.is_empty() && !next.ends_with('\n') {
            next.push('\n');
        }
        next.push_str(&format!("{why}\n{entry}\n"));
    }
    if next == existing {
        return;
    }

    if let Err(e) = std::fs::write(&gitignore, next) {
        eprintln!("Could not write {}: {e}", gitignore.display());
    }
}

pub fn status(path: &Path) -> Result<Vec<GitFileStatus>, GitError> {
    let repo = ensure_repo(path)?;
    let mut opts = git2::StatusOptions::new();
    opts.include_untracked(true).recurse_untracked_dirs(true);
    let statuses = repo.statuses(Some(&mut opts))?;

    Ok(statuses
        .iter()
        .filter_map(|entry| {
            let path = entry.path().ok()?.to_string();
            let flags = entry.status();
            let change = if flags.is_wt_new() || flags.is_index_new() {
                GitChange::Added
            } else if flags.is_wt_deleted() || flags.is_index_deleted() {
                GitChange::Deleted
            } else if flags.is_wt_renamed() || flags.is_index_renamed() {
                GitChange::Renamed
            } else {
                GitChange::Modified
            };
            Some(GitFileStatus { path, change })
        })
        .collect())
}

pub fn set_remote(path: &Path, owner_repo: &str) -> Result<(), GitError> {
    let repo = ensure_repo(path)?;
    let url = format!("https://github.com/{owner_repo}.git");

    if repo.find_remote("origin").is_ok() {
        repo.remote_set_url("origin", &url)?;
    } else {
        repo.remote("origin", &url)?;
    }
    Ok(())
}

fn remote_callbacks<'a>(token: &str) -> RemoteCallbacks<'a> {
    let mut callbacks = RemoteCallbacks::new();
    let token = token.to_string();
    callbacks.credentials(move |_url, _username_from_url, _allowed| {
        Cred::userpass_plaintext("x-access-token", &token)
    });
    callbacks
}

#[derive(Debug, Clone, Copy)]
pub struct Author<'a> {
    pub name: &'a str,
    pub email: &'a str,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PullResult {
    pub merged: bool,
    pub conflicts: usize,
}

fn remote_branch(repo: &Repository) -> Result<String, GitError> {
    let on_remote = |name: &str| {
        repo.find_reference(&format!("refs/remotes/origin/{name}"))
            .is_ok()
    };
    let current = repo
        .head()
        .ok()
        .and_then(|head| head.shorthand().ok().map(String::from));
    current
        .into_iter()
        .chain(["main".to_string(), "master".to_string()])
        .find(|name| on_remote(name))
        .ok_or(GitError::NoRemoteBranch)
}

fn text_at(repo: &Repository, tree: &Tree, path: &str) -> Option<String> {
    let entry = tree.get_path(Path::new(path)).ok()?;
    let blob = repo.find_blob(entry.id()).ok()?;
    String::from_utf8(blob.content().to_vec()).ok()
}

fn bring_back_data(repo: &Repository, dir: &Path) -> Result<(), GitError> {
    let Ok(head) = repo.head().and_then(|head| head.peel_to_tree()) else {
        return Ok(());
    };
    if dir.join(ABOUT_PATH).exists() || head.get_path(Path::new(ABOUT_PATH)).is_err() {
        return Ok(());
    }
    let mut checkout = git2::build::CheckoutBuilder::new();
    checkout
        .safe()
        .recreate_missing(true)
        .path(library_data::DIR);
    Ok(repo.checkout_head(Some(&mut checkout))?)
}

fn commit_all<'r>(
    repo: &'r Repository,
    sync_notes: bool,
    message: &str,
    author: Author,
) -> Result<Commit<'r>, GitError> {
    let mut index = repo.index()?;
    index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None)?;
    if !sync_notes {
        index.remove_dir(Path::new(library_data::NOTES_PATH), 0)?;
    }
    index.write()?;
    let tree = repo.find_tree(index.write_tree()?)?;

    let parent = match repo.head() {
        Ok(head) => Some(head.peel_to_commit()?),
        Err(_) => None,
    };
    if let Some(parent) = &parent
        && parent.tree_id() == tree.id()
    {
        return Ok(parent.clone());
    }

    let signature = Signature::now(author.name, author.email)?;
    let parents: Vec<&Commit> = parent.iter().collect();
    let id = repo.commit(
        Some("HEAD"),
        &signature,
        &signature,
        message,
        &tree,
        &parents,
    )?;
    Ok(repo.find_commit(id)?)
}

fn keep_both(dir: &Path, index: &mut Index) -> Result<usize, GitError> {
    let conflicts = index.conflicts()?.collect::<Result<Vec<_>, _>>()?;
    let mut copies = 0;
    for conflict in conflicts {
        let sides = [&conflict.ancestor, &conflict.our, &conflict.their];
        for side in sides.into_iter().flatten() {
            let path = String::from_utf8_lossy(&side.path).into_owned();
            let _ = index.conflict_remove(Path::new(&path));
        }
        let mut keep = |mut entry: IndexEntry| {
            entry.flags = 0;
            entry.flags_extended = 0;
            index.add(&entry)
        };
        match (conflict.our, conflict.their) {
            (Some(_), Some(theirs)) if theirs.path == GITIGNORE.as_bytes() => keep(theirs)?,
            (Some(ours), Some(mut theirs)) => {
                let name = String::from_utf8_lossy(&theirs.path).into_owned();
                keep(ours)?;
                let copy = conflict_name(&name, "GitHub", |name| {
                    dir.join(name).exists() || index.get_path(Path::new(name), 0).is_some()
                });
                theirs.path = copy.into_bytes();
                theirs.flags = 0;
                theirs.flags_extended = 0;
                index.add(&theirs)?;
                copies += 1;
            }
            (Some(only), None) | (None, Some(only)) => keep(only)?,
            (None, None) => {}
        }
    }
    Ok(copies)
}

fn merged_about(
    repo: &Repository,
    dir: &Path,
    base: Option<&Tree>,
    theirs: &Tree,
) -> Option<String> {
    let ours = std::fs::read_to_string(dir.join(ABOUT_PATH)).ok();
    let theirs = text_at(repo, theirs, ABOUT_PATH);
    match (ours, theirs) {
        (Some(ours), Some(theirs)) => {
            let base = base.and_then(|base| text_at(repo, base, ABOUT_PATH));
            library_data::merge_files(ABOUT_PATH, base.as_deref(), &ours, &theirs)
        }
        (ours, theirs) => ours.or(theirs),
    }
}

fn data_in(tree: Option<&Tree>) -> Result<BTreeMap<String, Oid>, GitError> {
    let mut found = BTreeMap::new();
    if let Some(tree) = tree {
        tree.walk(TreeWalkMode::PreOrder, |folder, entry| {
            let Ok(name) = entry.name() else {
                return TreeWalkResult::Skip;
            };
            let path = format!("{folder}{name}");
            match entry.kind() {
                Some(ObjectType::Tree) if folder.is_empty() && name != library_data::DIR => {
                    return TreeWalkResult::Skip;
                }
                Some(ObjectType::Blob) if path.starts_with(&format!("{}/", library_data::DIR)) => {
                    found.insert(path, entry.id());
                }
                _ => {}
            }
            TreeWalkResult::Ok
        })?;
    }
    Ok(found)
}

fn entry_for(path: &str, id: Oid) -> IndexEntry {
    IndexEntry {
        ctime: IndexTime::new(0, 0),
        mtime: IndexTime::new(0, 0),
        dev: 0,
        ino: 0,
        mode: 0o100_644,
        uid: 0,
        gid: 0,
        file_size: 0,
        id,
        flags: 0,
        flags_extended: 0,
        path: path.as_bytes().to_vec(),
    }
}

fn merge_data(
    repo: &Repository,
    index: &mut Index,
    sync_notes: bool,
    [base, ours, theirs]: [Option<&Tree>; 3],
) -> Result<usize, GitError> {
    let (base, ours, theirs) = (data_in(base)?, data_in(ours)?, data_in(theirs)?);
    let paths: BTreeSet<&String> = base
        .keys()
        .chain(ours.keys())
        .chain(theirs.keys())
        .collect();
    for path in &paths {
        let _ = index.conflict_remove(Path::new(path));
    }
    index.remove_dir(Path::new(library_data::DIR), 0)?;

    let text = |id: Oid| -> Result<String, GitError> {
        Ok(String::from_utf8_lossy(repo.find_blob(id)?.content()).into_owned())
    };
    let mut copies = 0;
    for path in paths {
        if !sync_notes && library_data::is_note(path) {
            continue;
        }
        let (was, here, there) = (base.get(path), ours.get(path), theirs.get(path));
        let id = match (here, there) {
            (here, there) if here == there || was == there => here,
            (here, there) if was == here => there,
            (Some(here), Some(there)) => {
                let was = was.map(|id| text(*id)).transpose()?;
                let merged =
                    library_data::merge_files(path, was.as_deref(), &text(*here)?, &text(*there)?);
                if let Some(merged) = merged {
                    index.add(&entry_for(path, repo.blob(merged.as_bytes())?))?;
                    continue;
                }
                let copy = conflict_name(path, "GitHub", |name| {
                    ours.contains_key(name) || theirs.contains_key(name)
                });
                index.add(&entry_for(&copy, *there))?;
                copies += 1;
                Some(here)
            }
            (here, there) => here.or(there),
        };
        if let Some(id) = id {
            index.add(&entry_for(path, *id))?;
        }
    }
    Ok(copies)
}

fn check_out(repo: &Repository, branch: &str, commit: &Commit) -> Result<(), GitError> {
    let mut checkout = git2::build::CheckoutBuilder::new();
    checkout.safe();
    repo.checkout_tree(commit.as_object(), Some(&mut checkout))?;
    let name = format!("refs/heads/{branch}");
    repo.reference(&name, commit.id(), true, "import from GitHub")?;
    repo.set_head(&name)?;
    Ok(())
}

pub fn pull(path: &Path, token: &str, author: Author) -> Result<PullResult, GitError> {
    let repo = ensure_repo(path)?;

    {
        let mut remote = repo.find_remote("origin")?;
        let mut fetch_opts = git2::FetchOptions::new();
        fetch_opts.remote_callbacks(remote_callbacks(token));
        remote.fetch(&[] as &[&str], Some(&mut fetch_opts), None)?;
    }

    let branch = remote_branch(&repo)?;
    let theirs = repo
        .find_reference(&format!("refs/remotes/origin/{branch}"))?
        .peel_to_commit()?;
    if repo.head().is_err() {
        repo.set_head(&format!("refs/heads/{branch}"))?;
    }
    bring_back_data(&repo, path)?;
    let before = repo.head().and_then(|head| head.peel_to_commit()).ok();
    let base = before
        .and_then(|before| repo.merge_base(before.id(), theirs.id()).ok())
        .and_then(|base| repo.find_commit(base).ok()?.tree().ok());
    let sync_notes = merged_about(&repo, path, base.as_ref(), &theirs.tree()?)
        .is_some_and(|about| library_data::says_sync_notes(&about));
    ensure_gitignore(path, sync_notes);
    let ours = commit_all(
        &repo,
        sync_notes,
        "Writing on this computer, before an import",
        author,
    )?;

    let annotated = repo.find_annotated_commit(theirs.id())?;
    let (analysis, _) = repo.merge_analysis(&[&annotated])?;
    if analysis.is_up_to_date() {
        return Ok(PullResult::default());
    }
    let stray_notes = !sync_notes
        && theirs
            .tree()?
            .get_path(Path::new(library_data::NOTES_PATH))
            .is_ok();
    if analysis.is_fast_forward() && !stray_notes {
        check_out(&repo, &branch, &theirs)?;
        ensure_gitignore(path, sync_notes);
        return Ok(PullResult::default());
    }

    let mut index = repo.merge_commits(&ours, &theirs, None)?;
    let trees = [base.as_ref(), Some(&ours.tree()?), Some(&theirs.tree()?)];
    let mut conflicts = merge_data(&repo, &mut index, sync_notes, trees)?;
    conflicts += keep_both(path, &mut index)?;
    let tree = repo.find_tree(index.write_tree_to(&repo)?)?;
    let signature = Signature::now(author.name, author.email)?;
    let merged = repo.commit(
        None,
        &signature,
        &signature,
        "Bring together the writing here and on GitHub",
        &tree,
        &[&ours, &theirs],
    )?;
    check_out(&repo, &branch, &repo.find_commit(merged)?)?;
    ensure_gitignore(path, sync_notes);
    Ok(PullResult {
        merged: true,
        conflicts,
    })
}

pub fn commit_and_push(
    path: &Path,
    message: &str,
    token: &str,
    author: Author,
) -> Result<(), GitError> {
    let repo = ensure_repo(path)?;
    bring_back_data(&repo, path)?;
    commit_all(&repo, library_data::syncs_notes(path), message, author)?;

    let mut remote = repo.find_remote("origin")?;
    let branch = repo.head()?.shorthand().unwrap_or("main").to_string();
    let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");

    let refused = RefCell::new(None);
    let mut callbacks = remote_callbacks(token);
    callbacks.push_update_reference(|_, reason| {
        if let Some(reason) = reason {
            *refused.borrow_mut() = Some(reason.to_string());
        }
        Ok(())
    });
    let mut push_opts = PushOptions::new();
    push_opts.remote_callbacks(callbacks);
    let pushed = remote.push(&[&refspec], Some(&mut push_opts));
    drop(push_opts);
    match pushed {
        Err(error) if error.code() == ErrorCode::NotFastForward => Err(GitError::RemoteAhead),
        Err(error) => Err(error.into()),
        Ok(()) => match refused.into_inner() {
            Some(reason) if reason.contains("fast-forward") || reason.contains("fetch first") => {
                Err(GitError::RemoteAhead)
            }
            Some(reason) => Err(GitError::Refused(reason)),
            None => Ok(()),
        },
    }
}

#[cfg(test)]
mod tests;
