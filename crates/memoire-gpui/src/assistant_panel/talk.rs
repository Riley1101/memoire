//! What has been said about one writing, and how it is drawn: questions and
//! answers, passages found elsewhere, what went wrong, and a place for each
//! reading's notes. Room is kept under a finished reply for what it cost, so
//! nothing moves when that shows. The last [`KEPT_TURNS`] turns are kept after a
//! restart ([`Saved`]), with passages cut to what is shown of them. A part that
//! can't be read back is said to be missing, and the rest is kept. The notes
//! themselves are the writing's (`open_notes.rs`).
//!
//! All that went into a reply is one [`Trail`], right after the question. Passages
//! found have their place in it; [`Item::Recall`] is only read back, from talks
//! kept before there was one.
//!
//! [`Item::AllNotes`] is where the writer asked to see every note. Only the last
//! one is a list, always of what is open now (`assistant_panel/found.rs`).

use super::*;
use crate::spent;
use memoire_ai::Turn;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

const STOPPED: &str = "Stopped.";
const UNREADABLE: &str = "This part of the conversation couldn't be read back.";
const CREDITS_URL: &str = "https://openrouter.ai/settings/credits";

const FEW_NOTES: &str = " Leave only the notes that matter most, three at most.";
const READ_BEFORE: &str = " You have read this before, and the writer has worked on it since. \
    Look at how it reads now. Don't repeat a note that is settled or still open. If nothing \
    new matters, leave no notes. You can't see the earlier version, \
    so don't say what changed. Finish with one sentence on what works as it stands.";

const FIXED_BEFORE: &str = " You have read this before, and the writer has worked on it since. \
    Look at how it reads now, and leave out any fix the writer turned down.";

const KEPT_TURNS: usize = 50;
const KEPT_PASSAGE: usize = 600;

