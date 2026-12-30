//! The companion: one conversation about the open writing. A message with no
//! reader picked is a question; a pill picks a reader for the next one, and
//! what it finds is a block of notes in the talk (`assistant_panel/found.rs`),
//! each marked on the page. Nothing here writes into the writing but a fix the
//! writer accepts.
//!
//! Each reply has a line that opens up to all that went into it
//! (`assistant_panel/trail.rs`).
//!
//! A full read has the readers follow one another, waiting for the writer after
//! each (`assistant_panel/full_read.rs`).
//!
//! Asked for the notes, it lists all that are open in one place in the talk, and
//! the blocks above say they are listed below.
//!
//! What a reply cost shows under it while the pointer is on it; Settings adds
//! them all up (`settings/usage.rs`).
//!
//! In a binder it also reads what the writer said about the book
//! (`codex/book.rs`), or about this piece of it, fresh from its file for each
//! message.
//!
//! Its text has a size of its own, set in Settings or with the text size
//! shortcuts while the cursor is in the panel; anywhere else those resize the
//! writing. A click on the talk puts the cursor in the box, but one on a note
//! leaves it on the page, so undoing a fix still works there.
//!
//! The shell keeps one panel for the whole window. Each writing has its own
//! conversation, which carries on while another writing is open and is there
//! again after a restart. It is saved when a message goes out and when its reply
//! ends. Notes that arrive while their writing is closed wait
//! for it to be opened again. A message not sent yet waits for its writing too.
//! The last conversation cleared can be put back from the panel until a new one
//! starts in its place.
//! Turning AI off or removing the key stops every run at once.

mod composer;
mod found;
mod full_read;
mod talk;
mod trail;

use editor_core::Position;
use gpui::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement, IntoElement, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, WeakEntity, Window, div, prelude::*,
    px,
};
use memoire_ai::notes::Remark;
use memoire_ai::{AgentEvent, AgentRequest, Assistant, Local, Mode, Passage, Problem, Usage};
use memoire_core::codex::{Book, BookScope};
use memoire_core::config::AiProvider;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use crate::actions::{LargerText, ResetText, SmallerText};
use crate::companion::{self, AROUND_CARET, preview, snapshot};
use crate::editor::{EditorView, Saved};
use crate::open_notes::{self, Added, Note, OpenNotes, Settling};
use crate::theme::{self, Theme};
use crate::toast::{self, Toast};
use crate::ui::field::{FieldEvent, TextField};
use crate::ui::{ButtonKind, Chrome, button, field_well};
use found::counted;
use full_read::FullRead;
use talk::{Conversation, Item, Request, Topic};
use trail::Trail;

const NEAR_BOTTOM: f32 = 48.;

pub enum AssistantEvent {
    OpenWriting(String),
    OpenEntry(String),
    Leave,
}

struct Draft {
    text: String,
    topic: Option<Topic>,
    reader: Option<Mode>,
    whole: bool,
}

fn followed(name: &str, from: &str, to: &str, folder: bool) -> Option<String> {
    if !folder {
        return (name == from).then(|| to.to_string());
    }
    let rest = name.strip_prefix(from)?;
    rest.starts_with('/').then(|| format!("{to}{rest}"))
}

pub struct AssistantPanel {
    assistant: Assistant,
    content_dir: Option<PathBuf>,
    book: Option<(BookScope, Book)>,
    name: String,
    editor: WeakEntity<EditorView>,
    notes: WeakEntity<OpenNotes>,
    conversations: HashMap<String, Conversation>,
    cleared: Option<(String, Conversation)>,
    drafts: HashMap<String, Draft>,
    reader: Option<Mode>,
    whole: bool,
    guess: Mode,
    all_readers: bool,
    topic: Option<Topic>,
    lit: Option<u64>,
    hovered: Option<usize>,
    runs: u64,
    field: Entity<TextField>,
    key: Entity<TextField>,
    engine: Option<AiProvider>,
    scroll: ScrollHandle,
    reveal: Rc<Cell<bool>>,
    _fields: [Subscription; 2],
    _writing: Vec<Subscription>,
}

