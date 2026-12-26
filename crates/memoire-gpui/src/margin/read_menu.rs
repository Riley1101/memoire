//! The toolbar's share of the companion: how many notes are open and the way
//! through them, the Read button, and what hangs from it: the readings to
//! choose from, turning AI on, and what went wrong.

use gpui::{
    Anchor, AnyElement, FontWeight, MouseButton, MouseDownEvent, anchored, deferred, div, px,
};

use super::*;
use crate::companion::scope;
use crate::icons::IconName;
use crate::theme::{self, Theme};
use crate::ui::{ButtonKind, Chrome, button, chip, field_well, tb_btn};

const KEYS_URL: &str = "https://openrouter.ai/keys";
const CREDITS_URL: &str = "https://openrouter.ai/settings/credits";

fn doing(mode: Mode) -> &'static str {
    match mode {
        Mode::Proofread => "Proofreading",
        Mode::Clarity => "Reading for clarity",
        Mode::Story => "Reading as a story",
        Mode::Poem => "Reading as a poem",
        Mode::Essay => "Reading as an essay",
        Mode::Notes | Mode::Chat => "Reading",
    }
}

fn notes(n: usize) -> String {
    match n {
        1 => "1 note".into(),
        n => format!("{n} notes"),
    }
}

fn explain(problem: Problem, message: &str) -> (&'static str, String) {
    match problem {
        Problem::Credit => (
            "Your OpenRouter credit has run out",
            "Add some on OpenRouter, then read again.".into(),
        ),
        Problem::Key => (
            "OpenRouter didn't take your key",
            "It may have been deleted or mistyped. Paste a new one.".into(),
        ),
        Problem::Busy => (
            "OpenRouter is busy",
            "Nothing's wrong at your end. Try again in a moment.".into(),
        ),
        Problem::Offline => (
            "Couldn't reach OpenRouter",
            "Check your internet connection, then try again.".into(),
        ),
        Problem::Other => ("The reading stopped", message.to_string()),
    }
}

