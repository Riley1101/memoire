//! A full read: one reader after another, the biggest things first, over the
//! same passage. Each leaves its notes and waits. The writer changes the text,
//! settles notes or answers, and then has the same reader go over it again or
//! calls the next one. Nothing starts by itself, and notes may be left open.
//!
//! Every reader starts afresh, so what it knows of the read so far is told to it
//! ([`FullRead::told`]): what it was asked to look at, what the writer said, and
//! what became of the notes. All of it is kept with the talk, so a full read can
//! be picked up after a restart.

use super::*;
use crate::editor::Passage as Place;
use crate::icons::{IconName, icon};
use crate::open_notes::{How, Settled};
use crate::ui::tb_btn;
use serde::{Deserialize, Serialize};

const SAID_KEPT: usize = 8;
const SAID_BYTES: usize = 300;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct FullRead {
    pub readers: Vec<Mode>,
    pub at: usize,
    pub reads: Vec<(Mode, i64)>,
    pub settled: Vec<Settled>,
    pub said: Vec<String>,
    pub aim: String,
    pub place: Place,
}

impl FullRead {
    pub fn new(craft: Mode, aim: String, place: Place) -> Self {
        Self {
            readers: vec![craft, Mode::Clarity, Mode::Proofread],
            at: 0,
            reads: Vec::new(),
            settled: Vec::new(),
            said: Vec::new(),
            aim,
            place,
        }
    }

    pub fn reader(&self) -> Option<Mode> {
        self.readers.get(self.at).copied()
    }

    pub fn rounds(&self, mode: Mode) -> usize {
        self.reads
            .iter()
            .filter(|(reader, _)| *reader == mode)
            .count()
    }

    pub fn reader_of(&self, reading: i64) -> Option<Mode> {
        let mut reads = self.reads.iter();
        reads.find(|(_, id)| *id == reading).map(|(mode, _)| *mode)
    }

    pub fn request(&self, typed: String) -> Option<Request> {
        let mode = self.reader()?;
        Some(Request {
            mode,
            typed,
            topic: None,
            round: self.rounds(mode) + 1,
        })
    }

    pub fn say(&mut self, mut said: String) {
        if said.len() > SAID_BYTES {
            said.truncate(said.floor_char_boundary(SAID_BYTES));
            said.push('…');
        }
        if self.said.last() == Some(&said) {
            return;
        }
        self.said.push(said);
        let over = self.said.len().saturating_sub(SAID_KEPT);
        self.said.drain(..over);
    }

    pub fn settle(&mut self, settled: Settled) {
        if self.reader_of(settled.reading).is_some() {
            self.settled.push(settled);
        }
    }

    pub fn reopen(&mut self, settled: &Settled) {
        if let Some(at) = self.settled.iter().rposition(|other| other == settled) {
            self.settled.remove(at);
        }
    }

    pub fn told(&self) -> Vec<String> {
        let aim = (!self.aim.is_empty())
            .then(|| format!("The writer asked this full read to look at: {}", self.aim));
        let said = self.said.iter().rev();
        let settled = self.settled.iter().rev().filter_map(|settled| {
            let reader = self.reader_of(settled.reading)?.label();
            let about = match settled.words.as_str() {
                "" => String::new(),
                words => format!(" on “{words}”"),
            };
            let body = &settled.body;
            Some(match settled.how {
                How::Done => format!("{reader} noted{about}: {body} The writer marked it done."),
                How::OnPurpose => format!("{reader} noted{about}: {body} The writer meant it."),
                How::Skipped => format!("The writer turned down this fix: {body}"),
                How::Accepted => return None,
            })
        });
        aim.into_iter()
            .chain(said.map(|said| format!("The writer said: {said}")))
            .chain(settled)
            .collect()
    }
}

fn became(how: How) -> &'static str {
    match how {
        How::Done => "done",
        How::OnPurpose => "on purpose",
        How::Accepted => "accepted",
        How::Skipped => "skipped",
    }
}

