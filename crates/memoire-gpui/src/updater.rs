//! Updates from GitHub Releases, as the Tauri app's `updater.svelte.js` does
//! them: a look shortly after launch and every few hours after, a download in
//! the background, and a toast offering a restart once it's on disk. Nothing
//! installs until the writer says so. Settings' Updates pane shows the state
//! and looks again on demand.
//!
//! The release's `latest.json` stays in the Tauri updater's shape, so installs
//! of the Tauri app can update onto this one. `cargo-packager-updater` reads
//! a manifest of its own, `latest-gpui.json`, keyed by how this copy was
//! installed (see [`target`]). Debian and RPM installs, and builds run from
//! source, don't update themselves.

use cargo_packager_updater::{Config, Update, UpdaterBuilder, semver::Version, url::Url};
use gpui::{App, AppContext, AsyncApp, Context, Entity, Global, Window};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::shell::Shell;
use crate::toast::{self, Toast};

/// The manifest this app's updater reads.
const ENDPOINT: &str =
    "https://github.com/Riley1101/memorie/releases/latest/download/latest-gpui.json";
/// The minisign key releases are signed with: the Tauri app's
/// `plugins.updater.pubkey`, so one key signs both manifests' files.
const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDY1NTQ2MDdDODlFQUI3REEKUldUYXQrcUpmR0JVWlNVNjNFMHpscVJhaFdFWEtORXdidlVOUHZZY2FVNXFnc2tqd1pIcmtQSGkK";
/// Lets the window and the library settle before the first look.
const FIRST_CHECK: Duration = Duration::from_secs(10);
/// How often a running app looks again.
const RECHECK: Duration = Duration::from_secs(6 * 60 * 60);
/// How often the download's progress is redrawn.
const PROGRESS_TICK: Duration = Duration::from_millis(150);

/// The version running.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The manifest key for this install: `<os>-<arch>-<format>`, one per kind
/// of installer, so an MSI install is offered an MSI and an NSIS one NSIS.
/// None where this copy can't replace itself.
fn target() -> Option<String> {
    let arch = std::env::consts::ARCH;
    let format = if cfg!(target_os = "macos") {
        "app"
    } else if cfg!(target_os = "windows") {
        // The NSIS installer puts the app in the user's local app data; the
        // MSI one under Program Files.
        let exe = std::env::current_exe().ok()?;
        let local = dirs::data_local_dir()?;
        if exe.starts_with(local) {
            "nsis"
        } else {
            "wix"
        }
    } else if std::env::var_os("APPIMAGE").is_some() {
        "appimage"
    } else {
        return None;
    };
    let os = std::env::consts::OS;
    Some(format!("{os}-{arch}-{format}"))
}

#[derive(Clone, PartialEq)]
pub enum Status {
    Idle,
    Checking,
    /// From 0 to 1, or None while the size is unknown.
    Downloading(Option<f32>),
    /// Downloaded and verified, waiting for a restart.
    Ready,
    /// Publishing to cloud sync, then installing.
    Installing,
    UpToDate,
    Error(String),
}

/// The release found.
#[derive(Clone)]
pub struct Available {
    pub version: String,
    pub notes: Option<String>,
}

pub struct Updater {
    pub status: Status,
    pub available: Option<Available>,
    pub last_checked: Option<web_time::SystemTime>,
    /// Where this copy can update itself: `None` for Debian and RPM installs
    /// and builds run from source.
    target: Option<String>,
    ready: Option<(Update, Vec<u8>)>,
}

struct Host(Entity<Updater>);
impl Global for Host {}

pub fn updater(cx: &App) -> Option<Entity<Updater>> {
    cx.try_global::<Host>().map(|host| host.0.clone())
}

/// Makes the updater and starts looking. Only release builds look on their
/// own: a debug build isn't a signed release to update from.
pub fn init(cx: &mut App) {
    let target = if cfg!(debug_assertions) {
        None
    } else {
        target()
    };
    let updater = cx.new(|_| Updater {
        status: Status::Idle,
        available: None,
        last_checked: None,
        target,
        ready: None,
    });
    cx.set_global(Host(updater.clone()));
    if !updater.read(cx).can_update() {
        return;
    }
    let weak = updater.downgrade();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(FIRST_CHECK).await;
        loop {
            let Ok(done) = weak.update(cx, |updater, cx| {
                updater.check(true, cx);
                updater.status == Status::Ready
            }) else {
                return;
            };
            // Found and downloaded: offered until the writer restarts.
            if done {
                return;
            }
            cx.background_executor().timer(RECHECK).await;
        }
    })
    .detach();
}

