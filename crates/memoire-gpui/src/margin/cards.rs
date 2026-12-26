//! The notes, drawn over the page's margin. They're laid out after the page
//! is, in the same frame, so a card keeps level with its words as the page
//! scrolls.

use gpui::{
    AnyElement, AvailableSpace, Bounds, FontWeight, IntoElement, MouseButton, SharedString, Window,
    canvas, div, point, px, size,
};
use memoire_ai::{FixKind, NoteKind};

use super::place::{CARD, EDGE, Place, place, stack};
use super::*;
use crate::theme::{self, Theme};
use crate::ui::{ButtonKind, Chrome, button};

const DOT: f32 = 24.;

fn label(remark: &Remark) -> &'static str {
    match remark {
        Remark::Note(note) => match note.kind {
            NoteKind::Question => "Question",
            NoteKind::Observation => "Observation",
            NoteKind::Continuity => "Continuity",
            NoteKind::Craft => "Craft",
            NoteKind::Argument => "Argument",
        },
        Remark::Fix(fix) => match fix.kind {
            FixKind::Spelling => "Spelling",
            FixKind::Grammar => "Grammar",
            FixKind::Punctuation => "Punctuation",
            FixKind::Citation => "Citation",
        },
        Remark::Question(_) => "Question",
        Remark::Overall(_) => "Overall",
    }
}

impl Margin {
    fn place(&self, theme: &Theme) -> Place {
        let padding = theme.page_width.padding(theme.layout().writer_padding_x);
        place(self.pane, theme.page_width, padding)
    }

    pub fn gutter(&self, cx: &App) -> f32 {
        if self.hidden || (self.reading.is_none() && self.shown(cx).is_empty()) {
            return 0.;
        }
        match self.place(&theme::theme(cx)) {
            Place::Cards { gutter, .. } => gutter,
            Place::Dots => 0.,
        }
    }

    fn card(&self, note: &Note, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let c = theme.colors();
        let id = note.id;
        let lit = self.current == Some(id);
        let now = self.editor.read(cx).mark_words(id).unwrap_or_default();
        let changed = !note.words().is_empty() && now != note.words();
        let act = |name: &'static str, label: &'static str, kind: ButtonKind| {
            button((name, id), None, label, kind, true, theme)
        };
        let close = |label: &'static str| {
            act("note-close", label, ButtonKind::Ghost).on_click(cx.listener(
                move |margin, _, _, cx| {
                    cx.stop_propagation();
                    margin.close(id, cx);
                },
            ))
        };
        let actions = div().flex().items_center().gap(px(6.));
        let (body, actions) =
            match &note.remark {
                Remark::Fix(fix) => (
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("{} → {}", fix.original, fix.replacement)),
                        )
                        .child(
                            div()
                                .text_color(c.muted_foreground)
                                .child(fix.reason.clone()),
                        ),
                    actions
                        .when(!changed, |row| {
                            row.child(act("note-accept", "Accept", ButtonKind::Primary).on_click(
                                cx.listener(move |margin, _, _, cx| {
                                    cx.stop_propagation();
                                    margin.accept(id, cx);
                                }),
                            ))
                        })
                        .child(close("Skip")),
                ),
                remark => (
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(note.body().to_string())
                        .children(match remark {
                            Remark::Note(note) => note.why.clone().map(|why| {
                                div()
                                    .text_color(c.muted_foreground)
                                    .when(!lit, gpui::Styled::truncate)
                                    .child(why)
                            }),
                            _ => None,
                        }),
                    actions
                        .child(act("note-reply", "Reply", ButtonKind::Secondary).on_click(
                            cx.listener(move |margin, _, _, cx| {
                                cx.stop_propagation();
                                margin.reply(id, cx);
                            }),
                        ))
                        .child(close("Done")),
                ),
            };
        div()
            .id(("note", id))
            .occlude()
            .when(lit, |card| card.debug_selector(|| "lit-note".into()))
            .w(px(CARD))
            .raised(theme)
            .border_1()
            .border_color(if lit { c.primary } else { c.border })
            .rounded(px(10.))
            .p(px(11.))
            .flex()
            .flex_col()
            .gap(px(7.))
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(c.foreground)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |margin, _, _, cx| margin.go_to(Some(id), cx)))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.primary)
                    .child(label(&note.remark)),
            )
            .child(body)
            .when(changed, |card| {
                card.child(
                    div()
                        .text_size(px(12.))
                        .text_color(c.muted_foreground)
                        .child("You've changed these words since."),
                )
            })
            .child(actions)
            .into_any_element()
    }

    fn dot(&self, id: u64, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let c = theme.colors();
        let lit = self.current == Some(id);
        let tip: SharedString = self.remark(id).map_or("", label).into();
        div()
            .id(("note-dot", id))
            .occlude()
            .size(px(DOT))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |margin, _, _, cx| {
                let to = (margin.current != Some(id)).then_some(id);
                margin.choose(to, cx);
            }))
            .tooltip(move |_, cx| cx.new(|_| crate::ui::Tooltip(tip.clone())).into())
            .child(
                div()
                    .size(px(if lit { 12. } else { 9. }))
                    .rounded_full()
                    .bg(gpui::Hsla::from(c.primary).opacity(if lit { 1. } else { 0.45 })),
            )
            .into_any_element()
    }
}

