//! GitHub sync for the content directory: a repository of its own, published
//! to one the writer names.
//!
//! A push never changes the writing here. When GitHub has something this
//! computer doesn't it is refused, and [`pull`] puts that right. A pull first
//! commits what is here, so nothing unpublished can be written over, then
//! brings the two together. A writing changed on both sides in the same place
//! stays as it is here, with GitHub's saved beside it; one deleted on one side
//! and edited on the other is kept.

use crate::error::GitError;
use crate::library::conflict_name;
use crate::library_data;
use crate::secret::Secret;
use git2::{
    Commit, Cred, ErrorCode, Index, IndexEntry, PushOptions, RemoteCallbacks, Repository, Signature,
};
use std::cell::RefCell;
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
    ensure_gitignore(path);
    Ok(repo)
}

fn ensure_gitignore(path: &Path) {
    let gitignore = path.join(GITIGNORE);
    let trash = (
        "# Deleted writings, kept locally so they can be restored.",
        format!("{}/", crate::trash::TRASH_DIR),
    );
    let notes = (
        "# The companion's notes and conversations, which are private.",
        format!("{}/{}/", library_data::DIR, library_data::NOTES),
    );
    let mut left_out = vec![trash];
    if !library_data::syncs_notes(path) {
        left_out.push(notes);
    }

    let existing = std::fs::read_to_string(&gitignore).unwrap_or_default();
    let mut next = existing.clone();
    for (why, entry) in left_out {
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

fn commit_all<'r>(
    repo: &'r Repository,
    message: &str,
    author: Author,
) -> Result<Commit<'r>, GitError> {
    let mut index = repo.index()?;
    index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None)?;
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
    let ours = commit_all(&repo, "Writing on this computer, before an import", author)?;

    let annotated = repo.find_annotated_commit(theirs.id())?;
    let (analysis, _) = repo.merge_analysis(&[&annotated])?;
    if analysis.is_up_to_date() {
        return Ok(PullResult::default());
    }
    if analysis.is_fast_forward() {
        check_out(&repo, &branch, &theirs)?;
        ensure_gitignore(path);
        return Ok(PullResult::default());
    }

    let mut index = repo.merge_commits(&ours, &theirs, None)?;
    let conflicts = keep_both(path, &mut index)?;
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
    ensure_gitignore(path);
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
    commit_all(&repo, message, author)?;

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
mod tests {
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
}
