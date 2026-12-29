//! Cloud sync: the
//! writing in the content directory published to GitHub or Dropbox, whichever
//! is the preferred storage in Settings → Cloud sync. Publishing, the sidebar's
//! Publish row and auto-push on exit all go to that one, so they never
//! disagree about where writing goes.
//!
//! The work is `memoire_core`'s `git` and `dropbox`, and its
//!  network calls need tokio, so they run on a small runtime of
//! their own and are awaited from here; the settings they read and write are
//! `config.yaml`. What happened is said in toasts.

use gpui::{App, AppContext, Context, Entity, Global, Task};
use memoire_core::config::{AiProvider, AppConfig, SyncProvider};
use memoire_core::dropbox::{self, AuthPollResult, DropboxAccount, DropboxFileStatus, SyncResult};
use memoire_core::error::GitError;
use memoire_core::git::{self, DeviceCode, DevicePollResult, GitFileStatus, GitHubUser};
use std::future::Future;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use crate::toast::{self, Toast};

const DROPBOX_POLL: Duration = Duration::from_millis(1500);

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

pub(crate) async fn on_runtime<T, E>(
    work: impl Future<Output = Result<T, E>> + Send + 'static,
) -> Result<T, String>
where
    T: Send + 'static,
    E: std::fmt::Display + Send + 'static,
{
    match runtime().spawn(work).await {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(panic) => Err(panic.to_string()),
    }
}