impl Margin {
    pub fn toolbar(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let shown = self.shown(cx);
        let quiet = |text: String| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(px(12.))
                .text_color(c.muted_foreground)
                .child(text)
        };
        let mut row = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.));
        if let Some(reading) = &self.reading {
            let so_far = match reading.found {
                0 => String::new(),
                n => format!(" {}", notes(n)),
            };
            return row
                .child(quiet(format!("{}…{so_far}", doing(reading.mode))))
                .child(
                    button(
                        "read-stop",
                        None,
                        "Stop",
                        ButtonKind::Secondary,
                        true,
                        theme,
                    )
                    .on_click(cx.listener(|margin, _, _, cx| margin.stop(cx))),
                )
                .into_any_element();
        }
        if !shown.is_empty() {
            let at = self
                .current
                .and_then(|id| shown.iter().position(|other| *other == id));
            row = row
                .child(quiet(match at {
                    Some(at) => format!("{} of {}", at + 1, notes(shown.len())),
                    None => notes(shown.len()),
                }))
                .child(
                    tb_btn("note-previous", IconName::ChevronLeft, "Previous note")
                        .small()
                        .quiet()
                        .on_click(cx.listener(|margin, _, _, cx| margin.step(false, cx)))
                        .render(theme),
                )
                .child(
                    tb_btn("note-next", IconName::ChevronRight, "Next note")
                        .small()
                        .quiet()
                        .on_click(cx.listener(|margin, _, _, cx| margin.step(true, cx)))
                        .render(theme),
                );
        } else if let Some(outcome) = self.outcome {
            row = row.child(quiet(
                match outcome {
                    Outcome::AllClear => "✓ All clear",
                    Outcome::NothingFound => "✓ Nothing to point out",
                }
                .into(),
            ));
        }
        row.child(
            div()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|margin, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        if margin.popup_closed_at.take() == Some(event.position) {
                            return;
                        }
                        margin.open_popup(window, cx);
                    }),
                )
                .child(button(
                    "read",
                    None,
                    "Read ▾",
                    ButtonKind::Secondary,
                    true,
                    theme,
                )),
        )
        .children(
            self.popup
                .clone()
                .map(|popup| self.popup(&popup, theme, cx)),
        )
        .into_any_element()
    }

    fn popup(&self, popup: &Popup, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let body = match popup {
            Popup::Choose => self.choices(theme, cx),
            Popup::SetUp => self.setting_up(theme, cx),
            Popup::Failed(problem, message) => Self::failed(*problem, message, theme, cx),
        };
        div()
            .absolute()
            .top(px(36.))
            .right_0()
            .child(
                deferred(
                    anchored().anchor(Anchor::TopRight).child(
                        div()
                            .id("read-popup")
                            .occlude()
                            .rounded(px(12.))
                            .glass(theme)
                            .font_family(theme::system_ui())
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(theme.colors().foreground)
                            .on_mouse_down_out(cx.listener(
                                |margin, event: &MouseDownEvent, _, cx| {
                                    margin.popup = None;
                                    margin.popup_closed_at = Some(event.position);
                                    cx.notify();
                                },
                            ))
                            .child(body),
                    ),
                )
                .with_priority(1),
            )
            .into_any_element()
    }

    fn choices(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let craft = self.craft(cx);
        let row = |id: &'static str, name: &'static str, about: &'static str| {
            let fill = c.fill;
            div()
                .id(id)
                .px(px(10.))
                .py(px(7.))
                .rounded(px(7.))
                .cursor_pointer()
                .hover(move |row| row.bg(fill))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(c.muted_foreground)
                        .child(about),
                )
        };
        let read = |mode: Mode| {
            cx.listener(move |margin: &mut Self, _: &gpui::ClickEvent, _, cx| margin.read(mode, cx))
        };
        let kinds = [Mode::Story, Mode::Poem, Mode::Essay].map(|mode| {
            chip(mode.key(), craft == mode, theme)
                .child(mode.label())
                .on_click(cx.listener(move |margin, _, _, cx| {
                    margin.craft = Some(mode);
                    cx.notify();
                }))
        });
        let about_craft = match craft {
            Mode::Poem => "Line, sound, metre and image",
            Mode::Essay => "Argument, evidence and citations",
            _ => "Character, pacing and the codex",
        };
        div()
            .w(px(280.))
            .p(px(6.))
            .child(
                row(
                    "read-proofread",
                    "Proofread",
                    "Spelling, grammar and punctuation",
                )
                .on_click(read(Mode::Proofread)),
            )
            .child(
                row("read-clarity", "Clarity", "Where a reader may get lost")
                    .on_click(read(Mode::Clarity)),
            )
            .child(row("read-craft", "Craft", about_craft).on_click(read(craft)))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .px(px(10.))
                    .pt(px(2.))
                    .pb(px(8.))
                    .children(kinds),
            )
            .child(
                row("read-ask", "Ask…", "Talk about this writing").on_click(cx.listener(
                    |margin, _, _, cx| {
                        margin.popup = None;
                        cx.emit(MarginEvent::Ask);
                        cx.notify();
                    },
                )),
            )
            .child(div().my(px(5.)).h(px(1.)).bg(c.border))
            .child(
                div()
                    .px(px(10.))
                    .py(px(5.))
                    .text_size(px(12.))
                    .text_color(c.muted_foreground)
                    .child(format!(
                        "{}. Sent to OpenRouter.",
                        scope(self.editor.read(cx))
                    )),
            )
            .into_any_element()
    }

    fn setting_up(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let muted = theme.colors().muted_foreground;
        let has_key = memoire_ai::provider::has_key();
        let ready = has_key || !self.key.read(cx).text().trim().is_empty();
        sheet()
            .child(title("Turn on the companion"))
            .child("It reads what you ask it to and points things out. It never writes for you.")
            .child(div().text_color(muted).child(
                "That text goes to OpenRouter, and you pay them for what you use. Your key stays \
                 on this computer.",
            ))
            .when(!has_key, |sheet| sheet.child(field_well(&self.key, theme)))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        button(
                            "ai-turn-on",
                            None,
                            "Turn on",
                            ButtonKind::Primary,
                            ready,
                            theme,
                        )
                        .on_click(cx.listener(|margin, _, window, cx| margin.turn_on(window, cx))),
                    )
                    .when(!has_key, |row| {
                        row.child(
                            button(
                                "ai-key-page",
                                None,
                                "Get a key",
                                ButtonKind::Ghost,
                                true,
                                theme,
                            )
                            .on_click(|_, _, cx| cx.open_url(KEYS_URL)),
                        )
                    }),
            )
            .into_any_element()
    }

    fn failed(
        problem: Problem,
        message: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (what, why) = explain(problem, message);
        let act = |id: &'static str, label: &'static str, kind: ButtonKind| {
            button(id, None, label, kind, true, theme)
        };
        let settings = |kind: ButtonKind| {
            act("read-settings", "AI settings", kind).on_click(|_, window, cx| {
                window.dispatch_action(Box::new(crate::actions::OpenAiSettings), cx);
            })
        };
        let first = match problem {
            Problem::Credit => Some(
                act("read-credit", "Add credit", ButtonKind::Primary)
                    .on_click(|_, _, cx| cx.open_url(CREDITS_URL)),
            ),
            Problem::Key => Some(settings(ButtonKind::Primary)),
            Problem::Busy | Problem::Offline => None,
            Problem::Other => Some(settings(ButtonKind::Secondary)),
        };
        sheet()
            .child(title(what))
            .child(div().text_color(theme.colors().muted_foreground).child(why))
            .child(div().flex().gap(px(6.)).children(first).child(
                act("read-again", "Try again", ButtonKind::Secondary).on_click(cx.listener(
                    |margin, _, _, cx| {
                        let mode = margin.last_mode;
                        margin.read(mode, cx);
                    },
                )),
            ))
            .into_any_element()
    }
}

fn sheet() -> gpui::Div {
    div().w(px(320.)).p(px(16.)).flex().flex_col().gap(px(10.))
}

fn title(text: &'static str) -> gpui::Div {
    div()
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}
