//! The codex (`routes/codex`): a story bible for a binder's people, places,
//! groups and things. It takes the library's place with a sidebar of its own
//! (every entry, by kind) beside a page: the overview (what's worth a look,
//! and who is in which chapter), or one entry, read as a page and edited
//! where it stands, with its mentions in the writing a tab away.
//!
//! An entry is saved when the writer leaves it, as the web app does, or with
//! Save (⌘S); one that can't be saved keeps them on it.
//!
//! Entries live as Markdown under `Codex/` (shared by every binder) and
//! `<binder>/Codex/`; `memoire_core::codex` reads, files and moves them, and
//! finds them in the writing.

mod entry;
mod overview;
mod sheet;
mod sidebar;

use gpui::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Point,
    Render, ScrollHandle, SharedString, Styled, Subscription, Task, Window, anchored, deferred,
    div, point, prelude::*, px,
};
use memoire_core::codex::{
    self, Entity as Entry, EntityKind, MatchMode, NameCandidate, NearMiss, SheetDraft,
    WritingMentions,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use crate::library::Library;
use crate::store::Store;
use crate::theme;
use crate::toast::{self, Toast};
use crate::trash::plural;
use crate::ui::Chrome;
use crate::ui::field::{FieldEvent, TextField};
use sheet::{Draft, Sheet};

/// The kinds, as the codex names them, with the fields a new entry of each
/// starts with (`KINDS`).
const KINDS: [(EntityKind, &str, &str, &[&str]); 4] = [
    (
        EntityKind::Character,
        "Character",
        "Characters",
        &["role", "appearance", "personality", "goals", "arc"],
    ),
    (
        EntityKind::Location,
        "Place",
        "Places",
        &["region", "description", "atmosphere"],
    ),
    (
        EntityKind::Faction,
        "Faction",
        "Factions",
        &["leader", "goals", "members"],
    ),
    (
        EntityKind::Item,
        "Thing",
        "Things",
        &["owner", "description", "properties"],
    ),
];

pub(crate) fn kind_info(kind: EntityKind) -> (&'static str, &'static str, &'static [&'static str]) {
    KINDS
        .iter()
        .find(|(k, ..)| *k == kind)
        .map(|(_, label, plural, fields)| (*label, *plural, *fields))
        .unwrap_or(("Character", "Characters", &[]))
}

/// "once", "twice", "5 times".
fn times(n: usize) -> String {
    match n {
        1 => "once".into(),
        2 => "twice".into(),
        n => format!("{n} times"),
    }
}

pub enum CodexEvent {
    /// Back to where the writer came from.
    Close,
    /// Open a writing that mentions an entry.
    Open(String),
}

/// An open entry's tabs.
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Sheet,
    Mentions,
}

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Binder,
    New,
    Kind,
    Scope,
    More,
}

/// What the binder's writings say about the codex, read off the main thread
/// each time the entries or the writings change.
#[derive(Default)]
struct Study {
    /// The binder's writings in book order: its chapters.
    chapters: Vec<String>,
    /// Each entry's mentions in each chapter, by path.
    counts: HashMap<String, Vec<usize>>,
    /// Names used often that no entry has.
    unknown: Vec<NameCandidate>,
}

impl Study {
    fn total(&self, path: &str) -> usize {
        self.counts.get(path).map_or(0, |c| c.iter().sum())
    }

    fn row(&self, path: &str) -> Vec<usize> {
        self.counts
            .get(path)
            .cloned()
            .unwrap_or_else(|| vec![0; self.chapters.len()])
    }

    /// "Ch 7", the way the presence grid numbers a chapter.
    fn chapter(&self, i: usize) -> String {
        format!("Ch {}", i + 1)
    }

    /// "Ch 7 · The Lantern Room".
    fn chapter_title(&self, i: usize) -> String {
        match self.chapters.get(i) {
            Some(name) => format!("Ch {} · {}", i + 1, crate::trash::label(name)),
            None => self.chapter(i),
        }
    }
}

/// The open entry's mentions, sentence by sentence, and spellings of its
/// name that look like typos.
struct Mentions {
    path: String,
    writings: Vec<WritingMentions>,
    near: Vec<NearMiss>,
}

/// An entry renamed from `from` to `to`, and the writings that still say
/// `from`, with how often and one sentence to show the change in.
struct Renamed {
    path: String,
    from: String,
    to: String,
    mode: MatchMode,
    aliases: Vec<String>,
    writings: Vec<(String, PathBuf, usize)>,
    example: Option<String>,
}

/// A suggestion for an entry: a kind other than the one it's filed as, or
/// an empty part to fill.
#[derive(Clone)]
struct Suggestion {
    target: Target,
    /// What's shown, and for the summary or a field, what's put in.
    value: String,
}

#[derive(Clone)]
enum Target {
    Kind(EntityKind),
    Summary,
    Field(String),
}

impl Suggestion {
    /// What it's for, above it.
    fn label(&self) -> String {
        match &self.target {
            Target::Kind(_) => "kind".into(),
            Target::Summary => "summary".into(),
            Target::Field(key) => key.clone(),
        }
    }
}

/// The assistant drafting an entry's empty fields from its mentions.
struct Drafting {
    path: String,
    /// Reading the writing and asking; then what it suggests.
    suggestions: Option<Vec<Suggestion>>,
    _task: Option<Task<()>>,
}