pub(super) type Left = (i64, Remark, Position);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Topic {
    pub words: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Request {
    pub mode: Mode,
    pub typed: String,
    pub topic: Option<Topic>,
    #[serde(default)]
    pub round: usize,
}

impl Request {
    pub fn message(&self) -> String {
        if let Some(topic) = &self.topic {
            let about = match topic.words.as_str() {
                "" => String::new(),
                words => format!(" on “{words}”"),
            };
            return format!(
                "You left me this note{about}: “{}”\n\n{}",
                topic.body, self.typed
            );
        }
        let mut asked = match (self.mode, self.typed.as_str()) {
            (Mode::Chat, typed) => typed.to_string(),
            (mode, "") => companion::request_for(mode).to_string(),
            (mode, typed) => format!("{} In particular: {typed}", companion::request_for(mode)),
        };
        if self.round > 0 && self.mode != Mode::Proofread {
            asked.push_str(FEW_NOTES);
        }
        if self.round > 1 {
            asked.push_str(match self.mode {
                Mode::Proofread => FIXED_BEFORE,
                _ => READ_BEFORE,
            });
        }
        asked
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Reading {
    pub id: i64,
    pub mode: Mode,
    pub found: usize,
    pub known: usize,
    pub finished: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) enum Item {
    Asked(Request),
    Text(String),
    Question(String),
    Reading(Reading),
    Recall(String, Vec<Passage>),
    Trail(Trail),
    AllNotes,
    Status(String),
    Failed(Problem, String),
}

#[derive(Serialize, Deserialize)]
pub(super) struct Saved {
    #[serde(deserialize_with = "items")]
    items: Vec<Item>,
    #[serde(default, deserialize_with = "readable")]
    costs: Vec<(usize, Usage)>,
    #[serde(default, deserialize_with = "readable")]
    waiting: Vec<(i64, Remark)>,
    #[serde(default, deserialize_with = "maybe")]
    full: Option<FullRead>,
}

fn maybe<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<FullRead>, D::Error> {
    let saved = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(saved).unwrap_or_default())
}

fn items<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Item>, D::Error> {
    let saved = Vec::<serde_json::Value>::deserialize(deserializer)?.into_iter();
    Ok(saved
        .map(|item| {
            serde_json::from_value(item).unwrap_or_else(|_| Item::Status(UNREADABLE.into()))
        })
        .collect())
}

fn readable<'de, T: DeserializeOwned, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<T>, D::Error> {
    let saved = Vec::<serde_json::Value>::deserialize(deserializer)?.into_iter();
    Ok(saved
        .filter_map(|one| serde_json::from_value(one).ok())
        .collect())
}

fn unanswered(items: &[Item]) -> bool {
    matches!(
        items,
        [.., Item::Asked(_)] | [.., Item::Asked(_), Item::Trail(_)]
    )
}

#[derive(Default)]
pub(super) struct Conversation {
    pub items: Vec<Item>,
    pub waiting: Vec<Left>,
    pub running: Option<Task<()>>,
    pub last: Option<Request>,
    pub run: u64,
    pub full: Option<FullRead>,
    turn: i64,
    from: Option<Position>,
    used: Option<Usage>,
    broken_off: bool,
    costs: Vec<(usize, Usage)>,
}

impl Conversation {
    pub fn saved(&self) -> Saved {
        let asked = self.items.iter().enumerate().rev();
        let start = asked
            .filter(|(_, item)| matches!(item, Item::Asked(_)))
            .nth(KEPT_TURNS - 1)
            .map_or(0, |(at, _)| at);
        let mut items = self.items[start..].to_vec();
        for item in &mut items {
            match item {
                Item::Recall(_, passages) => {
                    for passage in passages {
                        let end = passage.text.floor_char_boundary(KEPT_PASSAGE);
                        passage.text.truncate(end);
                    }
                }
                Item::Trail(trail) => trail.kept(KEPT_PASSAGE),
                _ => {}
            }
        }
        let costs = self.costs.iter();
        let waiting = self.waiting.iter();
        Saved {
            items,
            costs: costs
                .filter_map(|(end, used)| Some((end.checked_sub(start)?, *used)))
                .collect(),
            waiting: waiting
                .map(|(reading, remark, _)| (*reading, remark.clone()))
                .collect(),
            full: self.full.clone(),
        }
    }

    pub fn from_saved(saved: Saved, from: Position) -> Self {
        let mut items = saved.items;
        for item in &mut items {
            if let Item::Trail(trail) = item {
                trail.close();
            }
        }
        if unanswered(&items) {
            items.push(Item::Status(STOPPED.into()));
        }
        let last = items.iter().rev().find_map(|item| match item {
            Item::Asked(request) => Some(request.clone()),
            _ => None,
        });
        let waiting = saved.waiting.into_iter();
        let mut talk = Self {
            items,
            costs: saved.costs,
            full: saved.full,
            last,
            waiting: waiting
                .map(|(reading, remark)| (reading, remark, from))
                .collect(),
            ..Self::default()
        };
        talk.forget_unread();
        talk
    }

    fn forget_unread(&mut self) {
        let Some(full) = &mut self.full else {
            return;
        };
        let nothing = |r: &Reading| !r.finished && r.found + r.known == 0;
        full.reads.retain(|(_, id)| {
            !self
                .items
                .iter()
                .any(|item| matches!(item, Item::Reading(r) if r.id == *id && nothing(r)))
        });
    }

    pub fn earlier(&self) -> Vec<Turn> {
        let mut turns: Vec<Turn> = Vec::new();
        let mut chatting = false;
        for item in &self.items {
            match item {
                Item::Asked(request) => {
                    chatting = request.mode == Mode::Chat;
                    if chatting {
                        turns.push(Turn {
                            asked: request.message(),
                            answered: String::new(),
                        });
                    }
                }
                Item::Text(said) | Item::Question(said) if chatting => {
                    if let Some(turn) = turns.last_mut() {
                        if !turn.answered.is_empty() {
                            turn.answered.push_str("\n\n");
                        }
                        turn.answered.push_str(said.trim());
                    }
                }
                _ => {}
            }
        }
        turns
    }

    pub fn ask(&mut self, request: Request, from: Position) {
        self.turn = chrono::Utc::now().timestamp_millis().max(self.turn + 1);
        self.from = Some(from);
        self.last = Some(request.clone());
        self.used = None;
        self.broken_off = false;
        let mode = request.mode;
        if let Some(full) = &mut self.full {
            if request.round > 0 {
                full.reads.push((mode, self.turn));
            } else if mode == Mode::Chat {
                full.say(match &request.topic {
                    Some(topic) => format!("on “{}”: {}", topic.body, request.typed),
                    None => request.typed.clone(),
                });
            }
        }
        self.items.push(Item::Asked(request));
        if mode != Mode::Chat {
            self.start_reading(mode);
        }
    }

    fn start_reading(&mut self, mode: Mode) {
        self.items.push(Item::Reading(Reading {
            id: self.turn,
            mode,
            found: 0,
            known: 0,
            finished: false,
        }));
    }

    fn trail(&mut self) -> &mut Trail {
        let asked = |item: &Item| matches!(item, Item::Asked(_));
        let turn = self.items.iter().rposition(asked).unwrap_or(0);
        let trail = |item: &Item| matches!(item, Item::Trail(_));
        let at = match self.items[turn..].iter().position(trail) {
            Some(at) => turn + at,
            None => {
                self.items.push(Item::Trail(Trail::default()));
                self.items.len() - 1
            }
        };
        match &mut self.items[at] {
            Item::Trail(trail) => trail,
            _ => unreachable!("it was just found or added"),
        }
    }

    fn close_trail(&mut self) {
        if let Some(Item::Trail(trail)) = self
            .items
            .iter_mut()
            .rev()
            .take_while(|item| !matches!(item, Item::Asked(_)))
            .find(|item| matches!(item, Item::Trail(_)))
        {
            trail.close();
        }
    }

    pub fn is_going(&self, trail: usize) -> bool {
        let Some(after) = self.items.get(trail + 1..) else {
            return false;
        };
        let speaking = !self.broken_off && matches!(after.last(), Some(Item::Text(_)));
        let asked = |item: &Item| matches!(item, Item::Asked(_));
        self.running.is_some() && !speaking && !after.iter().any(asked)
    }

    fn reading(&mut self, id: i64) -> Option<&mut Reading> {
        self.items.iter_mut().rev().find_map(|item| match item {
            Item::Reading(reading) if reading.id == id => Some(reading),
            _ => None,
        })
    }

    pub fn reads(&self, id: i64) -> bool {
        self.running.is_some() && self.turn == id
    }

    fn leave(&self, remark: Remark) -> Option<Left> {
        Some((self.turn, remark, self.from?))
    }

    pub fn receive(&mut self, event: AgentEvent) -> Option<Left> {
        match event {
            AgentEvent::Text { delta, .. } => {
                let blank = delta.trim().is_empty();
                match self.items.last_mut() {
                    Some(Item::Text(text)) => {
                        let apart = |c: char| c.is_whitespace();
                        if self.broken_off && !text.ends_with(apart) && !delta.starts_with(apart) {
                            text.push_str("\n\n");
                        }
                        text.push_str(&delta);
                    }
                    _ if blank => {}
                    _ => self.items.push(Item::Text(delta.trim_start().into())),
                }
                self.broken_off &= blank;
            }
            AgentEvent::Thought { delta } => {
                self.broken_off |= !delta.trim().is_empty();
                self.trail().think(&delta);
            }
            AgentEvent::Step(step) => {
                self.broken_off = true;
                self.trail().step(step);
            }
            AgentEvent::Note(note) => return self.leave(Remark::Note(note)),
            AgentEvent::Fix(fix) => return self.leave(Remark::Fix(fix)),
            AgentEvent::Question { text } => {
                if self.reading(self.turn).is_some() {
                    return self.leave(Remark::Question(text));
                }
                self.items.push(Item::Question(text));
            }
            AgentEvent::ListNotes => {
                if !self.just_listed() {
                    self.items.push(Item::AllNotes);
                }
            }
            AgentEvent::Usage(used) => self.used = Some(used),
            AgentEvent::Done => {
                self.running = None;
                if let Some(reading) = self.reading(self.turn) {
                    reading.finished = true;
                }
                self.close_trail();
                if unanswered(&self.items) {
                    self.items.push(Item::Status("Nothing to add.".into()));
                }
                self.settle();
            }
            AgentEvent::Error { message, problem } => self.fail(problem, message),
        }
        None
    }

    pub fn listed(&self) -> Option<usize> {
        let list = |item: &Item| matches!(item, Item::AllNotes);
        self.items.iter().rposition(list)
    }

    pub fn just_listed(&self) -> bool {
        let asked = |item: &Item| matches!(item, Item::Asked(_));
        self.listed() > self.items.iter().rposition(asked)
    }

    pub fn found(&mut self, id: i64, added: Added) {
        if added == Added::New && self.reading(id).is_none() {
            self.start_reading(Mode::Chat);
            if let Some(Item::Reading(reading)) = self.items.last_mut() {
                reading.id = id;
                reading.finished = true;
            }
        }
        if let Some(reading) = self.reading(id) {
            match added {
                Added::New => reading.found += 1,
                Added::Known => reading.known += 1,
                Added::Dropped => {}
            }
        }
    }

    pub fn fail(&mut self, problem: Problem, message: String) {
        self.running = None;
        self.close_trail();
        let turn = self.turn;
        self.items.retain(
            |item| !matches!(item, Item::Reading(r) if r.id == turn && r.found + r.known == 0),
        );
        if self.reading(turn).is_none()
            && let Some(full) = &mut self.full
        {
            full.reads.retain(|(_, id)| *id != turn);
        }
        self.items.push(Item::Failed(problem, message));
        self.settle();
    }

    fn settle(&mut self) {
        if let Some(used) = self.used.take() {
            self.costs.push((self.items.len().saturating_sub(1), used));
        }
    }

    pub fn cost_of(&self, item: usize) -> Option<(usize, Usage)> {
        let (end, used) = *self.costs.iter().find(|(end, _)| *end >= item)?;
        let asked = |item: &Item| matches!(item, Item::Asked(_));
        let reply = self.items.get(item..=end)?;
        (!reply.iter().any(asked)).then_some((end, used))
    }

    pub fn stop(&mut self) {
        if self.running.take().is_some() {
            self.close_trail();
            self.forget_unread();
            if self.reading(self.turn).is_none() {
                self.items.push(Item::Status(STOPPED.into()));
            }
        }
    }
}

impl AssistantPanel {
    pub(super) fn render_talk(
        &self,
        notes: Option<&OpenNotes>,
        shown: &[&Note],
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let items = self.conversation().map_or(&[][..], |c| c.items.as_slice());
        notes
            .and_then(|notes| self.render_earlier(notes, shown, theme, cx))
            .into_iter()
            .chain(items.iter().enumerate().map(|(i, item)| {
                let last = i + 1 == items.len();
                let drawn = match (item, notes) {
                    (Item::Reading(reading), Some(notes)) => {
                        self.render_reading(reading, notes, shown, theme, cx)
                    }
                    (Item::AllNotes, Some(notes)) => {
                        self.render_all_notes(i, notes, shown, theme, cx)
                    }
                    _ => self.render_item(i, item, last, theme, cx),
                };
                self.with_cost(i, drawn, theme, cx)
            }))
            .collect()
    }

    fn with_cost(
        &self,
        i: usize,
        item: AnyElement,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(conversation) = self.conversation() else {
            return item;
        };
        let Some((end, used)) = conversation.cost_of(i) else {
            return item;
        };
        let shown = self
            .hovered
            .and_then(|hovered| conversation.cost_of(hovered))
            .is_some_and(|(hovered, _)| hovered == end);
        div()
            .id(("reply", i))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(item)
            .when(i == end, |reply| {
                reply.child(
                    div()
                        .debug_selector(|| "reply-cost".into())
                        .px(px(theme.layout().row_pad_x))
                        .text_size(theme.companion_px(11.))
                        .line_height(theme.companion_px(14.))
                        .text_color(theme.colors().muted_foreground)
                        .when(!shown, |line| line.opacity(0.))
                        .child(spent::line(&used)),
                )
            })
            .on_hover(cx.listener(move |panel, over: &bool, _, cx| {
                if *over {
                    panel.hovered = Some(i);
                } else if panel.hovered == Some(i) {
                    panel.hovered = None;
                }
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_item(
        &self,
        i: usize,
        item: &Item,
        last: bool,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let c = theme.colors();
        let muted = c.muted_foreground;
        let text = |text: &str| {
            div()
                .flex_none()
                .px(px(theme.layout().row_pad_x))
                .child(text.trim_end().to_string())
        };
        match item {
            Item::Asked(request) => Self::render_asked(request, theme),
            Item::Text(reply) => text(reply).into_any_element(),
            Item::Status(status) => text(status).text_color(muted).into_any_element(),
            Item::Question(question) => card(i, theme).child(question.clone()).into_any_element(),
            Item::Reading(_) | Item::AllNotes => div().into_any_element(),
            Item::Trail(trail) => {
                let going = self.conversation().is_some_and(|c| c.is_going(i));
                if !going && trail.marks.is_empty() {
                    return div().into_any_element();
                }
                Self::render_trail(i, trail, going, theme, cx)
            }
            Item::Failed(problem, message) => {
                self.render_failed(*problem, message, last, theme, cx)
            }
            Item::Recall(query, passages) => div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    text(&match passages.len() {
                        0 => format!("Found nothing for “{query}”"),
                        _ => format!("Found for “{query}”"),
                    })
                    .text_color(muted),
                )
                .children(passages.iter().enumerate().map(|(n, passage)| {
                    Self::render_passage(format!("recall-{i}-{n}"), passage, theme, cx)
                }))
                .into_any_element(),
        }
    }

    pub(super) fn render_passage(
        id: String,
        passage: &Passage,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let writing = passage.writing.clone();
        let place = match passage.section.as_str() {
            "" => passage.title.clone(),
            section => format!("{} · {section}", passage.title),
        };
        card(SharedString::from(id), theme)
            .cursor_pointer()
            .child(
                div()
                    .text_size(theme.companion_px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(place),
            )
            .child(
                div()
                    .text_color(theme.colors().muted_foreground)
                    .child(preview(&passage.text)),
            )
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                cx.emit(if memoire_core::codex::is_codex_name(&writing) {
                    AssistantEvent::OpenEntry(writing.clone())
                } else {
                    AssistantEvent::OpenWriting(writing.clone())
                });
            }))
    }

    fn render_asked(request: &Request, theme: &Theme) -> AnyElement {
        let c = theme.colors();
        let label = (request.mode != Mode::Chat).then(|| match request.round {
            0 | 1 => request.mode.label().to_string(),
            _ => format!("{}, again", request.mode.label()),
        });
        div()
            .flex_none()
            .flex()
            .justify_end()
            .pl(px(32.))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .px(px(11.))
                    .py(px(7.))
                    .rounded(px(10.))
                    .bg(gpui::Hsla::from(c.primary).opacity(0.13))
                    .children(label.map(|label| {
                        div()
                            .text_size(theme.companion_px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.primary)
                            .child(label)
                    }))
                    .children(request.topic.as_ref().map(|topic| {
                        div()
                            .text_size(theme.companion_px(12.))
                            .text_color(c.muted_foreground)
                            .child(topic.quote())
                    }))
                    .when(!request.typed.is_empty(), |bubble| {
                        bubble.child(request.typed.clone())
                    }),
            )
            .into_any_element()
    }

    fn render_failed(
        &self,
        problem: Problem,
        message: &str,
        last: bool,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (what, why) = companion::explain(problem, message);
        let act = |id: &'static str, label: &'static str, kind: ButtonKind| {
            button(id, None, label, kind, true, theme)
        };
        let settings = |kind: ButtonKind| {
            act("talk-settings", "AI settings", kind).on_click(|_, window, cx| {
                window.dispatch_action(Box::new(crate::actions::OpenAiSettings), cx);
            })
        };
        let first = match problem {
            Problem::Credit => Some(
                act("talk-credit", "Add credit", ButtonKind::Primary)
                    .on_click(|_, _, cx| cx.open_url(CREDITS_URL)),
            ),
            Problem::Key | Problem::SignIn | Problem::CodexSignIn => {
                Some(settings(ButtonKind::Primary))
            }
            Problem::Busy
            | Problem::Offline
            | Problem::PlanLimit
            | Problem::ClaudeBusy
            | Problem::ClaudeOffline
            | Problem::CodexLimit
            | Problem::CodexBusy
            | Problem::CodexOffline => None,
            Problem::Other => Some(settings(ButtonKind::Secondary)),
        };
        card("talk-failed", theme)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(what))
            .child(div().text_color(theme.colors().muted_foreground).child(why))
            .when(last && !self.running(), |card| {
                card.child(
                    div().flex().gap(px(6.)).children(first).child(
                        act("talk-again", "Try again", ButtonKind::Secondary)
                            .on_click(cx.listener(|panel, _, _, cx| panel.try_again(cx))),
                    ),
                )
            })
            .into_any_element()
    }
}

impl Topic {
    pub fn quote(&self) -> String {
        preview(if self.words.is_empty() {
            &self.body
        } else {
            &self.words
        })
    }
}
