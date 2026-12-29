//! Backups in the app (`memoire_core::backup` makes them): one a day while the
//! app is open, one before writing is brought in from GitHub or Dropbox, and
//! one when the writer asks. Settings › Storage lists them.
//!
//! A restore takes a restart. The backup is checked, what is open is saved, and
//! the files change places as the app starts ([`finish_restore`]), before
//! anything is read. Nothing is published on the way out.

use chrono::Local;
use gpui::{App, AppContext, Context, Entity, Global, Window};
use memoire_core::backup::{self, Backup, Kind, Places};
use memoire_core::config::AppConfig;
use memoire_core::error::BackupError;
use std::path::PathBuf;
use std::time::Duration;

use crate::shell::Shell;
use crate::toast::{self, Toast};

const FIRST_LOOK: Duration = Duration::from_secs(20);
const LOOK_AGAIN: Duration = Duration::from_secs(60 * 60);

pub struct Backups {
    pub list: Vec<Backup>,
    pub working: bool,
}

struct Host(Entity<Backups>);
impl Global for Host {}

pub fn backups(cx: &App) -> Option<Entity<Backups>> {
    cx.try_global::<Host>().map(|host| host.0.clone())
}

fn places() -> Option<Places> {
    let app = memoire_core::paths::app_dir().ok()?;
    Some(Places::new(&app, &crate::sync::load_config()?))
}

pub fn folder() -> Option<PathBuf> {
    places().map(|places| places.folder())
}

pub fn can_hold(folder: &std::path::Path) -> bool {
    places().is_some_and(|places| places.can_hold(folder))
}

pub fn finish_restore(config: &AppConfig) -> Option<Result<(), BackupError>> {
    let app = memoire_core::paths::app_dir().ok()?;
    backup::finish_restore(&Places::new(&app, config), Local::now().naive_local())
}

pub fn before_import() -> Result<(), String> {
    let Some(places) = places().filter(backup::has_writings) else {
        return Ok(());
    };
    backup::make(&places, Kind::BeforeImport, Local::now().naive_local())
        .map(|_| ())
        .map_err(|error| format!("Your library couldn't be backed up first. {error}"))
}

pub fn init(cx: &mut App) {
    let backups = cx.new(|_| Backups {
        list: Vec::new(),
        working: false,
    });
    cx.set_global(Host(backups.clone()));
    let weak = backups.downgrade();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(FIRST_LOOK).await;
        loop {
            let made = cx
                .background_executor()
                .spawn(async {
                    let places = places()?;
                    let now = Local::now().naive_local();
                    backup::is_due(&places, now).then(|| backup::make(&places, Kind::Daily, now))
                })
                .await;
            if let Some(Err(error)) = made {
                eprintln!("memoire-gpui: the daily backup failed: {error}");
            }
            if weak.update(cx, |_, cx| Backups::refresh(cx)).is_err() {
                return;
            }
            cx.background_executor().timer(LOOK_AGAIN).await;
        }
    })
    .detach();
}

impl Backups {
    pub fn refresh(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_executor()
                .spawn(async { places().map(|places| places.list()).unwrap_or_default() })
                .await;
            this.update(cx, |this, cx| {
                this.list = list;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn make_now(&mut self, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let Some(places) = places() else {
            toast::error("Couldn't back up", "The settings can't be read.", cx);
            return;
        };
        self.working = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn(
                    async move { backup::make(&places, Kind::Manual, Local::now().naive_local()) },
                )
                .await;
            this.update(cx, |this, cx| {
                this.working = false;
                match made {
                    Ok(_) => toast::show(Toast::success("Backed up"), cx),
                    Err(error) => toast::error("Couldn't back up", error.to_string(), cx),
                }
                Self::refresh(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn restore(&mut self, path: PathBuf, window: &Window, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let Some(places) = places() else {
            return;
        };
        self.working = true;
        cx.notify();
        let shell = window.root::<Shell>().flatten();
        cx.spawn(async move |this, cx| {
            let asked = places.clone();
            let ready = cx
                .background_executor()
                .spawn(async move { backup::ask_to_restore(&asked, &path) })
                .await;
            this.update(cx, |this, cx| {
                if let Err(error) = ready {
                    this.working = false;
                    toast::error("Couldn't restore", error.to_string(), cx);
                    cx.notify();
                    return;
                }
                let saved =
                    shell.is_none_or(|shell| shell.update(cx, Shell::leave_for_good).is_ok());
                if saved {
                    crate::updater::relaunch(cx);
                } else {
                    backup::forget_restore(&places);
                    this.working = false;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
pub fn pretend(list: Vec<Backup>, cx: &mut App) {
    let backups = cx.new(|_| Backups {
        list,
        working: false,
    });
    cx.set_global(Host(backups));
}
