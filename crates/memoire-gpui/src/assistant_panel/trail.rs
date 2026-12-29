//! How a reply came about: the model's thinking, every tool it used and what was
//! made ready for it, in the order they happened. In the talk it is one quiet
//! line, saying what goes on now and afterwards what was looked at; a click
//! opens the whole trail.
//!
//! Thinking is shown as it came, with no check on it, so it is never open by
//! itself. It isn't kept after a restart; the steps are. Neither is sent back to
//! the model.

use super::*;
use crate::icons::{IconName, icon};
use memoire_ai::{Step, StepEnd, StepKind};
use serde::{Deserialize, Serialize};

const CUT_SHORT: &str = "Stopped";
const ABOUT_CHARS: usize = 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) enum Mark {
    Thought(String),
    Step(Step),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Trail {
    pub marks: Vec<Mark>,
    #[serde(skip)]
    pub open: bool,
}

impl Trail {
    pub fn think(&mut self, delta: &str) {
        match self.marks.last_mut() {
            Some(Mark::Thought(thought)) => thought.push_str(delta),
            _ if delta.trim().is_empty() => {}
            _ => self.marks.push(Mark::Thought(delta.trim_start().into())),
        }
    }

    pub fn step(&mut self, step: Step) {
        let known = self.marks.iter_mut().rev().find_map(|mark| match mark {
            Mark::Step(known) if known.id == step.id => Some(known),
            _ => None,
        });
        match known {
            Some(known) => *known = step,
            None => self.marks.push(Mark::Step(step)),
        }
    }

    fn steps(&self) -> impl DoubleEndedIterator<Item = &Step> {
        self.marks.iter().filter_map(|mark| match mark {
            Mark::Step(step) => Some(step),
            Mark::Thought(_) => None,
        })
    }

    pub fn close(&mut self) {
        for mark in &mut self.marks {
            if let Mark::Step(step) = mark
                && step.end.is_none()
            {
                step.end = Some(StepEnd {
                    detail: CUT_SHORT.into(),
                    ..StepEnd::default()
                });
            }
        }
    }

    pub fn kept(&mut self, passage_chars: usize) {
        self.marks.retain(|mark| matches!(mark, Mark::Step(_)));
        for mark in &mut self.marks {
            if let Mark::Step(Step { end: Some(end), .. }) = mark {
                for passage in &mut end.passages {
                    let cut = passage.text.floor_char_boundary(passage_chars);
                    passage.text.truncate(cut);
                }
            }
        }
    }

    pub fn now(&self) -> String {
        let going = self.steps().rev().find(|step| step.end.is_none());
        going.map_or_else(|| "Thinking…".into(), |step| format!("{}…", going_on(step)))
    }

    pub fn summary(&self) -> String {
        let did = |kind: StepKind| {
            let worked = |step: &&Step| step.end.as_ref().is_some_and(|end| end.worked);
            self.steps()
                .filter(|step| step.kind == kind)
                .filter(worked)
                .count()
        };
        let mut parts: Vec<String> = Vec::new();
        match did(StepKind::Sheet) {
            0 => {}
            1 => parts.push("read 1 sheet".into()),
            n => parts.push(format!("read {n} sheets")),
        }
        for (kind, what) in [
            (StepKind::Recall, "searched your library"),
            (StepKind::Continuity, "checked the codex"),
            (StepKind::Echoes, "counted repeats"),
            (StepKind::Notes, "listed your notes"),
        ] {
            if did(kind) > 0 {
                parts.push(what.into());
            }
        }
        if parts.is_empty() {
            let thought = self.marks.iter().any(|m| matches!(m, Mark::Thought(_)));
            parts.push(
                if thought {
                    "thought it over"
                } else {
                    "how it got here"
                }
                .into(),
            );
        }
        let line = parts.join(", ");
        let mut chars = line.chars();
        chars.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(chars).collect()
        })
    }
}

fn quoted(step: &Step) -> String {
    let about = step.about.split_whitespace().collect::<Vec<_>>().join(" ");
    match about.char_indices().nth(ABOUT_CHARS) {
        Some((end, _)) => format!("“{}…”", about[..end].trim_end()),
        None => format!("“{about}”"),
    }
}

fn going_on(step: &Step) -> String {
    match step.kind {
        StepKind::Page => format!("Reading {}", step.about),
        StepKind::Library => "Catching up on your library".into(),
        StepKind::Note => "Leaving a note".into(),
        StepKind::Ask => "Asking you a question".into(),
        StepKind::Fix => "Proposing a fix".into(),
        StepKind::Echoes => "Counting repeated words".into(),
        StepKind::Continuity => "Checking against the codex".into(),
        StepKind::Sheet => format!("Reading the sheet for {}", step.about),
        StepKind::Recall => format!("Searching your library for {}", quoted(step)),
        StepKind::Notes => "Gathering your notes".into(),
    }
}

