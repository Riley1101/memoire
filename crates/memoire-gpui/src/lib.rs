//! Memoire on GPUI.
//!
//! Opens on home, the library beside it. Files
//! named on the command line (or by "Open with") open too: a writing in the
//! library as itself, `cargo run -p memoire-gpui -- ~/Writing/Draft.md`, and
//! anything else in import.
//!
//! The app is this library; `main.rs` only calls [`run`]. Being a library
//! lets the web build (`crates/web`) reuse the editor and its screens: it
//! builds without the `desktop` feature, which is everything else.

pub mod actions;
mod ai;
#[cfg(feature = "desktop")]
mod assistant_panel;
#[cfg(feature = "desktop")]
mod backup;
mod book;
mod codex;
#[cfg(feature = "desktop")]
mod companion;
pub mod editor;
mod export_dialog;
pub mod files;
pub mod find_bar;
pub mod fuzzy;
pub mod goals;
mod history;
mod home;
pub mod icons;
mod import_dialog;
pub mod keymap;
pub mod kinds;
mod library;
#[cfg(feature = "desktop")]
mod library_data;
#[cfg(feature = "desktop")]
mod local_ai;
#[cfg(feature = "desktop")]
mod log;
mod manuscript;
#[cfg(feature = "desktop")]
mod menu;
#[cfg(feature = "desktop")]
mod open_notes;
#[cfg(feature = "desktop")]
mod open_with;
mod palette;
pub mod scene;
mod scene_panel;
mod settings;
mod shell;
mod shortcuts;
pub mod spell;
#[cfg(feature = "desktop")]
mod spent;
pub mod stats;
pub mod store;
#[cfg(feature = "desktop")]
mod sync;
pub mod theme;
mod tidy_dialog;
mod tiles;
pub mod time;
mod titles;
pub mod toast;
pub mod toc_rail;
mod trash;
pub mod ui;
#[cfg(feature = "desktop")]
mod updater;
mod versions;
pub mod writing;

use gpui::App;
use std::borrow::Cow;

pub fn load_fonts(cx: &App) {
    let fonts = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-normal.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-italic.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-medium.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-semibold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-bold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-bold-italic.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/public-sans-regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/public-sans-semibold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/public-sans-bold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/playfair-display-regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/playfair-display-semibold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/jetbrains-mono-regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/courier-prime-regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/courier-prime-bold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/courier-prime-italic.ttf").as_slice()),
    ];
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("memoire-gpui: failed to load bundled fonts: {error:#}");
    }
}

pub use shell::Shell;

pub fn init(
    store: store::Store,
    content_dir: Option<&std::path::Path>,
    history_dir: Option<&std::path::Path>,
    cx: &mut App,
) {
    load_fonts(cx);
    cx.set_global(store);
    spell::init(cx);
    theme::refresh(cx);
    cx.set_global(history(content_dir, history_dir));
    #[cfg(feature = "desktop")]
    {
        open_notes::init(cx);
        if let Some(dir) = content_dir {
            open_notes::tidy(dir, cx);
        }
    }
    keymap::bind(cx);
}

fn history(
    content_dir: Option<&std::path::Path>,
    history_dir: Option<&std::path::Path>,
) -> versions::Versions {
    let mut versions = versions::Versions::load(history_dir);
    if let Some(dir) = content_dir {
        match memoire_core::trash::purge_expired(dir) {
            Ok(gone) => {
                versions.update(|history| {
                    for entry in &gone {
                        memoire_core::trash::forget_history(&entry.id, history);
                    }
                });
                if !gone.is_empty() {
                    trash::tidy_pictures(dir, versions.dir());
                }
            }
            Err(error) => eprintln!("memoire-gpui: can't tidy the trash: {error}"),
        }
    }
    versions
}

