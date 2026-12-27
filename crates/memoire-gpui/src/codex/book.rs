//! The page about the whole book: a few short lines, what is done on purpose
//! and the facts every reader needs, all of which the companion is told before
//! each message. The file is `memoire_core`'s (`codex/book.rs`).
//!
//! The page is about the whole binder or about one piece in it, for binders
//! whose pieces have nothing to do with each other. A row of choices under the
//! title goes from one to the other; it offers the piece the codex was opened
//! from, and any other that already has a page.
//!
//! An empty line shows a suggestion when there is one, with where it came
//! from: a guess counted from the chapters, or, once asked for, a draft by AI,
//! which is shown over the guess. Clicking a suggestion lets the writer type
//! instead. Only what they keep or type goes in the file. A dismissed guess is
//! remembered with the app's own state and stays away until the chapters
//! suggest something else.

use gpui::{
    AnyElement, App, Context, Entity, Focusable, FontWeight, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Subscription, Task, Window, div, point,
    prelude::*, px,
};
use memoire_core::codex::{self, Book, BookField, BookGuess, BookScope};

use super::{CodexScreen, read_all};
use crate::icons::{IconName, icon};
use crate::store::{Store, key};
use crate::theme::{self, Theme};
use crate::toast;
use crate::trash::plural;
use crate::ui::field::TextField;
use crate::ui::{ButtonKind, Chrome, button, tb_btn};

const DRAFT_BUDGET: usize = 24_000;

pub(super) struct BookPage {
    scope: BookScope,
    choices: Vec<BookScope>,
    others: Vec<BookScope>,
    saved: Book,
    fields: Vec<(BookField, Entity<TextField>)>,
    drafting: Option<Task<()>>,
    drafted: Vec<(BookField, String)>,
    _subscriptions: Vec<Subscription>,
}

struct Suggested {
    field: BookField,
    value: String,
    reason: String,
    drafted: bool,
}

fn placeholder(field: BookField) -> &'static str {
    match field {
        BookField::Genre => "Literary mystery, memoir, fantasy…",
        BookField::PointOfView => "Third person, close on one character",
        BookField::Tense => "Past",
        BookField::Spelling => "British",
        BookField::Dialogue => "Double quotation marks",
        BookField::OnPurpose => "Fragments are fine. The dialect stays.",
        BookField::Facts => "Where and when it's set, what the narrator hides.",
    }
}

fn hint(field: BookField) -> &'static str {
    match field {
        BookField::OnPurpose => {
            "Choices the companion shouldn't question or correct. One on each line."
        }
        _ => "What every reader needs to know. People and places go in the codex.",
    }
}

impl BookPage {
    fn typed(&self, cx: &App) -> Book {
        let mut book = Book::default();
        for (field, text) in &self.fields {
            book.set(*field, text.read(cx).text());
        }
        book
    }

    fn empty(&self, cx: &App) -> Vec<BookField> {
        self.fields
            .iter()
            .filter(|(_, text)| text.read(cx).text().trim().is_empty())
            .map(|(field, _)| *field)
            .collect()
    }
}

fn dismissed_key(scope: &BookScope) -> String {
    match &scope.piece {
        Some(piece) => format!("{}/{piece}", scope.binder),
        None => scope.binder.clone(),
    }
}

fn dismissed(scope: &BookScope, cx: &App) -> Vec<String> {
    cx.global::<Store>()
        .object(key::BOOK_DISMISSED)
        .remove(&dismissed_key(scope))
        .and_then(|list| serde_json::from_value(list).ok())
        .unwrap_or_default()
}

#[cfg(feature = "desktop")]
pub fn book_moved(from: &str, to: &str, cx: &mut App) {
    let bare = |name: &str| name.strip_suffix(".md").unwrap_or(name).to_string();
    let (from, to) = (bare(from), bare(to));
    cx.update_global::<Store, _>(|store, _| {
        let old = store.object(key::BOOK_DISMISSED);
        let moved: serde_json::Map<_, _> = old
            .iter()
            .map(|(scope, list)| {
                let rest = scope
                    .strip_prefix(&from)
                    .filter(|rest| rest.is_empty() || rest.starts_with('/'));
                let scope = rest.map_or_else(|| scope.clone(), |rest| format!("{to}{rest}"));
                (scope, list.clone())
            })
            .collect();
        if moved != old {
            store.set(
                key::BOOK_DISMISSED,
                serde_json::Value::Object(moved).to_string(),
            );
        }
    });
}

fn dismissal(field: BookField, value: &str) -> String {
    format!("{}: {value}", field.label())
}

fn dismiss(scope: &BookScope, field: BookField, value: &str, cx: &mut App) {
    let mut list = dismissed(scope, cx);
    list.push(dismissal(field, value));
    cx.update_global::<Store, _>(|store, _| {
        store.set_in(key::BOOK_DISMISSED, &dismissed_key(scope), list.into());
    });
}

