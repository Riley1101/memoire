//! The companion in the margin: its notes beside the words they are about.
//!
//! The Read button on the toolbar asks for a reading; the notes arrive as
//! cards in the page's right margin, level with their words, or as dots where
//! there's no room for cards. A fix is accepted or skipped, a note replied to
//! or marked done, and what is left open is there again after a restart.
//!
//! It belongs to one open writing: leaving the writing stops a reading that
//! is still going. Nothing is read unless the writer asks.

mod cards;
mod place;
mod read_menu;

use editor_core::Position;
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, Focusable, Global, Pixels, Point, Subscription,
    Task, Window, prelude::*,
};
use memoire_ai::index::Index;
use memoire_ai::notes::{NoteStore, Remark, SavedNote, SavedNotes};
use memoire_ai::{AgentEvent, AgentRequest, Assistant, Mode, Problem};
use std::path::PathBuf;

use crate::companion::{settings, snapshot};
use crate::editor::{EditorView, MarkHit, Saved};
use crate::toast::{self, Toast};
use crate::ui::field::{FieldEvent, TextField};

pub enum MarginEvent {
    Ask,
    Reply { words: String, body: String },
}

struct Note {
    id: u64,
    remark: Remark,
}

impl Note {
    fn words(&self) -> &str {
        match &self.remark {
            Remark::Note(note) => first_line(&note.anchor),
            Remark::Fix(fix) => &fix.original,
            Remark::Question(_) | Remark::Overall(_) => "",
        }
    }

    fn body(&self) -> &str {
        match &self.remark {
            Remark::Note(note) => &note.body,
            Remark::Fix(fix) => &fix.reason,
            Remark::Question(text) | Remark::Overall(text) => text,
        }
    }
}

struct Reading {
    mode: Mode,
    from: Position,
    found: usize,
    said: String,
    _task: Task<()>,
}

#[derive(Clone, PartialEq)]
enum Popup {
    Choose,
    SetUp,
    Failed(Problem, String),
}

#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    AllClear,
    NothingFound,
}

pub struct Margin {
    name: String,
    editor: Entity<EditorView>,
    assistant: Assistant,
    notes: Vec<Note>,
    skipped: Vec<(String, String)>,
    current: Option<u64>,
    reading: Option<Reading>,
    outcome: Option<Outcome>,
    popup: Option<Popup>,
    popup_closed_at: Option<Point<Pixels>>,
    craft: Option<Mode>,
    last_mode: Mode,
    key: Entity<TextField>,
    hidden: bool,
    pane: f32,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<MarginEvent> for Margin {}

struct Saves(NoteStore);

impl Global for Saves {}

pub fn init(cx: &mut App) {
    let Some(path) = NoteStore::default_path() else {
        return;
    };
    match NoteStore::open(&path) {
        Ok(store) => cx.set_global(Saves(store)),
        Err(error) => eprintln!("The companion's notes won't be kept: {error}"),
    }
}

pub fn renamed(from: &str, to: &str, folder: bool, cx: &App) {
    if let Some(Saves(store)) = cx.try_global::<Saves>()
        && let Err(error) = store.rename(from, to, folder)
    {
        eprintln!("The companion's notes on {from} didn't follow its new name: {error}");
    }
}

fn first_line(text: &str) -> &str {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
}

fn request_for(mode: Mode) -> &'static str {
    match mode {
        Mode::Proofread => "Proofread this.",
        Mode::Clarity => "Where might a reader get lost?",
        Mode::Story => "Read this as a story, and check it against the codex.",
        Mode::Poem => "Read this as a poem.",
        Mode::Essay => "Read this as an essay.",
        Mode::Notes | Mode::Chat => "Read this.",
    }
}

