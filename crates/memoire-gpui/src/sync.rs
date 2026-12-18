//! Cloud sync (`sync.svelte.js`, `git.svelte.js`, `dropbox.svelte.js`): the
//! writing in the content directory published to GitHub or Dropbox, whichever
//! is the preferred storage in Settings → Cloud sync. Publishing, the sidebar's
//! Publish row and auto-push on exit all go to that one, so they never
//! disagree about where writing goes.
//!
//! The work is `memoire_core`'s `git` and `dropbox`, as the Tauri commands
//! call it. Their network calls need tokio, so they run on a small runtime of
//! their own and are awaited from here; the settings they read and write are
//! `config.yaml`, shared with the Tauri app. What happened is said in toasts.

use gpui::{App, AppContext, Context, Entity, Global, Task};
use memoire_core::config::{AppConfig, SyncProvider};
use memoire_core::dropbox::{self, AuthPollResult, DropboxAccount, DropboxFileStatus, SyncResult};
use memoire_core::git::{self, DeviceCode, DevicePollResult, GitFileStatus, GitHubUser};
use std::future::Future;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use crate::toast::{self, Toast};

/// How often to ask whether the browser has finished a Dropbox sign-in.
const DROPBOX_POLL: Duration = Duration::from_millis(1500);

/// The runtime the network calls run on.
fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("memoire-sync")
            .enable_all()
            .build()
            .expect("can't start the sync runtime")
    })
}

/// Runs `work` on the sync runtime; the result comes back as a string error
/// either way, as the Tauri commands give it.
pub(crate) async fn on_runtime<T: Send + 'static>(
    work: impl Future<Output = Result<T, String>> + Send + 'static,
) -> Result<T, String> {
    runtime()
        .spawn(work)
        .await
        .unwrap_or_else(|error| Err(error.to_string()))
}

/// Runs blocking `work` (git) off the UI thread.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    runtime()
        .spawn_blocking(work)
        .await
        .unwrap_or_else(|error| Err(error.to_string()))
}

fn config_path() -> Option<PathBuf> {
    memoire_core::utils::get_app_dir()
        .ok()
        .map(|dir| dir.join("config.yaml"))
}

pub(crate) fn load_config() -> Option<AppConfig> {
    AppConfig::load(config_path()?.to_str()?).ok()
}

#[derive(Default)]
pub struct Github {
    pub user: Option<GitHubUser>,
    /// The session's been read this run.
    checked: bool,
    pub checking: bool,
    /// Why the session couldn't be read, said in Settings rather than as a
    /// toast at every launch while offline.
    pub session_error: Option<String>,
    /// Signing in: the code to type at GitHub, while it waits.
    pub device: Option<DeviceCode>,
    pub connecting: bool,
    pub status: Vec<GitFileStatus>,
    pub loading_status: bool,
    /// Asked for again while loading: read again once it's done.
    status_again: bool,
    pub importing: bool,
    pub pushing: bool,
    poll: Option<Task<()>>,
}

#[derive(Default)]
pub struct Dropbox {
    pub account: Option<DropboxAccount>,
    checked: bool,
    pub checking: bool,
    /// Why the session couldn't be read, said in Settings rather than as a
    /// toast at every launch while offline.
    pub session_error: Option<String>,
    /// Waiting for the browser to come back from Dropbox's consent page.
    pub connecting: bool,
    pub status: Vec<DropboxFileStatus>,
    pub loading_status: bool,
    /// Asked for again while loading: read again once it's done.
    status_again: bool,
    pub pulling: bool,
    pub pushing: bool,
    poll: Option<Task<()>>,
}

impl Dropbox {
    /// What a push would send: conflicts and Dropbox-only files it skips.
    pub fn pending_push(&self) -> usize {
        self.status
            .iter()
            .filter(|f| {
                matches!(
                    f.status.as_str(),
                    "local_new" | "local_modified" | "local_deleted"
                )
            })
            .count()
    }
}

pub struct Sync {
    pub config: Option<AppConfig>,
    pub github: Github,
    pub dropbox: Dropbox,
    /// Pushing before the window closes.
    pub closing: bool,
}

/// Where Publish goes, and how it stands.
#[derive(Clone)]
pub struct Target {
    pub provider: SyncProvider,
    pub label: &'static str,
    /// Signed in, with a repository or folder chosen.
    pub ready: bool,
    /// Files a publish would send.
    pub pending: usize,
    pub busy: bool,
}