impl CodexScreen {
    pub(super) fn open_own_book(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(binder) = self.binder.clone().filter(|_| self.book.is_none()) else {
            return;
        };
        let scope = self
            .writing
            .as_deref()
            .and_then(|writing| BookScope::for_writing(&self.content_dir, writing))
            .filter(|scope| scope.binder == binder)
            .unwrap_or_else(|| BookScope::whole(&binder));
        self.open_book(scope, window, cx);
    }

    fn other_pieces(&self, choices: &[BookScope]) -> Vec<BookScope> {
        let mut pieces: Vec<BookScope> = Vec::new();
        for (name, _) in self.chapters() {
            if let Some(piece) = BookScope::piece_of(&name)
                && !pieces.contains(&piece)
            {
                pieces.push(piece);
            }
        }
        if pieces.len() < 2 {
            return Vec::new();
        }
        pieces.retain(|piece| !choices.contains(piece));
        pieces
    }

    fn book_choices(&self, scope: &BookScope) -> Vec<BookScope> {
        let own = self.writing.as_deref().and_then(BookScope::piece_of);
        let mut choices = vec![BookScope::whole(&scope.binder)];
        let pieces = own
            .into_iter()
            .chain(BookScope::written(&self.content_dir, &scope.binder))
            .chain([scope.clone()]);
        for piece in pieces {
            if piece.binder == scope.binder && !choices.contains(&piece) {
                choices.push(piece);
            }
        }
        let alone = self
            .chapters()
            .iter()
            .filter_map(|(name, _)| BookScope::piece_of(name))
            .all(|piece| choices.get(1) == Some(&piece));
        if alone && choices.len() == 2 && scope.piece.is_none() {
            choices.truncate(1);
        }
        choices
    }