pub struct CodexScreen {
    content_dir: PathBuf,
    library: Rc<Library>,
    /// The binder whose codex shows, with the shared entries; none for the
    /// shared codex on its own.
    binder: Option<String>,
    entries: Vec<Entry>,
    tab: Tab,
    search: Entity<TextField>,
    sheet: Option<Sheet>,
    study: Study,
    studying: Option<Task<()>>,
    mentions: Option<Mentions>,
    finding: Option<Task<()>>,
    /// The open menu, where it opens, and where the press that closed one
    /// from outside was, so it doesn't reopen it.
    menu: Option<(Menu, Point<Pixels>)>,
    menu_closed_at: Option<Point<Pixels>>,
    renamed: Option<Renamed>,
    finding_renamed: Option<Task<()>>,
    drafting: Option<Drafting>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _search: Subscription,
}

impl EventEmitter<CodexEvent> for CodexScreen {}

impl CodexScreen {
    pub fn new(
        content_dir: PathBuf,
        library: Rc<Library>,
        binder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextField::new("Find an entry", cx));
        let subscription =
            cx.subscribe_in(
                &search,
                window,
                |screen, _, event, window, cx| match event {
                    FieldEvent::Changed => cx.notify(),
                    FieldEvent::Submit => {
                        if let Some(first) = screen.visible(cx).first().map(|e| (*e).clone()) {
                            screen.open_entry(&first, window, cx);
                        }
                    }
                    FieldEvent::Cancel => screen.back(window, cx),
                    _ => {}
                },
            );
        let mut screen = Self {
            content_dir,
            library,
            binder: binder.filter(|b| !b.is_empty()),
            entries: Vec::new(),
            tab: Tab::Sheet,
            search,
            sheet: None,
            study: Study::default(),
            studying: None,
            mentions: None,
            finding: None,
            menu: None,
            menu_closed_at: None,
            renamed: None,
            finding_renamed: None,
            drafting: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _search: subscription,
        };
        screen.reload(cx);
        screen
    }

    /// Reads the entries again, and what the writing says about them.
    fn reload(&mut self, cx: &mut Context<Self>) {
        match codex::list_entities(&self.content_dir, self.binder.as_deref()) {
            Ok(entries) => self.entries = entries,
            Err(error) => {
                self.entries.clear();
                toast::show(
                    Toast::error("Couldn't read the codex").description(error),
                    cx,
                );
            }
        }
        self.restudy(cx);
        cx.notify();
    }

    pub fn set_library(&mut self, library: Rc<Library>, cx: &mut Context<Self>) {
        self.library = library;
        self.restudy(cx);
    }

    /// The binder's writings, in book order, with their files. The shared
    /// codex on its own has none.
    fn chapters(&self) -> Vec<(String, PathBuf)> {
        let Some(binder) = &self.binder else {
            return Vec::new();
        };
        let library = &self.library;
        crate::manuscript::outline(
            library.writings.iter().map(|w| w.name.as_str()),
            library.folders.iter().map(String::as_str),
            binder,
            |name| library.find(name).and_then(|w| w.order.clone()),
        )
        .into_iter()
        .filter(|e| !e.folder)
        .filter_map(|e| Some((e.path.clone(), library.find(&e.path)?.path.clone())))
        .collect()
    }

    /// Counts every entry's mentions, chapter by chapter, and looks for
    /// names that have no entry; then the open entry's mentions.
    fn restudy(&mut self, cx: &mut Context<Self>) {
        let chapters = self.chapters();
        let entries = self.entries.clone();
        self.studying = Some(cx.spawn(async move |screen, cx| {
            let study = cx
                .background_executor()
                .spawn(async move { study(entries, read_all(chapters)) })
                .await;
            let _ = screen.update(cx, |screen, cx| {
                screen.study = study;
                screen.studying = None;
                cx.notify();
            });
        }));
        self.find_mentions(cx);
    }

    /// The open entry's mentions, sentence by sentence.
    fn find_mentions(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.sheet.as_ref().and_then(|s| s.path.clone()) else {
            self.mentions = None;
            self.finding = None;
            return;
        };
        if self.mentions.as_ref().is_some_and(|m| m.path != path) {
            self.mentions = None;
        }
        let chapters = self.chapters();
        let entries = self.entries.clone();
        self.finding = Some(cx.spawn(async move |screen, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    let texts = read_all(chapters);
                    Mentions {
                        writings: codex::mention_snippets(&entries, &path, &texts),
                        near: codex::near_misses(&entries, &path, &texts),
                        path,
                    }
                })
                .await;
            let _ = screen.update(cx, |screen, cx| {
                screen.mentions = Some(found);
                screen.finding = None;
                cx.notify();
            });
        }));
    }

    // ----- names to leave alone -------------------------------------------

    fn ignored(cx: &App) -> Vec<String> {
        ignored(cx)
    }

    fn ignore(&mut self, word: &str, cx: &mut Context<Self>) {
        ignore(word, cx);
        cx.notify();
    }

    // ----- the sheet -----------------------------------------------------

    /// A text field for the sheet, which redraws (for Save) as it changes;
    /// ↵ in a one-line field saves.
    fn sheet_field(
        &self,
        placeholder: &str,
        text: &str,
        rows: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<TextField>, Subscription) {
        let field = cx.new(|cx| {
            let mut field = match rows {
                Some(rows) => TextField::multiline(placeholder.to_string(), rows, cx),
                None => TextField::new(placeholder.to_string(), cx),
            };
            field.set_text(text, cx);
            field
        });
        let subscription =
            cx.subscribe_in(&field, window, |screen, _, event, window, cx| match event {
                FieldEvent::Changed => cx.notify(),
                FieldEvent::Submit => {
                    screen.save(cx);
                }
                FieldEvent::Cancel => screen.back(window, cx),
                _ => {}
            });
        (field, subscription)
    }

    fn sheet_for(&self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) -> Sheet {
        let mut subscriptions = Vec::new();
        let mut make = |placeholder: &str, text: &str, rows, subscriptions: &mut Vec<_>| {
            let (field, subscription) = self.sheet_field(placeholder, text, rows, window, cx);
            subscriptions.push(subscription);
            field
        };
        let name = make("Name", &entry.name, None, &mut subscriptions);
        let aliases = make(
            "Other names, split by commas",
            &entry.aliases.join(", "),
            None,
            &mut subscriptions,
        );
        let summary = make(
            "Who or what this is, in a line or two.",
            &entry.summary,
            Some(2),
            &mut subscriptions,
        );
        let notes = make(
            "Anything else worth remembering.",
            &entry.notes,
            Some(10),
            &mut subscriptions,
        );
        // The kind's usual fields that it doesn't have yet, empty.
        let mut pairs: Vec<(String, String)> = entry
            .fields
            .iter()
            .map(|f| (f.key.clone(), f.value.clone()))
            .collect();
        for key in kind_info(entry.kind).2 {
            if !pairs
                .iter()
                .any(|(k, _)| k.trim().eq_ignore_ascii_case(key))
            {
                pairs.push((key.to_string(), String::new()));
            }
        }
        let fields = pairs
            .iter()
            .map(|(k, v)| {
                (
                    make("Field", k, None, &mut subscriptions),
                    make("Not written yet", v, Some(1), &mut subscriptions),
                )
            })
            .collect();
        let relationships = entry
            .relationships
            .iter()
            .map(|r| {
                (
                    make("Who or what", &r.to, None, &mut subscriptions),
                    make("rival, mentor, born in…", &r.kind, None, &mut subscriptions),
                )
            })
            .collect();
        Sheet {
            path: (!entry.path.is_empty()).then(|| entry.path.clone()),
            saved: Draft::of(entry),
            kind: entry.kind,
            scope: entry.scope.clone(),
            match_mode: entry.match_mode,
            pinned: entry.pinned,
            name,
            aliases,
            summary,
            notes,
            fields,
            relationships,
            confirming: false,
            _subscriptions: subscriptions,
        }
    }

    fn open_entry(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.as_ref().and_then(|s| s.path.as_deref()) == Some(entry.path.as_str()) {
            return;
        }
        if !self.save(cx) {
            return;
        }
        self.sheet = Some(self.sheet_for(entry, window, cx));
        self.tab = Tab::Sheet;
        self.menu = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.focus.focus(window, cx);
        self.find_mentions(cx);
        cx.notify();
    }

    /// Opens the entry at `path` (content-relative), as a click on it would.
    pub fn show_entry(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.entries.iter().find(|e| e.path == path).cloned() {
            self.open_entry(&entry, window, cx);
        }
    }

    fn blank(&self, name: &str, kind: EntityKind) -> Entry {
        Entry {
            path: String::new(),
            scope: self.binder.clone(),
            name: name.to_string(),
            kind,
            aliases: Vec::new(),
            summary: String::new(),
            fields: Vec::new(),
            relationships: Vec::new(),
            match_mode: MatchMode::CaseSensitive,
            pinned: false,
            notes: String::new(),
        }
    }

    /// A blank sheet of `kind`, its name field ready.
    fn start_new(&mut self, kind: EntityKind, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if !self.save(cx) {
            return;
        }
        let sheet = self.sheet_for(&self.blank("", kind), window, cx);
        sheet.name.focus_handle(cx).focus(window, cx);
        self.sheet = Some(sheet);
        self.tab = Tab::Sheet;
        self.mentions = None;
        cx.notify();
    }

    /// Files a new entry for a name the writing uses, and opens it.
    fn add_name(
        &mut self,
        name: &str,
        kind: EntityKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.save(cx) {
            return;
        }
        let draft = Draft::of(&self.blank(name, kind));
        match codex::save_entity(&self.content_dir, &draft.input(), None) {
            Ok(saved) => {
                self.reload(cx);
                self.open_entry(&saved, window, cx);
            }
            Err(error) => toast::show(
                Toast::error(format!("Couldn't add “{name}”")).description(error),
                cx,
            ),
        }
    }

    /// Saves the open sheet if it changed: whether it's safe to leave it —
    /// saved, unchanged, or a new one with nothing in it.
    pub fn save(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(sheet) = &self.sheet else {
            return true;
        };
        let draft = sheet.draft(cx);
        if !sheet.is_dirty(cx) || (sheet.path.is_none() && draft.is_blank()) {
            return true;
        }
        if draft.name.is_empty() {
            toast::show(
                Toast::error("Give this entry a name")
                    .description("It needs one before it can be saved."),
                cx,
            );
            return false;
        }
        let path = sheet.path.clone();
        let old_name = sheet.saved.name.trim().to_string();
        match codex::save_entity(&self.content_dir, &draft.input(), path.as_deref()) {
            Ok(saved) => {
                if path.is_some() && !old_name.is_empty() && old_name != saved.name.trim() {
                    self.find_renamed(&saved, old_name, cx);
                }
                if let Some(sheet) = &mut self.sheet {
                    sheet.path = Some(saved.path.clone());
                    sheet.saved = Draft::of(&saved);
                }
                // Filed under another binder: show that binder's codex.
                if saved.scope.is_some() && saved.scope != self.binder {
                    self.binder = saved.scope.clone();
                }
                self.reload(cx);
                true
            }
            Err(error) => {
                toast::show(
                    Toast::error("Couldn't save the entry").description(error),
                    cx,
                );
                false
            }
        }
    }

    /// The writings an entry's mentions are looked for in when it's renamed:
    /// its binder's, or every writing for a shared entry.
    fn writings_for(&self, scope: Option<&str>) -> Vec<(String, PathBuf)> {
        match scope {
            Some(binder) => self
                .library
                .inside(binder)
                .map(|w| (w.name.clone(), w.path.clone()))
                .collect(),
            None => self
                .library
                .writings
                .iter()
                .map(|w| (w.name.clone(), w.path.clone()))
                .collect(),
        }
    }

    /// Looks, off the main thread, for writings that still use an entry's
    /// old name, and a sentence to show the change in.
    fn find_renamed(&mut self, saved: &Entry, from: String, cx: &mut Context<Self>) {
        self.renamed = None;
        let writings = self.writings_for(saved.scope.as_deref());
        let (path, to, mode, aliases) = (
            saved.path.clone(),
            saved.name.trim().to_string(),
            saved.match_mode,
            saved.aliases.clone(),
        );
        self.finding_renamed = Some(cx.spawn(async move |screen, cx| {
            let search = from.clone();
            let (found, example) = cx
                .background_executor()
                .spawn(async move {
                    let mut example = None;
                    let found = writings
                        .into_iter()
                        .filter_map(|(name, path)| {
                            let text = std::fs::read_to_string(&path).ok()?;
                            let n = codex::rename_mentions(&text, &search, "", mode).1;
                            if n > 0 && example.is_none() {
                                example = first_sentence(&search, mode, &name, &text);
                            }
                            (n > 0).then_some((name, path, n))
                        })
                        .collect::<Vec<_>>();
                    (found, example)
                })
                .await;
            let _ = screen.update(cx, |screen, cx| {
                screen.finding_renamed = None;
                if !found.is_empty() {
                    screen.renamed = Some(Renamed {
                        path,
                        from,
                        to,
                        mode,
                        aliases,
                        writings: found,
                        example,
                    });
                    cx.notify();
                }
            });
        }));
    }

    /// Changes `from` to `to` in `writings`, each saved as a new version so
    /// its history can take it back: how many changed, and which couldn't be.
    fn rewrite(
        writings: &[(String, PathBuf)],
        from: &str,
        to: &str,
        mode: MatchMode,
        cx: &mut Context<Self>,
    ) -> (usize, Vec<String>) {
        let (mut changed, mut failed) = (0, Vec::new());
        for (name, path) in writings {
            let Ok(text) = crate::shell::read_writing(name, path, cx) else {
                failed.push(name.clone());
                continue;
            };
            let (fresh, n) = codex::rename_mentions(&text, from, to, mode);
            if n == 0 {
                continue;
            }
            match std::fs::write(path, &fresh) {
                Ok(()) => {
                    cx.update_global::<crate::versions::Versions, _>(|versions, _| {
                        versions.record(name, &fresh)
                    });
                    changed += 1;
                }
                Err(_) => failed.push(name.clone()),
            }
        }
        (changed, failed)
    }

    fn said(changed: usize, failed: Vec<String>, done: String) -> Toast {
        if failed.is_empty() {
            Toast::success(format!("{done} in {}", plural(changed, "writing")))
        } else {
            Toast::error(format!(
                "Couldn't change {}",
                plural(failed.len(), "writing")
            ))
            .description(failed.join(", "))
        }
    }

    /// Changes the old name to the new one in every writing that still uses it.
    fn replace_renamed(&mut self, cx: &mut Context<Self>) {
        let Some(renamed) = self.renamed.take() else {
            return;
        };
        let writings: Vec<(String, PathBuf)> = renamed
            .writings
            .iter()
            .map(|(name, path, _)| (name.clone(), path.clone()))
            .collect();
        let (changed, failed) =
            Self::rewrite(&writings, &renamed.from, &renamed.to, renamed.mode, cx);
        let done = format!("“{}” is now “{}”", renamed.from, renamed.to);
        toast::show(Self::said(changed, failed, done), cx);
        self.restudy(cx);
        cx.notify();
    }

    /// Corrects a likely typo of the open entry's name wherever it's used.
    fn fix_near_miss(&mut self, near: &NearMiss, cx: &mut Context<Self>) {
        let writings: Vec<(String, PathBuf)> = near
            .writings
            .iter()
            .filter_map(|name| Some((name.clone(), self.library.find(name)?.path.clone())))
            .collect();
        let (changed, failed) = Self::rewrite(
            &writings,
            &near.word,
            &near.meant,
            MatchMode::CaseSensitive,
            cx,
        );
        let done = format!("“{}” is now “{}”", near.word, near.meant);
        toast::show(Self::said(changed, failed, done), cx);
        self.restudy(cx);
        cx.notify();
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet.take() else {
            return;
        };
        let name = sheet.saved.name.clone();
        if let Some(path) = &sheet.path {
            match codex::delete_entity(&self.content_dir, path) {
                Ok(()) => toast::show(Toast::success(format!("Deleted “{name}”.")), cx),
                Err(error) => {
                    toast::show(
                        Toast::error("Couldn't delete the entry").description(error),
                        cx,
                    );
                    self.sheet = Some(sheet);
                    cx.notify();
                    return;
                }
            }
        }
        self.mentions = None;
        self.drafting = None;
        self.reload(cx);
    }

    /// Esc: closes a menu or a question, then the entry, then the codex.
    fn back(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
            return;
        }
        if let Some(sheet) = &mut self.sheet
            && sheet.confirming
        {
            sheet.confirming = false;
            cx.notify();
            return;
        }
        if self.sheet.is_some() {
            self.close_entry(cx);
        } else {
            cx.emit(CodexEvent::Close);
        }
    }

    /// Back to the overview from an entry, once it's saved.
    fn close_entry(&mut self, cx: &mut Context<Self>) {
        if self.save(cx) {
            self.sheet = None;
            self.mentions = None;
            self.drafting = None;
            self.scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        }
    }

    fn set_kind(&mut self, kind: EntityKind, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let Some(sheet) = &self.sheet else { return };
        if sheet.kind == kind {
            return;
        }
        // The old kind's empty template fields give way to the new one's.
        let old = kind_info(sheet.kind).2;
        let kept: Vec<(String, String)> = sheet
            .fields
            .iter()
            .map(|(k, v)| (k.read(cx).text().to_string(), v.read(cx).text().to_string()))
            .filter(|(k, v)| {
                !v.trim().is_empty() || !old.iter().any(|o| o.eq_ignore_ascii_case(k.trim()))
            })
            .collect();
        let missing: Vec<&str> = kind_info(kind)
            .2
            .iter()
            .copied()
            .filter(|key| !kept.iter().any(|(k, _)| k.trim().eq_ignore_ascii_case(key)))
            .collect();
        let mut fields = Vec::new();
        let mut subscriptions = Vec::new();
        for (k, v) in kept
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .chain(missing.into_iter().map(|k| (k, "")))
        {
            let (key, a) = self.sheet_field("Field", k, None, window, cx);
            let (value, b) = self.sheet_field("Not written yet", v, Some(1), window, cx);
            subscriptions.extend([a, b]);
            fields.push((key, value));
        }
        if let Some(sheet) = &mut self.sheet {
            sheet.kind = kind;
            sheet.fields = fields;
            sheet._subscriptions.extend(subscriptions);
        }
        cx.notify();
    }

    /// Adds a field named `key` to the open sheet: its value's editor.
    fn push_field(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextField> {
        let (k, a) = self.sheet_field("Field", key, None, window, cx);
        let (v, b) = self.sheet_field("Not written yet", "", Some(1), window, cx);
        if let Some(sheet) = &mut self.sheet {
            sheet.fields.push((k, v.clone()));
            sheet._subscriptions.extend([a, b]);
        }
        v
    }

    fn add_row(&mut self, relationship: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (first, second) = if relationship {
            ("Who or what", "rival, mentor, born in…")
        } else {
            ("Field", "Not written yet")
        };
        let (a, sa) = self.sheet_field(first, "", None, window, cx);
        let (b, sb) = self.sheet_field(second, "", (!relationship).then_some(1), window, cx);
        a.focus_handle(cx).focus(window, cx);
        if let Some(sheet) = &mut self.sheet {
            if relationship {
                sheet.relationships.push((a, b));
            } else {
                sheet.fields.push((a, b));
            }
            sheet._subscriptions.extend([sa, sb]);
        }
        cx.notify();
    }

    // ----- drafting with the assistant -------------------------------------

    /// Asks the assistant to fill the open entry's empty fields (and its
    /// summary, if it has none) from what the writing says. Nothing is kept
    /// until the writer keeps it.
    fn draft_with_ai(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = &self.sheet else { return };
        let Some(path) = sheet.path.clone() else {
            return;
        };
        let entry = sheet.draft(cx).entry(&path);
        let filed = sheet.kind;
        let keys = sheet.empty_fields(cx);
        let want_summary = entry.summary.is_empty();
        let chapters = self.chapters();
        let task = cx.spawn(async move |screen, cx| {
            let name = entry.name.clone();
            let message = cx
                .background_executor()
                .spawn({
                    let keys = keys.clone();
                    async move {
                        let texts = read_all(chapters);
                        let passages = codex::gather_passages(&entry, &texts, 20_000);
                        (!passages.is_empty())
                            .then(|| codex::draft_message(&entry, &keys, &passages))
                    }
                })
                .await;
            let reply = match message {
                Some(message) => {
                    crate::ai::complete(memoire_core::prompts::CODEX_DRAFT_PROMPT, message).await
                }
                None => Err(format!(
                    "No writing mentions “{name}” yet, so there's nothing to draw on."
                )),
            };
            let draft = reply.and_then(|reply| {
                memoire_core::providers::parse_json_reply::<SheetDraft>(&reply).map_err(|_| {
                    "The model's answer couldn't be read. Try again, or use a larger model."
                        .to_string()
                })
            });
            let _ = screen.update(cx, |screen, cx| {
                match draft {
                    Ok(draft) => {
                        let draft = draft.keep_only(&keys, want_summary);
                        let mut suggestions = Vec::new();
                        // First, as it changes which fields the sheet has.
                        if let Some(kind) = draft.other_kind(filed) {
                            suggestions.push(Suggestion {
                                target: Target::Kind(kind),
                                value: format!(
                                    "{}, not {}: the writing reads it as one",
                                    kind_info(kind).0,
                                    kind_info(filed).0.to_lowercase()
                                ),
                            });
                        }
                        if !draft.summary.is_empty() {
                            suggestions.push(Suggestion {
                                target: Target::Summary,
                                value: draft.summary,
                            });
                        }
                        // In the sheet's order, not the model's.
                        for key in &keys {
                            if let Some((_, value)) = draft
                                .fields
                                .iter()
                                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                            {
                                suggestions.push(Suggestion {
                                    target: Target::Field(key.clone()),
                                    value: value.clone(),
                                });
                            }
                        }
                        if suggestions.is_empty() {
                            screen.drafting = None;
                            toast::show(
                                Toast::error("Nothing to suggest")
                                    .description("The writing doesn't say enough yet."),
                                cx,
                            );
                        } else if let Some(drafting) = &mut screen.drafting {
                            drafting.suggestions = Some(suggestions);
                            drafting._task = None;
                        }
                    }
                    Err(error) => {
                        screen.drafting = None;
                        toast::show(
                            Toast::error("Couldn't draft the entry").description(error),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        });
        self.tab = Tab::Sheet;
        self.drafting = Some(Drafting {
            path,
            suggestions: None,
            _task: Some(task),
        });
        cx.notify();
    }

    /// Puts a suggestion into the sheet (unsaved, like typing it), or drops
    /// it; the draft closes with its last suggestion.
    fn settle(&mut self, index: usize, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(suggestion) = self
            .drafting
            .as_mut()
            .and_then(|d| d.suggestions.as_mut())
            .filter(|s| index < s.len())
            .map(|s| s.remove(index))
        else {
            return;
        };
        if keep && self.sheet.is_some() {
            let target = match &suggestion.target {
                Target::Kind(kind) => {
                    self.set_kind(*kind, window, cx);
                    None
                }
                Target::Summary => self.sheet.as_ref().map(|sheet| sheet.summary.clone()),
                Target::Field(key) => {
                    let row = self.sheet.as_ref().and_then(|sheet| {
                        sheet
                            .fields
                            .iter()
                            .find(|(k, _)| k.read(cx).text().trim().eq_ignore_ascii_case(key))
                            .map(|(_, v)| v.clone())
                    });
                    // A new kind took its row away: the writer kept it all the same.
                    Some(row.unwrap_or_else(|| self.push_field(key, window, cx)))
                }
            };
            if let Some(field) = target {
                field.update(cx, |f, cx| f.set_text(&suggestion.value, cx));
            }
        }
        if self
            .drafting
            .as_ref()
            .and_then(|d| d.suggestions.as_ref())
            .is_some_and(Vec::is_empty)
        {
            self.drafting = None;
        }
        cx.notify();
    }

    fn settle_all(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        while self
            .drafting
            .as_ref()
            .and_then(|d| d.suggestions.as_ref())
            .is_some_and(|s| !s.is_empty())
        {
            self.settle(0, keep, window, cx);
        }
        self.drafting = None;
        cx.notify();
    }

    // ----- the list ------------------------------------------------------

    /// The entries the sidebar lists: narrowed by what's typed, by name.
    fn visible(&self, cx: &App) -> Vec<&Entry> {
        let query = self.search.read(cx).text().trim().to_lowercase();
        let mut visible: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| {
                query.is_empty()
                    || e.name.to_lowercase().contains(&query)
                    || e.aliases.iter().any(|a| a.to_lowercase().contains(&query))
                    || e.summary.to_lowercase().contains(&query)
            })
            .collect();
        visible.sort_by_key(|e| e.name.to_lowercase());
        visible
    }

    fn switch_binder(&mut self, binder: Option<String>, cx: &mut Context<Self>) {
        self.menu = None;
        if !self.save(cx) {
            return;
        }
        self.sheet = None;
        self.mentions = None;
        self.drafting = None;
        self.binder = binder;
        self.reload(cx);
    }

    fn toggle_menu(&mut self, menu: Menu, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.menu_closed_at.take() == Some(at) {
            return;
        }
        self.menu = match self.menu {
            Some((open, _)) if open == menu => None,
            _ => Some((menu, at)),
        };
        cx.notify();
    }

    /// ⌘S: the open entry saved.
    fn save_action(&mut self, _: &crate::editor::Save, _: &mut Window, cx: &mut Context<Self>) {
        self.save(cx);
    }

    fn escape(&mut self, _: &crate::shell::Escape, window: &mut Window, cx: &mut Context<Self>) {
        self.back(window, cx);
    }

    // ----- menus ---------------------------------------------------------

    /// The open menu, below where it was opened.
    fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (menu, at) = self.menu?;
        let theme = theme::theme(cx);
        let mut list = crate::ui::menu(&theme)
            .id("codex-menu")
            .occlude()
            .on_mouse_down_out(cx.listener(|screen, event: &MouseDownEvent, _, cx| {
                screen.menu = None;
                screen.menu_closed_at = Some(event.position);
                cx.notify();
            }));
        let binders: Vec<String> = self
            .library
            .binders
            .iter()
            .map(|(b, _)| b.clone())
            .collect();
        match menu {
            Menu::Binder | Menu::Scope => {
                let current = match menu {
                    Menu::Binder => self.binder.clone(),
                    _ => self.sheet.as_ref().and_then(|s| s.scope.clone()),
                };
                let choices = std::iter::once(None).chain(binders.into_iter().map(Some));
                for (i, choice) in choices.enumerate() {
                    let label = match (&choice, menu) {
                        (None, Menu::Binder) => "Shared only".to_string(),
                        (None, _) => "Shared by every binder".to_string(),
                        (Some(b), Menu::Binder) => b.clone(),
                        (Some(b), _) => format!("{b} only"),
                    };
                    let mark = if choice == current { "✓" } else { "" };
                    list = list.child(
                        crate::ui::menu_item(i, label, mark, false, &theme).on_click(cx.listener(
                            move |screen, _, _, cx| {
                                if menu == Menu::Binder {
                                    screen.switch_binder(choice.clone(), cx);
                                } else {
                                    screen.menu = None;
                                    if let Some(sheet) = &mut screen.sheet {
                                        sheet.scope = choice.clone();
                                    }
                                    cx.notify();
                                }
                            },
                        )),
                    );
                }
            }
            Menu::New | Menu::Kind => {
                let current = self.sheet.as_ref().map(|s| s.kind);
                for (i, (kind, label, ..)) in KINDS.iter().enumerate() {
                    let kind = *kind;
                    let (text, mark) = if menu == Menu::New {
                        (format!("New {}", label.to_lowercase()), "")
                    } else {
                        (
                            label.to_string(),
                            if current == Some(kind) { "✓" } else { "" },
                        )
                    };
                    list = list.child(crate::ui::menu_item(i, text, mark, false, &theme).on_click(
                        cx.listener(move |screen, _, window, cx| {
                            if menu == Menu::New {
                                screen.start_new(kind, window, cx);
                            } else {
                                screen.set_kind(kind, window, cx);
                            }
                        }),
                    ));
                }
            }
            Menu::More => {
                let Some(sheet) = &self.sheet else {
                    return None;
                };
                let tick = |on: bool| if on { "✓" } else { "" };
                let found = sheet.match_mode != MatchMode::Off;
                // Kind and scope open their own menu where this one was.
                let then = |next: Menu| {
                    cx.listener(
                        move |screen: &mut Self,
                              _: &gpui::ClickEvent,
                              _: &mut Window,
                              cx: &mut Context<Self>| {
                            screen.menu = Some((next, at));
                            cx.notify();
                        },
                    )
                };
                list = list
                    .w(px(240.))
                    .child(
                        crate::ui::menu_item(
                            "more-kind",
                            "Kind",
                            kind_info(sheet.kind).0,
                            false,
                            &theme,
                        )
                        .on_click(then(Menu::Kind)),
                    )
                    .child(
                        crate::ui::menu_item(
                            "more-scope",
                            "Shared with",
                            if sheet.scope.is_some() {
                                "This binder"
                            } else {
                                "Every binder"
                            },
                            false,
                            &theme,
                        )
                        .on_click(then(Menu::Scope)),
                    )
                    .child(crate::ui::menu_rule(&theme))
                    .child(
                        crate::ui::menu_item(
                            "more-recognise",
                            "Find in the writing",
                            tick(found),
                            false,
                            &theme,
                        )
                        .on_click(cx.listener(|screen, _, _, cx| {
                            if let Some(sheet) = &mut screen.sheet {
                                sheet.match_mode = if sheet.match_mode == MatchMode::Off {
                                    MatchMode::CaseSensitive
                                } else {
                                    MatchMode::Off
                                };
                            }
                            cx.notify();
                        })),
                    )
                    .when(found, |list| {
                        list.child(
                            crate::ui::menu_item(
                                "more-capitals",
                                "Match capitals exactly",
                                tick(sheet.match_mode == MatchMode::CaseSensitive),
                                false,
                                &theme,
                            )
                            .on_click(cx.listener(
                                |screen, _, _, cx| {
                                    if let Some(sheet) = &mut screen.sheet {
                                        sheet.match_mode = match sheet.match_mode {
                                            MatchMode::CaseSensitive => MatchMode::Insensitive,
                                            _ => MatchMode::CaseSensitive,
                                        };
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .child(
                        crate::ui::menu_item(
                            "more-pinned",
                            "Always tell the assistant",
                            tick(sheet.pinned),
                            false,
                            &theme,
                        )
                        .on_click(cx.listener(|screen, _, _, cx| {
                            if let Some(sheet) = &mut screen.sheet {
                                sheet.pinned = !sheet.pinned;
                            }
                            cx.notify();
                        })),
                    );
                if sheet.path.is_some() {
                    list = list.child(crate::ui::menu_rule(&theme)).child(
                        crate::ui::menu_item("delete-entry", "Delete entry…", "", true, &theme)
                            .on_click(cx.listener(|screen, _, _, cx| {
                                screen.menu = None;
                                if let Some(sheet) = &mut screen.sheet {
                                    sheet.confirming = true;
                                }
                                cx.notify();
                            })),
                    );
                }
            }
        }
        let anchor = match menu {
            Menu::New | Menu::More | Menu::Kind | Menu::Scope => gpui::Anchor::TopRight,
            _ => gpui::Anchor::TopLeft,
        };
        Some(
            deferred(
                anchored()
                    .anchor(anchor)
                    .position(at + point(px(0.), px(14.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(list),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// Something that opens `menu` where it's pressed.
    fn opens(
        &self,
        element: gpui::Stateful<gpui::Div>,
        menu: Menu,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        element.cursor_pointer().on_mouse_down(
            MouseButton::Left,
            cx.listener(move |screen, event: &MouseDownEvent, _, cx| {
                screen.toggle_menu(menu, event.position, cx)
            }),
        )
    }
}

/// Names and spellings the writer said to leave alone (`codexIgnored`):
/// not offered as new entries, nor as typos.
pub(crate) fn ignored(cx: &App) -> Vec<String> {
    cx.global::<Store>()
        .get("codexIgnored")
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default()
}

pub(crate) fn ignore(word: &str, cx: &mut App) {
    let mut ignored = ignored(cx);
    if !ignored.iter().any(|w| w == word) {
        ignored.push(word.to_string());
    }
    let raw = serde_json::to_string(&ignored).unwrap_or_default();
    cx.update_global::<Store, _>(|store, _| store.set("codexIgnored", raw));
}

/// The writings' text, where it can be read.
fn read_all(writings: Vec<(String, PathBuf)>) -> Vec<(String, String)> {
    writings
        .into_iter()
        .filter_map(|(name, path)| Some((name, std::fs::read_to_string(path).ok()?)))
        .collect()
}

/// Each entry's mentions chapter by chapter, and names with no entry.
fn study(entries: Vec<Entry>, texts: Vec<(String, String)>) -> Study {
    let chapters: Vec<String> = texts.iter().map(|(name, _)| name.clone()).collect();
    let unknown = codex::unknown_names(&entries, &texts, 3);
    let matrix = codex::matrix(entries, texts);
    let scenes: HashMap<&str, &HashMap<String, usize>> = matrix
        .scenes
        .iter()
        .map(|s| (s.name.as_str(), &s.counts))
        .collect();
    let counts = matrix
        .entities
        .iter()
        .map(|entry| {
            let row = chapters
                .iter()
                .map(|name| {
                    scenes
                        .get(name.as_str())
                        .and_then(|c| c.get(&entry.path))
                        .copied()
                        .unwrap_or(0)
                })
                .collect();
            (entry.path.clone(), row)
        })
        .collect();
    Study {
        chapters,
        counts,
        unknown,
    }
}

/// The first sentence in `text` that names `from`, as plain text.
fn first_sentence(from: &str, mode: MatchMode, name: &str, text: &str) -> Option<String> {
    let probe = Entry {
        path: "probe".into(),
        scope: None,
        name: from.to_string(),
        kind: EntityKind::Character,
        aliases: Vec::new(),
        summary: String::new(),
        fields: Vec::new(),
        relationships: Vec::new(),
        match_mode: if mode == MatchMode::Off {
            MatchMode::CaseSensitive
        } else {
            mode
        },
        pinned: false,
        notes: String::new(),
    };
    let found = codex::mention_snippets(&[probe], "probe", &[(name.to_string(), text.to_string())]);
    let snippet = found.first()?.snippets.first()?;
    Some(snippet.parts.iter().map(|p| p.text.as_str()).collect())
}

impl Focusable for CodexScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CodexScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let l = theme.layout();
        let (bar, body) = match &self.sheet {
            Some(sheet) => (
                self.entry_bar(sheet, &theme, cx),
                self.entry_page(sheet, &theme, cx),
            ),
            None => (self.page_bar(&theme, cx), self.overview(&theme, cx)),
        };
        let menu = self.render_menu(cx);
        div()
            .id("codex")
            .key_context("Codex")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::save_action))
            .on_action(cx.listener(Self::escape))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .gap(px(12.))
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(c.foreground)
            .child(self.sidebar(&theme, cx))
            .child(
                div()
                    .lifted(&theme)
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(l.radius_group))
                    .child(bar)
                    .child(
                        div()
                            .id("codex-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .px(px(32.))
                            .pt(px(8.))
                            .pb(px(56.))
                            .child(body),
                    ),
            )
            .children(menu)
    }
}

/// A short id for something drawn once per entry.
fn id_for(prefix: &str, key: &str) -> SharedString {
    format!("{prefix}-{key}").into()
}