struct Host(Entity<Sync>);
impl Global for Host {}

/// Makes the sync state and reads the preferred storage's session.
pub fn init(cx: &mut App) -> Entity<Sync> {
    let sync = cx.new(|cx| {
        let mut sync = Sync {
            config: load_config(),
            github: Github::default(),
            dropbox: Dropbox::default(),
            closing: false,
        };
        sync.refresh(cx);
        sync
    });
    cx.set_global(Host(sync.clone()));
    sync
}

pub fn sync(cx: &App) -> Option<Entity<Sync>> {
    cx.try_global::<Host>().map(|host| host.0.clone())
}

impl Sync {
    pub fn provider(&self) -> SyncProvider {
        self.config
            .as_ref()
            .map(|c| c.sync_provider.clone())
            .unwrap_or_default()
    }

    pub fn target(&self) -> Target {
        let config = self.config.as_ref();
        match self.provider() {
            SyncProvider::Github => Target {
                provider: SyncProvider::Github,
                label: "GitHub",
                ready: self.github.user.is_some()
                    && config.is_some_and(|c| c.github_repo.is_some()),
                pending: self.github.status.len(),
                busy: self.github.pushing,
            },
            SyncProvider::Dropbox => Target {
                provider: SyncProvider::Dropbox,
                label: "Dropbox",
                ready: self.dropbox.account.is_some()
                    && config.is_some_and(|c| c.dropbox_folder.is_some()),
                pending: self.dropbox.pending_push(),
                busy: self.dropbox.pushing,
            },
            SyncProvider::None => Target {
                provider: SyncProvider::None,
                label: "",
                ready: false,
                pending: 0,
                busy: false,
            },
        }
    }

    fn content_dir(&self) -> Option<PathBuf> {
        self.config.as_ref().map(|c| c.content_directory.clone())
    }

    /// Reads `config.yaml` afresh, changes it and writes it back.
    fn edit_config(&mut self, change: impl FnOnce(&mut AppConfig), cx: &mut Context<Self>) {
        let saved = (|| {
            let path = config_path().ok_or("Can't find Memoire's settings folder.")?;
            let path = path
                .to_str()
                .ok_or("The settings folder's path isn't UTF-8.")?;
            let mut config = AppConfig::load(path).map_err(|e| e.to_string())?;
            change(&mut config);
            config.save(path).map_err(|e| e.to_string())?;
            Ok::<_, String>(config)
        })();
        match saved {
            Ok(config) => self.config = Some(config),
            Err(error) => error_toast("Couldn't save the setting", error, cx),
        }
        cx.notify();
    }

