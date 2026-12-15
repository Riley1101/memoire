//! Memoire on GPUI.
//!
//! Phase 1 of `docs/gpui-rewrite.md`: a writing opened through `editor-core`
//! and edited in place — caret, selection, typing, input methods, undo — with
//! the engine in the same process as the view.
//!
//! Run: `cargo run -p memoire-gpui -- path/to/writing.md` (⌘/Ctrl-S saves).

mod editor;
mod store;
mod theme;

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
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-semibold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-bold.ttf").as_slice()),
        // Public Sans ships one variable upright face; these are its 400, 600
        // and 700 instances. The web app has no italic either (WebKit slants it).
        Cow::Borrowed(include_bytes!("../assets/fonts/public-sans-regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/public-sans-semibold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/public-sans-bold.ttf").as_slice()),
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

    application().run(move |cx: &mut App| {
        load_fonts(cx);
        let store = store::Store::load();
        cx.set_global(theme::Theme::from_store(&store, cx.window_appearance()));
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
                let view = cx.new(|cx| EditorView::new(document, path, cx));
                view.focus_handle(cx).focus(window, cx);
                view
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
