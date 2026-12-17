//! Find and replace in the open writing (`editor-find.svelte`): a small bar
//! at the paper's top right. It holds only the query and the options; the
//! matches, their highlights and the replacing are the editor's.

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, IntoElement, KeyBinding,
    ParentElement, Render, SharedString, Styled, Subscription, Window, actions, div, prelude::*,
    px,
};
use memoire_core::search::{SearchOptions, build_regex};

use crate::editor::{self, EditorView};
use crate::icons::{IconName, icon};
use crate::theme::{self, Theme};
use crate::ui::field::{FieldEvent, TextField};
use crate::ui::{Chrome, Tooltip};
use crate::writing::shortcut;

actions!(
    find,
    [
        /// ⌘F: find in this writing, starting from the selected text.
        OpenFind,
        /// ⌘⌥F (Ctrl+H elsewhere): find and replace.
        OpenReplace,
        /// ⌘G and ↵: the next match.
        FindNext,
        /// ⌘⇧G and ⇧↵: the previous match.
        FindPrevious,
        /// ⌘↵ in the bar: replace every match.
        ReplaceAll,
        ToggleCase,
        ToggleWholeWord,
        ToggleRegex,
    ]
);

pub fn bind_keys(cx: &mut App) {
    let os = |mac: &'static str, other: &'static str| {
        if cfg!(target_os = "macos") {
            mac
        } else {
            other
        }
    };
    let writing = Some("Writing");
    let bar = Some("FindBar");
    cx.bind_keys([
        KeyBinding::new(os("cmd-f", "ctrl-f"), OpenFind, writing),
        KeyBinding::new(os("cmd-alt-f", "ctrl-h"), OpenReplace, writing),
        KeyBinding::new(os("cmd-g", "ctrl-g"), FindNext, writing),
        KeyBinding::new(os("cmd-shift-g", "ctrl-shift-g"), FindPrevious, writing),
        KeyBinding::new("shift-enter", FindPrevious, bar),
        KeyBinding::new(os("cmd-enter", "ctrl-enter"), ReplaceAll, bar),
        KeyBinding::new("alt-c", ToggleCase, bar),
        KeyBinding::new("alt-w", ToggleWholeWord, bar),
        KeyBinding::new("alt-r", ToggleRegex, bar),
        // The fields keep no history of their own: ⌘Z undoes in the writing,
        // so a Replace all can be taken back without leaving the bar.
        KeyBinding::new(os("cmd-z", "ctrl-z"), editor::Undo, bar),
        KeyBinding::new(os("cmd-shift-z", "ctrl-shift-z"), editor::Redo, bar),
        KeyBinding::new(os("cmd-y", "ctrl-y"), editor::Redo, bar),
    ]);
}

pub enum FindBarEvent {
    Close,
}

pub struct FindBar {
    editor: Entity<EditorView>,
    query: Entity<TextField>,
    replacement: Entity<TextField>,
    show_replace: bool,
    options: SearchOptions,
    /// Why the query isn't a pattern, in regex mode.
    error: Option<String>,
    /// What the last Replace All did, until the query changes.
    replaced: Option<usize>,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<FindBarEvent> for FindBar {}

impl FindBar {
    pub fn new(editor: Entity<EditorView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| TextField::new("Find", cx));
        let replacement = cx.new(|cx| TextField::new("Replace with", cx));
        let subscriptions = [
            cx.subscribe_in(&query, window, |bar, _, event, window, cx| match event {
                FieldEvent::Changed => {
                    bar.replaced = None;
                    bar.search(cx);
                }
                FieldEvent::Submit | FieldEvent::Down => bar.step(true, cx),
                FieldEvent::Up => bar.step(false, cx),
                FieldEvent::Cancel => cx.emit(FindBarEvent::Close),
                FieldEvent::Next if bar.show_replace => {
                    bar.replacement.focus_handle(cx).focus(window, cx)
                }
                FieldEvent::Next => {}
            }),
            cx.subscribe_in(
                &replacement,
                window,
                |bar, _, event, window, cx| match event {
                    FieldEvent::Submit => bar.replace_current(cx),
                    FieldEvent::Cancel => cx.emit(FindBarEvent::Close),
                    FieldEvent::Next => bar.query.focus_handle(cx).focus(window, cx),
                    _ => {}
                },
            ),
            // The counter follows edits made in the writing meanwhile.
            cx.observe(&editor, |_, _, cx| cx.notify()),
        ];
        Self {
            editor,
            query,
            replacement,
            show_replace: false,
            options: SearchOptions::default(),
            error: None,
            replaced: None,
            _subscriptions: subscriptions,
        }
    }