    /// The preferred storage's session, then what's changed.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        match self.provider() {
            SyncProvider::Github => self.github_session(false, cx),
            SyncProvider::Dropbox => self.dropbox_session(false, cx),
            SyncProvider::None => {}
        }
    }

    pub fn set_provider(&mut self, provider: SyncProvider, cx: &mut Context<Self>) {
        if self.provider() == provider {
            return;
        }
        self.edit_config(|c| c.sync_provider = provider, cx);
        self.refresh(cx);
    }

    pub fn set_github_auto_push(&mut self, on: bool, cx: &mut Context<Self>) {
        self.edit_config(|c| c.auto_push_on_exit = on, cx);
    }

    pub fn set_dropbox_auto_push(&mut self, on: bool, cx: &mut Context<Self>) {
        self.edit_config(|c| c.dropbox_auto_push_on_exit = on, cx);
    }

    // ----- GitHub ---------------------------------------------------------

    /// Reads who's signed in, once a run unless `force`d; then the changes.
    pub fn github_session(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.github.checking || (self.github.checked && !force) {
            if self.target().ready {
                self.github_status(cx);
            }
            return;
        }
        self.github.checking = true;
        cx.notify();
        cx.spawn(async move |sync, cx| {
            let user = on_runtime(async {
                match git::load_token().map_err(|e| e.to_string())? {
                    Some(token) => git::fetch_github_user(&token)
                        .await
                        .map(Some)
                        .map_err(|e| e.to_string()),
                    None => Ok(None),
                }
            })
            .await;
            sync.update(cx, |sync, cx| {
                sync.github.checking = false;
                sync.github.checked = true;
                sync.github.session_error = None;
                match user {
                    Ok(user) => sync.github.user = user,
                    Err(error) => sync.github.session_error = Some(error.trim().to_string()),
                }
                if sync.target().ready {
                    sync.github_status(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Starts GitHub's device sign-in: a code to type at the page it opens.
    pub fn github_login(&mut self, cx: &mut Context<Self>) {
        if self.github.connecting {
            return;
        }
        self.github.connecting = true;
        cx.notify();
        cx.spawn(async move |sync, cx| {
            let code =
                on_runtime(async { git::start_device_flow().await.map_err(|e| e.to_string()) })
                    .await;
            sync.update(cx, |sync, cx| match code {
                Ok(code) => {
                    cx.open_url(&code.verification_uri);
                    let (device_code, interval) = (code.device_code.clone(), code.interval);
                    sync.github.device = Some(code);
                    sync.github_poll(device_code, interval, cx);
                    cx.notify();
                }
                Err(error) => {
                    sync.github.connecting = false;
                    error_toast("Couldn't start signing in to GitHub", error, cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn github_poll(&mut self, device_code: String, interval: u64, cx: &mut Context<Self>) {
        self.github.poll = Some(cx.spawn(async move |sync, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(interval))
                .await;
            let code = device_code.clone();
            let result = on_runtime(async move {
                git::poll_device_flow(&code)
                    .await
                    .map_err(|e| e.to_string())
            })
            .await;
            sync.update(cx, |sync, cx| {
                let done = |sync: &mut Sync| {
                    sync.github.connecting = false;
                    sync.github.device = None;
                };
                match result {
                    Ok(DevicePollResult::Pending) => sync.github_poll(device_code, interval, cx),
                    // GitHub asks for five seconds more between tries.
                    Ok(DevicePollResult::SlowDown) => {
                        sync.github_poll(device_code, interval + 5, cx)
                    }
                    Ok(DevicePollResult::Success { user }) => {
                        done(sync);
                        sync.github.user = Some(user);
                        sync.github.checked = true;
                        if sync.target().ready {
                            sync.github_status(cx);
                        }
                    }
                    Ok(DevicePollResult::Expired) => {
                        done(sync);
                        error_toast(
                            "GitHub sign-in timed out",
                            "The code expired. Try again.".to_string(),
                            cx,
                        );
                    }
                    Ok(DevicePollResult::Error { message }) | Err(message) => {
                        done(sync);
                        error_toast("Couldn't sign in to GitHub", message, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn github_cancel_login(&mut self, cx: &mut Context<Self>) {
        self.github.poll = None;
        self.github.device = None;
        self.github.connecting = false;
        cx.notify();
    }

    pub fn github_logout(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = git::clear_token() {
            error_toast("Couldn't disconnect GitHub", error.to_string(), cx);
            return;
        }
        self.github.user = None;
        self.github.status.clear();
        cx.notify();
    }

    /// Points the content directory's repository at `owner/repo`.
    pub fn github_set_repo(&mut self, repo: String, cx: &mut Context<Self>) {
        let repo = repo.trim().to_string();
        let Some(dir) = self.content_dir() else {
            return;
        };
        if let Err(error) = git::set_remote(&dir, &repo) {
            error_toast("Couldn't use that repository", error.to_string(), cx);
            return;
        }
        self.edit_config(|c| c.github_repo = Some(repo), cx);
        toast::show(Toast::success("Repository saved"), cx);
        self.github_status(cx);
    }

    /// Import: pulls the repository's writing into the content directory.
    pub fn github_import(
        &mut self,
        repo: String,
        on_done: impl FnOnce(&mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let repo = repo.trim().to_string();
        let Some(dir) = self.content_dir() else {
            return;
        };
        let saved =
            |sync: &Self| sync.config.as_ref().and_then(|c| c.github_repo.as_ref()) == Some(&repo);
        if !saved(self) {
            self.github_set_repo(repo.clone(), cx);
            // Not saved (it said why): pulling would use the old remote.
            if !saved(self) {
                return;
            }
        }
        if self.github.importing {
            return;
        }
        self.github.importing = true;
        cx.notify();
        cx.spawn(async move |sync, cx| {
            let pulled = blocking(move || {
                let token = git::load_token()
                    .map_err(|e| e.to_string())?
                    .ok_or("Not signed in to GitHub.")?;
                git::pull(&dir, &token).map_err(|e| e.to_string())
            })
            .await;
            sync.update(cx, |sync, cx| {
                sync.github.importing = false;
                match pulled {
                    Ok(()) => {
                        toast::show(Toast::success("Imported from GitHub"), cx);
                        on_done(cx);
                    }
                    Err(error) => error_toast("Import failed", error, cx),
                }
                sync.github_status(cx);
            })
            .ok();
        })
        .detach();
    }

    pub fn github_status(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.content_dir() else {
            return;
        };
        if self.github.loading_status {
            self.github.status_again = true;
            return;
        }
        self.github.loading_status = true;
        cx.notify();
        cx.spawn(async move |sync, cx| {
            let status = blocking(move || git::status(&dir).map_err(|e| e.to_string())).await;
            sync.update(cx, |sync, cx| {
                sync.github.loading_status = false;
                match status {
                    Ok(status) => sync.github.status = status,
                    Err(error) => error_toast("Couldn't read the changes", error, cx),
                }
                // A push or import finished meanwhile: this read is stale.
                if std::mem::take(&mut sync.github.status_again) {
                    sync.github_status(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Commits everything changed and pushes it; `then` hears whether it went.
    pub fn github_push(
        &mut self,
        message: String,
        then: impl FnOnce(bool, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = self.content_dir() else {
            return;
        };
        if self.github.pushing {
            return;
        }
        self.github.pushing = true;
        cx.notify();
        cx.spawn(async move |sync, cx| {
            let pushed = on_runtime(github_commit_and_push(dir, message)).await;
            sync.update(cx, |sync, cx| {
                sync.github.pushing = false;
                let ok = pushed.is_ok();
                if let Err(error) = pushed {
                    error_toast("Couldn't push to GitHub", error, cx);
                }
                sync.github_status(cx);
                then(ok, cx);
            })
            .ok();
        })
        .detach();
    }

    // ----- Dropbox --------------------------------------------------------

    pub fn dropbox_session(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.dropbox.checking || (self.dropbox.checked && !force) {
            if self.target().ready {
                self.dropbox_status(cx);
            }
            return;
        }
        self.dropbox.checking = true;
        cx.notify();
        cx.spawn(async move |sync, cx| {
            let account =
                on_runtime(async { dropbox::current_account().await.map_err(|e| e.to_string()) })
                    .await;
            sync.update(cx, |sync, cx| {
                sync.dropbox.checking = false;
                sync.dropbox.checked = true;
                sync.dropbox.session_error = None;
                match account {
                    Ok(account) => sync.dropbox.account = account,
                    Err(error) => sync.dropbox.session_error = Some(error.trim().to_string()),
                }
                if sync.target().ready {
                    sync.dropbox_status(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens Dropbox's consent page; a listener here hears it come back.
    pub fn dropbox_login(&mut self, cx: &mut Context<Self>) {
        if self.dropbox.connecting {
            return;
        }
        match dropbox::start_login() {
            Ok(start) => {
                cx.open_url(&start.auth_url);
                self.dropbox.connecting = true;
                self.dropbox_poll(cx);
            }
            Err(error) => error_toast("Couldn't start connecting Dropbox", error.to_string(), cx),
        }
        cx.notify();
    }

    fn dropbox_poll(&mut self, cx: &mut Context<Self>) {
        self.dropbox.poll = Some(cx.spawn(async move |sync, cx| {
            cx.background_executor().timer(DROPBOX_POLL).await;
            let result =
                on_runtime(async { dropbox::poll_login().await.map_err(|e| e.to_string()) }).await;
            sync.update(cx, |sync, cx| {
                match result {
                    Ok(AuthPollResult::Pending) => {
                        sync.dropbox_poll(cx);
                        return;
                    }
                    Ok(AuthPollResult::Success { account }) => {
                        sync.dropbox.account = Some(account);
                        sync.dropbox.checked = true;
                        if sync.target().ready {
                            sync.dropbox_status(cx);
                        }
                    }
                    Ok(AuthPollResult::Expired) => {
                        error_toast("Dropbox sign-in timed out", "Try again.".to_string(), cx)
                    }
                    Ok(AuthPollResult::Error { message }) | Err(message) => {
                        error_toast("Couldn't connect Dropbox", message, cx)
                    }
                }
                sync.dropbox.connecting = false;
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn dropbox_cancel_login(&mut self, cx: &mut Context<Self>) {
        dropbox::cancel_login();
        self.dropbox.poll = None;
        self.dropbox.connecting = false;
        cx.notify();
    }

    pub fn dropbox_logout(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = dropbox::clear_refresh_token() {
            error_toast("Couldn't disconnect Dropbox", error.to_string(), cx);
            return;
        }
        self.dropbox.account = None;
        self.dropbox.status.clear();
        cx.notify();
    }

    pub fn dropbox_set_folder(&mut self, folder: String, cx: &mut Context<Self>) {
        let folder = dropbox::normalize_folder(&folder);
        self.edit_config(|c| c.dropbox_folder = Some(folder), cx);
        toast::show(Toast::success("Folder saved"), cx);
        self.dropbox_status(cx);
    }

    fn dropbox_target(&self) -> Option<(PathBuf, String)> {
        let config = self.config.as_ref()?;
        Some((
            config.content_directory.clone(),
            config.dropbox_folder.clone()?,
        ))
    }

    pub fn dropbox_status(&mut self, cx: &mut Context<Self>) {
        let Some((dir, folder)) = self.dropbox_target() else {
            return;
        };
        if self.dropbox.loading_status {
            self.dropbox.status_again = true;
            return;
        }
        self.dropbox.loading_status = true;
        cx.notify();
        cx.spawn(async move |sync, cx| {
            let status = on_runtime(async move {
                dropbox::status(&dir, &folder)
                    .await
                    .map_err(|e| e.to_string())
            })
            .await;
            sync.update(cx, |sync, cx| {
                sync.dropbox.loading_status = false;
                match status {
                    Ok(status) => sync.dropbox.status = status,
                    Err(error) => error_toast("Couldn't read the changes", error, cx),
                }
                if std::mem::take(&mut sync.dropbox.status_again) {
                    sync.dropbox_status(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Brings writing down from Dropbox into the content directory.
    pub fn dropbox_pull(
        &mut self,
        folder: String,
        on_done: impl FnOnce(&mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let folder = dropbox::normalize_folder(&folder);
        if self.config.as_ref().and_then(|c| c.dropbox_folder.as_ref()) != Some(&folder) {
            self.edit_config(|c| c.dropbox_folder = Some(folder.clone()), cx);
        }
        let Some((dir, folder)) = self.dropbox_target() else {
            return;
        };
        if self.dropbox.pulling {
            return;
        }
        self.dropbox.pulling = true;
        cx.notify();
        cx.spawn(async move |sync, cx| {
            let pulled = on_runtime(async move {
                dropbox::pull(&dir, &folder)
                    .await
                    .map_err(|e| e.to_string())
            })
            .await;
            sync.update(cx, |sync, cx| {
                sync.dropbox.pulling = false;
                match pulled {
                    Ok(result) => {
                        let mut toast = Toast::success(format!(
                            "Pulled {} from Dropbox",
                            files(result.downloaded)
                        ));
                        if result.conflicts > 0 {
                            toast = toast.description(format!(
                                "{} changed on both sides: Dropbox's version was saved beside yours as “(Dropbox conflict)”.",
                                files(result.conflicts)
                            ));
                        }
                        toast::show(toast, cx);
                        on_done(cx);
                    }
                    Err(error) => error_toast("Pull failed", error, cx),
                }
                sync.dropbox_status(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Uploads what changed; `then` hears what happened.
    pub fn dropbox_push(
        &mut self,
        then: impl FnOnce(Result<SyncResult, String>, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some((dir, folder)) = self.dropbox_target() else {
            return;
        };
        if self.dropbox.pushing {
            return;
        }
        self.dropbox.pushing = true;
        cx.notify();
        cx.spawn(async move |sync, cx| {
            let pushed = on_runtime(async move {
                dropbox::push(&dir, &folder)
                    .await
                    .map_err(|e| e.to_string())
            })
            .await;
            sync.update(cx, |sync, cx| {
                sync.dropbox.pushing = false;
                sync.dropbox_status(cx);
                then(pushed, cx);
            })
            .ok();
        })
        .detach();
    }

    // ----- publish --------------------------------------------------------

    /// Publishes to the preferred storage, saying how it went.
    pub fn publish(&mut self, cx: &mut Context<Self>) {
        let target = self.target();
        match target.provider {
            SyncProvider::None => toast::show(
                Toast::error("Cloud sync is off")
                    .description("Pick GitHub or Dropbox under Settings → Cloud sync."),
                cx,
            ),
            _ if !target.ready => {
                let what = match target.provider {
                    SyncProvider::Github => "a repository",
                    _ => "a folder",
                };
                toast::show(
                    Toast::error(format!("{} isn't set up", target.label)).description(format!(
                        "Connect {} and choose {what} under Settings → Cloud sync.",
                        target.label
                    )),
                    cx,
                );
            }
            SyncProvider::Dropbox => self.dropbox_push(
                |pushed, cx| match pushed {
                    Ok(result) if result.conflicts > 0 => toast::show(
                        Toast::success("Published to Dropbox").description(format!(
                            "{} changed on both sides were skipped: pull in Settings to keep both versions.",
                            files(result.conflicts)
                        )),
                        cx,
                    ),
                    Ok(_) => toast::show(Toast::success("Published to Dropbox"), cx),
                    Err(error) => error_toast("Publish failed", error, cx),
                },
                cx,
            ),
            SyncProvider::Github => {
                let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M");
                self.github_push(
                    format!("Update writing — {stamp}"),
                    |ok, cx| {
                        if ok {
                            toast::show(Toast::success("Published to GitHub"), cx);
                        }
                    },
                    cx,
                );
            }
        }
    }

    /// Auto-push on exit (`AppState::sync_on_exit`): the work to wait for
    /// before the window closes, if it's turned on for the preferred storage.
    pub fn push_on_exit(&mut self, cx: &mut Context<Self>) -> Option<Task<()>> {
        let config = load_config()?;
        let dir = config.content_directory.clone();
        let work: Task<()> = match config.sync_provider {
            SyncProvider::Github if config.auto_push_on_exit && config.github_repo.is_some() => {
                let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
                let message = format!("Auto-sync on exit — {stamp}");
                cx.background_spawn(async move {
                    if let Err(error) = on_runtime(github_commit_and_push(dir, message)).await {
                        eprintln!("memoire-gpui: GitHub auto-push on exit failed: {error}");
                    }
                })
            }
            SyncProvider::Dropbox if config.dropbox_auto_push_on_exit => {
                let folder = config.dropbox_folder?;
                cx.background_spawn(async move {
                    let pushed = on_runtime(async move {
                        dropbox::push(&dir, &folder)
                            .await
                            .map_err(|e| e.to_string())
                    })
                    .await;
                    if let Err(error) = pushed {
                        eprintln!("memoire-gpui: Dropbox auto-push on exit failed: {error}");
                    }
                })
            }
            _ => return None,
        };
        self.closing = true;
        cx.notify();
        Some(work)
    }
}

/// Commits and pushes as the signed-in GitHub user (`git_commit_and_push`).
async fn github_commit_and_push(dir: PathBuf, message: String) -> Result<(), String> {
    let token = git::load_token()
        .map_err(|e| e.to_string())?
        .ok_or("Not signed in to GitHub.")?;
    let user = git::fetch_github_user(&token)
        .await
        .map_err(|e| e.to_string())?;
    let name = user.name.unwrap_or_else(|| user.login.clone());
    let email = format!("{}@users.noreply.github.com", user.login);
    tokio::task::spawn_blocking(move || {
        git::commit_and_push(&dir, &message, &token, &name, &email).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn files(n: u32) -> String {
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}

fn error_toast(title: &str, error: String, cx: &mut App) {
    toast::show(Toast::error(title.to_string()).description(error), cx);
}

/// Called as the window is about to close: with auto-push on exit turned on,
/// starts the push, keeps the window until it's done and then quits. A second
/// close while it runs closes at once.
pub fn hold_close_for_push(cx: &mut App) -> bool {
    let Some(sync) = sync(cx) else {
        return false;
    };
    if sync.read(cx).closing {
        return false;
    }
    let label = sync.read(cx).target().label;
    let Some(work) = sync.update(cx, |sync, cx| sync.push_on_exit(cx)) else {
        return false;
    };
    toast::show(
        Toast::success(format!("Publishing to {label} before closing…"))
            .description("Close again to quit without waiting."),
        cx,
    );
    cx.spawn(async move |cx| {
        work.await;
        cx.update(|cx| cx.quit());
    })
    .detach();
    true
}
