//! Memoire on GPUI.
//!
//! The first step of the rewrite in `docs/gpui-rewrite.md`. It opens a Markdown
//! writing through `editor-core` and draws the engine's document as it is: no
//! DOM and no IPC, because the engine lives in the same process as the view.
//! Editing comes in Phase 1 of the plan.
//!
//! Run: `cargo run -p memoire-gpui -- path/to/writing.md`

mod document_view;

use document_view::DocumentView;
use gpui::{App, AppContext, Bounds, TaskExt, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;
use std::borrow::Cow;

const SAMPLE: &str = "# Memoire\n\nOpen a writing with `memoire-gpui path/to/writing.md`.\n\n\
This window draws **editor-core**'s document _directly_, with no webview in between.\n";

/// Source Serif 4 is the writing face, the same one the Tauri app bundles.
/// Shipped with the binary so prose looks the same on every machine.
fn load_fonts(cx: &App) {
    let fonts = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-normal.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/source-serif4-italic.ttf").as_slice()),
    ];
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("memoire-gpui: failed to load bundled fonts: {error:#}");
    }
}

fn main() {
    let (name, text) = match std::env::args().nth(1) {
        Some(path) => match std::fs::read_to_string(&path) {
            Ok(text) => (path, text),
            Err(error) => {
                eprintln!("memoire-gpui: can't read {path}: {error}");
                std::process::exit(1);
            }
        },
        None => ("sample.md".to_string(), SAMPLE.to_string()),
    };
    let document = editor_core::parse(name.as_str(), &text);

    application().run(move |cx: &mut App| {
        load_fonts(cx);
        let bounds = Bounds::centered(None, size(px(1100.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |_, cx| cx.new(|_| DocumentView::new(document)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