pub(super) fn tally(mode: Mode, reads: usize, found: usize, open: usize) -> String {
    if reads == 0 {
        return format!("{}: not read", mode.label());
    }
    let thing = if mode == Mode::Proofread {
        "fix"
    } else {
        "note"
    };
    let reads = counted(reads, "read");
    let left = match (found, open) {
        (0, 0) => return format!("{}: {reads}, nothing to point out", mode.label()),
        (_, 0) => "all settled".to_string(),
        (_, open) => format!("{open} open"),
    };
    let found = counted(found.max(open), thing);
    format!("{}: {reads}, {found}, {left}", mode.label())
}

impl AssistantPanel {
    pub(super) fn full(&self) -> Option<&FullRead> {
        self.conversation()?.full.as_ref()
    }

    pub(super) fn start_full(&mut self, aim: String, cx: &mut Context<Self>) -> bool {
        let Some(editor) = self.editor.upgrade() else {
            return false;
        };
        let place = editor.read(cx).passage(AROUND_CARET);
        let full = FullRead::new(self.guess, aim.clone(), place);
        let Some(request) = full.request(aim) else {
            return false;
        };
        self.send_as(request, Some(full), cx)
    }

    pub(super) fn read_again(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.full().and_then(|full| full.request(String::new())) {
            self.send(request, cx);
        }
    }

    pub(super) fn call_next(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.full().map(|full| full.at) {
            self.go_to_reader(at + 1, cx);
        }
    }

    fn go_to_reader(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(was) = self.full().map(|full| full.at) else {
            return;
        };
        if self.running() {
            return;
        }
        self.with_full(cx, |full| full.at = at);
        let Some(request) = self.full().and_then(|full| full.request(String::new())) else {
            self.scroll.scroll_to_bottom();
            return;
        };
        if !self.send(request, cx) {
            self.with_full(cx, |full| full.at = was);
        }
    }

    pub(super) fn end_full(&mut self, cx: &mut Context<Self>) {
        if let Some(conversation) = self.conversations.get_mut(&self.name) {
            conversation.full = None;
            self.keep(&self.name, cx);
            self.placeholder(cx);
            cx.notify();
        }
    }

