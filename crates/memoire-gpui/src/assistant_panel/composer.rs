//! The foot of the companion's panel: the readers as pills and the box a
//! message is written in, or, while AI is off, the card that turns it on.

use super::*;
use crate::icons::{IconName, icon};
use crate::local_ai::{LocalAi, plan_name};
use crate::ui::{seg_button, segmented};
use gpui::Div;
use memoire_ai::Local;
use memoire_ai::local::Status;

fn pill(
    id: &'static str,
    label: &'static str,
    on: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let kind = if on {
        ButtonKind::Primary
    } else {
        ButtonKind::Secondary
    };
    button(id, None, label, kind, true, theme)
        .h(px(24.))
        .rounded_full()
}

impl AssistantPanel {
    pub(super) fn readers(&self) -> Vec<Mode> {
        let crafts = [Mode::Story, Mode::Poem, Mode::Essay];
        let all = self.all_readers;
        [Mode::Proofread, Mode::Clarity]
            .into_iter()
            .chain(
                crafts
                    .into_iter()
                    .filter(|mode| all || *mode == self.guess || self.reader == Some(*mode)),
            )
            .collect()
    }

    fn render_pills(&self, theme: &Theme, cx: &Context<Self>) -> impl IntoElement + use<> {
        let readers = self.readers();
        let more = readers.len() < 5;
        div()
            .flex()
            .flex_wrap()
            .gap(px(5.))
            .child({
                let on = self.whole;
                pill("full-read", "Full read", on, theme)
                    .debug_selector(|| "full-read".into())
                    .on_click(cx.listener(move |panel, _, window, cx| {
                        panel.pick_whole(!on, cx);
                        panel.field.focus_handle(cx).focus(window, cx);
                    }))
            })
            .children(readers.into_iter().map(|mode| {
                let on = self.reader == Some(mode);
                pill(mode.key(), mode.label(), on, theme).on_click(cx.listener(
                    move |panel, _, window, cx| {
                        panel.pick((!on).then_some(mode), cx);
                        panel.field.focus_handle(cx).focus(window, cx);
                    },
                ))
            }))
            .when(more, |pills| {
                pills.child(
                    pill("more-readers", "More", false, theme).on_click(cx.listener(
                        |panel, _, _, cx| {
                            panel.all_readers = true;
                            cx.notify();
                        },
                    )),
                )
            })
    }

