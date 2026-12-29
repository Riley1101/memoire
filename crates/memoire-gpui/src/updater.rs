//! Updates from GitHub Releases: a look shortly after launch and every few
//! hours after, a download in the background, and a toast offering a restart once it's on disk. Nothing
//! installs until the writer says so. Settings' Updates pane shows the state
//! and looks again on demand.
//!
//! The release's `latest.json` stays in the shape 0.3's updater reads, so
//! installs of 0.3 can update onto this one. `cargo-packager-updater` reads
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

const ENDPOINT: &str =
    "https://github.com/Riley1101/memoire/releases/latest/download/latest-gpui.json";
const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDY1NTQ2MDdDODlFQUI3REEKUldUYXQrcUpmR0JVWlNVNjNFMHpscVJhaFdFWEtORXdidlVOUHZZY2FVNXFnc2tqd1pIcmtQSGkK";
const FIRST_CHECK: Duration = Duration::from_secs(10);
const RECHECK: Duration = Duration::from_secs(6 * 60 * 60);
const PROGRESS_TICK: Duration = Duration::from_millis(150);

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn target() -> Option<String> {
    let arch = std::env::consts::ARCH;
    let format = if cfg!(target_os = "macos") {
        "app"
    } else if cfg!(target_os = "windows") {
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
    Downloading(Option<f32>),
    Ready,
    Installing,
    UpToDate,
    Error(String),
}

#[derive(Clone)]
pub struct Available {
    pub version: String,
    pub notes: Option<String>,
}

pub struct Updater {
    pub status: Status,
    pub available: Option<Available>,
    pub last_checked: Option<web_time::SystemTime>,
    target: Option<String>,
    ready: Option<(Update, Vec<u8>)>,
}

struct Host(Entity<Updater>);
impl Global for Host {}

pub fn updater(cx: &App) -> Option<Entity<Updater>> {
    cx.try_global::<Host>().map(|host| host.0.clone())
}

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
            if done {
                return;
            }
            cx.background_executor().timer(RECHECK).await;
        }
    })
    .detach();
}

impl Updater {
    pub fn can_update(&self) -> bool {
        self.target.is_some()
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self.status,
            Status::Checking | Status::Downloading(_) | Status::Installing
        )
    }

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

    fn announce(&self, cx: &mut App) {
        let Some(available) = &self.available else {
            return;
        };
        toast::show(
            Toast::success(format!("Memoire {} is ready", available.version))
                .description("Restart to finish updating. Your writing is saved.")
                .action("Restart", restart)
                .persistent(),
            cx,
        );
    }
}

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

fn failed(this: &gpui::WeakEntity<Updater>, error: String, silent: bool, cx: &mut AsyncApp) {
    eprintln!("memoire: update check failed: {error}");
    this.update(cx, |this, cx| {
        this.last_checked = Some(web_time::SystemTime::now());
        if !silent {
            toast::error("Couldn't check for updates", error.clone(), cx);
        }
        this.status = Status::Error(error);
        cx.notify();
    })
    .ok();
}

pub fn restart(window: &mut Window, cx: &mut App) {
    let Some(updater) = updater(cx) else { return };
    if updater.read(cx).status != Status::Ready {
        return;
    }
    let shell = window.root::<Shell>().flatten();
    if let Some(shell) = shell
        && shell
            .update(cx, super::shell::Shell::leave_for_good)
            .is_err()
    {
        return;
    }
    updater.update(cx, |updater, cx| {
        updater.status = Status::Installing;
        cx.notify();
    });
    let publish = crate::sync::sync(cx).and_then(|sync| {
        let label = sync.read(cx).target().label;
        let work = sync.update(cx, super::sync::Sync::push_on_exit)?;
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
        toast::error("The update couldn't be installed", error.clone(), cx);
        updater.update(cx, |updater, cx| {
            updater.status = Status::Error(error);
            cx.notify();
        });
        return;
    }
    relaunch(cx);
}

pub fn relaunch(cx: &mut App) {
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        cx.set_restart_path(appimage.into());
    }
    cx.restart();
}
