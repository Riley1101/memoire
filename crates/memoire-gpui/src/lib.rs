//! Memoire on GPUI.
//!
//! See `docs/gpui-rewrite.md`. Opens on home, the library beside it. Files
//! named on the command line (or by "Open with") open too: a writing in the
//! library as itself, `cargo run -p memoire-gpui -- ~/Writing/Draft.md`, and
//! anything else in import.
//!
//! The app is this library; `main.rs` only calls [`run`]. Being a library
//! lets the web build (`crates/web`) reuse the editor and its screens: it
//! builds without the `desktop` feature, which is everything else.

pub mod actions;
mod ai;
mod codex;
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
mod log;
mod manuscript;
#[cfg(feature = "desktop")]
mod menu;
#[cfg(feature = "desktop")]
mod open_with;
mod palette;
pub mod scene;
mod scene_panel;
mod settings;
mod shell;
mod shortcuts;
pub mod spell;
pub mod stats;
pub mod store;
#[cfg(feature = "desktop")]
mod sync;
pub mod theme;
mod tiles;
pub mod time;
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

/// Source Serif 4 is the writing face, the same one the Tauri app bundles.
/// Shipped with the binary so prose looks the same on every machine.
pub fn load_fonts(cx: &App) {
    let fonts = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-normal.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-italic.ttf").as_slice()),
        // Static instances of the variable font: GPUI doesn't apply a variable
        // font's weight axis, so bold and semibold need faces of their own.
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-medium.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-semibold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-bold.ttf").as_slice()),
        // Its 700 italic, cut at the same 14pt optical size as the others.
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-bold-italic.ttf").as_slice()),
        // Public Sans ships one variable upright face; these are its 400, 600
        // and 700 instances. The web app has no italic either (WebKit slants it).
        Cow::Borrowed(include_bytes!("../assets/fonts/public-sans-regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/public-sans-semibold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/public-sans-bold.ttf").as_slice()),
        // Paper's title and headings (`--font-writer-heading`): h1 and h2 at
        // 400, the title, h3 and h4 at 600.
        Cow::Borrowed(include_bytes!("../assets/fonts/playfair-display-regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/playfair-display-semibold.ttf").as_slice()),
        // `--font-mono`: code, at 400.
        Cow::Borrowed(include_bytes!("../assets/fonts/jetbrains-mono-regular.ttf").as_slice()),
        // A screenplay's page: Courier, as every script is set, in the cut
        // drawn for screenwriters (OFL, see `courier-prime-OFL.txt`).
        Cow::Borrowed(include_bytes!("../assets/fonts/courier-prime-regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/courier-prime-bold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/courier-prime-italic.ttf").as_slice()),
    ];
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("memoire-gpui: failed to load bundled fonts: {error:#}");
    }
}

pub use shell::Shell;

/// The app, before its window opens, on the desktop and in a browser: its
/// fonts, settings, spelling, theme and keys, and the library's version
/// history.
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
    keymap::bind(cx);
}

/// The version history, once anything deleted more than the retention
/// period ago has gone for good, and its history with it.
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

/// Starts the desktop app: the window, the library, files to open.
#[cfg(feature = "desktop")]
pub fn run() {
    use gpui::{AppContext, Bounds, WindowBounds, WindowOptions, px, size};
    use gpui_platform::application;

    log::init();
    // Files to open straight away ("Open with", or the command line). With
    // the app already running they go to it, and this copy is done.
    let Some(open_with::Inbox {
        sender: opened,
        receiver: mut to_open,
    }) = open_with::claim(open_with::launch_paths())
    else {
        return;
    };
    // The library's root, and where its version history is kept.
    // A first launch writes the default config, and so has a library to
    // write in; one that can't be read is said once the window is up.
    let (config, config_error) = match memoire_core::load_config() {
        Ok(config) => (Some(config), None),
        Err(error) => {
            eprintln!("memoire-gpui: {error}");
            (None, Some(error))
        }
    };
    let content_dir = config.as_ref().map(|c| c.content_directory.clone());
    let history_dir = config.map(|c| c.undotree_dir);

    let app = application().with_assets(icons::Assets);
    // macOS hands files to the running app, at launch too.
    app.on_open_urls(move |urls| {
        let paths = open_with::paths_from_urls(&urls);
        if !paths.is_empty() {
            opened.send(paths).ok();
        }
    });
    app.run(move |cx: &mut App| {
        // The identifier the installed app has had since the Tauri app.
        cx.set_app_identity("com.memoire.app", "Memoire");
        init(
            store::Store::load(),
            content_dir.as_deref(),
            history_dir.as_deref(),
            cx,
        );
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
                // Matches the installed `memoire.desktop`, so the desktop
                // shows the app's name and icon for its window.
                app_id: Some("memoire".into()),
                ..Default::default()
            },
            move |window, cx| {
                // "System" follows the desktop going light or dark.
                window
                    .observe_window_appearance(|_, cx| theme::refresh(cx))
                    .detach();
                let shell = cx.new(|cx| shell::Shell::new(content_dir, history_dir, cx));
                shell.update(cx, |shell, cx| shell.focus(window, cx));
                // Each batch of files brings the window forward and opens:
                // writings in the library as themselves, the rest in import.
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
                // Closing the window saves the writing that's open; one that
                // can't be saved keeps the window open, its error showing.
                let closing = shell.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    let saved = closing
                        .update(cx, |shell, cx| shell.leave_writing(cx).is_ok())
                        .unwrap_or(true);
                    saved && !sync::hold_close_for_push(cx)
                });
                shell
            },
        );
        // Quitting saves first, as closing the window does.
        cx.spawn(async move |cx| match window.await {
            Ok(window) => {
                cx.update(|cx| {
                    cx.on_action(move |_: &menu::Quit, cx| {
                        let saved = window
                            .update(cx, |shell, _, cx| shell.leave_writing(cx).is_ok())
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
        cx.activate(true);
        updater::init(cx);
    });
}