impl Updater {
    /// Whether this copy can replace itself.
    pub fn can_update(&self) -> bool {
        self.target.is_some()
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self.status,
            Status::Checking | Status::Downloading(_) | Status::Installing
        )
    }

    /// Looks for a newer release and downloads it. `silent` keeps "up to
    /// date" and failures to the pane and the log, as background looks do.
    pub fn check(&mut self, silent: bool, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        if self.status == Status::Ready {
            if !silent {
                self.announce(cx);
            }
            return;
        }
        let Some(target) = self.target.clone() else {
            if !silent {
                toast::show(
                    Toast::success("This copy doesn't update itself")
                        .description("Install updates with the package manager it came from."),
                    cx,
                );
            }
            return;
        };
        self.status = Status::Checking;
        cx.notify();

        let received = Arc::new(AtomicU64::new(0));
        let total = Arc::new(AtomicU64::new(0));
        cx.spawn(async move |this, cx| {
            let looked = cx.background_spawn(async move { look(target) }).await;
            let update = match looked {
                Ok(Some(update)) => update,
                Ok(None) => {
                    this.update(cx, |this, cx| {
                        this.last_checked = Some(web_time::SystemTime::now());
                        this.status = Status::UpToDate;
                        if !silent {
                            toast::show(Toast::success("You're on the latest version."), cx);
                        }
                        cx.notify();
                    })
                    .ok();
                    return;
                }
                Err(error) => {
                    failed(&this, error, silent, cx);
                    return;
                }
            };
            let fetched = this.update(cx, |this, cx| {
                this.last_checked = Some(web_time::SystemTime::now());
                this.available = Some(Available {
                    version: update.version.clone(),
                    notes: update.body.clone().filter(|notes| !notes.trim().is_empty()),
                });
                this.status = Status::Downloading(None);
                cx.notify();
                // Redraws the progress while the download runs.
                let (seen, size) = (received.clone(), total.clone());
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(PROGRESS_TICK).await;
                        let still = this.update(cx, |this, cx| {
                            if !matches!(this.status, Status::Downloading(_)) {
                                return false;
                            }
                            let size = size.load(Ordering::Relaxed);
                            let progress = (size > 0).then(|| {
                                (seen.load(Ordering::Relaxed) as f32 / size as f32).min(1.)
                            });
                            this.status = Status::Downloading(progress);
                            cx.notify();
                            true
                        });
                        if !matches!(still, Ok(true)) {
                            return;
                        }
                    }
                })
                .detach();
                // Verified against the signature before it's handed back.
                cx.background_spawn(async move {
                    let bytes = update
                        .download_extended(
                            |chunk, length| {
                                if let Some(length) = length {
                                    total.store(length, Ordering::Relaxed);
                                }
                                received.fetch_add(chunk as u64, Ordering::Relaxed);
                            },
                            || {},
                        )
                        .map_err(|e| e.to_string())?;
                    Ok::<_, String>((update, bytes))
                })
            });
            let Ok(fetched) = fetched else { return };
            match fetched.await {
                Ok(ready) => {
                    this.update(cx, |this, cx| {
                        this.ready = Some(ready);
                        this.status = Status::Ready;
                        this.announce(cx);
                        cx.notify();
                    })
                    .ok();
                }
                Err(error) => failed(&this, error, silent, cx),
            }
        })
        .detach();
    }

    /// The toast that stays until the writer restarts.
    fn announce(&self, cx: &mut App) {
        let Some(available) = &self.available else {
            return;
        };
        toast::show(
            Toast::success(format!("Memoire {} is ready", available.version))
                .description("Restart to finish updating. Your writing is saved.")
                .action("Restart", |window, cx| restart(window, cx))
                .persistent(),
            cx,
        );
    }
}

/// Asks the manifest whether there's a newer release.
fn look(target: String) -> Result<Option<Update>, String> {
    let config = Config {
        endpoints: vec![Url::parse(ENDPOINT).expect("a valid address")],
        pubkey: PUBKEY.to_string(),
        windows: None,
    };
    let current = Version::parse(VERSION).expect("a semver version");
    UpdaterBuilder::new(current, config)
        .target(target)
        .timeout(Duration::from_secs(120))
        .build()
        .and_then(|updater| updater.check())
        .map_err(|e| e.to_string())
}

/// A look or a download that went wrong: logged, shown in the pane, and in
/// a toast when the writer asked. A missed background look is tried again
/// later.
fn failed(this: &gpui::WeakEntity<Updater>, error: String, silent: bool, cx: &mut AsyncApp) {
    eprintln!("memoire: update check failed: {error}");
    this.update(cx, |this, cx| {
        this.last_checked = Some(web_time::SystemTime::now());
        if !silent {
            toast::show(
                Toast::error("Couldn't check for updates").description(error.clone()),
                cx,
            );
        }
        this.status = Status::Error(error);
        cx.notify();
    })
    .ok();
}

/// Saves the open writing, publishes to cloud sync as closing the window
/// does (when that's turned on), installs the update and starts the new
/// version. On Windows the installer takes over: it ends this process and
/// relaunches the app when it's done, so publishing has to come first.
pub fn restart(window: &mut Window, cx: &mut App) {
    let Some(updater) = updater(cx) else { return };
    if updater.read(cx).status != Status::Ready {
        return;
    }
    let shell = window.root::<Shell>().flatten();
    if let Some(shell) = shell
        && shell
            .update(cx, |shell, cx| shell.leave_writing(cx))
            .is_err()
    {
        // The writing couldn't be saved; it stays open with its error.
        return;
    }
    updater.update(cx, |updater, cx| {
        updater.status = Status::Installing;
        cx.notify();
    });
    let publish = crate::sync::sync(cx).and_then(|sync| {
        let label = sync.read(cx).target().label;
        let work = sync.update(cx, |sync, cx| sync.push_on_exit(cx))?;
        toast::show(
            Toast::success(format!("Publishing to {label} before updating…")),
            cx,
        );
        Some(work)
    });
    cx.spawn(async move |cx| {
        if let Some(publish) = publish {
            publish.await;
        }
        cx.update(|cx| install(&updater, cx));
    })
    .detach();
}

fn install(updater: &Entity<Updater>, cx: &mut App) {
    let Some((update, bytes)) = updater.update(cx, |updater, _| updater.ready.take()) else {
        return;
    };
    if let Err(error) = update.install(bytes) {
        let error = error.to_string();
        toast::show(
            Toast::error("The update couldn't be installed").description(error.clone()),
            cx,
        );
        updater.update(cx, |updater, cx| {
            updater.status = Status::Error(error);
            cx.notify();
        });
        return;
    }
    // An AppImage runs from a mount that goes with this process: start the
    // file that was just replaced.
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        cx.set_restart_path(appimage.into());
    }
    cx.restart();
}