pub(super) fn told(step: &Step) -> String {
    let Some(end) = &step.end else {
        return format!("{}…", going_on(step));
    };
    if !end.worked {
        return match step.kind {
            StepKind::Page => format!("Tried to read {}", step.about),
            StepKind::Library => "Couldn't search your library".into(),
            StepKind::Note => format!("Tried to leave a note on {}", quoted(step)),
            StepKind::Ask => "Tried to ask you a question".into(),
            StepKind::Fix => format!("Tried to fix {}", quoted(step)),
            StepKind::Echoes => "Tried to count repeated words".into(),
            StepKind::Continuity => "Tried to check against the codex".into(),
            StepKind::Sheet => format!("Looked for a sheet for {}", step.about),
            StepKind::Recall => format!("Tried to search your library for {}", quoted(step)),
            StepKind::Notes => "Tried to list your notes".into(),
        };
    }
    match step.kind {
        StepKind::Page => format!("Read {}", step.about),
        StepKind::Library => "Caught up on your library".into(),
        StepKind::Note => format!("Left a note on {}", quoted(step)),
        StepKind::Ask => format!("Asked {}", quoted(step)),
        StepKind::Fix => format!("Proposed a fix to {}", quoted(step)),
        StepKind::Echoes => "Counted repeated words".into(),
        StepKind::Continuity => "Checked against the codex".into(),
        StepKind::Sheet => format!("Read the sheet for {}", step.about),
        StepKind::Recall => format!("Searched your library for {}", quoted(step)),
        StepKind::Notes => "Listed your notes".into(),
    }
}

fn detail(end: &StepEnd) -> Option<String> {
    let detail = end.detail.replace('\'', "’");
    let mut chars = detail.chars();
    let first = chars.next()?;
    Some(first.to_uppercase().chain(chars).collect())
}

fn glyph(kind: StepKind) -> IconName {
    match kind {
        StepKind::Page => IconName::FileText,
        StepKind::Library => IconName::RefreshCw,
        StepKind::Note => IconName::MessageSquareText,
        StepKind::Ask => IconName::HelpCircle,
        StepKind::Fix => IconName::SpellCheck,
        StepKind::Echoes => IconName::TextSearch,
        StepKind::Continuity => IconName::GitCompare,
        StepKind::Sheet => IconName::BookUser,
        StepKind::Recall => IconName::Search,
        StepKind::Notes => IconName::List,
    }
}

impl AssistantPanel {
    fn unfold(&mut self, i: usize, cx: &mut Context<Self>) {
        let conversation = self.conversations.get_mut(&self.name);
        if let Some(Item::Trail(trail)) = conversation.and_then(|c| c.items.get_mut(i)) {
            trail.open = !trail.open;
            cx.notify();
        }
    }

    pub(super) fn render_trail(
        i: usize,
        trail: &Trail,
        going: bool,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let muted = c.muted_foreground;
        let chevron = if trail.open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let over = c.foreground;
        let line = div()
            .id(("trail", i))
            .debug_selector(|| "trail-line".into())
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .text_size(theme.companion_px(12.))
            .line_height(theme.companion_px(16.))
            .text_color(muted)
            .hover(move |line| line.text_color(over))
            .when(going, |line| {
                line.child(div().flex_none().size(px(7.)).rounded_full().bg(c.primary))
            })
            .child(div().min_w_0().truncate().child(if going {
                trail.now()
            } else {
                trail.summary()
            }))
            .child(icon(chevron, 12., 2.).flex_none().text_color(muted))
            .on_click(cx.listener(move |panel, _, _, cx| {
                cx.stop_propagation();
                panel.unfold(i, cx);
            }));
        let marks = trail.marks.len();
        div()
            .flex_none()
            .px(px(theme.layout().row_pad_x))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(line)
            .when(trail.open && marks > 0, |all| {
                all.child(
                    div()
                        .debug_selector(|| "trail-marks".into())
                        .flex()
                        .flex_col()
                        .children(trail.marks.iter().enumerate().map(|(n, mark)| {
                            Self::render_mark((i, n), mark, n + 1 == marks, theme, cx)
                        })),
                )
            })
            .into_any_element()
    }

    fn render_mark(
        (i, n): (usize, usize),
        mark: &Mark,
        last: bool,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let muted = c.muted_foreground;
        let (sign, body) = match mark {
            Mark::Thought(thought) => (
                IconName::Brain,
                div()
                    .text_color(muted)
                    .child(thought.trim_end().to_string()),
            ),
            Mark::Step(step) => (glyph(step.kind), Self::render_step((i, n), step, theme, cx)),
        };
        div()
            .flex()
            .gap(px(8.))
            .child(
                div()
                    .flex_none()
                    .w(px(14.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(3.))
                    .child(
                        div()
                            .h(theme.companion_px(18.))
                            .flex()
                            .items_center()
                            .child(icon(sign, 13., 2.).text_color(muted)),
                    )
                    .when(!last, |rail| {
                        rail.child(div().flex_1().w(px(1.)).bg(c.hair))
                    }),
            )
            .child(body.flex_1().min_w_0().when(!last, |body| body.pb(px(9.))))
            .into_any_element()
    }

    fn render_step(
        (i, n): (usize, usize),
        step: &Step,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let c = theme.colors();
        let end = step.end.as_ref();
        let title = div()
            .id(SharedString::from(format!("step-{i}-{n}")))
            .child(told(step));
        let title = match end.and_then(|end| end.entry.clone()) {
            Some(entry) => title
                .cursor_pointer()
                .text_color(c.primary)
                .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    cx.emit(AssistantEvent::OpenEntry(entry.clone()));
                })),
            None => title,
        };
        let passages = end.map_or(&[][..], |end| end.passages.as_slice());
        div()
            .flex()
            .flex_col()
            .child(title)
            .children(end.and_then(detail).map(|detail| {
                div()
                    .text_size(theme.companion_px(12.))
                    .line_height(theme.companion_px(16.))
                    .text_color(c.muted_foreground)
                    .child(detail)
            }))
            .when(!passages.is_empty(), |body| {
                body.child(div().pt(px(6.)).flex().flex_col().gap(px(6.)).children(
                    passages.iter().enumerate().map(|(at, passage)| {
                        let id = format!("step-{i}-{n}-{at}");
                        Self::render_passage(id, passage, theme, cx)
                    }),
                ))
            })
    }
}