fn craft_for(text: &str, screenplay: bool) -> Mode {
    if screenplay {
        return Mode::Story;
    }
    let cites = regex::Regex::new(r"\([^()]*\b(1[5-9]|20)\d\d[a-z]?\)|\[\d{1,3}\]")
        .is_ok_and(|cite| cite.find_iter(text).count() >= 2);
    if cites {
        return Mode::Essay;
    }
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let short = lines
        .iter()
        .filter(|line| line.chars().count() <= 60)
        .count();
    let spoken = lines
        .iter()
        .filter(|line| line.starts_with(['“', '"', '‘', '—']))
        .count();
    if lines.len() >= 4 && short * 10 >= lines.len() * 9 && spoken * 4 < lines.len() {
        Mode::Poem
    } else {
        Mode::Story
    }
}

impl Margin {
    pub fn new(
        name: String,
        editor: Entity<EditorView>,
        content_dir: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let key = cx.new(|cx| TextField::secret("Paste your OpenRouter key", cx));
        let subscriptions = vec![
            cx.observe(&editor, |_, _, cx| cx.notify()),
            cx.subscribe(&editor, |margin, _, _: &Saved, cx| margin.save(cx)),
            cx.subscribe(&editor, |margin, _, MarkHit(id), cx| {
                margin.choose(Some(*id), cx);
            }),
            cx.subscribe_in(&key, window, |margin, _, event, window, cx| match event {
                FieldEvent::Submit => margin.turn_on(window, cx),
                FieldEvent::Cancel => margin.close_popup(window, cx),
                _ => cx.notify(),
            }),
        ];
        let assistant = match (content_dir, Index::default_path()) {
            (Some(dir), Some(index)) => Assistant::default().with_library(dir, index),
            _ => Assistant::default(),
        };
        let mut margin = Self {
            name,
            editor,
            assistant,
            notes: Vec::new(),
            skipped: Vec::new(),
            current: None,
            reading: None,
            outcome: None,
            popup: None,
            popup_closed_at: None,
            craft: None,
            last_mode: Mode::Proofread,
            key,
            hidden: false,
            pane: 0.,
            _subscriptions: subscriptions,
        };
        margin.load(cx);
        margin
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(Saves(store)) = cx.try_global::<Saves>() else {
            return;
        };
        match store.load(&self.name) {
            Ok(saved) => self.restore(saved, cx),
            Err(error) => eprintln!("Couldn't read the notes on {}: {error}", self.name),
        }
    }

    fn restore(&mut self, saved: SavedNotes, cx: &mut Context<Self>) {
        self.skipped = saved.skipped;
        for note in saved.open {
            let id = self.editor.update(cx, |editor, _| {
                editor.mark_near(&note.words, note.block, note.offset)
            });
            if let Some(id) = id {
                self.notes.push(Note {
                    id,
                    remark: note.remark,
                });
            }
        }
    }

    fn saved(&self, cx: &App) -> SavedNotes {
        let editor = self.editor.read(cx);
        SavedNotes {
            open: self
                .notes
                .iter()
                .filter_map(|note| {
                    let (block, offset) = editor.mark_place(note.id)?;
                    Some(SavedNote {
                        remark: note.remark.clone(),
                        words: editor.mark_words(note.id)?,
                        block,
                        offset,
                    })
                })
                .collect(),
            skipped: self.skipped.clone(),
        }
    }

