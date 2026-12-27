//! The notes left open on the writing on screen: each is marked on the words
//! it is about, and belongs to the reading that left it. A fix is accepted or
//! skipped, a note replied to or marked done, and what is left open is there
//! again after a restart. One whose words are gone isn't shown, but it is kept
//! and comes back when they do, as when a cut passage is pasted again or an
//! older version is opened and left. The companion's panel draws them
//! (`assistant_panel.rs`).
//!
//! What was said about a writing is kept in the same place for the panel. Both
//! stay with a deleted writing under its name in the trash, so a new one with
//! the old name doesn't get them, and go when it is gone for good.

use editor_core::Position;
use gpui::{App, Context, Entity, EventEmitter, Global, Subscription};
use memoire_ai::notes::{NoteStore, Remark, SavedNote, SavedNotes};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::editor::{EditorView, MarkHit, Saved};
use crate::toast::{self, Toast};

pub struct Picked;

pub struct Note {
    pub id: u64,
    pub reading: i64,
    pub remark: Remark,
    place: (usize, usize),
}

impl Note {
    pub fn words(&self) -> &str {
        match &self.remark {
            Remark::Note(note) => first_line(&note.anchor),
            Remark::Fix(fix) => &fix.original,
            Remark::Question(_) | Remark::Overall(_) => "",
        }
    }