async fn blocking<T, E>(work: impl FnOnce() -> Result<T, E> + Send + 'static) -> Result<T, String>
where
    T: Send + 'static,
    E: std::fmt::Display + Send + 'static,
{
    match runtime().spawn_blocking(work).await {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(panic) => Err(panic.to_string()),
    }
}

pub(crate) fn load_config() -> Option<AppConfig> {
    AppConfig::load(&memoire_core::paths::config_path().ok()?).ok()
}

pub struct Session<Account, Changed> {
    pub account: Option<Account>,
    checked: bool,
    pub checking: bool,
    pub session_error: Option<String>,
    pub connecting: bool,
    pub status: Vec<Changed>,
    pub loading_status: bool,
    status_again: bool,
    pub pulling: bool,
    pub pushing: bool,
    poll: Option<Task<()>>,
}

impl<Account, Changed> Default for Session<Account, Changed> {
    fn default() -> Self {
        Self {
            account: None,
            checked: false,
            checking: false,
            session_error: None,
            connecting: false,
            status: Vec::new(),
            loading_status: false,
            status_again: false,
            pulling: false,
            pushing: false,
            poll: None,
        }
    }
}

pub type Github = Session<GitHubUser, GitFileStatus>;
pub type Dropbox = Session<DropboxAccount, DropboxFileStatus>;

impl Dropbox {
    pub fn pending_push(&self) -> usize {
        self.status.iter().filter(|f| f.change.is_pushed()).count()
    }
}

pub struct Sync {
    pub config: Option<AppConfig>,
    pub github: Github,
    pub github_device: Option<DeviceCode>,
    pub dropbox: Dropbox,
    pub closing: bool,
}

pub use crate::library::SyncTarget as Target;

struct Host(Entity<Sync>);
impl Global for Host {}

pub fn init(cx: &mut App) -> Entity<Sync> {
    let sync = cx.new(|cx| {
        let mut sync = Sync {
            config: load_config(),
            github: Github::default(),
            github_device: None,
            dropbox: Dropbox::default(),
            closing: false,
        };
        sync.refresh(cx);
        sync
    });
    cx.set_global(Host(sync.clone()));
    sync
}

#[cfg(test)]
pub fn pretend(config: AppConfig, cx: &mut App) {
    let sync = cx.new(|_| Sync {
        config: Some(config),
        github: Github::default(),
        github_device: None,
        dropbox: Dropbox::default(),
        closing: false,
    });
    cx.set_global(Host(sync));
}

pub fn sync(cx: &App) -> Option<Entity<Sync>> {
    cx.try_global::<Host>().map(|host| host.0.clone())
}

impl Sync {
    pub fn provider(&self) -> SyncProvider {
        self.config
            .as_ref()
            .map(|c| c.sync_provider)
            .unwrap_or_default()
    }

    pub fn target(&self) -> Target {
        let config = self.config.as_ref();
        match self.provider() {
            SyncProvider::Github => Target {
                provider: SyncProvider::Github,
                label: "GitHub",
                ready: self.github.account.is_some()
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

    fn edit_config(&mut self, change: impl FnOnce(&mut AppConfig), cx: &mut Context<Self>) {
        let saved = (|| {
            let path = memoire_core::paths::config_path()?;
            let mut config = AppConfig::load(&path)?;
            change(&mut config);
            config.save(&path)?;
            Ok::<_, memoire_core::error::ConfigError>(config)
        })();
        match saved {
            Ok(config) => self.config = Some(config),
            Err(error) => toast::error("Couldn't save the setting", error, cx),
        }
        cx.notify();
    }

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

    pub fn set_backup_dir(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        self.edit_config(|c| c.backup_dir = folder, cx);
    }

    pub fn set_ai_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        self.edit_config(|c| c.ai_enabled = on, cx);
    }

    pub fn set_openrouter_model(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        self.edit_config(|c| c.openrouter_model = model, cx);
    }

    pub fn set_ai_provider(&mut self, provider: AiProvider, cx: &mut Context<Self>) {
        self.edit_config(|c| c.ai_provider = Some(provider), cx);
    }

    pub fn set_claude_model(&mut self, model: &str, cx: &mut Context<Self>) {
        self.edit_config(|c| c.claude_model = Some(model.to_string()), cx);
    }

    pub fn set_codex_model(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        self.edit_config(|c| c.codex_model = model, cx);
    }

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
                let Some(token) = git::load_token()? else {
                    return Ok((None, None));
                };
                match git::fetch_github_user(&token).await {
                    Ok(user) => Ok((Some(user), None)),
                    Err(GitError::Unauthorized) => {
                        git::clear_token()?;
                        Ok((None, Some(GitError::Unauthorized.to_string())))
                    }
                    Err(error) => Err(error),
                }
            })
            .await;
            sync.update(cx, |sync, cx| {
                sync.github.checking = false;
                sync.github.checked = true;
                sync.github.session_error = None;
                match user {
                    Ok((user, expired)) => {
                        sync.github.account = user;
                        sync.github.session_error = expired;
                        if sync.github.account.is_none() {
                            sync.github.status.clear();
                        }
                    }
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

    pub fn github_login(&mut self, cx: &mut Context<Self>) {
        if self.github.connecting {
            return;
        }
        self.github.connecting = true;
        cx.notify();
        cx.spawn(async move |sync, cx| {
            let code = on_runtime(async { git::start_device_flow().await }).await;
            sync.update(cx, |sync, cx| match code {
                Ok(code) => {
                    cx.open_url(&code.verification_uri);
                    let (device_code, interval) = (code.device_code.clone(), code.interval);
                    sync.github_device = Some(code);
                    sync.github_poll(device_code, interval, cx);
                    cx.notify();
                }
                Err(error) => {
                    sync.github.connecting = false;
                    toast::error("Couldn't start signing in to GitHub", error, cx);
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
            let result = on_runtime(async move { git::poll_device_flow(&code).await }).await;
            sync.update(cx, |sync, cx| {
                let done = |sync: &mut Sync| {
                    sync.github.connecting = false;
                    sync.github_device = None;
                };
                match result {
                    Ok(DevicePollResult::Pending) => sync.github_poll(device_code, interval, cx),
                    Ok(DevicePollResult::SlowDown) => {
                        sync.github_poll(device_code, interval + 5, cx);
                    }
                    Ok(DevicePollResult::Success { user }) => {
                        done(sync);
                        sync.github.account = Some(user);
                        sync.github.session_error = None;
                        sync.github.checked = true;
                        if sync.target().ready {
                            sync.github_status(cx);
                        }
                    }
                    Ok(DevicePollResult::Expired) => {
                        done(sync);
                        toast::error(
                            "GitHub sign-in timed out",
                            "The code expired. Try again.".to_string(),
                            cx,
                        );
                    }
                    Ok(DevicePollResult::Error { message }) | Err(message) => {
                        done(sync);
                        toast::error("Couldn't sign in to GitHub", message, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn github_cancel_login(&mut self, cx: &mut Context<Self>) {
        self.github.poll = None;
        self.github_device = None;
        self.github.connecting = false;
        cx.notify();
    }

    pub fn github_logout(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = git::clear_token() {
            toast::error("Couldn't disconnect GitHub", error.to_string(), cx);
            return;
        }
        self.github.account = None;
        self.github.status.clear();
        cx.notify();
    }

    pub fn github_set_repo(&mut self, repo: String, cx: &mut Context<Self>) {
        let repo = repo.trim().to_string();
        let Some(dir) = self.content_dir() else {
            return;
        };
        if let Err(error) = git::set_remote(&dir, &repo) {
            toast::error("Couldn't use that repository", error.to_string(), cx);
            return;
        }
        self.edit_config(|c| c.github_repo = Some(repo), cx);
        toast::show(Toast::success("Repository saved"), cx);
        self.github_status(cx);
    }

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
            if !saved(self) {
                return;
            }
        }
        if self.github.pulling {
            return;
        }
        self.github.pulling = true;
        cx.notify();
        cx.spawn(async move |sync, cx| {
            let pulled = on_runtime(as_github_user(move |token, author| {
                crate::backup::before_import().map_err(std::io::Error::other)?;
                git::pull(&dir, token, author)
            }))
            .await;
            sync.update(cx, |sync, cx| {
                sync.github.pulling = false;
                match pulled {
                    Ok(result) => {
                        let mut toast = Toast::success("Imported from GitHub");
                        if result.conflicts > 0 {
                            toast = toast.description(format!(
                                "{} changed on both sides: GitHub's version was saved beside yours as “(GitHub conflict)”.",
                                files(result.conflicts as u32)
                            ));
                        } else if result.merged {
                            toast = toast.description(
                                "Brought together with the changes here. Publish to send them.",
                            );
                        }
                        toast::show(toast, cx);
                        on_done(cx);
                    }
                    Err(error) => toast::error("Import failed", error, cx),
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
            let status = blocking(move || git::status(&dir)).await;
            sync.update(cx, |sync, cx| {
                sync.github.loading_status = false;
                match status {
                    Ok(status) => sync.github.status = status,
                    Err(error) => toast::error("Couldn't read the changes", error, cx),
                }
                if std::mem::take(&mut sync.github.status_again) {
                    sync.github_status(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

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
            let pushed = on_runtime(as_github_user(move |token, author| {
                git::commit_and_push(&dir, &message, token, author)
            }))
            .await;
            sync.update(cx, |sync, cx| {
                sync.github.pushing = false;
                let ok = pushed.is_ok();
                if let Err(error) = pushed {
                    toast::error("Couldn't push to GitHub", error, cx);
                }
                sync.github_status(cx);
                then(ok, cx);
            })
            .ok();
        })
        .detach();
    }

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
            let account = on_runtime(async { dropbox::current_account().await }).await;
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
            Err(error) => toast::error("Couldn't start connecting Dropbox", error.to_string(), cx),
        }
        cx.notify();
    }

    fn dropbox_poll(&mut self, cx: &mut Context<Self>) {
        self.dropbox.poll = Some(cx.spawn(async move |sync, cx| {
            cx.background_executor().timer(DROPBOX_POLL).await;
            let result = on_runtime(async { dropbox::poll_login().await }).await;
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
                        toast::error("Dropbox sign-in timed out", "Try again.".to_string(), cx);
                    }
                    Ok(AuthPollResult::Error { message }) | Err(message) => {
                        toast::error("Couldn't connect Dropbox", message, cx);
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
            toast::error("Couldn't disconnect Dropbox", error.to_string(), cx);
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
            let status = on_runtime(async move { dropbox::status(&dir, &folder).await }).await;
            sync.update(cx, |sync, cx| {
                sync.dropbox.loading_status = false;
                match status {
                    Ok(status) => sync.dropbox.status = status,
                    Err(error) => toast::error("Couldn't read the changes", error, cx),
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
            let pulled = match blocking(crate::backup::before_import).await {
                Ok(()) => on_runtime(async move { dropbox::pull(&dir, &folder).await }).await,
                Err(error) => Err(error),
            };
            sync.update(cx, |sync, cx| {
                sync.dropbox.pulling = false;
                match pulled {
                    Ok(result) => {
                        let mut toast = Toast::success(format!(
                            "Pulled {} from Dropbox",
                            files(result.downloaded)
                        ));
                        let mut said = Vec::new();
                        if result.conflicts > 0 {
                            said.push(format!(
                                "{} changed on both sides: Dropbox's version was saved beside yours as “(Dropbox conflict)”.",
                                files(result.conflicts)
                            ));
                        }
                        if result.deleted > 0 {
                            said.push(format!(
                                "{} deleted from Dropbox moved to Recently deleted.",
                                files(result.deleted)
                            ));
                        }
                        if !said.is_empty() {
                            toast = toast.description(said.join(" "));
                        }
                        toast::show(toast, cx);
                        on_done(cx);
                    }
                    Err(error) => toast::error("Pull failed", error, cx),
                }
                sync.dropbox_status(cx);
            })
            .ok();
        })
        .detach();
    }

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
            let pushed = on_runtime(async move { dropbox::push(&dir, &folder).await }).await;
            sync.update(cx, |sync, cx| {
                sync.dropbox.pushing = false;
                crate::library_data::synced(cx);
                sync.dropbox_status(cx);
                then(pushed, cx);
            })
            .ok();
        })
        .detach();
    }

    pub fn publish(&mut self, cx: &mut Context<Self>) {
        let target = self.target();
        match target.provider {
            SyncProvider::None => toast::error(
                "Cloud sync is off",
                "Pick GitHub or Dropbox under Settings → Cloud sync.",
                cx,
            ),
            _ if !target.ready => {
                let what = match target.provider {
                    SyncProvider::Github => "a repository",
                    _ => "a folder",
                };
                toast::error(
                    format!("{} isn't set up", target.label),
                    format!(
                        "Connect {} and choose {what} under Settings → Cloud sync.",
                        target.label
                    ),
                    cx,
                );
            }
            SyncProvider::Dropbox => self.dropbox_push(
                |pushed, cx| match pushed {
                    Ok(result) => {
                        let mut toast = Toast::success("Published to Dropbox");
                        if let Some(text) = left_out(&result) {
                            toast = toast.description(text);
                        }
                        toast::show(toast, cx);
                    }
                    Err(error) => toast::error("Publish failed", error, cx),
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

    pub fn push_on_exit(&mut self, cx: &mut Context<Self>) -> Option<Task<()>> {
        let config = self.config.as_ref()?;
        let dir = config.content_directory.clone();
        let work: Task<()> = match config.sync_provider {
            SyncProvider::Github if config.auto_push_on_exit && config.github_repo.is_some() => {
                let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
                let message = format!("Auto-sync on exit — {stamp}");
                cx.background_spawn(async move {
                    let pushed = on_runtime(as_github_user(move |token, author| {
                        git::commit_and_push(&dir, &message, token, author)
                    }))
                    .await;
                    if let Err(error) = pushed {
                        eprintln!("memoire-gpui: GitHub auto-push on exit failed: {error}");
                    }
                })
            }
            SyncProvider::Dropbox if config.dropbox_auto_push_on_exit => {
                let folder = config.dropbox_folder.clone()?;
                cx.background_spawn(async move {
                    let pushed =
                        on_runtime(async move { dropbox::push(&dir, &folder).await }).await;
                    match pushed {
                        Ok(result) => {
                            if let Some(text) = left_out(&result) {
                                eprintln!("memoire-gpui: Dropbox auto-push on exit: {text}");
                            }
                        }
                        Err(error) => {
                            eprintln!("memoire-gpui: Dropbox auto-push on exit failed: {error}");
                        }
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

async fn as_github_user<T: Send + 'static>(
    work: impl FnOnce(&str, git::Author) -> Result<T, GitError> + Send + 'static,
) -> Result<T, GitError> {
    let token = git::load_token()?.ok_or(GitError::NotSignedIn)?;
    let user = git::fetch_github_user(&token).await?;
    let name = user.name.unwrap_or_else(|| user.login.clone());
    let email = format!("{}@users.noreply.github.com", user.login);
    tokio::task::spawn_blocking(move || {
        let author = git::Author {
            name: &name,
            email: &email,
        };
        work(&token, author)
    })
    .await
    .map_err(std::io::Error::other)?
}

pub fn left_out(result: &SyncResult) -> Option<String> {
    let mut said = Vec::new();
    if result.held > 0 {
        said.push(format!(
            "{} missing from your library stayed in Dropbox: pull in Settings to bring them back.",
            files(result.held)
        ));
    }
    if result.conflicts > 0 {
        said.push(format!(
            "{} changed on both sides were skipped: pull in Settings to keep both versions.",
            files(result.conflicts)
        ));
    }
    (!said.is_empty()).then(|| said.join(" "))
}

fn files(n: u32) -> String {
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}

pub fn hold_close_for_push(cx: &mut App) -> bool {
    let Some(sync) = sync(cx) else {
        return false;
    };
    if sync.read(cx).closing {
        return false;
    }
    let label = sync.read(cx).target().label;
    let Some(work) = sync.update(cx, Sync::push_on_exit) else {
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