    fn save(&self, cx: &App) {
        if let Some(Saves(store)) = cx.try_global::<Saves>()
            && let Err(error) = store.save(&self.name, &self.saved(cx))
        {
            eprintln!("Couldn't keep the notes on {}: {error}", self.name);
        }
    }

    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.hidden = hidden;
        cx.notify();
    }

    fn shown(&self, cx: &App) -> Vec<u64> {
        let editor = self.editor.read(cx);
        let mut placed: Vec<_> = self
            .notes
            .iter()
            .filter_map(|note| Some((editor.mark_place(note.id)?, note.id)))
            .collect();
        placed.sort_unstable();
        placed.into_iter().map(|(_, id)| id).collect()
    }

    fn choose(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        self.current = id;
        self.editor
            .update(cx, |editor, cx| editor.light_mark(id, cx));
        cx.notify();
    }

    fn go_to(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        self.choose(id, cx);
        if let Some(id) = id {
            self.editor
                .update(cx, |editor, cx| editor.reveal_mark(id, cx));
        }
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.current.is_some();
        if open {
            self.choose(None, cx);
        }
        open
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        if shown.is_empty() {
            return;
        }
        let at = self
            .current
            .and_then(|id| shown.iter().position(|other| *other == id));
        let next = match (at, forward) {
            (Some(at), true) => (at + 1) % shown.len(),
            (Some(at), false) => (at + shown.len() - 1) % shown.len(),
            (None, true) => 0,
            (None, false) => shown.len() - 1,
        };
        self.go_to(Some(shown[next]), cx);
    }

    fn accept(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(Remark::Fix(fix)) = self.remark(id).cloned() else {
            return;
        };
        let next = self.after(id, cx);
        let done = self.editor.update(cx, |editor, cx| {
            editor.replace_mark(id, &fix.replacement, cx)
        });
        if done {
            self.finish(id, next, cx);
        } else {
            toast::show(
                Toast::error("Couldn't make that fix").description("Those words have changed."),
                cx,
            );
        }
    }

    fn close(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(Remark::Fix(fix)) = self.remark(id) {
            let turned_down = (fix.original.clone(), fix.replacement.clone());
            self.skipped.push(turned_down);
        }
        let next = self.after(id, cx);
        self.finish(id, next, cx);
    }

    fn after(&self, id: u64, cx: &App) -> Option<u64> {
        let shown = self.shown(cx);
        let at = shown.iter().position(|other| *other == id)?;
        shown
            .get(at + 1)
            .or_else(|| shown.first())
            .copied()
            .filter(|next| *next != id)
    }

    fn finish(&mut self, id: u64, next: Option<u64>, cx: &mut Context<Self>) {
        self.notes.retain(|note| note.id != id);
        self.editor.update(cx, |editor, _| editor.unmark(id));
        if self.shown(cx).is_empty() && self.reading.is_none() {
            self.outcome = Some(Outcome::AllClear);
        }
        self.go_to(next, cx);
        self.save(cx);
    }

    fn reply(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(note) = self.notes.iter().find(|note| note.id == id) else {
            return;
        };
        let reply = MarginEvent::Reply {
            words: self
                .editor
                .read(cx)
                .mark_words(id)
                .unwrap_or_else(|| note.words().to_string()),
            body: note.body().to_string(),
        };
        self.choose(Some(id), cx);
        cx.emit(reply);
    }

    fn remark(&self, id: u64) -> Option<&Remark> {
        self.notes
            .iter()
            .find(|note| note.id == id)
            .map(|note| &note.remark)
    }

    fn craft(&self, cx: &App) -> Mode {
        self.craft.unwrap_or_else(|| {
            let editor = self.editor.read(cx);
            craft_for(&editor.plain_text(), editor.is_screenplay())
        })
    }

    pub fn read(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.popup = None;
        self.outcome = None;
        cx.notify();
        if self.reading.is_some() {
            return;
        }
        if !crate::ai::available(cx) {
            self.popup = Some(Popup::SetUp);
            return;
        }
        self.last_mode = mode;
        let settings = match settings(cx) {
            Ok(settings) => settings,
            Err(error) => {
                self.popup = Some(Popup::Failed(Problem::Key, error.to_string()));
                return;
            }
        };
        let editor = self.editor.read(cx);
        let context = snapshot(&self.name, editor);
        if context.passage().trim().is_empty() {
            toast::show(Toast::error("There's nothing written here to read yet"), cx);
            return;
        }
        let from = editor.passage_start(crate::companion::AROUND_CARET);
        self.assistant.forget(&self.name);
        let mut run = self.assistant.run(
            settings,
            AgentRequest {
                mode,
                message: request_for(mode).to_string(),
                context,
            },
        );
        let task = cx.spawn(async move |margin, cx| {
            while let Some(event) = run.next().await {
                let last = matches!(event, AgentEvent::Done | AgentEvent::Error { .. });
                let heard = margin.update(cx, |margin, cx| margin.receive(event, cx));
                if last || heard.is_err() {
                    break;
                }
            }
        });
        self.begin(mode, from, task);
    }

    fn begin(&mut self, mode: Mode, from: Position, task: Task<()>) {
        self.reading = Some(Reading {
            mode,
            from,
            found: 0,
            said: String::new(),
            _task: task,
        });
    }

    fn receive(&mut self, event: AgentEvent, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.reading else {
            return;
        };
        let from = reading.from;
        match event {
            AgentEvent::Text { delta, .. } => reading.said.push_str(&delta),
            AgentEvent::Recall { .. } => {}
            AgentEvent::Note(note) => self.add(Remark::Note(note), from, cx),
            AgentEvent::Fix(fix) => self.add(Remark::Fix(fix), from, cx),
            AgentEvent::Question { text } => self.add(Remark::Question(text), from, cx),
            AgentEvent::Done => {
                let Some(reading) = self.reading.take() else {
                    return;
                };
                let said = reading.said.trim();
                if reading.found == 0 && reading.mode != Mode::Proofread && !said.is_empty() {
                    self.add(Remark::Overall(said.to_string()), from, cx);
                } else if self.shown(cx).is_empty() {
                    self.outcome = Some(Outcome::NothingFound);
                }
            }
            AgentEvent::Error { message, problem } => {
                self.reading = None;
                self.popup = Some(Popup::Failed(problem, message));
            }
        }
        cx.notify();
    }

    fn add(&mut self, remark: Remark, from: Position, cx: &mut Context<Self>) {
        if self
            .notes
            .iter()
            .any(|note| note.remark == remark && !matches!(remark, Remark::Fix(_)))
        {
            self.count_note();
            return;
        }
        if let Remark::Fix(fix) = &remark
            && self
                .skipped
                .iter()
                .any(|(was, with)| *was == fix.original && *with == fix.replacement)
        {
            return;
        }
        let is_fix = matches!(remark, Remark::Fix(_));
        let note = Note { id: 0, remark };
        let words = note.words().to_string();
        let taken = is_fix && self.notes.iter().any(|other| other.words() == words);
        let id = self.editor.update(cx, |editor, _| {
            if words.is_empty() {
                editor.mark_block(from.block)
            } else {
                editor.mark_after(&words, from, taken)
            }
        });
        let Some(id) = id else {
            if taken {
                self.count_note();
            }
            return;
        };
        self.count_note();
        self.notes.push(Note { id, ..note });
        self.save(cx);
    }

    fn count_note(&mut self) {
        if let Some(reading) = &mut self.reading {
            reading.found += 1;
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.reading = None;
        cx.notify();
    }

    fn turn_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.read(cx).text().trim().to_string();
        if !key.is_empty() {
            if let Err(error) = memoire_ai::provider::save_key(&key) {
                toast::error("Couldn't save the key", error.to_string(), cx);
                return;
            }
            self.key.update(cx, |field, cx| field.set_text("", cx));
        }
        if !memoire_ai::provider::has_key() {
            return;
        }
        if let Some(sync) = crate::sync::sync(cx) {
            sync.update(cx, |sync, cx| sync.set_ai_enabled(true, cx));
        }
        self.popup = Some(Popup::Choose);
        self.editor.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn open_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::ai::available(cx) {
            self.popup = Some(Popup::Choose);
        } else {
            self.set_up(window, cx);
        }
        cx.notify();
    }

    fn set_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = Some(Popup::SetUp);
        self.key.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        self.editor.focus_handle(cx).focus(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