    pub(super) fn with_full(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut FullRead)) {
        let conversation = self.conversations.get_mut(&self.name);
        if let Some(full) = conversation.and_then(|c| c.full.as_mut()) {
            act(full);
            self.keep(&self.name, cx);
            self.placeholder(cx);
            cx.notify();
        }
    }

    pub(super) fn settled_in(&self, reading: i64) -> Vec<&Settled> {
        let full = self.full().filter(|full| {
            let reader = full.reader_of(reading);
            reader.is_some_and(|mode| mode != Mode::Proofread && full.reader() == Some(mode))
        });
        let all = full.map_or(&[][..], |full| full.settled.as_slice());
        all.iter().filter(|s| s.reading == reading).collect()
    }

    pub(super) fn render_settled(settled: &Settled, theme: &Theme) -> AnyElement {
        let c = theme.colors();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(c.hair)
            .px(px(11.))
            .py(px(8.))
            .text_color(c.muted_foreground)
            .child(
                icon(IconName::Check, 13., 2.)
                    .flex_none()
                    .text_color(c.primary),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(preview(&settled.body)),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(theme.companion_px(12.))
                    .child(became(settled.how)),
            )
            .into_any_element()
    }

    pub(super) fn render_steps(&self, theme: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let full = self.full()?;
        let c = theme.colors();
        let count = full.readers.len();
        let steps = full.readers.iter().enumerate().map(|(i, mode)| {
            let sign = if i < full.at {
                icon(IconName::Check, 12., 2.5)
                    .flex_none()
                    .text_color(c.primary)
                    .into_any_element()
            } else {
                let dot = div().flex_none().size(px(7.)).rounded_full();
                let dot = if i == full.at {
                    dot.bg(c.primary)
                } else {
                    dot.border_1().border_color(c.muted_foreground)
                };
                dot.into_any_element()
            };
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(5.))
                .when(i + 1 < count, gpui::Styled::flex_1)
                .child(sign)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .when(i != full.at, |name| name.text_color(c.muted_foreground))
                        .child(mode.label()),
                )
                .when(i + 1 < count, |step| {
                    step.child(div().flex_1().min_w(px(6.)).h(px(1.)).bg(c.hair).mr(px(6.)))
                })
        });
        Some(
            div()
                .debug_selector(|| "full-steps".into())
                .flex_none()
                .mx(px(12.))
                .mt(px(8.))
                .raised(theme)
                .rounded(px(9.))
                .pl(px(11.))
                .pr(px(5.))
                .py(px(3.))
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(theme.companion_px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .children(steps),
                )
                .child(
                    tb_btn("full-end", IconName::X, "End the full read")
                        .small()
                        .quiet()
                        .on_click(cx.listener(|panel, _, _, cx| {
                            if panel.running() {
                                panel.stop(cx);
                            }
                            panel.end_full(cx);
                        }))
                        .render(theme),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_turn(
        &self,
        shown: &[&Note],
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let full = self.full().filter(|_| !self.running())?;
        let act = |id: &'static str, label: String, kind: ButtonKind| {
            button(id, None, label, kind, true, theme)
        };
        let row = div()
            .debug_selector(|| "full-turn".into())
            .flex_none()
            .px(px(theme.layout().row_pad_x))
            .flex()
            .flex_wrap()
            .gap(px(6.));
        let items = self.conversation().map_or(&[][..], |c| c.items.as_slice());
        if full.reader().is_some() {
            let failed = matches!(items.last(), Some(Item::Failed(..)));
            let next = match full.readers.get(full.at + 1) {
                Some(next) => format!("Next: {}", next.label()),
                None => "Finish".into(),
            };
            let row = row
                .when(!failed, |row| {
                    row.child(
                        act("full-again", "Read again".into(), ButtonKind::Secondary)
                            .on_click(cx.listener(|panel, _, _, cx| panel.read_again(cx))),
                    )
                })
                .child(
                    act("full-next", next, ButtonKind::Primary)
                        .debug_selector(|| "full-next".into())
                        .on_click(cx.listener(|panel, _, _, cx| panel.call_next(cx))),
                );
            return Some(row.into_any_element());
        }
        let open = |mode: Mode| {
            let left = shown.iter();
            left.filter(|note| full.reader_of(note.reading) == Some(mode))
                .count()
        };
        let lines = full.readers.iter().map(|mode| {
            let found = items.iter().filter_map(|item| match item {
                Item::Reading(r) if full.reader_of(r.id) == Some(*mode) => Some(r.found),
                _ => None,
            });
            tally(*mode, full.rounds(*mode), found.sum(), open(*mode))
        });
        let left: usize = full.readers.iter().map(|mode| open(*mode)).sum();
        let end = match left {
            0 => "That's the full read.".to_string(),
            1 => "That's the full read. One note is still open.".to_string(),
            left => format!("That's the full read. {left} notes are still open."),
        };
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .px(px(theme.layout().row_pad_x))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .text_size(theme.companion_px(12.))
                        .text_color(theme.colors().muted_foreground)
                        .children(lines),
                )
                .child(div().px(px(theme.layout().row_pad_x)).child(end))
                .child(
                    row.when(left > 0, |row| {
                        let label = if left == 1 { "Show it" } else { "Show them" };
                        row.child(
                            act("full-open", label.into(), ButtonKind::Secondary).on_click(
                                cx.listener(|panel, _, _, cx| {
                                    panel.with_notes(cx, |notes, cx| notes.step(true, cx));
                                }),
                            ),
                        )
                    })
                    .child(
                        act(
                            "full-restart",
                            "Read all again".into(),
                            ButtonKind::Secondary,
                        )
                        .on_click(cx.listener(|panel, _, _, cx| panel.go_to_reader(0, cx))),
                    ),
                )
                .into_any_element(),
        )
    }
}