    pub(super) fn open_book(
        &mut self,
        scope: BookScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.binder.as_deref() != Some(scope.binder.as_str())
            || self.book.as_ref().is_some_and(|page| page.scope == scope)
            || !self.save(cx)
        {
            return;
        }
        let choices = self.book_choices(&scope);
        let others = self.other_pieces(&choices);
        let saved = match Book::load(&self.content_dir, &scope) {
            Ok(book) => book,
            Err(error) => {
                toast::error("Couldn't open the page about this book", error, cx);
                return;
            }
        };
        let mut subscriptions = Vec::new();
        let fields = BookField::ALL
            .into_iter()
            .map(|field| {
                let rows = if field.is_section() { 3 } else { 1 };
                let (text, subscription) =
                    Self::sheet_field(placeholder(field), saved.get(field), Some(rows), window, cx);
                subscriptions.push(subscription);
                (field, text)
            })
            .collect();
        self.sheet = None;
        self.mentions = None;
        self.drafting = None;
        self.menu = None;
        self.book = Some(BookPage {
            scope,
            choices,
            others,
            saved,
            fields,
            drafting: None,
            drafted: Vec::new(),
            _subscriptions: subscriptions,
        });
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn save_book(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(page) = &mut self.book else {
            return true;
        };
        let book = page.typed(cx);
        if book == page.saved {
            return true;
        }
        match book.save(&self.content_dir, &page.scope) {
            Ok(()) => {
                page.saved = book;
                cx.notify();
                true
            }
            Err(error) => {
                toast::error("Couldn't save the page about this book", error, cx);
                false
            }
        }
    }

    fn suggested(&self, page: &BookPage, cx: &App) -> Vec<Suggested> {
        let dismissed = dismissed(&page.scope, cx);
        let guessed = self.study.guesses.get(&page.scope);
        page.empty(cx)
            .into_iter()
            .filter_map(|field| {
                if let Some((_, value)) = page.drafted.iter().find(|(f, _)| *f == field) {
                    return Some(Suggested {
                        field,
                        value: value.clone(),
                        reason: "Drafted from your chapters".into(),
                        drafted: true,
                    });
                }
                let guess = guessed?.guesses.iter().find(|g| g.field == field)?;
                (!dismissed.contains(&dismissal(field, &guess.value))).then(|| Suggested {
                    field,
                    value: guess.value.clone(),
                    reason: guess.reason.clone(),
                    drafted: false,
                })
            })
            .collect()
    }

    fn outdated(&self, page: &BookPage, cx: &App) -> Vec<BookGuess> {
        let dismissed = dismissed(&page.scope, cx);
        let Some(guessed) = self.study.guesses.get(&page.scope) else {
            return Vec::new();
        };
        let book = page.typed(cx);
        let guesses = guessed.guesses.iter();
        guesses
            .filter(|guess| guess.contradicts(book.get(guess.field)))
            .filter(|guess| !dismissed.contains(&dismissal(guess.field, &guess.value)))
            .cloned()
            .collect()
    }

    fn settle_outdated(&mut self, guess: &BookGuess, change: bool, cx: &mut Context<Self>) {
        let Some(page) = &self.book else { return };
        if change {
            if let Some((_, text)) = page.fields.iter().find(|(f, _)| *f == guess.field) {
                text.update(cx, |text, cx| text.set_text(&guess.value, cx));
            }
        } else {
            dismiss(&page.scope, guess.field, &guess.value, cx);
        }
        cx.notify();
    }

    fn settle_book(&mut self, fields: &[BookField], keep: bool, cx: &mut Context<Self>) {
        let Some(page) = &self.book else { return };
        let suggested: Vec<Suggested> = self
            .suggested(page, cx)
            .into_iter()
            .filter(|s| fields.contains(&s.field))
            .collect();
        let scope = page.scope.clone();
        for suggestion in suggested {
            let Some(page) = &mut self.book else { return };
            page.drafted.retain(|(field, _)| *field != suggestion.field);
            if keep {
                if let Some((_, text)) = page.fields.iter().find(|(f, _)| *f == suggestion.field) {
                    text.update(cx, |text, cx| text.set_text(&suggestion.value, cx));
                }
            } else if !suggestion.drafted {
                dismiss(&scope, suggestion.field, &suggestion.value, cx);
            }
        }
        cx.notify();
    }

    fn draft_book(&mut self, cx: &mut Context<Self>) {
        let mut chapters = self.chapters();
        let Some(page) = &mut self.book else { return };
        chapters.retain(|(name, _)| page.scope.covers(name));
        let (book, asked) = (page.typed(cx), page.empty(cx));
        page.drafted.clear();
        page.drafting = Some(cx.spawn(async move |screen, cx| {
            let passages = cx
                .background_executor()
                .spawn(async move { codex::chapter_openings(&read_all(chapters), DRAFT_BUDGET) })
                .await;
            let draft = if passages.is_empty() {
                Err("There's nothing written here yet.".to_string())
            } else {
                crate::ai::draft_book(book, asked.clone(), passages).await
            };
            let _ = screen.update(cx, |screen, cx| {
                let Some(page) = &mut screen.book else { return };
                page.drafting = None;
                match draft {
                    Ok(draft) => {
                        page.drafted = draft.answers(&asked);
                        if page.drafted.is_empty() {
                            toast::error(
                                "Nothing to suggest",
                                "The chapters don't say enough yet.",
                                cx,
                            );
                        }
                    }
                    Err(error) => toast::error("Couldn't draft this page", error, cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn book_bar(page: &BookPage, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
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

    pub(super) fn book_page(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use gpui::TestAppContext;
    use std::rc::Rc;

    const CHAPTER: &str = "She was cold and he knew it. She took her coat and went to him, and he \
        looked at her. The harbour was grey.\n\nHe had her letter. She saw his hands. The neighbours \
        were at their doors.";

    #[gpui::test]
    fn guesses_are_kept_or_dismissed_and_only_kept_ones_are_saved(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Novel")).unwrap();
        std::fs::write(dir.path().join("Novel/One.md"), CHAPTER).unwrap();
        cx.update(|cx| {
            cx.set_global(Store::default());
            theme::refresh(cx);
            toast::init(cx);
        });
        let root = dir.path().to_path_buf();
        let library = Rc::new(Library::load(Some(&root), None, &[]));
        let (screen, cx) = cx.add_window_view(|window, cx| {
            CodexScreen::new(
                root.clone(),
                library,
                Some("Novel".into()),
                None,
                window,
                cx,
            )
        });
        cx.run_until_parked();
        let shown = |screen: &CodexScreen, cx: &App| -> Vec<BookField> {
            let page = screen.book.as_ref().unwrap();
            screen.suggested(page, cx).iter().map(|s| s.field).collect()
        };
        screen.update_in(cx, |screen, window, cx| {
            screen.show_entry("Novel/Codex/About this book.md", window, cx);
            assert_eq!(
                shown(screen, cx),
                [
                    BookField::PointOfView,
                    BookField::Tense,
                    BookField::Spelling
                ]
            );
            screen.settle_book(&[BookField::Spelling], false, cx);
            screen.settle_book(&[BookField::Tense], true, cx);
            assert_eq!(shown(screen, cx), [BookField::PointOfView]);

            let page = screen.book.as_mut().unwrap();
            page.drafted = vec![
                (BookField::PointOfView, "Third, close on her".into()),
                (BookField::Tense, "Present".into()),
            ];
            assert_eq!(shown(screen, cx), [BookField::PointOfView]);
        });
        cx.run_until_parked();
        screen.update_in(cx, |screen, window, cx| {
            screen.settle_book(&BookField::ALL, true, cx);
            screen.back(window, cx);
            assert!(screen.book.is_none());
            let book = Book::load(&root, &BookScope::whole("Novel")).unwrap();
            assert_eq!(book.get(BookField::PointOfView), "Third, close on her");
            assert_eq!(book.get(BookField::Tense), "Past");
            assert_eq!(book.get(BookField::Spelling), "");
            screen.open_own_book(window, cx);
            assert!(shown(screen, cx).is_empty(), "a dismissed guess stays away");

            let page = screen.book.as_ref().unwrap();
            assert!(screen.outdated(page, cx).is_empty());
            for (field, text) in &page.fields {
                if matches!(field, BookField::Tense | BookField::PointOfView) {
                    text.update(cx, |text, cx| text.set_text("Present, first person", cx));
                }
            }
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("book-changed").is_some());
        screen.update(cx, |screen, cx| {
            let changed = screen.outdated(screen.book.as_ref().unwrap(), cx);
            let fields: Vec<BookField> = changed.iter().map(|guess| guess.field).collect();
            assert_eq!(fields, [BookField::PointOfView, BookField::Tense]);
            screen.settle_outdated(&changed[0], false, cx);
            screen.settle_outdated(&changed[1], true, cx);
            let page = screen.book.as_ref().unwrap();
            assert!(screen.outdated(page, cx).is_empty());
            assert_eq!(page.typed(cx).get(BookField::Tense), "Past");
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_dismissed_guess_stays_dismissed_under_a_new_name(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let mut store = Store::default();
            store.set_in(key::BOOK_DISMISSED, "Novel", vec!["Tense: Past"].into());
            store.set_in(key::BOOK_DISMISSED, "Novel/One", vec!["Tense: Past"].into());
            store.set_in(key::BOOK_DISMISSED, "Novella", vec!["Tense: Past"].into());
            cx.set_global(store);
            book_moved("Novel/One.md", "Novel/Two.md", cx);
            book_moved("Novel", "Book", cx);
            let keys = cx.global::<Store>().object(key::BOOK_DISMISSED);
            let keys: Vec<&str> = keys.keys().map(String::as_str).collect();
            assert_eq!(keys, ["Book", "Book/Two", "Novella"]);
        });
    }

    #[gpui::test]
    fn unrelated_pieces_in_a_binder_have_pages_of_their_own(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("CUNY/Report")).unwrap();
        std::fs::write(dir.path().join("CUNY/Report/01.md"), CHAPTER).unwrap();
        let diary = "I am here and my coat is wet. He sees me and I know it is my turn. She is \
            late, my hand is cold, and I sit.";
        std::fs::write(dir.path().join("CUNY/Diary.md"), diary).unwrap();
        cx.update(|cx| {
            cx.set_global(Store::default());
            theme::refresh(cx);
            toast::init(cx);
        });
        let root = dir.path().to_path_buf();
        let library = Rc::new(Library::load(Some(&root), None, &[]));
        let (screen, cx) = cx.add_window_view(|window, cx| {
            let binder = Some("CUNY".into());
            let mut screen = CodexScreen::new(root.clone(), library, binder, None, window, cx);
            screen.opened_from("CUNY/Report/01.md".into());
            screen
        });
        cx.run_until_parked();
        let report = BookScope::piece_of("CUNY/Report/01.md").unwrap();
        screen.update_in(cx, |screen, window, cx| {
            screen.open_own_book(window, cx);
            let page = screen.book.as_ref().unwrap();
            assert_eq!(page.scope, BookScope::whole("CUNY"));
            assert_eq!(page.choices, [BookScope::whole("CUNY"), report.clone()]);
            let diary = BookScope::piece_of("CUNY/Diary.md").unwrap();
            assert_eq!(page.others, [diary], "one click away, from Home too");
            let fields = |screen: &CodexScreen, cx: &App| {
                let page = screen.book.as_ref().unwrap();
                screen
                    .suggested(page, cx)
                    .iter()
                    .map(|s| s.value.clone())
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                fields(screen, cx),
                ["British"],
                "the two disagree on the rest"
            );

            screen.open_book(report.clone(), window, cx);
            assert_eq!(fields(screen, cx), ["Third person", "Past", "British"]);
            screen.settle_book(&BookField::ALL, true, cx);
            screen.back(window, cx);
            assert!(
                Book::load(&root, &BookScope::whole("CUNY"))
                    .unwrap()
                    .is_blank()
            );
            assert_eq!(
                BookScope::for_writing(&root, "CUNY/Report/01.md"),
                Some(report)
            );

            screen.open_own_book(window, cx);
            assert!(screen.book.as_ref().unwrap().scope.piece.is_some());
        });
        cx.run_until_parked();
    }
}
