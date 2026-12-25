//! Find and replace in the open writing: a small bar
//! at the paper's top right. It holds only the query and the options; the
//! matches, their highlights and the replacing are the editor's.

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, ParentElement, Render,
    SharedString, Styled, Subscription, Window, actions, div, prelude::*, px,
};
use memoire_core::search::{SearchOptions, build_regex};

use crate::editor::{self, EditorView};
use crate::icons::IconName;
use crate::theme::{self, Theme};
use crate::ui::field::{FieldEvent, TextField};
use crate::ui::{ButtonKind, Chrome, Tooltip, tb_btn, tb_text};

actions!(
    find,
    [
        OpenFind,
        OpenReplace,
        FindNext,
        FindPrevious,
        ReplaceAll,
        ToggleCase,
        ToggleWholeWord,
        ToggleRegex,
    ]
);

pub enum FindBarEvent {
    Close,
}

pub struct FindBar {
    editor: Entity<EditorView>,
    query: Entity<TextField>,
    replacement: Entity<TextField>,
    show_replace: bool,
    options: SearchOptions,
    invalid: bool,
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
                    bar.replacement.focus_handle(cx).focus(window, cx);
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
            cx.observe(&editor, |_, _, cx| cx.notify()),
        ];
        Self {
            editor,
            query,
            replacement,
            show_replace: false,
            options: SearchOptions::default(),
            invalid: false,
            replaced: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn open(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.show_replace |= replace;
        let selected = self.editor.read(cx).selected_query();
        let query = match selected {
            Some(text) if self.options.regex => regex::escape(&text),
            Some(text) => text,
            None => self.query.read(cx).text().to_string(),
        };
        self.query
            .update(cx, |field, cx| field.set_text(&query, cx));
        self.replaced = None;
        self.search(cx);
        self.query.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).text();
        let regex = if query.is_empty() {
            self.invalid = false;
            None
        } else {
            match build_regex(query, &self.options) {
                Ok(regex) => {
                    self.invalid = false;
                    Some(regex)
                }
                Err(_) => {
                    self.invalid = true;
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
        self.replaced = None;
        cx.notify();
    }

    fn toggle(&mut self, option: fn(&mut SearchOptions) -> &mut bool, cx: &mut Context<Self>) {
        let on = option(&mut self.options);
        *on = !*on;
        self.search(cx);
    }

    fn counter(&self, cx: &App) -> (String, bool) {
        if let Some(count) = self.replaced {
            let undo = crate::keymap::hint(&editor::Undo, cx).unwrap_or_default();
            return (format!("Replaced {count} · {undo} undoes"), false);
        }
        if self.query.read(cx).text().is_empty() {
            return (String::new(), false);
        }
        if self.invalid {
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

fn field_box(theme: &Theme, field: &Entity<TextField>, error: bool) -> gpui::Div {
    crate::ui::field_well(field, theme)
        .gap(px(6.))
        .w(px(240.))
        .when(error, |b| {
            b.border_1().border_color(theme.colors().destructive)
        })
}

fn push(
    theme: &Theme,
    id: &'static str,
    label: &'static str,
    tip: String,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    let tip = SharedString::from(tip);
    crate::ui::button(id, None, label, ButtonKind::Secondary, enabled, theme)
        .h(px(26.))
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
        let has_matches = total > 0 && !self.invalid;
        let alt = if crate::keymap::is_mac() {
            "⌥"
        } else {
            "Alt+"
        };

        let find_row = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                tb_btn(
                    "find-expand",
                    if self.show_replace {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    if self.show_replace {
                        "Hide replace"
                    } else {
                        "Replace"
                    },
                )
                .small()
                .quiet()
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
                field_box(&theme, &self.query, self.invalid).child(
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
                tb_text("find-case", "Aa", format!("Match case ({alt}C)"))
                    .small()
                    .pressed(self.options.case_sensitive)
                    .on_click(
                        cx.listener(|bar, _, _, cx| bar.toggle(|o| &mut o.case_sensitive, cx)),
                    ),
            )
            .child(
                tb_text("find-word", "ab", format!("Whole word ({alt}W)"))
                    .small()
                    .pressed(self.options.whole_word)
                    .on_click(cx.listener(|bar, _, _, cx| bar.toggle(|o| &mut o.whole_word, cx))),
            )
            .child(
                tb_text("find-regex", ".*", format!("Regular expression ({alt}R)"))
                    .small()
                    .pressed(self.options.regex)
                    .on_click(cx.listener(|bar, _, _, cx| bar.toggle(|o| &mut o.regex, cx))),
            )
            .child(div().w(px(4.)))
            .child(
                tb_btn(
                    "find-previous",
                    IconName::ArrowUp,
                    crate::keymap::with_hint("Previous", &FindPrevious, cx),
                )
                .small()
                .enabled(has_matches)
                .on_click(cx.listener(|bar, _, _, cx| bar.step(false, cx))),
            )
            .child(
                tb_btn(
                    "find-next",
                    IconName::ArrowDown,
                    crate::keymap::with_hint("Next", &FindNext, cx),
                )
                .small()
                .enabled(has_matches)
                .on_click(cx.listener(|bar, _, _, cx| bar.step(true, cx))),
            )
            .child(
                tb_btn("find-close", IconName::X, "Close (Esc)")
                    .small()
                    .quiet()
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
                        crate::keymap::with_hint("Replace every match", &ReplaceAll, cx),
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
            .on_action(cx.listener(|bar, _: &ToggleWholeWord, _, cx| {
                bar.toggle(|o| &mut o.whole_word, cx);
            }))
            .on_action(cx.listener(|bar, _: &ToggleRegex, _, cx| bar.toggle(|o| &mut o.regex, cx)))
            .glass(&theme)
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