#[cfg(feature = "desktop")]
pub fn run() {
    use gpui::{AppContext, Bounds, WindowBounds, WindowOptions, px, size};
    use gpui_platform::application;

    log::init();
    let Some(open_with::Inbox {
        sender: opened,
        receiver: mut to_open,
    }) = open_with::claim(open_with::launch_paths())
    else {
        return;
    };
    let load_config = || match memoire_core::config::AppConfig::load_or_create() {
        Ok(config) => (Some(config), None),
        Err(error) => {
            eprintln!("memoire-gpui: {error}");
            (None, Some(error.to_string()))
        }
    };
    let (mut config, mut config_error) = load_config();
    let restored = config.as_ref().and_then(backup::finish_restore);
    if let Some(Err(error)) = &restored {
        eprintln!("memoire-gpui: the restore failed: {error}");
    }
    if restored.is_some() {
        (config, config_error) = load_config();
    }
    let content_dir = config.as_ref().map(|c| c.content_directory.clone());
    let history_dir = config.map(|c| c.undotree_dir);

    let app = application().with_assets(icons::Assets);
    app.on_open_urls(move |urls| {
        let paths = open_with::paths_from_urls(&urls);
        if !paths.is_empty() {
            opened.send(paths).ok();
        }
    });
    app.run(move |cx: &mut App| {
        cx.set_app_identity("com.memoire.app", "Memoire");
        let mut store = store::Store::load();
        let taken_up = content_dir.as_deref().map(|dir| {
            library_data::take_up(
                &mut store,
                dir,
                memoire_ai::notes::NoteStore::default_path().as_deref(),
                backup::before_import,
            )
        });
        init(store, content_dir.as_deref(), history_dir.as_deref(), cx);
        menu::init(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1100.), px(760.)), cx);
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("Memoire".into()),
                    ..Default::default()
                }),
                app_id: Some("memoire".into()),
                ..Default::default()
            },
            move |window, cx| {
                window
                    .observe_window_appearance(|_, cx| theme::refresh(cx))
                    .detach();
                let shell = cx.new(|cx| shell::Shell::new(content_dir, history_dir, window, cx));
                shell.update(cx, |shell, cx| {
                    shell.reopen_last(window, cx);
                    shell.focus(window, cx);
                });
                let inbox = shell.downgrade();
                window
                    .spawn(cx, async move |cx| {
                        while let Some(paths) = to_open.recv().await {
                            let open = cx.update(|window, cx| {
                                window.activate_window();
                                inbox.update(cx, |shell, cx| shell.open_paths(paths, window, cx))
                            });
                            if !matches!(open, Ok(Ok(()))) {
                                break;
                            }
                        }
                    })
                    .detach();
                let closing = shell.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    let saved = closing
                        .update(cx, |shell, cx| shell.leave_for_good(cx).is_ok())
                        .unwrap_or(true);
                    saved && !sync::hold_close_for_push(cx)
                });
                shell
            },
        );
        cx.spawn(async move |cx| match window.await {
            Ok(window) => {
                cx.update(|cx| {
                    cx.on_action(move |_: &menu::Quit, cx| {
                        let saved = window
                            .update(cx, |shell, _, cx| shell.leave_for_good(cx).is_ok())
                            .unwrap_or(true);
                        if saved && !sync::hold_close_for_push(cx) {
                            cx.quit();
                        }
                    });
                });
            }
            Err(error) => eprintln!("memoire-gpui: can't open the window: {error:#}"),
        })
        .detach();
        if let Some(error) = config_error {
            toast::show(
                toast::Toast::error("Couldn't open your library").description(error),
                cx,
            );
        }
        match restored {
            Some(Ok(())) => toast::show(
                toast::Toast::success("Restored your backup").description(
                    "What you had before is under Settings → Storage, as “Before a restore”.",
                ),
                cx,
            ),
            Some(Err(error)) => toast::show(
                toast::Toast::error("Couldn't restore the backup").description(error.to_string()),
                cx,
            ),
            None => {}
        }
        match taken_up {
            Some(Ok(library_data::Found::Newer)) => toast::show(
                toast::Toast::error("Update Memoire to change your notes and goals").description(
                    "A newer version saved them. You can read them, but changes won't be kept.",
                ),
                cx,
            ),
            Some(Err(error)) => {
                eprintln!("memoire-gpui: the library's own data isn't in use: {error}");
                toast::show(
                    toast::Toast::error("Couldn't bring your notes and goals together")
                        .description(format!("Memoire will try again next time. {error}")),
                    cx,
                );
            }
            _ => {}
        }
        cx.activate(true);
        updater::init(cx);
        backup::init(cx);
    });
}