    pub(super) fn render_book_link(
        &self,
        text: &'static str,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let path = self.book_link()?;
        let link = theme.colors().primary;
        Some(
            div()
                .id("assistant-book")
                .cursor_pointer()
                .text_color(link)
                .hover(gpui::Styled::underline)
                .child(text)
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(AssistantEvent::OpenEntry(path.clone()));
                }))
                .into_any_element(),
        )
    }

    pub(super) fn render_put_back(theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let c = theme.colors();
        div()
            .id("assistant-put-back")
            .px(px(theme.layout().row_pad_x))
            .cursor_pointer()
            .text_color(c.muted_foreground)
            .hover(|link| link.text_color(c.foreground))
            .child("Bring back the cleared conversation")
            .on_click(cx.listener(|panel, _, _, cx| {
                cx.stop_propagation();
                panel.put_back(cx);
            }))
            .into_any_element()
    }

    pub(super) fn render_composer(&self, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let c = theme.colors();
        let muted = c.muted_foreground;
        let running = self.running();
        let started = self.conversation().is_some_and(|c| !c.items.is_empty());
        let picked = self.reader.is_some() || self.whole;
        let can_send = picked || !self.field.read(cx).text().trim().is_empty();
        let scope = if running {
            "Reading…".to_string()
        } else {
            let editor = self.editor.upgrade();
            let scope = editor.map(|editor| companion::scope(editor.read(cx)));
            let scope = scope.unwrap_or_default();
            if self.whole {
                let first = self.guess.label();
                format!("{scope}: {first}, then Clarity, then Proofread. Waits after each.")
            } else {
                scope
            }
        };
        let told = (!running && self.book.as_ref().is_some_and(|(_, book)| !book.is_blank()))
            .then(|| self.render_book_link("and what you said about this book", theme, cx))
            .flatten();
        let send = div()
            .id("assistant-send")
            .flex_none()
            .size(px(26.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(c.primary)
            .child(icon(IconName::ArrowUp, 14., 2.).text_color(c.primary_foreground));
        let end = if running {
            button(
                "assistant-stop",
                None,
                "Stop",
                ButtonKind::Secondary,
                true,
                theme,
            )
            .on_click(cx.listener(|panel, _, _, cx| panel.stop(cx)))
        } else if can_send {
            let over = c.primary_hover;
            send.cursor_pointer()
                .hover(move |send| send.bg(over))
                .on_click(cx.listener(|panel, _, _, cx| panel.submit(cx)))
        } else {
            send.opacity(0.35)
        };
        let topic = self.topic.as_ref().map(|topic| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(theme.companion_px(12.))
                .text_color(muted)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .pl(px(8.))
                        .border_l_2()
                        .border_color(c.primary)
                        .child(topic.quote()),
                )
                .child(
                    crate::ui::tb_btn("assistant-topic-drop", IconName::X, "Not about this note")
                        .small()
                        .quiet()
                        .on_click(cx.listener(|panel, _, _, cx| {
                            panel.topic = None;
                            panel.placeholder(cx);
                            cx.notify();
                        }))
                        .render(theme),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(self.render_pills(theme, cx))
            .child(
                div()
                    .raised(theme)
                    .border_1()
                    .border_color(if picked || self.topic.is_some() {
                        c.primary
                    } else {
                        c.border
                    })
                    .rounded(px(12.))
                    .p(px(9.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(topic)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .min_h(px(24.))
                            .overflow_hidden()
                            .child(div().flex_1().min_w_0().child(self.field.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_h(px(28.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(theme.companion_px(12.))
                                    .line_height(theme.companion_px(16.))
                                    .text_color(muted)
                                    .child(scope)
                                    .children(told),
                            )
                            .when(started && !running, |row| {
                                row.child(
                                    button(
                                        "assistant-clear",
                                        None,
                                        "Clear",
                                        ButtonKind::Ghost,
                                        true,
                                        theme,
                                    )
                                    .on_click(cx.listener(|panel, _, _, cx| panel.clear(cx))),
                                )
                            })
                            .child(end),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_set_up(&self, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let answers = self.engine(cx);
        let engine = |label: &'static str, engine: AiProvider| {
            seg_button(label, answers == engine, theme)
                .flex_1()
                .px(px(4.))
                .child(label)
                .on_click(cx.listener(move |panel, _, _, cx| {
                    panel.engine = Some(engine);
                    crate::local_ai::look(engine, cx);
                    cx.notify();
                }))
        };
        let head = card("assistant-set-up", theme)
            .gap(px(10.))
            .child(
                div()
                    .text_size(theme.companion_px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Turn on the companion"),
            )
            .child("It reads what you ask it to and points things out. It never writes for you.")
            .child(
                segmented(theme)
                    .child(engine("OpenRouter", AiProvider::OpenRouter))
                    .child(engine("Claude Code", AiProvider::Claude))
                    .child(engine("OpenAI Codex", AiProvider::Codex)),
            );
        match Local::of(answers) {
            None => self.set_up_open_router(head, theme, cx),
            Some(which) => Self::set_up_local(which, head, theme, cx),
        }
    }

    fn turn_on_button(ready: bool, theme: &Theme, cx: &Context<Self>) -> gpui::Stateful<Div> {
        button(
            "ai-turn-on",
            None,
            "Turn on",
            ButtonKind::Primary,
            ready,
            theme,
        )
        .on_click(cx.listener(|panel, _, window, cx| panel.turn_on(window, cx)))
    }

    fn set_up_local(
        which: Local,
        head: gpui::Stateful<Div>,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let muted = theme.colors().muted_foreground;
        let Some(ai) = crate::local_ai::get(which, cx) else {
            return head.into_any_element();
        };
        let act = |id: &'static str, label: &str, kind: ButtonKind| {
            button(id, None, label.to_string(), kind, true, theme)
        };
        let again = |kind: ButtonKind| {
            let ai = ai.clone();
            act("set-up-check", "Check again", kind)
                .on_click(move |_, _, cx| ai.update(cx, LocalAi::check))
        };
        let row = div().flex().flex_wrap().gap(px(6.));
        let state = ai.read(cx);
        let (said, buttons) = if state.is_signing_in() {
            let (page, stop) = (state.page.clone(), ai.clone());
            let open = page.map(|page| {
                act("set-up-page", "Open again", ButtonKind::Secondary)
                    .on_click(move |_, _, cx| cx.open_url(&page))
            });
            let cancel = act("set-up-cancel", "Cancel", ButtonKind::Ghost)
                .on_click(move |_, _, cx| stop.update(cx, LocalAi::cancel));
            (
                "Waiting for your browser. Finish signing in there, then come back.".to_string(),
                row.children(open).child(cancel),
            )
        } else if state.is_checking() {
            (format!("Looking for {which}…"), row)
        } else {
            match &state.status {
                Some(Ok(Status::Ready { plan, .. })) => (
                    plan.as_deref().map_or("Signed in".to_string(), |plan| {
                        format!("Signed in · {}", plan_name(plan))
                    }),
                    row.child(Self::turn_on_button(true, theme, cx)),
                ),
                Some(Ok(Status::SignedOut)) => {
                    let ai = ai.clone();
                    let sign_in = act(
                        "set-up-sign-in",
                        &format!("Sign in to {}", which.account()),
                        ButtonKind::Primary,
                    )
                    .on_click(move |_, _, cx| ai.update(cx, LocalAi::sign_in));
                    ("Not signed in".to_string(), row.child(sign_in))
                }
                Some(Ok(Status::Missing)) => (
                    format!("{which} isn't installed on this computer."),
                    row.child(
                        act("set-up-install", "How to install", ButtonKind::Secondary)
                            .on_click(move |_, _, cx| cx.open_url(which.install_url())),
                    )
                    .child(again(ButtonKind::Ghost)),
                ),
                Some(Ok(Status::Old)) => (
                    format!(
                        "{which} needs an update: run “{}” in a terminal.",
                        which.update_command()
                    ),
                    row.child(again(ButtonKind::Secondary)),
                ),
                Some(Err(error)) => (error.clone(), row.child(again(ButtonKind::Secondary))),
                None => (String::new(), row.child(again(ButtonKind::Secondary))),
            }
        };
        head.when(!said.is_empty(), |card| card.child(said))
            .child(div().text_color(muted).child(format!(
                "What it reads goes to {} through {which}, and counts toward your {} plan.",
                which.maker(),
                which.account()
            )))
            .child(buttons)
            .into_any_element()
    }

    fn set_up_open_router(
        &self,
        head: gpui::Stateful<Div>,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let muted = theme.colors().muted_foreground;
        let has_key = memoire_ai::provider::has_key();
        let ready = has_key || !self.key.read(cx).text().trim().is_empty();
        head.child(div().text_color(muted).child(format!(
            "What it reads goes to OpenRouter, and you pay them for what you use. Your key stays {}.",
            memoire_core::secret::PLACE
        )))
        .when(!has_key, |card| card.child(field_well(&self.key, theme)))
        .child(
            div()
                .flex()
                .gap(px(6.))
                .child(Self::turn_on_button(ready, theme, cx))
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
                        .on_click(|_, _, cx| cx.open_url(companion::KEYS_URL)),
                    )
                }),
        )
        .into_any_element()
    }
}