fn measured(element: &mut AnyElement, width: f32, window: &mut Window, cx: &mut App) -> f32 {
    let room = size(
        AvailableSpace::Definite(px(width)),
        AvailableSpace::MinContent,
    );
    element.layout_as_root(room, window, cx).height.into()
}

impl Render for Margin {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let place = self.place(&theme);
        let shown = if self.hidden {
            Vec::new()
        } else {
            self.shown(cx)
        };
        let note = |id: u64| self.notes.iter().find(|note| note.id == id);
        let (cards, dots): (Vec<_>, Vec<_>) = match place {
            Place::Cards { .. } => (
                shown
                    .iter()
                    .filter_map(|id| Some((*id, self.card(note(*id)?, &theme, cx))))
                    .collect(),
                Vec::new(),
            ),
            Place::Dots => (
                self.current
                    .filter(|id| shown.contains(id))
                    .and_then(|id| Some((id, self.card(note(id)?, &theme, cx))))
                    .into_iter()
                    .collect(),
                shown
                    .iter()
                    .map(|id| (*id, self.dot(*id, &theme, cx)))
                    .collect(),
            ),
        };
        let (editor, margin) = (self.editor.clone(), cx.entity());
        let (current, pane) = (self.current, self.pane);
        div().absolute().inset_0().overflow_hidden().child(
            canvas(
                move |bounds, window, cx| {
                    let width = f32::from(bounds.size.width);
                    if (width - pane).abs() > 0.5 {
                        cx.defer(move |cx| {
                            margin.update(cx, |margin, cx| {
                                margin.pane = width;
                                cx.notify();
                            });
                        });
                    }
                    let words = |id: u64, cx: &App| editor.read(cx).mark_bounds(id);
                    let mut drawn = Vec::new();
                    let mut put = |mut element: AnyElement,
                                   x: f32,
                                   y: f32,
                                   window: &mut Window,
                                   cx: &mut App| {
                        element.prepaint_at(point(bounds.left() + px(x), px(y)), window, cx);
                        drawn.push(element);
                    };
                    for (id, mut dot) in dots {
                        let Some(at) = words(id, cx) else { continue };
                        measured(&mut dot, DOT, window, cx);
                        put(
                            dot,
                            width - EDGE - DOT,
                            f32::from(at.top()) + 3.,
                            window,
                            cx,
                        );
                    }
                    let mut level = Vec::new();
                    for (id, mut card) in cards {
                        let Some(at) = words(id, cx) else { continue };
                        let height = measured(&mut card, CARD, window, cx);
                        level.push((id, card, at, height));
                    }
                    if let Place::Cards { left, .. } = place {
                        let wanted: Vec<_> = level
                            .iter()
                            .map(|(_, _, at, height)| (f32::from(at.top()) - 6., *height))
                            .collect();
                        let lit = level.iter().position(|(id, ..)| Some(*id) == current);
                        for ((_, card, ..), top) in level.into_iter().zip(stack(&wanted, lit)) {
                            put(card, left, top, window, cx);
                        }
                    } else {
                        for (_, card, at, height) in level {
                            let y = below(at, height, bounds);
                            let x = (width - EDGE - DOT - CARD).max(8.);
                            put(card, x, y, window, cx);
                        }
                    }
                    drawn
                },
                |_, drawn, window, cx| {
                    for mut element in drawn {
                        element.paint(window, cx);
                    }
                },
            )
            .size_full(),
        )
    }
}

fn below(words: Bounds<Pixels>, height: f32, pane: Bounds<Pixels>) -> f32 {
    let under = f32::from(words.bottom()) + 8.;
    if under + height <= f32::from(pane.bottom()) - 60. {
        under
    } else {
        f32::from(words.top()) - height - 8.
    }
}
