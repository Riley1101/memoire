//! How the page about the whole book is drawn: its lines and suggestions, the
//! choice of piece above them, and the box that explains where guesses and
//! drafts come from. What it holds and does is in `book.rs`.

use gpui::{
    AnyElement, Context, Entity, Focusable, FontWeight, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Window, div, px,
};
use memoire_core::codex::{Book, BookField, BookGuess};

use super::{BookPage, Suggested};
use crate::codex::CodexScreen;
use crate::icons::{IconName, icon};
use crate::theme::{self, Theme};
use crate::trash::plural;
use crate::ui::field::TextField;
use crate::ui::{ButtonKind, Chrome, button, tb_btn};

fn hint(field: BookField) -> &'static str {
    match field {
        BookField::OnPurpose => {
            "Choices the companion shouldn't question or correct. One on each line."
        }
        _ => "What every reader needs to know. People and places go in the codex.",
    }
}

impl CodexScreen {
    pub(in crate::codex) fn book_bar(
        page: &BookPage,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let l = theme.layout();
        let save = (page.typed(cx) != page.saved).then(|| {
            button("save-book", None, "Save", ButtonKind::Primary, true, theme).on_click(
                cx.listener(|screen, _, _, cx| {
                    screen.save(cx);
                }),
            )
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(l.toolbar_height))
            .pl(px(l.toolbar_pad_left))
            .pr(px(l.toolbar_pad_right))
            .child(
                tb_btn("book-back", IconName::ArrowLeft, "Back to Overview")
                    .on_click(cx.listener(|screen, _, _, cx| screen.close_entry(cx))),
            )
            .child(div().flex_1())
            .children(save)
            .into_any_element()
    }

    pub(in crate::codex) fn book_page(
        &self,
        page: &BookPage,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let suggested = self.suggested(page, cx);
        let outdated = self.outdated(page, cx);
        let book = page.typed(cx);
        let rows: Vec<AnyElement> = page
            .fields
            .iter()
            .map(|(field, text)| {
                let suggestion = suggested
                    .iter()
                    .find(|s| s.field == *field)
                    .filter(|_| !text.focus_handle(cx).is_focused(window));
                let value = match suggestion {
                    Some(suggestion) => Self::suggestion(suggestion, text, theme, cx),
                    None => div()
                        .font_family(theme::SERIF)
                        .text_size(px(15.))
                        .line_height(px(23.))
                        .text_color(c.reading_foreground)
                        .child(text.clone())
                        .into_any_element(),
                };
                let changed = outdated
                    .iter()
                    .find(|guess| guess.field == *field)
                    .map(|guess| Self::changed(guess, theme, cx));
                if field.is_section() {
                    Self::book_section(*field, value, &book, theme)
                } else {
                    div()
                        .flex()
                        .items_start()
                        .gap(px(16.))
                        .py(px(8.))
                        .border_b_1()
                        .border_color(c.border)
                        .child(
                            div()
                                .w(px(120.))
                                .flex_none()
                                .pt(px(3.))
                                .text_size(px(12.))
                                .text_color(c.muted_foreground)
                                .child(field.label()),
                        )
                        .child(div().flex_1().min_w_0().child(value).children(changed))
                        .into_any_element()
                }
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .max_w(px(640.))
            .pt(px(12.))
            .child(
                div()
                    .font_family(theme::SERIF)
                    .text_size(px(30.))
                    .line_height(px(38.))
                    .text_color(c.reading_foreground)
                    .child(match &page.scope.piece {
                        Some(piece) => format!("About {piece}"),
                        None => "About this book".to_string(),
                    }),
            )
            .child(
                div()
                    .pt(px(4.))
                    .pb(px(18.))
                    .text_color(c.muted_foreground)
                    .child(match &page.scope.piece {
                        Some(piece) => format!(
                            "The companion reads this for {piece}, instead of the page for all \
                             of {}. Everything here is optional.",
                            page.scope.binder
                        ),
                        None => "The companion reads this before every question. Everything here \
                                 is optional."
                            .to_string(),
                    }),
            )
            .children(Self::book_scopes(page, theme, cx))
            .children(self.book_help(page, &suggested, theme, cx))
            .children(rows)
            .into_any_element()
    }

    fn changed(guess: &BookGuess, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (take, leave) = (guess.clone(), guess.clone());
        let field = guess.field as usize;
        div()
            .debug_selector(|| "book-changed".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .pt(px(4.))
            .child(
                div()
                    .meta(theme)
                    .text_color(theme.colors().warning)
                    .child(format!(
                        "Your chapters now look like: {}. {}.",
                        guess.value, guess.reason
                    )),
            )
            .child(
                button(
                    ("book-change", field),
                    None,
                    "Change it",
                    ButtonKind::Secondary,
                    true,
                    theme,
                )
                .on_click(
                    cx.listener(move |screen, _, _, cx| screen.settle_outdated(&take, true, cx)),
                ),
            )
            .child(
                button(
                    ("book-leave", field),
                    None,
                    "Keep mine",
                    ButtonKind::Ghost,
                    true,
                    theme,
                )
                .on_click(
                    cx.listener(move |screen, _, _, cx| screen.settle_outdated(&leave, false, cx)),
                ),
            )
            .into_any_element()
    }

    fn book_scopes(page: &BookPage, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        if page.choices.len() < 2 && page.others.is_empty() {
            return None;
        }
        let more = (!page.others.is_empty()).then(|| {
            button(
                "book-others",
                None,
                "Other pieces…",
                ButtonKind::Ghost,
                true,
                theme,
            )
            .rounded_full()
            .on_click(cx.listener(|screen, _, _, cx| {
                if let Some(page) = &mut screen.book {
                    page.choices.append(&mut page.others);
                }
                cx.notify();
            }))
        });
        let choices = page.choices.iter().enumerate().map(|(i, scope)| {
            let on = *scope == page.scope;
            let label = match &scope.piece {
                Some(piece) => piece.clone(),
                None => format!("All of {}", scope.binder),
            };
            let kind = if on {
                ButtonKind::Primary
            } else {
                ButtonKind::Secondary
            };
            let scope = scope.clone();
            button(("book-scope", i), None, label, kind, true, theme)
                .rounded_full()
                .on_click(cx.listener(move |screen, _, window, cx| {
                    screen.open_book(scope.clone(), window, cx);
                }))
        });
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .pb(px(16.))
                .children(choices)
                .children(more)
                .into_any_element(),
        )
    }

    fn book_section(field: BookField, value: AnyElement, book: &Book, theme: &Theme) -> AnyElement {
        let c = theme.colors();
        let filled = !book.get(field).is_empty();
        let warning = filled.then(|| book.stops_at(field)).flatten().map(|end| {
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .p(px(10.))
                .rounded(px(10.))
                .bg(c.fill)
                .child(
                    icon(IconName::CircleAlert, 14., 1.8)
                        .flex_none()
                        .mt(px(2.))
                        .text_color(c.warning),
                )
                .child(div().flex_1().min_w_0().child(format!(
                    "Too long. The companion stops reading at “…{end}”. Put what matters most \
                         first, or move people and places to the codex."
                )))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .pt(px(24.))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.muted_foreground)
                    .child(field.label()),
            )
            .child(div().meta(theme).child(hint(field)))
            .children(warning)
            .child(value)
            .into_any_element()
    }

    fn suggestion(
        suggestion: &Suggested,
        text: &Entity<TextField>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let field = suggestion.field;
        let text = text.clone();
        let mark = if field.is_section() { "" } else { "?" };
        div()
            .flex()
            .items_start()
            .gap(px(6.))
            .child(
                div()
                    .id(("book-suggestion", field as usize))
                    .flex_1()
                    .min_w_0()
                    .cursor_text()
                    .child(
                        div()
                            .font_family(theme::SERIF)
                            .text_size(px(15.))
                            .line_height(px(23.))
                            .text_color(c.primary)
                            .child(format!("{}{mark}", suggestion.value)),
                    )
                    .child(div().meta(theme).child(suggestion.reason.clone()))
                    .on_click(cx.listener(move |_, _, window, cx| {
                        text.focus_handle(cx).focus(window, cx);
                        cx.notify();
                    })),
            )
            .child(
                button(
                    ("book-keep", field as usize),
                    Some(IconName::Check),
                    "Keep",
                    ButtonKind::Secondary,
                    true,
                    theme,
                )
                .on_click(
                    cx.listener(move |screen, _, _, cx| screen.settle_book(&[field], true, cx)),
                ),
            )
            .child(
                button(
                    ("book-dismiss", field as usize),
                    None,
                    if suggestion.drafted {
                        "Discard"
                    } else {
                        "Dismiss"
                    },
                    ButtonKind::Ghost,
                    true,
                    theme,
                )
                .on_click(
                    cx.listener(move |screen, _, _, cx| screen.settle_book(&[field], false, cx)),
                ),
            )
            .into_any_element()
    }

    fn book_help(
        &self,
        page: &BookPage,
        suggested: &[Suggested],
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let c = theme.colors();
        let line = |text: String| div().flex_1().min_w_0().child(text);
        let row = || div().flex().items_center().gap(px(8.));
        let drafted: Vec<BookField> = suggested
            .iter()
            .filter(|s| s.drafted)
            .map(|s| s.field)
            .collect();
        let chapters = self
            .study
            .guesses
            .get(&page.scope)
            .map_or(0, |guessed| guessed.chapters);

        let mut lines: Vec<AnyElement> = Vec::new();
        if page.drafting.is_some() {
            lines.push(
                row()
                    .child(icon(IconName::Sparkles, 14., 1.6).text_color(c.muted_foreground))
                    .child(line("Reading your chapters…".into()).text_color(c.muted_foreground))
                    .child(
                        button(
                            "book-stop",
                            None,
                            "Stop",
                            ButtonKind::Secondary,
                            true,
                            theme,
                        )
                        .on_click(cx.listener(|screen, _, _, cx| {
                            if let Some(page) = &mut screen.book {
                                page.drafting = None;
                            }
                            cx.notify();
                        })),
                    )
                    .into_any_element(),
            );
        } else if !drafted.is_empty() {
            let n = drafted.len();
            let all = drafted.clone();
            lines.push(
                row()
                    .child(icon(IconName::Sparkles, 14., 1.6).text_color(c.primary))
                    .child(
                        line(format!("Drafted by AI: {}", plural(n, "suggestion")))
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(
                        button(
                            "book-discard-all",
                            None,
                            "Discard all",
                            ButtonKind::Ghost,
                            true,
                            theme,
                        )
                        .on_click(cx.listener(move |screen, _, _, cx| {
                            screen.settle_book(&drafted, false, cx);
                        })),
                    )
                    .child(
                        button(
                            "book-keep-drafted",
                            None,
                            format!("Keep all {n}"),
                            ButtonKind::Primary,
                            true,
                            theme,
                        )
                        .on_click(
                            cx.listener(move |screen, _, _, cx| screen.settle_book(&all, true, cx)),
                        ),
                    )
                    .into_any_element(),
            );
            lines.push(
                div()
                    .meta(theme)
                    .child("Nothing is saved until you keep it. Click a line to write your own.")
                    .into_any_element(),
            );
        } else {
            if !suggested.is_empty() {
                let n = suggested.len();
                let guessed: Vec<BookField> = suggested.iter().map(|s| s.field).collect();
                let count = if n == 1 {
                    "1 guess".to_string()
                } else {
                    format!("{n} guesses")
                };
                lines.push(
                    row()
                        .child(line(format!(
                            "{count} from your {}. Counted on this computer, nothing was sent.",
                            plural(chapters, "chapter")
                        )))
                        .child(
                            button(
                                "book-keep-guesses",
                                None,
                                if n == 1 {
                                    "Keep it".to_string()
                                } else {
                                    format!("Keep all {n}")
                                },
                                ButtonKind::Secondary,
                                true,
                                theme,
                            )
                            .on_click(cx.listener(
                                move |screen, _, _, cx| screen.settle_book(&guessed, true, cx),
                            )),
                        )
                        .into_any_element(),
                );
            }
            if chapters > 0 && !page.empty(cx).is_empty() {
                lines.push(if crate::ai::available(cx) {
                    row()
                        .child(
                            line(format!(
                                "AI can draft what's empty. It reads the start of your \
                                     chapters, which are sent to {}.",
                                crate::ai::goes_to(cx)
                            ))
                            .text_color(c.muted_foreground),
                        )
                        .child(
                            button(
                                "book-draft",
                                Some(IconName::Sparkles),
                                "Draft what's empty",
                                ButtonKind::Secondary,
                                true,
                                theme,
                            )
                            .on_click(cx.listener(|screen, _, _, cx| screen.draft_book(cx))),
                        )
                        .into_any_element()
                } else {
                    row()
                        .child(
                            button(
                                "book-turn-on",
                                Some(IconName::Sparkles),
                                "Turn on AI to draft what's empty",
                                ButtonKind::Ghost,
                                true,
                                theme,
                            )
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(crate::shell::OpenAiSettings), cx);
                            }),
                        )
                        .into_any_element()
                });
            }
        }
        (!lines.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(14.))
                .mb(px(8.))
                .rounded(px(12.))
                .bg(c.fill)
                .children(lines)
                .into_any_element()
        })
    }
}
