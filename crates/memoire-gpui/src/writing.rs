//! The writing screen (`src/routes/[lexical]/+page.svelte`): the paper on the
//! desk, its toolbar, the writing, and the command bar floating over it.

use gpui::{
    Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, ParentElement, Render,
    Styled, Window, div, prelude::*, px,
};

use std::path::Path;

use crate::editor::EditorView;
use crate::icons::IconName;
use crate::library::{self, Library};
use crate::store::Store;
use crate::theme;
use crate::ui::{Chrome, capsule, tb_btn};

/// Paper's byline, as md-editor builds it: the folder, then when the writing
/// was last modified (`Dec 15, 12:48 PM`).
pub fn byline(path: &Path, content_dir: Option<&Path>) -> String {
    let modified = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .map(chrono::DateTime::<chrono::Local>::from)
        .unwrap_or_else(|_| chrono::Local::now());
    let when = format!(
        "{}, {}",
        modified.format("%b %-d"),
        modified.format("%I:%M %p")
    );
    let folder = content_dir
        .and_then(|root| path.parent()?.strip_prefix(root).ok())
        .map(|dir| {
            dir.components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join(" / ")
        })
        .filter(|dir| !dir.is_empty());
    match folder {
        Some(folder) => format!("{folder} · {when}"),
        None => when,
    }
}

/// ⌘ on macOS, Ctrl elsewhere, as `shortcut()` spells it.
fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

pub struct WritingScreen {
    editor: Entity<EditorView>,
    library: Library,
}

impl WritingScreen {
    pub fn new(editor: Entity<EditorView>, library: Library, cx: &mut Context<Self>) -> Self {
        // The title and the word count follow the writing.
        cx.observe(&editor, |_, _, cx| cx.notify()).detach();
        Self { editor, library }
    }
}

impl Focusable for WritingScreen {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl Render for WritingScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let l = theme.layout();
        let store = cx.global::<Store>();
        let outline_open = store.get("outlineOpen") == Some("true");
        let library_open = store.get("libraryOpen") == Some("true");
        // The panel docks from 1024px; narrower, the web app opens it as a
        // sheet instead (not ported yet).
        let docked = library_open && window.viewport_size().width >= px(1024.);
        let sidebar = docked.then(|| library::sidebar(&self.library, &theme, store, shortcut("K")));
        let screen = cx.entity().downgrade();
        let (name, words) = {
            let editor = self.editor.read(cx);
            (editor.name(), editor.word_count())
        };

        // The paper's own toolbar: the library on the left, the writing's
        // title in the middle, its panels and export on the right. Without
        // the library docked it starts at 20px rather than the toolbar's own.
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(l.toolbar_height))
            // Beside the docked library the toolbar keeps its own padding.
            .pl(px(if docked { l.toolbar_pad_left } else { 20. }))
            .pr(px(l.toolbar_pad_right))
            .child(
                capsule(&theme).child(
                    tb_btn("library", IconName::PanelLeft, "Library")
                        .pressed(docked)
                        .on_click(move |_, _, cx| {
                            cx.update_global::<Store, _>(|store, _| {
                                let open = store.get("libraryOpen") == Some("true");
                                store.set("libraryOpen", (!open).to_string());
                            });
                            screen.update(cx, |_, cx| cx.notify()).ok();
                        })
                        .render(&theme),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .max_w(px(40. * 7.))
                            .truncate()
                            .text_size(px(13.))
                            .line_height(px(13. * 1.25))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.foreground)
                            .child(if name.is_empty() {
                                "Untitled".to_string()
                            } else {
                                name
                            }),
                    ),
            )
            .child(
                capsule(&theme)
                    .child(
                        tb_btn(
                            "history",
                            IconName::History,
                            format!("History · {}", shortcut("U")),
                        )
                        .render(&theme),
                    )
                    .child(
                        tb_btn(
                            "scene",
                            IconName::PanelRight,
                            format!("Scene panel · {}", shortcut("Shift+O")),
                        )
                        .pressed(outline_open)
                        .render(&theme),
                    ),
            )
            .child(
                capsule(&theme).child(tb_btn("export", IconName::Share, "Export…").render(&theme)),
            );

        // Floats over the last lines of the page, so the text shows through.
        let command_bar = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(12.))
            .flex()
            .justify_center()
            .px(px(16.))
            .child(
                div()
                    .glass(&theme)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(40.))
                    .px(px(4.))
                    .rounded_full()
                    .meta(&theme)
                    .child(div().px(px(8.)).child(format!(
                        "{words} {}",
                        if words == 1 { "word" } else { "words" }
                    )))
                    .child(
                        div()
                            .id("commands")
                            .flex()
                            .items_center()
                            .h(px(32.))
                            .px(px(12.))
                            .rounded_full()
                            .bg(gpui::Hsla::from(c.foreground).opacity(0.06))
                            .text_color(c.foreground)
                            .hover(|s| s.bg(c.fill))
                            .child(shortcut("K")),
                    ),
            );

        // The same frame as the library screens: the paper laid on the desk
        // with one gutter.
        div()
            .size_full()
            .flex()
            .gap(px(12.))
            .p(px(12.))
            .bg(c.frame)
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .text_color(c.foreground)
            .children(sidebar)
            .child(
                div()
                    .lifted(&theme)
                    .relative()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(l.radius_group))
                    .child(toolbar)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(self.editor.clone())
                            .child(command_bar),
                    ),
            )
    }
}