    /// Opened again, or opened: takes the selected text as the query when
    /// there is some, searches, and puts the caret in the query.
    pub fn open(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.show_replace |= replace;
        let selected = self.editor.read(cx).selected_query();
        let query = match selected {
            Some(text) if self.options.regex => regex::escape(&text),
            Some(text) => text,
            None => self.query.read(cx).text().to_string(),
        };
        // `set_text` selects it all, so typing starts a new query.
        self.query
            .update(cx, |field, cx| field.set_text(&query, cx));
        self.replaced = None;
        self.search(cx);
        self.query.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Runs the query against the writing, or clears the highlights when it
    /// is empty or not a pattern.
    fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).text();
        let regex = if query.is_empty() {
            self.error = None;
            None
        } else {
            match build_regex(query, &self.options) {
                Ok(regex) => {
                    self.error = None;
                    Some(regex)
                }
                Err(error) => {
                    self.error = Some(error);
                    None
                }
            }
        };
        let expand = self.options.regex;
        self.editor
            .update(cx, |editor, cx| editor.search(regex, expand, cx));
        cx.notify();
    }

    pub fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.find_step(forward, cx));
    }

    fn replace_current(&mut self, cx: &mut Context<Self>) {
        let with = self.replacement.read(cx).text().to_string();
        self.editor
            .update(cx, |editor, cx| editor.replace_current(&with, cx));
    }

    fn replace_all(&mut self, cx: &mut Context<Self>) {
        let with = self.replacement.read(cx).text().to_string();
        let count = self
            .editor
            .update(cx, |editor, cx| editor.replace_all(&with, cx));
        self.replaced = (count > 0).then_some(count);
        cx.notify();
    }

    fn step_history(&mut self, redo: bool, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.step_history(redo, cx));
        // "Replaced 4 · ⌘Z undoes" no longer holds.
        self.replaced = None;
        cx.notify();
    }

    fn toggle(&mut self, option: fn(&mut SearchOptions) -> &mut bool, cx: &mut Context<Self>) {
        let on = option(&mut self.options);
        *on = !*on;
        self.search(cx);
    }

    /// "3 of 12", or why there is no count.
    fn counter(&self, cx: &App) -> (String, bool) {
        if let Some(count) = self.replaced {
            let undo = shortcut("Z");
            return (format!("Replaced {count} · {undo} undoes"), false);
        }
        if self.query.read(cx).text().is_empty() {
            return (String::new(), false);
        }
        if self.error.is_some() {
            return ("Not a pattern".into(), true);
        }
        match self.editor.read(cx).find_count() {
            Some(count) if count.total > 0 => {
                let more = if count.capped { "+" } else { "" };
                match count.current {
                    Some(at) => (format!("{} of {}{more}", at + 1, count.total), false),
                    None => (format!("{}{more}", count.total), false),
                }
            }
            _ => ("No results".into(), false),
        }
    }
}

impl Focusable for FindBar {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

/// A field in the bar: the text field in a filled box, with room on the
/// right for what goes there.
fn field_box(theme: &Theme, field: &Entity<TextField>, error: bool) -> gpui::Div {
    let c = theme.colors();
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .w(px(240.))
        .h(px(28.))
        .px(px(8.))
        .rounded(px(6.))
        .bg(c.fill)
        .when(error, |b| b.border_1().border_color(c.destructive))
        .child(div().flex_1().min_w_0().child(field.clone()))
}

/// A small square button: an option that stays pressed, or an arrow.
fn square(
    theme: &Theme,
    id: &'static str,
    tip: String,
    pressed: bool,
    enabled: bool,
    content: impl IntoElement,
) -> gpui::Stateful<gpui::Div> {
    let c = theme.colors();
    let tip = SharedString::from(tip);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(px(6.))
        .text_size(px(12.))
        .font_family(theme::MONO)
        .text_color(if pressed {
            c.foreground
        } else {
            c.muted_foreground
        })
        .when(pressed, |b| b.bg(c.selection))
        .when(enabled, |b| {
            b.hover(|b| b.bg(c.fill).text_color(c.foreground))
        })
        .when(!enabled, |b| b.opacity(0.4))
        .child(content)
        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
}

/// A labelled push button, for Replace and All.
fn push(
    theme: &Theme,
    id: &'static str,
    label: &'static str,
    tip: String,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    let c = theme.colors();
    let tip = SharedString::from(tip);
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(26.))
        .px(px(10.))
        .rounded(px(6.))
        .bg(c.fill)
        .text_size(px(12.))
        .text_color(c.foreground)
        .when(enabled, |b| b.hover(|b| b.opacity(0.85)))
        .when(!enabled, |b| b.opacity(0.4))
        .child(label)
        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
}

