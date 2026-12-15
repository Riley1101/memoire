//! Memoire on GPUI.
//!
//! Phase 1 of `docs/gpui-rewrite.md`: a writing opened through `editor-core`
//! and edited in place — caret, selection, typing, input methods, undo — with
//! the engine in the same process as the view.
//!
//! Run: `cargo run -p memoire-gpui -- path/to/writing.md` (⌘/Ctrl-S saves).

mod editor;
mod icons;
mod library;
mod store;
mod theme;
mod ui;
mod writing;

use editor::EditorView;
use gpui::{App, AppContext, Bounds, Focusable, TaskExt, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;
use std::borrow::Cow;
use std::path::PathBuf;

const SAMPLE: &str = "# Memoire\n\nOpen a writing with `memoire-gpui path/to/writing.md`.\n\n\
Click anywhere and type: **editor-core** holds the document, _GPUI_ draws it.\n";

/// Source Serif 4 is the writing face, the same one the Tauri app bundles.
/// Shipped with the binary so prose looks the same on every machine.
fn load_fonts(cx: &App) {
    let fonts = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-normal.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-italic.ttf").as_slice()),
        // Static instances of the variable font: GPUI doesn't apply a variable
        // font's weight axis, so bold and semibold need faces of their own.
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-medium.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-semibold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-bold.ttf").as_slice()),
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
    ];
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("memoire-gpui: failed to load bundled fonts: {error:#}");
    }
}

fn main() {
    let path = std::env::args().nth(1).map(PathBuf::from);
    let text = match &path {
        Some(path) => std::fs::read_to_string(path).unwrap_or_else(|error| {
            eprintln!("memoire-gpui: can't read {}: {error}", path.display());
            std::process::exit(1);
        }),
        None => SAMPLE.to_string(),
    };
    let name = path
        .as_ref()
        .map_or("sample.md".to_string(), |p| p.display().to_string());
    let document = editor_core::parse(name.as_str(), &text);
    // The library's root, for showing a writing's folder.
    let content_dir = memoire_core::utils::get_app_dir()
        .ok()
        .and_then(|dir| {
            memoire_core::config::AppConfig::load(dir.join("config.yaml").to_str()?).ok()
        })
        .map(|config| config.content_directory);

    application()
        .with_assets(icons::Assets)
        .run(move |cx: &mut App| {
            load_fonts(cx);
            let store = store::Store::load();
            let mut theme = theme::Theme::from_store(&store, cx.window_appearance());
            if let Ok(spec) = std::env::var("MEMOIRE_THEME") {
                theme = theme.with_overrides(&spec);
            }
            cx.set_global(theme);
            cx.set_global(store);
            editor::bind_keys(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let bounds = Bounds::centered(None, size(px(1100.), px(760.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                move |window, cx| {
                    let byline = path
                        .as_deref()
                        .map(|p| writing::byline(p, content_dir.as_deref()))
                        .unwrap_or_default();
                    let editor = cx.new(|cx| {
                        let mut editor = EditorView::new(document, path, cx);
                        editor.set_byline(byline);
                        editor
                    });
                    editor.focus_handle(cx).focus(window, cx);
                    let library = library::Library::load(content_dir.as_deref());
                    cx.new(|cx| writing::WritingScreen::new(editor, library, cx))
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
