//! The foot of the companion's panel: the readers as pills and the box a
//! message is written in, or, while AI is off, the card that turns it on.

use super::*;
use crate::icons::{IconName, icon};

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

    pub(super) fn render_composer(&self, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let c = theme.colors();
        let muted = c.muted_foreground;
        let running = self.running();
        let started = self.conversation().is_some_and(|c| !c.items.is_empty());
        let can_send = self.reader.is_some() || !self.field.read(cx).text().trim().is_empty();
        let scope = if running {
            "Reading…".to_string()
        } else {
            self.editor
                .upgrade()
                .map(|editor| companion::scope(editor.read(cx)))
                .unwrap_or_default()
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
                    .border_color(if self.reader.is_some() || self.topic.is_some() {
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
        let muted = theme.colors().muted_foreground;
        let has_key = memoire_ai::provider::has_key();
        let ready = has_key || !self.key.read(cx).text().trim().is_empty();
        card("assistant-set-up", theme)
            .gap(px(10.))
            .child(
                div()
                    .text_size(theme.companion_px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Turn on the companion"),
            )
            .child("It reads what you ask it to and points things out. It never writes for you.")
            .child(div().text_color(muted).child(format!(
                "That text goes to OpenRouter, and you pay them for what you use. Your key stays \
                 {}.",
                memoire_core::secret::PLACE
            )))
            .when(!has_key, |card| card.child(field_well(&self.key, theme)))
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
                        .on_click(cx.listener(|panel, _, window, cx| panel.turn_on(window, cx))),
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
                            .on_click(|_, _, cx| cx.open_url(companion::KEYS_URL)),
                        )
                    }),
            )
            .into_any_element()
    }
}