impl Render for FindBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let (counter, bad) = self.counter(cx);
        let total = self
            .editor
            .read(cx)
            .find_count()
            .map_or(0, |count| count.total);
        let has_matches = total > 0 && self.error.is_none();
        let muted: Hsla = c.muted_foreground.into();
        let arrow = |name| icon(name, 14., 1.5).text_color(muted);
        let alt = if cfg!(target_os = "macos") {
            "⌥"
        } else {
            "Alt+"
        };

        let find_row = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                square(
                    &theme,
                    "find-expand",
                    if self.show_replace {
                        "Hide replace".into()
                    } else {
                        "Replace".into()
                    },
                    false,
                    true,
                    arrow(if self.show_replace {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    }),
                )
                .on_click(cx.listener(|bar, _, window, cx| {
                    bar.show_replace = !bar.show_replace;
                    let field = if bar.show_replace {
                        &bar.replacement
                    } else {
                        &bar.query
                    };
                    field.focus_handle(cx).focus(window, cx);
                    cx.notify();
                })),
            )
            .child(
                field_box(&theme, &self.query, self.error.is_some()).child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(if bad {
                            c.destructive
                        } else {
                            c.muted_foreground
                        })
                        .child(counter),
                ),
            )
            .child(div().w(px(4.)))
            .child(
                square(
                    &theme,
                    "find-case",
                    format!("Match case ({alt}C)"),
                    self.options.case_sensitive,
                    true,
                    "Aa",
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.toggle(|o| &mut o.case_sensitive, cx))),
            )
            .child(
                square(
                    &theme,
                    "find-word",
                    format!("Whole word ({alt}W)"),
                    self.options.whole_word,
                    true,
                    "ab",
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.toggle(|o| &mut o.whole_word, cx))),
            )
            .child(
                square(
                    &theme,
                    "find-regex",
                    format!("Regular expression ({alt}R)"),
                    self.options.regex,
                    true,
                    ".*",
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.toggle(|o| &mut o.regex, cx))),
            )
            .child(div().w(px(4.)))
            .child(
                square(
                    &theme,
                    "find-previous",
                    format!("Previous ({})", shortcut("⇧G")),
                    false,
                    has_matches,
                    arrow(IconName::ArrowUp),
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.step(false, cx))),
            )
            .child(
                square(
                    &theme,
                    "find-next",
                    format!("Next ({})", shortcut("G")),
                    false,
                    has_matches,
                    arrow(IconName::ArrowDown),
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.step(true, cx))),
            )
            .child(
                square(
                    &theme,
                    "find-close",
                    "Close (Esc)".into(),
                    false,
                    true,
                    arrow(IconName::X),
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(FindBarEvent::Close))),
            );

        let replace_row = self.show_replace.then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .pl(px(26.))
                .child(field_box(&theme, &self.replacement, false))
                .child(
                    push(
                        &theme,
                        "replace-one",
                        "Replace",
                        "Replace this match (↵)".into(),
                        has_matches,
                    )
                    .on_click(cx.listener(|bar, _, _, cx| bar.replace_current(cx))),
                )
                .child(
                    push(
                        &theme,
                        "replace-all",
                        "All",
                        format!("Replace every match ({})", shortcut("↵")),
                        has_matches,
                    )
                    .on_click(cx.listener(|bar, _, _, cx| bar.replace_all(cx))),
                )
        });

        div()
            .id("find-bar")
            .key_context("FindBar")
            .occlude()
            .on_action(cx.listener(|bar, _: &FindPrevious, _, cx| bar.step(false, cx)))
            .on_action(cx.listener(|bar, _: &ReplaceAll, _, cx| bar.replace_all(cx)))
            .on_action(cx.listener(|bar, _: &editor::Undo, _, cx| bar.step_history(false, cx)))
            .on_action(cx.listener(|bar, _: &editor::Redo, _, cx| bar.step_history(true, cx)))
            .on_action(
                cx.listener(|bar, _: &ToggleCase, _, cx| bar.toggle(|o| &mut o.case_sensitive, cx)),
            )
            .on_action(
                cx.listener(|bar, _: &ToggleWholeWord, _, cx| {
                    bar.toggle(|o| &mut o.whole_word, cx)
                }),
            )
            .on_action(cx.listener(|bar, _: &ToggleRegex, _, cx| bar.toggle(|o| &mut o.regex, cx)))
            .glass(&theme)
            .bg(c.glass_solid)
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(6.))
            .rounded(px(10.))
            .text_size(px(13.))
            .text_color(c.foreground)
            .child(find_row)
            .children(replace_row)
    }
}