    pub fn body(&self) -> &str {
        match &self.remark {
            Remark::Note(note) => &note.body,
            Remark::Fix(fix) => &fix.reason,
            Remark::Question(text) | Remark::Overall(text) => text,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Added {
    New,
    Known,
    Dropped,
}

pub struct OpenNotes {
    name: String,
    editor: Entity<EditorView>,
    notes: Vec<Note>,
    skipped: Vec<(String, String)>,
    current: Option<u64>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Picked> for OpenNotes {}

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

pub fn tidy(content_dir: &std::path::Path, cx: &App) {
    use memoire_core::trash::{self, TRASH_DIR};
    let (Some(Saves(store)), Ok(entries)) = (cx.try_global::<Saves>(), trash::list(content_dir))
    else {
        return;
    };
    let kept = |name: &str| match name.split('/').collect::<Vec<_>>()[..] {
        [TRASH_DIR, id, ..] => entries.iter().any(|entry| entry.id == id),
        _ => true,
    };
    if let Err(error) = store.retain(kept) {
        eprintln!("The companion's notes on deleted writings weren't cleared: {error}");
    }
}

pub fn load_talk<T: DeserializeOwned>(writing: &str, cx: &App) -> Option<T> {
    let Saves(store) = cx.try_global::<Saves>()?;
    store.load_talk(writing).unwrap_or_else(|error| {
        eprintln!("Couldn't read what was said about {writing}: {error}");
        None
    })
}

pub fn save_talk<T: Serialize>(writing: &str, talk: Option<&T>, cx: &App) {
    if let Some(Saves(store)) = cx.try_global::<Saves>()
        && let Err(error) = store.save_talk(writing, talk)
    {
        eprintln!("Couldn't keep what was said about {writing}: {error}");
    }
}

#[cfg(test)]
pub fn pretend_saves(cx: &mut App) {
    if let Ok(store) = NoteStore::in_memory() {
        cx.set_global(Saves(store));
    }
}

fn first_line(text: &str) -> &str {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
}

impl OpenNotes {
    pub fn new(name: String, editor: Entity<EditorView>, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.subscribe(&editor, |notes, _, _: &Saved, cx| notes.save(cx)),
            cx.subscribe(&editor, |notes, _, MarkHit(id), cx| {
                notes.choose(Some(*id), cx);
                cx.emit(Picked);
            }),
        ];
        let mut notes = Self {
            name,
            editor,
            notes: Vec::new(),
            skipped: Vec::new(),
            current: None,
            _subscriptions: subscriptions,
        };
        notes.load(cx);
        notes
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
                editor
                    .mark_near(&note.words, note.block, note.offset)
                    .or_else(|| editor.mark_lost(&note.words))
            });
            if let Some(id) = id {
                self.notes.push(Note {
                    id,
                    reading: note.reading,
                    remark: note.remark,
                    place: (note.block, note.offset),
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
                    let (block, offset) = editor.mark_place(note.id).unwrap_or(note.place);
                    Some(SavedNote {
                        remark: note.remark.clone(),
                        words: editor
                            .mark_words(note.id)
                            .or_else(|| editor.lost_words(note.id))?,
                        block,
                        offset,
                        reading: note.reading,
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

    pub fn current(&self) -> Option<u64> {
        self.current
    }

    pub fn find(&self, id: u64) -> Option<&Note> {
        self.notes.iter().find(|note| note.id == id)
    }

    pub fn shown(&self, cx: &App) -> Vec<&Note> {
        if self.notes.is_empty() {
            return Vec::new();
        }
        let marks = self.editor.read(cx).marks_in_order();
        marks.into_iter().filter_map(|id| self.find(id)).collect()
    }

    fn shown_ids(&self, cx: &App) -> Vec<u64> {
        self.shown(cx).iter().map(|note| note.id).collect()
    }

    pub fn words_changed(&self, note: &Note, cx: &App) -> bool {
        let now = self.editor.read(cx).mark_words(note.id).unwrap_or_default();
        !note.words().is_empty() && now != note.words()
    }

    pub fn about(&self, id: u64, cx: &App) -> Option<(String, String)> {
        let note = self.find(id)?;
        let words = self
            .editor
            .read(cx)
            .mark_words(id)
            .unwrap_or_else(|| note.words().to_string());
        Some((words, note.body().to_string()))
    }

    pub fn choose(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        self.current = id;
        self.editor
            .update(cx, |editor, cx| editor.light_mark(id, cx));
        cx.notify();
    }

    pub fn go_to(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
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

    pub fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let shown = self.shown_ids(cx);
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

    pub fn accept(&mut self, id: u64, cx: &mut Context<Self>) {
        let next = self.after(id, cx);
        if self.replace(&[id], cx) == 0 {
            toast::show(
                Toast::error("Couldn't make that fix").description("Those words have changed."),
                cx,
            );
            return;
        }
        self.go_to(next, cx);
        self.save(cx);
    }

    pub fn accept_all(&mut self, reading: i64, cx: &mut Context<Self>) {
        let fixes: Vec<u64> = self
            .notes
            .iter()
            .filter(|note| note.reading == reading)
            .map(|note| note.id)
            .collect();
        if self.replace(&fixes, cx) > 0 {
            self.choose(None, cx);
            self.save(cx);
        }
    }

    fn replace(&mut self, ids: &[u64], cx: &mut Context<Self>) -> usize {
        let fixes: Vec<(u64, String)> = ids
            .iter()
            .filter_map(|id| match &self.find(*id)?.remark {
                Remark::Fix(fix) => Some((*id, fix.replacement.clone())),
                _ => None,
            })
            .collect();
        let done = self
            .editor
            .update(cx, |editor, cx| editor.replace_marks(&fixes, cx));
        self.notes.retain(|note| !done.contains(&note.id));
        done.len()
    }

    pub fn close(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(Remark::Fix(fix)) = self.find(id).map(|note| &note.remark) {
            let turned_down = (fix.original.clone(), fix.replacement.clone());
            self.skipped.push(turned_down);
        }
        let next = self.after(id, cx);
        self.notes.retain(|note| note.id != id);
        self.editor.update(cx, |editor, _| editor.unmark(id));
        self.go_to(next, cx);
        self.save(cx);
    }

    fn after(&self, id: u64, cx: &App) -> Option<u64> {
        let shown = self.shown_ids(cx);
        let at = shown.iter().position(|other| *other == id)?;
        shown
            .get(at + 1)
            .or_else(|| shown.first())
            .copied()
            .filter(|next| *next != id)
    }

    pub fn add(
        &mut self,
        remark: Remark,
        reading: i64,
        from: Position,
        cx: &mut Context<Self>,
    ) -> Added {
        let is_fix = matches!(remark, Remark::Fix(_));
        if !is_fix && self.notes.iter().any(|note| note.remark == remark) {
            return Added::Known;
        }
        if let Remark::Fix(fix) = &remark
            && self
                .skipped
                .iter()
                .any(|(was, with)| *was == fix.original && *with == fix.replacement)
        {
            return Added::Dropped;
        }
        let note = Note {
            id: 0,
            reading,
            remark,
            place: (0, 0),
        };
        let words = note.words().to_string();
        let taken = is_fix && self.notes.iter().any(|other| other.words() == words);
        let id = self.editor.update(cx, |editor, _| {
            if words.is_empty() {
                editor
                    .mark_block(from.block)
                    .or_else(|| editor.mark_near("", 0, 0))
            } else {
                editor.mark_after(&words, from, taken)
            }
        });
        let Some(id) = id else {
            return if taken { Added::Known } else { Added::Dropped };
        };
        self.notes.push(Note { id, ..note });
        self.save(cx);
        cx.notify();
        Added::New
    }
}

#[cfg(test)]
mod tests;
