//! The keyboard shortcuts (⌘? / Ctrl+?), on glass over whatever is showing.
//! Each key is read from the keymap, so the sheet always says what the keys
//! really do.

use gpui::{
    Action, App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Render, Styled, Window, div, prelude::*, px,
};

use crate::editor;
use crate::find_bar;
use crate::home;
use crate::keymap;
use crate::shell;
use crate::theme::{self, Theme};
use crate::ui::Chrome;

pub struct Close;

pub struct Shortcuts {
    focus: FocusHandle,
}

impl EventEmitter<Close> for Shortcuts {}

impl Focusable for Shortcuts {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Shortcuts {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
        }
    }
}

enum Keys {
    Action(Box<dyn Action>),
    Text(&'static str),
}

type Row = (&'static str, Keys);
type Section = (&'static str, Vec<Row>);

fn act(label: &'static str, action: impl Action) -> Row {
    (label, Keys::Action(Box::new(action)))
}

fn columns(screenplays: bool) -> [Vec<Section>; 3] {
    let mut columns = [
        vec![
            (
                "General",
                vec![
                    act("Command menu", shell::OpenPalette),
                    act("Keyboard shortcuts", shell::ShowShortcuts),
                    act("Settings", shell::OpenSettings),
                    act("New writing", shell::NewWriting),
                    act("Home", shell::GoHome),
                    act("Back", shell::GoBack),
                    act("Forward", shell::GoForward),
                    act("Show or hide the library", shell::ToggleLibrary),
                    act("Export", shell::Export),
                    act("Import", shell::Import),
                    act("Focus mode", shell::ToggleFocusMode),
                ],
            ),
            (
                "Text size",
                vec![
                    act("Larger", shell::LargerText),
                    act("Smaller", shell::SmallerText),
                    act("Usual size", shell::ResetText),
                ],
            ),
            (
                "Home",
                vec![
                    ("Move between items", Keys::Text("← ↑ → ↓")),
                    act("Open", home::OpenSelected),
                    act("Up a folder", home::ParentFolder),
                    act("New folder", home::NewFolder),
                    act("Rename", home::RenameSelected),
                    act("Move to trash", home::MoveToTrash),
                ],
            ),
        ],
        vec![
            (
                "This writing",
                vec![
                    act("Save", editor::Save),
                    act("Close, back to its folder", shell::CloseWriting),
                    act("Previous in its binder", shell::PreviousWriting),
                    act("Next in its binder", shell::NextWriting),
                    act("Its binder’s manuscript", shell::ToggleBook),
                    act("History", shell::ToggleHistory),
                    act("Previous version", shell::PreviousVersion),
                    act("Next version", shell::NextVersion),
                    act("Scene panel", shell::ToggleScene),
                    #[cfg(feature = "desktop")]
                    act("Companion", shell::ToggleAssistant),
                    #[cfg(feature = "desktop")]
                    ("New line in a message", Keys::Text("Shift Enter")),
                ],
            ),
            (
                "Find",
                vec![
                    act("Find", find_bar::OpenFind),
                    act("Find and replace", find_bar::OpenReplace),
                    act("Next match", find_bar::FindNext),
                    act("Previous match", find_bar::FindPrevious),
                    act("Replace all", find_bar::ReplaceAll),
                ],
            ),
            (
                "Moving",
                vec![
                    act("Word left", editor::WordLeft),
                    act("Word right", editor::WordRight),
                    act("Paragraph up", editor::ParagraphUp),
                    act("Paragraph down", editor::ParagraphDown),
                    act("Start of the writing", editor::DocumentStart),
                    act("End of the writing", editor::DocumentEnd),
                    ("Select as you go", Keys::Text("add Shift")),
                ],
            ),
        ],
        vec![
            (
                "Editing",
                vec![
                    act("Undo", editor::Undo),
                    act("Redo", editor::Redo),
                    act("Paste without formatting", editor::PastePlain),
                    act("Select all", editor::SelectAll),
                ],
            ),
            (
                "Formatting",
                vec![
                    act("Bold", editor::Bold),
                    act("Italic", editor::Italic),
                    act("Code", editor::InlineCode),
                    act("Link", editor::EditLink),
                    act("Heading 1", editor::Heading1),
                    act("Heading 2", editor::Heading2),
                    act("Heading 3", editor::Heading3),
                    act("Body text", editor::BodyText),
                    act("Bulleted list", editor::BulletedList),
                    act("Numbered list", editor::NumberedList),
                    act("Indent a list item", editor::Indent),
                    act("Outdent it", editor::Outdent),
                ],
            ),
        ],
    ];
    if screenplays {
        columns[2].push((
            "Screenplay",
            vec![
                act("Scene heading", editor::SceneHeading),
                act("Action", editor::ActionLine),
                act("Character", editor::CharacterCue),
                act("Parenthetical", editor::Parenthetical),
                act("Dialogue", editor::DialogueLine),
                act("Transition", editor::TransitionLine),
                act("Centered", editor::CenteredLine),
                act("Next element", editor::Indent),
                act("Previous element", editor::Outdent),
            ],
        ));
    }
    columns
}

fn row(label: &'static str, keys: &Keys, theme: &Theme, cx: &App) -> impl IntoElement {
    let c = theme.colors();
    let keys = match keys {
        Keys::Action(action) => keymap::hint(action.as_ref(), cx).unwrap_or_default(),
        Keys::Text(text) => text.to_string(),
    };
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .py(px(3.))
        .child(div().min_w_0().truncate().child(label))
        .child(
            div()
                .flex_none()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(theme.layout().radius_field))
                .bg(c.fill)
                .text_size(px(12.))
                .text_color(c.muted_foreground)
                .child(keys),
        )
}

impl Render for Shortcuts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let screenplays = cx
            .try_global::<crate::store::Store>()
            .is_some_and(super::store::Store::screenplays);
        let columns = columns(screenplays).map(|sections| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(18.))
                .children(sections.into_iter().map(|(title, rows)| {
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .pb(px(6.))
                                .meta(&theme)
                                .font_weight(FontWeight::MEDIUM)
                                .child(title),
                        )
                        .children(
                            rows.iter()
                                .map(|(label, keys)| row(label, keys, &theme, cx)),
                        )
                }))
        });
        div()
            .id("shortcuts")
            .key_context("Shortcuts")
            .track_focus(&self.focus)
            .occlude()
            .on_action(cx.listener(|_, _: &shell::Escape, _, cx| cx.emit(Close)))
            .on_action(cx.listener(|_, _: &shell::ShowShortcuts, _, cx| cx.emit(Close)))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(980.))
            .max_w_full()
            .max_h_full()
            .overflow_y_scroll()
            .p(px(24.))
            .rounded(px(theme.layout().radius_window))
            .glass(&theme)
            .text_color(c.popover_foreground)
            .text_size(px(13.))
            .line_height(px(18.))
            .font_family(theme::system_ui())
            .child(
                div()
                    .pb(px(18.))
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Keyboard shortcuts"),
            )
            .child(div().flex().gap(px(32.)).children(columns))
    }
}
