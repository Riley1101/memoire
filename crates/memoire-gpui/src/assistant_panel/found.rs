//! What a reading found, as one block of the talk: a line for each open note,
//! in the order of the page, and the one the writer picked opened up. The strip
//! above the talk goes from one open note to the next wherever the talk is.

use super::talk::Reading;
use super::*;
use crate::companion::{fix_label, note_label};
use crate::icons::IconName;
use crate::open_notes::Settled;
use crate::ui::tb_btn;
use gpui::MouseButton;

type Row = gpui::Stateful<gpui::Div>;

const RADIUS: gpui::Pixels = px(10.);

fn label(remark: &Remark) -> &'static str {
    match remark {
        Remark::Note(note) => note_label(note.kind),
        Remark::Fix(fix) => fix_label(fix.kind),
        Remark::Question(_) => "Question",
        Remark::Overall(_) => "Overall",
    }
}

fn fix_text(was: &str, with: &str) -> String {
    if with.is_empty() {
        format!("Take out “{was}”")
    } else {
        format!("{was} → {with}")
    }
}

pub(super) fn counted(n: usize, one: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        n if one.ends_with('x') => format!("{n} {one}es"),
        n => format!("{n} {one}s"),
    }
}

pub(super) fn progress(reading: &Reading, open: usize, going: bool) -> String {
    let thing = if reading.mode == Mode::Proofread {
        "fix"
    } else {
        "note"
    };
    match (open, reading.found, reading.known) {
        _ if going => "Reading…".into(),
        (0, 0, _) if !reading.finished => "Stopped".into(),
        (0, 0, 0) => "✓ Nothing to point out".into(),
        (0, 0, _) => "✓ Nothing new".into(),
        (0, 1, _) => "✓ Done".into(),
        (0, found, _) => format!("✓ All {found} done"),
        (open, ..) => counted(open, thing),
    }
}

impl AssistantPanel {
    fn index_of(&self, reading: i64, cx: &App) -> usize {
        let items = self.conversation().map_or(&[][..], |c| c.items.as_slice());
        let at = items
            .iter()
            .position(|item| matches!(item, Item::Reading(r) if r.id == reading));
        at.map_or(0, |at| at + usize::from(self.has_earlier(cx)))
    }

    pub(super) fn show_lit(&self, cx: &App) {
        let reading = self.notes.upgrade().and_then(|notes| {
            let notes = notes.read(cx);
            Some(notes.find(notes.current()?)?.reading)
        });
        if let Some(reading) = reading {
            self.scroll.scroll_to_item(self.index_of(reading, cx));
        }
    }

    fn in_talk(&self, reading: i64) -> bool {
        self.conversation().is_some_and(|c| {
            c.items
                .iter()
                .any(|item| matches!(item, Item::Reading(r) if r.id == reading))
        })
    }

    pub(super) fn has_earlier(&self, cx: &App) -> bool {
        self.notes.upgrade().is_some_and(|notes| {
            let shown = notes.read(cx).shown(cx);
            shown.iter().any(|note| !self.in_talk(note.reading))
        })
    }

    pub(super) fn render_earlier(
        &self,
        notes: &OpenNotes,
        shown: &[&Note],
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let earlier: Vec<&Note> = shown
            .iter()
            .copied()
            .filter(|note| !self.in_talk(note.reading))
            .collect();
        if earlier.is_empty() {
            return None;
        }
        let count = counted(earlier.len(), "note");
        Some(Self::block(
            (0, "Earlier", count),
            notes,
            &earlier,
            &[],
            theme,
            cx,
        ))
    }

    pub(super) fn render_reading(
        &self,
        reading: &Reading,
        notes: &OpenNotes,
        shown: &[&Note],
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let open: Vec<&Note> = shown
            .iter()
            .copied()
            .filter(|note| note.reading == reading.id)
            .collect();
        let going = self
            .conversation()
            .is_some_and(|c| c.reads(reading.id) && reading.mode != Mode::Chat);
        let name = if reading.mode == Mode::Chat {
            "On the page"
        } else {
            reading.mode.label()
        };
        let progress = progress(reading, open.len(), going);
        let settled = self.settled_in(reading.id);
        Self::block(
            (reading.id, name, progress),
            notes,
            &open,
            &settled,
            theme,
            cx,
        )
    }