impl EventEmitter<AssistantEvent> for AssistantPanel {}

impl Focusable for AssistantPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if crate::ai::available(cx) {
            self.field.focus_handle(cx)
        } else {
            self.key.focus_handle(cx)
        }
    }
}

impl AssistantPanel {
    pub fn new(content_dir: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| TextField::message("Ask about this writing", cx));
        let key = cx.new(|cx| TextField::secret("Paste your OpenRouter key", cx));
        let fields = [
            cx.subscribe_in(&field, window, |panel, _, event, _, cx| match event {
                FieldEvent::Submit => panel.submit(cx),
                FieldEvent::Cancel => cx.emit(AssistantEvent::Leave),
                _ => cx.notify(),
            }),
            cx.subscribe_in(&key, window, |panel, _, event, window, cx| match event {
                FieldEvent::Submit => panel.turn_on(window, cx),
                FieldEvent::Cancel => cx.emit(AssistantEvent::Leave),
                _ => cx.notify(),
            }),
        ];
        if let Some(sync) = crate::sync::sync(cx) {
            cx.observe(&sync, |panel, _, cx| {
                if !crate::ai::available(cx) {
                    panel.stop_all(cx);
                }
            })
            .detach();
        }
        for ai in crate::local_ai::all(cx) {
            cx.observe(&ai, |_, _, cx| cx.notify()).detach();
        }
        Self {
            assistant: companion::assistant(content_dir.clone()),
            content_dir,
            book: None,
            name: String::new(),
            editor: WeakEntity::new_invalid(),
            notes: WeakEntity::new_invalid(),
            conversations: HashMap::new(),
            cleared: None,
            drafts: HashMap::new(),
            reader: None,
            whole: false,
            guess: Mode::Story,
            all_readers: false,
            topic: None,
            lit: None,
            hovered: None,
            runs: 0,
            field,
            key,
            engine: None,
            scroll: ScrollHandle::new(),
            reveal: Rc::default(),
            _fields: fields,
            _writing: Vec::new(),
        }
    }

    pub fn show_writing(
        &mut self,
        name: String,
        editor: &Entity<EditorView>,
        notes: &Entity<OpenNotes>,
        cx: &mut Context<Self>,
    ) {
        self.read_book(&name);
        if !crate::ai::available(cx) {
            crate::local_ai::look(self.engine(cx), cx);
        }
        if self.name == name && self.notes.entity_id() == notes.entity_id() {
            return;
        }
        if self.name != name {
            self.swap_draft(&name, cx);
            self.hovered = None;
        }
        self.name = name;
        self.editor = editor.downgrade();
        self.notes = notes.downgrade();
        self.lit = notes.read(cx).current();
        self._writing = vec![
            cx.observe(editor, |_, _, cx| cx.notify()),
            cx.subscribe(editor, |panel, editor, _: &Saved, cx| {
                panel.guess = companion::craft(editor.read(cx));
            }),
            cx.observe(notes, |panel, notes, cx| {
                let lit = notes.read(cx).current();
                if panel.lit != lit {
                    panel.lit = lit;
                    panel.show_lit(cx);
                }
                cx.notify();
            }),
            cx.subscribe(notes, |panel, _, event: &Settling, cx| {
                panel.with_full(cx, |full| match event {
                    Settling::Settled(settled) => {
                        settled.iter().cloned().for_each(|s| full.settle(s));
                    }
                    Settling::Reopened(settled) => full.reopen(settled),
                });
            }),
        ];
        self.guess = companion::craft(editor.read(cx));
        if !self.conversations.contains_key(&self.name)
            && let Some(saved) = open_notes::load_talk(&self.name, cx)
        {
            let from = editor.read(cx).passage_start(AROUND_CARET);
            let talk = Conversation::from_saved(saved, from);
            self.conversations.insert(self.name.clone(), talk);
        }
        self.deliver(cx);
        self.placeholder(cx);
        self.scroll.scroll_to_bottom();
        self.show_lit(cx);
        cx.notify();
    }

    fn swap_draft(&mut self, next: &str, cx: &mut Context<Self>) {
        let text = self.field.read(cx).text().to_string();
        let (topic, reader) = (self.topic.take(), self.reader.take());
        let whole = std::mem::take(&mut self.whole);
        if !text.trim().is_empty() {
            let draft = Draft {
                text,
                topic,
                reader,
                whole,
            };
            self.drafts.insert(self.name.clone(), draft);
        }
        let draft = self.drafts.remove(next);
        let (text, topic, reader, whole) = draft.map_or_else(Default::default, |draft| {
            (draft.text, draft.topic, draft.reader, draft.whole)
        });
        self.field.update(cx, |field, cx| field.set_text(&text, cx));
        self.pick(reader, cx);
        self.topic = topic;
        self.whole = whole;
        self.placeholder(cx);
    }

    fn read_book(&mut self, writing: &str) {
        self.book = self.content_dir.as_deref().and_then(|dir| {
            let scope = BookScope::for_writing(dir, writing)?;
            let book = Book::load(dir, &scope).ok()?;
            Some((scope, book))
        });
    }

    fn book_link(&self) -> Option<String> {
        self.book.as_ref().map(|(scope, _)| scope.page())
    }

    fn deliver(&mut self, cx: &mut Context<Self>) {
        let Some(notes) = self.notes.upgrade() else {
            return;
        };
        let Some(conversation) = self.conversations.get_mut(&self.name) else {
            return;
        };
        let waiting = std::mem::take(&mut conversation.waiting);
        if waiting.is_empty() {
            return;
        }
        for (reading, remark, from) in waiting {
            let added = notes.update(cx, |notes, cx| notes.add(remark, reading, from, cx));
            conversation.found(reading, added);
        }
        let name = self.name.clone();
        self.keep(&name, cx);
    }

    fn keep(&self, name: &str, cx: &App) {
        let saved = self.conversations.get(name).map(Conversation::saved);
        open_notes::save_talk(name, saved.as_ref(), cx);
    }

    fn conversation(&self) -> Option<&Conversation> {
        self.conversations.get(&self.name)
    }

    fn running(&self) -> bool {
        self.conversation().is_some_and(|c| c.running.is_some())
    }

    fn pick(&mut self, reader: Option<Mode>, cx: &mut Context<Self>) {
        self.reader = reader;
        self.whole = false;
        if reader.is_some() {
            self.topic = None;
        }
        self.placeholder(cx);
        cx.notify();
    }

    fn pick_whole(&mut self, on: bool, cx: &mut Context<Self>) {
        self.pick(None, cx);
        self.whole = on;
        if on {
            self.topic = None;
        }
        self.placeholder(cx);
    }

    fn placeholder(&self, cx: &mut Context<Self>) {
        let text = if self.topic.is_some() {
            "Reply to this note"
        } else if self.reader.is_some() || self.whole {
            "Anything to look for? (optional)"
        } else if self.full().is_some_and(|full| full.reader().is_some()) {
            "Say what you think"
        } else {
            "Ask about this writing"
        };
        self.field
            .update(cx, |field, cx| field.set_placeholder(text, cx));
    }

    fn reply(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((words, body)) = self
            .notes
            .upgrade()
            .and_then(|notes| notes.read(cx).about(id, cx))
        else {
            return;
        };
        self.reader = None;
        self.whole = false;
        self.topic = Some(Topic { words, body });
        self.placeholder(cx);
        self.field.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let typed = self.field.read(cx).text().trim().to_string();
        if typed.is_empty() && self.reader.is_none() && !self.whole {
            return;
        }
        let sent = if self.whole {
            self.start_full(typed, cx)
        } else {
            let request = Request {
                mode: self.reader.unwrap_or(Mode::Chat),
                typed,
                topic: self.topic.clone(),
                round: 0,
            };
            self.send(request, cx)
        };
        if sent {
            self.field.update(cx, |field, cx| field.set_text("", cx));
            self.topic = None;
            self.all_readers = false;
            self.pick(None, cx);
        }
    }

    pub fn read_as(&mut self, mode: Mode, cx: &mut Context<Self>) {
        let request = Request {
            mode,
            typed: String::new(),
            topic: None,
            round: 0,
        };
        if !self.send(request, cx) {
            self.pick(Some(mode), cx);
        }
    }

    fn send(&mut self, request: Request, cx: &mut Context<Self>) -> bool {
        self.send_as(request, None, cx)
    }

    fn send_as(
        &mut self,
        request: Request,
        begins: Option<FullRead>,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(editor), Some(notes)) = (self.editor.upgrade(), self.notes.upgrade()) else {
            return false;
        };
        if self.running() || !crate::ai::available(cx) {
            return false;
        }
        let name = self.name.clone();
        self.read_book(&name);
        let editor = editor.read(cx);
        let mut from = editor.passage_start(AROUND_CARET);
        let mut context = snapshot(&self.name, editor);
        let same = self
            .full()
            .filter(|_| request.round > 0 && begins.is_none());
        if let Some(full) = same {
            from = editor.start_of(full.place);
            context.window = editor.text_of(full.place);
            context.selection = None;
        }
        if let Some((_, book)) = &self.book {
            context.style = book.style();
            context.book = book.facts();
        }
        if request.mode != Mode::Chat && context.passage().trim().is_empty() {
            toast::show(Toast::error("There's nothing written here to read yet"), cx);
            return false;
        }
        context.notes = notes
            .read(cx)
            .shown(cx)
            .iter()
            .map(|note| match note.words() {
                "" => note.body().to_string(),
                words => format!("on “{words}”: {}", note.body()),
            })
            .collect();
        context.meant = notes.read(cx).meant(cx);

        let conversation = self.conversations.entry(self.name.clone()).or_default();
        if begins.is_some() {
            conversation.full = begins;
        }
        if let Some(full) = &conversation.full {
            context.full_read = full.told();
        }
        let earlier = if request.mode == Mode::Chat {
            conversation.earlier()
        } else {
            Vec::new()
        };
        conversation.ask(request.clone(), from);
        self.scroll.scroll_to_bottom();
        cx.notify();
        let settings = match companion::settings(cx) {
            Ok(settings) => settings,
            Err(error) => {
                let local = Local::of(crate::ai::answers(cx));
                let problem = local.map_or(Problem::Key, |_| Problem::Other);
                conversation.fail(problem, error.to_string());
                self.keep(&name, cx);
                if let Some(which) = local {
                    crate::local_ai::check(which, cx);
                }
                return true;
            }
        };
        let mut run = self.assistant.run(
            settings,
            AgentRequest {
                mode: request.mode,
                message: request.message(),
                context,
                earlier,
            },
        );
        self.runs += 1;
        let id = self.runs;
        conversation.run = id;
        conversation.running = Some(cx.spawn(async move |panel, cx| {
            while let Some(event) = run.next().await {
                let last = matches!(event, AgentEvent::Done | AgentEvent::Error { .. });
                let heard = panel.update(cx, |panel, cx| {
                    if let Some(name) = panel.name_of(id) {
                        panel.receive(&name, event, cx);
                    }
                });
                if last || heard.is_err() {
                    break;
                }
            }
        }));
        self.keep(&name, cx);
        true
    }

    fn try_again(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.conversation().and_then(|c| c.last.clone()) {
            self.send(request, cx);
        }
    }

    fn receive(&mut self, name: &str, event: AgentEvent, cx: &mut Context<Self>) {
        let Some(conversation) = self.conversations.get_mut(name) else {
            return;
        };
        let signed_out = match event {
            AgentEvent::Error { problem, .. } => match problem {
                Problem::SignIn => Some(Local::Claude),
                Problem::CodexSignIn => Some(Local::Codex),
                _ => None,
            },
            _ => None,
        };
        let listing = matches!(event, AgentEvent::ListNotes);
        let step = matches!(event, AgentEvent::Step(_));
        let ended = matches!(event, AgentEvent::Done | AgentEvent::Error { .. });
        let left = self.scroll.max_offset().y + self.scroll.offset().y;
        if let Some((reading, remark, from)) = conversation.receive(event) {
            match self.notes.upgrade().filter(|_| name == self.name) {
                Some(notes) => {
                    let added = notes.update(cx, |notes, cx| notes.add(remark, reading, from, cx));
                    conversation.found(reading, added);
                }
                None => conversation.waiting.push((reading, remark, from)),
            }
        }
        if ended {
            self.keep(name, cx);
        }
        if let Some(which) = signed_out {
            crate::local_ai::check(which, cx);
        }
        if name == self.name {
            let list = self.conversation().filter(|c| c.just_listed());
            let list = list.and_then(Conversation::listed);
            if left <= px(NEAR_BOTTOM) {
                match list {
                    Some(at) if listing => self.scroll.scroll_to_top_of_item(at),
                    Some(_) if step => {}
                    _ => self.scroll.scroll_to_bottom(),
                }
            }
            cx.notify();
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(conversation) = self.conversations.get_mut(&self.name) {
            conversation.stop();
            self.keep(&self.name, cx);
            cx.notify();
        }
    }

    fn stop_all(&mut self, cx: &mut Context<Self>) {
        self.stop_where(|_| true, cx);
        cx.notify();
    }

    fn stop_where(&mut self, which: impl Fn(&str) -> bool, cx: &App) {
        let running = |(name, talk): (&String, &Conversation)| {
            (talk.running.is_some() && which(name)).then(|| name.clone())
        };
        let names: Vec<String> = self.conversations.iter().filter_map(running).collect();
        for name in names {
            if let Some(conversation) = self.conversations.get_mut(&name) {
                conversation.stop();
            }
            self.keep(&name, cx);
        }
    }

    pub fn stop_inside(&mut self, path: &str, folder: bool, cx: &App) {
        self.stop_where(|name| followed(name, path, "", folder).is_some(), cx);
    }

    pub fn synced(&mut self) {
        self.cleared = None;
        self.conversations.retain(|_, talk| talk.running.is_some());
    }

    pub fn renamed(&mut self, from: &str, to: &str, folder: bool) {
        let follow = |name: &str| followed(name, from, to, folder);
        self.drafts = std::mem::take(&mut self.drafts)
            .into_iter()
            .map(|(name, draft)| (follow(&name).unwrap_or(name), draft))
            .collect();
        self.conversations = std::mem::take(&mut self.conversations)
            .into_iter()
            .map(|(name, conversation)| (follow(&name).unwrap_or(name), conversation))
            .collect();
        if let Some((name, _)) = &mut self.cleared
            && let Some(new) = follow(name)
        {
            *name = new;
        }
        if let Some(name) = follow(&self.name) {
            self.name = name;
        }
        let name = self.name.clone();
        self.read_book(&name);
    }

    fn name_of(&self, run: u64) -> Option<String> {
        self.conversations
            .iter()
            .find(|(_, conversation)| conversation.run == run)
            .map(|(name, _)| name.clone())
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        let Some(conversation) = self.conversations.remove(&self.name) else {
            return;
        };
        self.cleared = Some((self.name.clone(), conversation));
        self.hovered = None;
        self.topic = None;
        self.keep(&self.name, cx);
        self.placeholder(cx);
        cx.notify();
    }

    fn can_put_back(&self) -> bool {
        self.conversation().is_none()
            && self
                .cleared
                .as_ref()
                .is_some_and(|(name, _)| *name == self.name)
    }

    fn put_back(&mut self, cx: &mut Context<Self>) {
        if !self.can_put_back() {
            return;
        }
        let Some((name, conversation)) = self.cleared.take() else {
            return;
        };
        self.conversations.insert(name.clone(), conversation);
        self.keep(&name, cx);
        self.placeholder(cx);
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn resize_text(&mut self, resize: impl FnOnce(&mut App), cx: &mut Context<Self>) {
        let left = self.scroll.max_offset().y + self.scroll.offset().y;
        resize(cx);
        if left <= px(NEAR_BOTTOM) {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn engine(&self, cx: &App) -> AiProvider {
        self.engine.unwrap_or_else(|| crate::ai::suggested(cx))
    }

    fn turn_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let engine = self.engine(cx);
        if engine == AiProvider::OpenRouter && !self.save_key(cx) {
            return;
        }
        if !crate::ai::ready(engine, cx) {
            return;
        }
        if let Some(sync) = crate::sync::sync(cx) {
            sync.update(cx, |sync, cx| {
                sync.set_ai_provider(engine, cx);
                sync.set_ai_enabled(true, cx);
            });
        }
        self.engine = None;
        self.field.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn save_key(&mut self, cx: &mut Context<Self>) -> bool {
        let key = self.key.read(cx).text().trim().to_string();
        if !key.is_empty() {
            if let Err(error) = memoire_ai::provider::save_key(&key) {
                toast::error("Couldn't save the key", error.to_string(), cx);
                return false;
            }
            self.key.update(cx, |field, cx| field.set_text("", cx));
        }
        true
    }
}

fn card(id: impl Into<gpui::ElementId>, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .raised(theme)
        .flex()
        .flex_col()
        .gap(px(6.))
        .p(px(10.))
        .rounded(px(10.))
}

impl Render for AssistantPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let ready = crate::ai::available(cx);
        let notes = self.notes.upgrade();
        let notes = notes.as_ref().map(|notes| notes.read(cx));
        let shown = notes.map(|notes| notes.shown(cx)).unwrap_or_default();
        let blocks = self.render_talk(notes, &shown, &theme, cx);
        let empty = blocks.is_empty();
        let muted = theme.colors().muted_foreground;
        let untold = self
            .book
            .as_ref()
            .is_some_and(|(_, book)| book.is_blank())
            .then(|| {
                self.render_book_link(
                    "Tell it about this book so it knows what's on purpose.",
                    &theme,
                    cx,
                )
            })
            .flatten();
        let strip = notes.and_then(|notes| Self::render_strip(notes, &shown, &theme, cx));
        let steps = self.render_steps(&theme, cx);
        let stripped = strip.is_some();
        let turn = self.render_turn(&shown, &theme, cx);
        div()
            .id("assistant-panel")
            .on_action(cx.listener(|panel, _: &LargerText, _, cx| {
                panel.resize_text(|cx| theme::step_companion_size(1., cx), cx);
            }))
            .on_action(cx.listener(|panel, _: &SmallerText, _, cx| {
                panel.resize_text(|cx| theme::step_companion_size(-1., cx), cx);
            }))
            .on_action(cx.listener(|panel, _: &ResetText, _, cx| {
                panel.resize_text(theme::reset_companion_size, cx);
            }))
            .text_size(theme.companion_px(13.))
            .line_height(theme.companion_px(18.))
            .size_full()
            .flex()
            .flex_col()
            .children(steps)
            .children(strip)
            .child(
                div()
                    .id("assistant-conversation")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(12.))
                    .pt(px(4.))
                    .when(!stripped, |talk| talk.mt(px(8.)))
                    .on_click(cx.listener(|panel, _, window, cx| {
                        panel.focus_handle(cx).focus(window, cx);
                    }))
                    .children(blocks)
                    .children(turn)
                    .when(empty && ready, |talk| {
                        talk.justify_end().child(
                            div()
                                .px(px(theme.layout().row_pad_x))
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(theme.companion_px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("What are you working out?"),
                                )
                                .child(div().text_color(muted).child(format!(
                                    "Ask anything about this writing or your library, or pick a \
                                     reader below. It won't write for you. What it reads is sent \
                                     to {}.",
                                    crate::ai::goes_to(cx)
                                )))
                                .children(untold),
                        )
                    })
                    .when(self.can_put_back(), |talk| {
                        talk.child(Self::render_put_back(&theme, cx))
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(12.))
                    .pt(px(4.))
                    .pb(px(12.))
                    .child(if ready {
                        self.render_composer(&theme, cx)
                    } else {
                        self.render_set_up(&theme, cx)
                    }),
            )
    }
}

#[cfg(test)]
mod tests;