    fn block(
        (reading, name, progress): (i64, &'static str, String),
        notes: &OpenNotes,
        open: &[&Note],
        settled: &[&Settled],
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let fixes = open
            .iter()
            .filter(|note| matches!(note.remark, Remark::Fix(_)) && !notes.words_changed(note, cx))
            .count();
        let accept_all = fixes > 1 && reading != 0;
        div()
            .id(("found", reading.unsigned_abs()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex_none()
            .raised(theme)
            .rounded(RADIUS)
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(px(8.))
                    .px(px(11.))
                    .py(px(8.))
                    .text_size(theme.companion_px(12.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.primary)
                            .child(name),
                    )
                    .child(div().text_color(c.muted_foreground).child(progress)),
            )
            .children(settled.iter().map(|s| Self::render_settled(s, theme)))
            .children(open.iter().enumerate().map(|(i, note)| {
                let row = if notes.current() == Some(note.id) {
                    Self::opened(note, notes.words_changed(note, cx), theme, cx)
                } else {
                    Self::line(note, theme, cx)
                };
                row.when(i + 1 == open.len() && !accept_all, |row| {
                    row.rounded_b(RADIUS)
                })
            }))
            .when(accept_all, |block| {
                block.child(
                    div()
                        .flex()
                        .border_t_1()
                        .border_color(c.hair)
                        .px(px(11.))
                        .py(px(8.))
                        .child(
                            button(
                                ("accept-all", reading.unsigned_abs()),
                                None,
                                format!("Accept all {fixes}"),
                                ButtonKind::Secondary,
                                true,
                                theme,
                            )
                            .on_click(cx.listener(
                                move |panel, _, _, cx| {
                                    panel.with_notes(cx, |notes, cx| {
                                        notes.accept_all(reading, cx);
                                    });
                                },
                            )),
                        ),
                )
            })
            .into_any_element()
    }

    pub(super) fn with_notes(
        &self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut OpenNotes, &mut Context<OpenNotes>),
    ) {
        if let Some(notes) = self.notes.upgrade() {
            notes.update(cx, act);
        }
    }

    fn line(note: &Note, theme: &Theme, cx: &Context<Self>) -> Row {
        let c = theme.colors();
        let (id, fill) = (note.id, c.fill);
        let text = match &note.remark {
            Remark::Fix(fix) => fix_text(&fix.original, &fix.replacement),
            _ => preview(note.body()),
        };
        div()
            .id(("note", id))
            .flex()
            .gap(px(8.))
            .border_t_1()
            .border_color(c.hair)
            .px(px(11.))
            .py(px(8.))
            .cursor_pointer()
            .hover(move |line| line.bg(fill))
            .child(
                div()
                    .flex_none()
                    .text_size(theme.companion_px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.primary)
                    .child(label(&note.remark)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(c.muted_foreground)
                    .child(text),
            )
            .on_click(cx.listener(move |panel, _, _, cx| {
                panel.with_notes(cx, |notes, cx| notes.go_to(Some(id), cx));
            }))
    }

    fn opened(note: &Note, changed: bool, theme: &Theme, cx: &Context<Self>) -> Row {
        let c = theme.colors();
        let id = note.id;
        let muted = c.muted_foreground;
        let act = |name: &'static str, label: &'static str, kind: ButtonKind| {
            button((name, id), None, label, kind, true, theme)
        };
        let close = |label: &'static str| {
            act("note-close", label, ButtonKind::Ghost).on_click(cx.listener(
                move |panel, _, _, cx| panel.with_notes(cx, |notes, cx| notes.close(id, cx)),
            ))
        };
        let actions = div().flex().items_center().gap(px(6.));
        let (body, why, actions) = match &note.remark {
            Remark::Fix(fix) => (
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(fix_text(&fix.original, &fix.replacement)),
                Some(fix.reason.clone()),
                actions
                    .when(!changed, |row| {
                        row.child(act("note-accept", "Accept", ButtonKind::Primary).on_click(
                            cx.listener(move |panel, _, _, cx| {
                                panel.with_notes(cx, |notes, cx| notes.accept(id, cx));
                            }),
                        ))
                    })
                    .child(close("Skip")),
            ),
            remark => (
                div().child(note.body().to_string()),
                match remark {
                    Remark::Note(note) => note.why.clone(),
                    _ => None,
                },
                actions
                    .child(act("note-reply", "Reply", ButtonKind::Secondary).on_click(
                        cx.listener(move |panel, _, window, cx| panel.reply(id, window, cx)),
                    ))
                    .child(close("Done"))
                    .child(
                        act("note-meant", "On purpose", ButtonKind::Ghost)
                            .debug_selector(|| "note-meant".into())
                            .on_click(cx.listener(move |panel, _, _, cx| {
                                panel.with_notes(cx, |notes, cx| notes.leave_on_purpose(id, cx));
                            })),
                    ),
            ),
        };
        div()
            .id(("note", id))
            .debug_selector(|| "open-note".into())
            .flex()
            .flex_col()
            .gap(px(6.))
            .border_t_1()
            .border_color(c.hair)
            .bg(gpui::Hsla::from(c.primary).opacity(0.06))
            .px(px(11.))
            .py(px(9.))
            .child(
                div()
                    .id(("note-fold", id))
                    .cursor_pointer()
                    .text_size(theme.companion_px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.primary)
                    .child(label(&note.remark))
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        panel.with_notes(cx, |notes, cx| notes.choose(None, cx));
                    })),
            )
            .child(body)
            .children(why.map(|why| div().text_color(muted).child(why)))
            .when(changed, |note| {
                note.child(
                    div()
                        .text_size(theme.companion_px(12.))
                        .text_color(muted)
                        .child("You've changed these words since."),
                )
            })
            .child(actions)
    }

    pub(super) fn render_strip(
        notes: &OpenNotes,
        shown: &[&Note],
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if shown.is_empty() {
            return None;
        }
        let at = notes
            .current()
            .and_then(|id| shown.iter().position(|note| note.id == id));
        let count = match at {
            Some(at) => format!("Note {} of {}", at + 1, shown.len()),
            None => format!("{} open", counted(shown.len(), "note")),
        };
        let step = |id: &'static str, glyph: IconName, tip: &'static str, forward: bool| {
            tb_btn(id, glyph, tip)
                .small()
                .quiet()
                .on_click(cx.listener(move |panel, _, _, cx| {
                    panel.with_notes(cx, |notes, cx| notes.step(forward, cx));
                }))
                .render(theme)
        };
        Some(
            div()
                .flex_none()
                .mx(px(12.))
                .my(px(8.))
                .raised(theme)
                .rounded(px(9.))
                .pl(px(11.))
                .pr(px(5.))
                .py(px(3.))
                .flex()
                .items_center()
                .text_size(theme.companion_px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(div().flex_1().child(count))
                .child(step(
                    "note-previous",
                    IconName::ChevronUp,
                    "Previous note",
                    false,
                ))
                .child(step("note-next", IconName::ChevronDown, "Next note", true))
                .into_any_element(),
        )
    }
}
