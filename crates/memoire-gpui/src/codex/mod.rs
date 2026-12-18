//! The codex (`routes/codex`): a sheet for each person, place, group and
//! thing in a binder's stories, on a page in Home's place with the library
//! beside it. The shelf shows them as cards, narrowed by kind or by what's
//! typed; opening one gives its sheet the page, with the way back and its
//! neighbours above it. A sheet is saved when the writer leaves it, as the
//! web app does, or with Save (⌘S); one that can't be saved keeps them on it.
//!
//! Entries live as Markdown under `Codex/` (shared by every binder) and
//! `<binder>/Codex/`; `memoire_core::codex` reads, files and moves them.

use gpui::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement, Pixels, Point, Render, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, Subscription, Task, Window, anchored, deferred, div, prelude::*, px,
};
use memoire_core::codex::{
    self, Entity as Entry, EntityInput, EntityKind, Field, MatchMode, Relationship,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use crate::icons::{IconName, icon};
use crate::library::Library;
use crate::theme::{self, Colors, Theme};
use crate::toast::{self, Toast};
use crate::trash::plural;
use crate::ui::field::{FieldEvent, TextField};
use crate::ui::{ButtonKind, Chrome, Tooltip};

/// The kinds, as the shelf and the sheet name them, with the fields a new
/// sheet of each starts with (`KINDS`).
const KINDS: [(EntityKind, &str, &str, &[&str]); 4] = [
    (
        EntityKind::Character,
        "Character",
        "Characters",
        &["role", "appearance", "personality", "goals", "arc"],
    ),
    (
        EntityKind::Location,
        "Location",
        "Locations",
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
        "Item",
        "Items",
        &["owner", "description", "properties"],
    ),
];

fn kind_info(kind: EntityKind) -> (&'static str, &'static str, &'static [&'static str]) {
    KINDS
        .iter()
        .find(|(k, ..)| *k == kind)
        .map(|(_, label, plural, fields)| (*label, *plural, *fields))
        .unwrap_or(("Character", "Characters", &[]))
}

/// A kind's dot, in the binder palette (`KIND_DOT`).
fn kind_colour(kind: EntityKind, c: &Colors) -> Hsla {
    match kind {
        EntityKind::Character => c.binder_clay,
        EntityKind::Location => c.binder_teal,
        EntityKind::Faction => c.binder_plum,
        EntityKind::Item => c.binder_ochre,
    }
    .into()
}

const MATCH_MODES: [(MatchMode, &str); 3] = [
    (MatchMode::CaseSensitive, "Exact case"),
    (MatchMode::Insensitive, "Any case"),
    (MatchMode::Off, "Never"),
];

pub enum CodexEvent {
    /// Back to where the writer came from.
    Close,
    /// Open a writing that mentions an entry.
    Open(String),
}

/// A sheet as it would be saved, trimmed and with empty rows dropped, to
/// tell whether it changed (`normalized`, `comparable`).
#[derive(Clone, Debug, PartialEq)]
struct Draft {
    scope: Option<String>,
    name: String,
    kind: EntityKind,
    aliases: Vec<String>,
    summary: String,
    fields: Vec<(String, String)>,
    relationships: Vec<(String, String)>,
    match_mode: MatchMode,
    pinned: bool,
    notes: String,
}

impl Draft {
    fn of(entry: &Entry) -> Self {
        Self {
            scope: entry.scope.clone(),
            name: entry.name.trim().to_string(),
            kind: entry.kind,
            aliases: entry.aliases.clone(),
            summary: entry.summary.trim().to_string(),
            fields: entry
                .fields
                .iter()
                .map(|f| (f.key.trim().to_string(), f.value.trim().to_string()))
                .filter(|(k, v)| !k.is_empty() && !v.is_empty())
                .collect(),
            relationships: entry
                .relationships
                .iter()
                .map(|r| (r.to.trim().to_string(), r.kind.trim().to_string()))
                .filter(|(to, _)| !to.is_empty())
                .collect(),
            match_mode: entry.match_mode,
            pinned: entry.pinned,
            notes: entry.notes.trim().to_string(),
        }
    }

    /// A new sheet with nothing typed into it: fine to drop.
    fn is_blank(&self) -> bool {
        self.name.is_empty()
            && self.aliases.is_empty()
            && self.summary.is_empty()
            && self.notes.is_empty()
            && self.fields.is_empty()
            && self.relationships.is_empty()
    }

    fn input(&self) -> EntityInput {
        EntityInput {
            scope: self.scope.clone(),
            name: self.name.clone(),
            kind: self.kind,
            aliases: self.aliases.clone(),
            summary: self.summary.clone(),
            fields: self
                .fields
                .iter()
                .map(|(key, value)| Field {
                    key: key.clone(),
                    value: value.clone(),
                })
                .collect(),
            relationships: self
                .relationships
                .iter()
                .map(|(to, kind)| Relationship {
                    to: to.clone(),
                    kind: kind.clone(),
                })
                .collect(),
            match_mode: self.match_mode,
            pinned: self.pinned,
            notes: self.notes.clone(),
        }
    }
}

/// One entry being edited: its fields as text fields.
struct Sheet {
    /// Where it was read from; none until a new sheet is first saved.
    path: Option<String>,
    /// What it was when opened or last saved.
    saved: Draft,
    kind: EntityKind,
    scope: Option<String>,
    match_mode: MatchMode,
    pinned: bool,
    name: Entity<TextField>,
    aliases: Entity<TextField>,
    summary: Entity<TextField>,
    notes: Entity<TextField>,
    fields: Vec<(Entity<TextField>, Entity<TextField>)>,
    relationships: Vec<(Entity<TextField>, Entity<TextField>)>,
    /// Asking whether to delete it.
    confirming: bool,
    _subscriptions: Vec<Subscription>,
}

impl Sheet {
    fn draft(&self, cx: &App) -> Draft {
        let text = |f: &Entity<TextField>| f.read(cx).text().trim().to_string();
        Draft {
            scope: self.scope.clone(),
            name: text(&self.name),
            kind: self.kind,
            aliases: self
                .aliases
                .read(cx)
                .text()
                .split(',')
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .map(str::to_string)
                .collect(),
            summary: text(&self.summary),
            fields: self
                .fields
                .iter()
                .map(|(k, v)| (text(k), text(v)))
                .filter(|(k, v)| !k.is_empty() && !v.is_empty())
                .collect(),
            relationships: self
                .relationships
                .iter()
                .map(|(to, kind)| (text(to), text(kind)))
                .filter(|(to, _)| !to.is_empty())
                .collect(),
            match_mode: self.match_mode,
            pinned: self.pinned,
            notes: text(&self.notes),
        }
    }

    fn is_dirty(&self, cx: &App) -> bool {
        self.path.is_none() || self.draft(cx) != self.saved
    }
}

pub struct CodexScreen {
    content_dir: PathBuf,
    library: Rc<Library>,
    /// The binder whose codex shows, with the shared entries; none for the
    /// shared codex on its own.
    binder: Option<String>,
    entries: Vec<Entry>,
    /// The kind the shelf is narrowed to.
    kind: Option<EntityKind>,
    search: Entity<TextField>,
    sheet: Option<Sheet>,
    /// For each entry, the binder's writings that mention it, in book order,
    /// and how often.
    mentions: HashMap<String, Vec<(String, usize)>>,
    counting: Option<Task<()>>,
    /// The binder picker or the new-entry menu, and where the press that
    /// closed one from outside was, so it doesn't reopen it.
    menu: Option<Menu>,
    menu_closed_at: Option<Point<Pixels>>,
    /// An entry just renamed whose old name the writings still use.
    renamed: Option<Renamed>,
    finding_renamed: Option<Task<()>>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _search: Subscription,
}

/// An entry renamed from `from` to `to`, and the writings that still say
/// `from`, with how often.
struct Renamed {
    path: String,
    from: String,
    to: String,
    mode: MatchMode,
    writings: Vec<(String, PathBuf, usize)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Binder,
    New,
    Scope,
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
                    FieldEvent::Cancel => screen.back(window, cx),
                    _ => {}
                },
            );
        let mut screen = Self {
            content_dir,
            library,
            binder: binder.filter(|b| !b.is_empty()),
            entries: Vec::new(),
            kind: None,
            search,
            sheet: None,
            mentions: HashMap::new(),
            counting: None,
            menu: None,
            menu_closed_at: None,
            renamed: None,
            finding_renamed: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _search: subscription,
        };
        screen.reload(cx);
        screen
    }

    /// Reads the entries again, and counts their mentions.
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
        self.count_mentions(cx);
        cx.notify();
    }

    pub fn set_library(&mut self, library: Rc<Library>, cx: &mut Context<Self>) {
        self.library = library;
        self.count_mentions(cx);
    }

    /// Where each entry is named in the binder's writings, read off the
    /// main thread. The shared codex alone has no writings to count.
    fn count_mentions(&mut self, cx: &mut Context<Self>) {
        let Some(binder) = self.binder.clone() else {
            self.mentions.clear();
            self.counting = None;
            return;
        };
        let library = &self.library;
        let in_order: Vec<(String, PathBuf)> = crate::manuscript::outline(
            library.writings.iter().map(|w| w.name.as_str()),
            library.folders.iter().map(String::as_str),
            &binder,
            |name| library.find(name).and_then(|w| w.order.clone()),
        )
        .into_iter()
        .filter(|e| !e.folder)
        .filter_map(|e| Some((e.path.clone(), library.find(&e.path)?.path.clone())))
        .collect();
        let entries = self.entries.clone();
        self.counting = Some(cx.spawn(async move |screen, cx| {
            let mentions = cx
                .background_executor()
                .spawn(async move { mentions(entries, in_order) })
                .await;
            let _ = screen.update(cx, |screen, cx| {
                screen.mentions = mentions;
                screen.counting = None;
                cx.notify();
            });
        }));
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
            "Ari, the Ashborn girl",
            &entry.aliases.join(", "),
            None,
            &mut subscriptions,
        );
        let summary = make(
            "One or two lines.",
            &entry.summary,
            Some(2),
            &mut subscriptions,
        );
        let notes = make(
            "Anything else worth remembering.",
            &entry.notes,
            Some(6),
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
                    make("", v, Some(1), &mut subscriptions),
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
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Opens the entry at `path` (content-relative), as a click on it would.
    pub fn show_entry(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.entries.iter().find(|e| e.path == path).cloned() {
            self.open_entry(&entry, window, cx);
        }
    }

    /// A blank sheet of `kind`, its name field ready.
    fn start_new(&mut self, kind: EntityKind, window: &mut Window, cx: &mut Context<Self>) {
        if !self.save(cx) {
            return;
        }
        let blank = Entry {
            path: String::new(),
            scope: self.binder.clone(),
            name: String::new(),
            kind,
            aliases: Vec::new(),
            summary: String::new(),
            fields: Vec::new(),
            relationships: Vec::new(),
            match_mode: MatchMode::CaseSensitive,
            pinned: false,
            notes: String::new(),
        };
        let sheet = self.sheet_for(&blank, window, cx);
        sheet.name.focus_handle(cx).focus(window, cx);
        self.sheet = Some(sheet);
        cx.notify();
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

    /// Looks, off the main thread, for writings that still use an entry's
    /// old name: its binder's, or every writing for a shared entry.
    fn find_renamed(&mut self, saved: &Entry, from: String, cx: &mut Context<Self>) {
        self.renamed = None;
        let writings: Vec<(String, PathBuf)> = match &saved.scope {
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
        };
        let (path, to, mode) = (
            saved.path.clone(),
            saved.name.trim().to_string(),
            saved.match_mode,
        );
        self.finding_renamed = Some(cx.spawn(async move |screen, cx| {
            let search = from.clone();
            let found = cx
                .background_executor()
                .spawn(async move {
                    writings
                        .into_iter()
                        .filter_map(|(name, path)| {
                            let text = std::fs::read_to_string(&path).ok()?;
                            let n = codex::rename_mentions(&text, &search, "", mode).1;
                            (n > 0).then_some((name, path, n))
                        })
                        .collect::<Vec<_>>()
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
                        writings: found,
                    });
                    cx.notify();
                }
            });
        }));
    }

    /// Changes the old name to the new one in every writing that still uses
    /// it. Each one changed is saved as a new version, so its history can
    /// take it back.
    fn replace_renamed(&mut self, cx: &mut Context<Self>) {
        let Some(renamed) = self.renamed.take() else {
            return;
        };
        let (mut changed, mut failed) = (0, Vec::new());
        for (name, path, _) in &renamed.writings {
            let Ok(text) = crate::shell::read_writing(name, path, cx) else {
                failed.push(name.clone());
                continue;
            };
            let (fresh, n) =
                codex::rename_mentions(&text, &renamed.from, &renamed.to, renamed.mode);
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
        let said = if failed.is_empty() {
            Toast::success(format!(
                "“{}” is now “{}” in {}",
                renamed.from,
                renamed.to,
                plural(changed, "writing")
            ))
        } else {
            Toast::error(format!(
                "Couldn't change {}",
                plural(failed.len(), "writing")
            ))
            .description(failed.join(", "))
        };
        toast::show(said, cx);
        self.count_mentions(cx);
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
        self.reload(cx);
    }

    /// Esc: from a sheet to the shelf, from the shelf out of the codex.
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
            if self.save(cx) {
                self.sheet = None;
                cx.notify();
            }
        } else {
            cx.emit(CodexEvent::Close);
        }
    }

    fn set_kind(&mut self, kind: EntityKind, window: &mut Window, cx: &mut Context<Self>) {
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
            let (value, b) = self.sheet_field("", v, Some(1), window, cx);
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

    fn add_row(&mut self, relationship: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (first, second) = if relationship {
            ("Who or what", "rival, mentor, born in…")
        } else {
            ("Field", "")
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

    // ----- the shelf -----------------------------------------------------

    /// The entries the shelf shows: narrowed by what's typed and by kind,
    /// by name.
    fn visible(&self, cx: &App) -> Vec<&Entry> {
        let query = self.search.read(cx).text().trim().to_lowercase();
        let mut visible: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| self.kind.is_none_or(|k| e.kind == k))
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
        self.binder = binder;
        self.reload(cx);
    }

    fn toggle_menu(&mut self, menu: Menu, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.menu_closed_at.take() == Some(at) {
            return;
        }
        self.menu = if self.menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.key == "s" && keystroke.modifiers.secondary(cx) {
            self.save(cx);
            cx.stop_propagation();
        } else if keystroke.key == "escape" {
            self.back(window, cx);
            cx.stop_propagation();
        }
    }

    // ----- drawing -------------------------------------------------------

    fn top_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let l = theme.layout();
        let foreground = c.foreground;
        let dot = match &self.binder {
            Some(binder) => {
                crate::library::binder_colour(binder, cx.global::<crate::store::Store>(), c).into()
            }
            None => Hsla::from(c.muted_foreground).opacity(0.4),
        };
        let binder = div()
            .id("codex-binder")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(26.))
            .px(px(10.))
            .max_w(px(220.))
            .rounded_full()
            .bg(c.fill)
            .text_size(px(12.))
            .cursor_pointer()
            .hover(move |s| s.text_color(foreground))
            .child(div().flex_none().size(px(8.)).rounded_full().bg(dot))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(self.binder.clone().unwrap_or("Shared only".into())),
            )
            .child(icon(IconName::ChevronDown, 12., 2.).text_color(c.muted_foreground))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|screen, event: &MouseDownEvent, _, cx| {
                    screen.toggle_menu(Menu::Binder, event.position, cx)
                }),
            );
        let new = crate::ui::button(
            "codex-new",
            Some(IconName::Plus),
            "New entry",
            ButtonKind::Primary,
            true,
            theme,
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|screen, event: &MouseDownEvent, _, cx| {
                screen.toggle_menu(Menu::New, event.position, cx)
            }),
        );
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(l.toolbar_height))
            .pl(px(l.toolbar_pad_left))
            .pr(px(l.toolbar_pad_right))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Codex"))
            .child(binder)
            .child(div().flex_1())
            .child(new)
            .into_any_element()
    }

    /// The open menu, under what opened it.
    fn menu(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu?;
        let mut list = crate::ui::menu(theme)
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
        let (anchor, top, left) = match menu {
            Menu::Binder => (gpui::Anchor::TopLeft, px(40.), Some(px(80.))),
            Menu::New => (gpui::Anchor::TopRight, px(40.), None),
            Menu::Scope => (gpui::Anchor::TopLeft, px(0.), Some(px(0.))),
        };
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
                        (Some(b), _) => b.clone(),
                    };
                    let mark = if choice == current { "✓" } else { "" };
                    list = list.child(crate::ui::menu_item(i, label, mark, false, theme).on_click(
                        cx.listener(move |screen, _, _, cx| {
                            if menu == Menu::Binder {
                                screen.switch_binder(choice.clone(), cx);
                            } else {
                                screen.menu = None;
                                if let Some(sheet) = &mut screen.sheet {
                                    sheet.scope = choice.clone();
                                }
                                cx.notify();
                            }
                        }),
                    ));
                }
            }
            Menu::New => {
                for (i, (kind, label, ..)) in KINDS.iter().enumerate() {
                    let kind = *kind;
                    list = list.child(
                        crate::ui::menu_item(
                            i,
                            format!("New {}", label.to_lowercase()),
                            "",
                            false,
                            theme,
                        )
                        .on_click(cx.listener(
                            move |screen, _, window, cx| {
                                screen.menu = None;
                                screen.start_new(kind, window, cx);
                            },
                        )),
                    );
                }
            }
        }
        if menu == Menu::Scope {
            // Drawn in place by the sheet's "Belongs to" row.
            return Some(list.into_any_element());
        }
        let l = theme.layout();
        let mut holder = div().absolute().top(top);
        holder = match left {
            Some(left) => holder.left(left + px(l.toolbar_pad_left)),
            None => holder.right(px(l.toolbar_pad_right)),
        };
        Some(
            holder
                .child(deferred(anchored().anchor(anchor).child(list)).with_priority(1))
                .into_any_element(),
        )
    }

    fn chip(id: impl Into<gpui::ElementId>, on: bool, theme: &Theme) -> gpui::Stateful<gpui::Div> {
        let c = theme.colors();
        let foreground = c.foreground;
        let chip = div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(26.))
            .px(px(10.))
            .rounded_full()
            .text_size(px(12.))
            .cursor_pointer();
        if on {
            chip.bg(c.selection).text_color(c.foreground)
        } else {
            chip.bg(c.fill)
                .text_color(c.muted_foreground)
                .hover(move |s| s.text_color(foreground))
        }
    }

    fn shelf(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        if self.entries.is_empty() {
            return self.empty(theme, cx);
        }
        let count = |kind: Option<EntityKind>| {
            self.entries
                .iter()
                .filter(|e| kind.is_none_or(|k| e.kind == k))
                .count()
        };
        let mut chips = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .pb(px(20.))
            .child(
                Self::chip("kind-all", self.kind.is_none(), theme)
                    .child("All")
                    .child(div().opacity(0.7).child(count(None).to_string()))
                    .on_click(cx.listener(|screen, _, _, cx| {
                        screen.kind = None;
                        cx.notify();
                    })),
            );
        for (kind, _, plural, _) in KINDS {
            chips = chips.child(
                Self::chip(
                    SharedString::from(format!("kind-{plural}")),
                    self.kind == Some(kind),
                    theme,
                )
                .child(div().size(px(8.)).rounded_full().bg(kind_colour(kind, c)))
                .child(plural)
                .child(div().opacity(0.7).child(count(Some(kind)).to_string()))
                .on_click(cx.listener(move |screen, _, _, cx| {
                    screen.kind = Some(kind);
                    cx.notify();
                })),
            );
        }
        chips = chips.child(
            div()
                .ml_auto()
                .flex()
                .items_center()
                .gap(px(6.))
                .w(px(200.))
                .h(px(28.))
                .px(px(8.))
                .rounded(px(7.))
                .bg(c.fill)
                .overflow_hidden()
                .child(icon(IconName::Search, 13., 1.8).text_color(c.muted_foreground))
                .child(self.search.clone()),
        );
        let visible = self.visible(cx);
        let body = if visible.is_empty() {
            div()
                .py(px(64.))
                .flex()
                .justify_center()
                .text_color(c.muted_foreground)
                .child("No entry matches that.")
                .into_any_element()
        } else {
            let cards: Vec<AnyElement> = visible
                .iter()
                .map(|entry| self.card(entry, theme, cx))
                .collect();
            div()
                .flex()
                .flex_wrap()
                .gap(px(12.))
                .children(cards)
                .into_any_element()
        };
        div().child(chips).child(body).into_any_element()
    }

    fn card(&self, entry: &Entry, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let fill = c.fill;
        let blurb = if !entry.summary.trim().is_empty() {
            entry.summary.trim().to_string()
        } else {
            entry
                .fields
                .iter()
                .find(|f| !f.value.trim().is_empty())
                .map(|f| f.value.trim().to_string())
                .unwrap_or_else(|| "No summary yet".into())
        };
        let mentions: usize = self
            .mentions
            .get(&entry.path)
            .map_or(0, |m| m.iter().map(|(_, n)| n).sum());
        let mut meta = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .meta(theme)
            .child(
                div()
                    .flex_none()
                    .size(px(8.))
                    .rounded_full()
                    .bg(kind_colour(entry.kind, c)),
            )
            .child(kind_info(entry.kind).0);
        if entry.scope.is_none() && self.binder.is_some() {
            meta = meta.child("· shared");
        }
        if mentions > 0 {
            meta = meta.child(
                div()
                    .id(SharedString::from(format!("mentions-{}", entry.path)))
                    .ml(px(2.))
                    .child(format!("· {mentions}"))
                    .tooltip(move |_, cx| {
                        cx.new(|_| Tooltip(format!("{mentions} mentions").into()))
                            .into()
                    }),
            );
        }
        let open = entry.clone();
        div()
            .id(SharedString::from(format!("entry-{}", entry.path)))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .w(px(164.))
            .pt(px(12.))
            .pb(px(10.))
            .px(px(8.))
            .rounded(px(14.))
            .cursor_pointer()
            .hover(move |s| s.bg(fill))
            .on_click(
                cx.listener(move |screen, _, window, cx| screen.open_entry(&open, window, cx)),
            )
            .child(crate::tiles::page(&entry.name, &blurb, theme))
            .child(
                div()
                    .mt(px(6.))
                    .max_w_full()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(entry.name.clone()),
            )
            .child(meta)
            .into_any_element()
    }

    fn empty(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let whose = self.binder.clone().unwrap_or("your stories".into());
        let mut buttons = div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(px(8.))
            .pt(px(8.));
        for (i, (kind, label, ..)) in KINDS.iter().enumerate() {
            let kind = *kind;
            buttons = buttons.child(
                crate::ui::button(
                    SharedString::from(format!("empty-new-{i}")),
                    Some(IconName::Plus),
                    format!("New {}", label.to_lowercase()),
                    if i == 0 {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Ghost
                    },
                    true,
                    theme,
                )
                .on_click(
                    cx.listener(move |screen, _, window, cx| screen.start_new(kind, window, cx)),
                ),
            );
        }
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .py(px(96.))
            .text_color(c.muted_foreground)
            .child(icon(IconName::BookUser, 30., 1.4).text_color(c.placeholder))
            .child(div().max_w(px(380.)).text_center().child(format!(
                "Keep sheets for the people, places, groups and things in {whose}."
            )))
            .child(buttons)
            .into_any_element()
    }

    /// The head over an open sheet: back to the shelf, and its neighbours.
    fn sheet_head(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors();
        let foreground = c.foreground;
        let fill = c.fill;
        let path = self.sheet.as_ref().and_then(|s| s.path.clone());
        let visible = self.visible(cx);
        let shelf: Vec<&Entry> = if visible.is_empty() {
            self.entries.iter().collect()
        } else {
            visible
        };
        let at = path
            .as_deref()
            .and_then(|p| shelf.iter().position(|e| e.path == p));
        let mut head = div().flex().items_center().gap(px(4.)).pb(px(16.)).child(
            div()
                .id("all-entries")
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(28.))
                .ml(px(-8.))
                .px(px(8.))
                .rounded_full()
                .text_color(c.muted_foreground)
                .cursor_pointer()
                .hover(move |s| s.bg(fill).text_color(foreground))
                .child(icon(IconName::ChevronLeft, 15., 1.7).text_color(c.muted_foreground))
                .child("All entries")
                .on_click(cx.listener(|screen, _, window, cx| screen.back(window, cx))),
        );
        if let Some(at) = at.filter(|_| shelf.len() > 1) {
            let step = |id: &'static str, glyph, to: Option<&Entry>| {
                let target = to.cloned();
                let tip: SharedString = to.map_or("".into(), |e| e.name.clone().into());
                let button = div()
                    .id(id)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .rounded_full()
                    .text_color(c.muted_foreground)
                    .child(icon(glyph, 15., 1.7).text_color(c.muted_foreground));
                match target {
                    Some(target) => button
                        .cursor_pointer()
                        .hover(move |s| s.bg(fill).text_color(foreground))
                        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                        .on_click(cx.listener(move |screen, _, window, cx| {
                            screen.open_entry(&target, window, cx)
                        })),
                    None => button.opacity(0.35),
                }
            };
            head = head.child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(step(
                        "previous-entry",
                        IconName::ChevronLeft,
                        at.checked_sub(1).map(|i| shelf[i]),
                    ))
                    .child(
                        div()
                            .meta(theme)
                            .child(format!("{} / {}", at + 1, shelf.len())),
                    )
                    .child(step(
                        "next-entry",
                        IconName::ChevronRight,
                        shelf.get(at + 1).copied(),
                    )),
            );
        }
        head.into_any_element()
    }

    fn render_sheet(&self, sheet: &Sheet, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let scope_menu = (self.menu == Some(Menu::Scope))
            .then(|| self.menu(theme, cx))
            .flatten()
            .map(|list| {
                deferred(
                    anchored()
                        .anchor(gpui::Anchor::TopLeft)
                        .child(div().mt(px(30.)).child(list)),
                )
                .with_priority(1)
            });
        let c = theme.colors();
        let foreground = c.foreground;
        let label = |text: &str| {
            div()
                .text_size(px(12.))
                .text_color(c.muted_foreground)
                .child(text.to_string())
        };
        let section = |text: &str| {
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.muted_foreground)
                .child(text.to_string())
        };
        let well = |field: &Entity<TextField>| {
            div()
                .flex()
                .items_center()
                .min_h(px(30.))
                .px(px(8.))
                .py(px(5.))
                .rounded(px(6.))
                .bg(c.fill)
                .overflow_hidden()
                .child(field.clone())
        };
        let remove = |id: SharedString, relationship: bool, i: usize| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(30.))
                .rounded_full()
                .text_color(c.muted_foreground)
                .cursor_pointer()
                .hover(move |s| s.text_color(foreground))
                .child(icon(IconName::X, 14., 1.5).text_color(c.muted_foreground))
                .on_click(cx.listener(move |screen, _, _, cx| {
                    if let Some(sheet) = &mut screen.sheet {
                        let rows = if relationship {
                            &mut sheet.relationships
                        } else {
                            &mut sheet.fields
                        };
                        if i < rows.len() {
                            rows.remove(i);
                        }
                    }
                    cx.notify();
                }))
        };
        let add = |id: &'static str, text: &'static str, relationship: bool| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(c.muted_foreground)
                .cursor_pointer()
                .hover(move |s| s.text_color(foreground))
                .child(icon(IconName::Plus, 12., 1.5).text_color(c.muted_foreground))
                .child(text)
                .on_click(cx.listener(move |screen, _, window, cx| {
                    screen.add_row(relationship, window, cx)
                }))
        };

        let dirty = sheet.is_dirty(cx);
        let named = !sheet.name.read(cx).text().trim().is_empty();
        let save = crate::ui::button(
            "save-entry",
            None,
            if dirty { "Save" } else { "Saved" },
            ButtonKind::Primary,
            dirty && named,
            theme,
        )
        .when(dirty && named, |b| {
            b.on_click(cx.listener(|screen, _, _, cx| {
                screen.save(cx);
            }))
        });
        let delete = sheet.path.is_some().then(|| {
            div()
                .id("delete-entry")
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.))
                .rounded_full()
                .text_color(c.muted_foreground)
                .cursor_pointer()
                .hover({
                    let red = c.destructive;
                    move |s| s.text_color(red)
                })
                .tooltip(|_, cx| cx.new(|_| Tooltip("Delete entry".into())).into())
                .child(icon(IconName::Trash2, 14., 1.5).text_color(c.muted_foreground))
                .on_click(cx.listener(|screen, _, _, cx| {
                    if let Some(sheet) = &mut screen.sheet {
                        sheet.confirming = true;
                    }
                    cx.notify();
                }))
        });
        let name = div()
            .flex()
            .items_start()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(theme::SERIF)
                    .text_size(px(28.))
                    .line_height(px(36.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c.heading_foreground)
                    .child(sheet.name.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .pt(px(4.))
                    .children(delete)
                    .child(save),
            );
        let confirm = sheet.confirming.then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(10.))
                .bg(c.fill)
                .child(div().flex_1().child(format!(
                    "Delete “{}”? This can't be undone.",
                    sheet.saved.name
                )))
                .child(
                    crate::ui::button(
                        "cancel-delete",
                        None,
                        "Cancel",
                        ButtonKind::Ghost,
                        true,
                        theme,
                    )
                    .on_click(cx.listener(|screen, _, _, cx| {
                        if let Some(sheet) = &mut screen.sheet {
                            sheet.confirming = false;
                        }
                        cx.notify();
                    })),
                )
                .child(
                    crate::ui::button(
                        "confirm-delete",
                        None,
                        "Delete",
                        ButtonKind::Secondary,
                        true,
                        theme,
                    )
                    .text_color(c.destructive)
                    .on_click(cx.listener(|screen, _, _, cx| screen.delete(cx))),
                )
        });

        let renamed = self
            .renamed
            .as_ref()
            .filter(|r| sheet.path.as_deref() == Some(r.path.as_str()))
            .map(|r| {
                let mentions: usize = r.writings.iter().map(|(.., n)| n).sum();
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(10.))
                    .bg(c.fill)
                    .child(icon(IconName::Replace, 14., 1.6).text_color(c.muted_foreground))
                    .child(div().flex_1().min_w_0().child(format!(
                        "Renamed from “{}”. {} still {} “{}” {}.",
                        r.from,
                        plural(r.writings.len(), "writing"),
                        if r.writings.len() == 1 { "says" } else { "say" },
                        r.from,
                        if mentions == 1 {
                            "once".to_string()
                        } else {
                            format!("{mentions} times")
                        },
                    )))
                    .child(
                        crate::ui::button(
                            "replace-renamed",
                            None,
                            format!("Change to “{}”", r.to),
                            ButtonKind::Secondary,
                            true,
                            theme,
                        )
                        .on_click(cx.listener(|screen, _, _, cx| screen.replace_renamed(cx))),
                    )
                    .child(
                        div()
                            .id("dismiss-renamed")
                            .cursor_pointer()
                            .child(icon(IconName::X, 14., 1.5).text_color(c.muted_foreground))
                            .on_click(cx.listener(|screen, _, _, cx| {
                                screen.renamed = None;
                                cx.notify();
                            })),
                    )
            });

        let mut kinds = div().flex().flex_wrap().gap(px(4.));
        for (kind, label, ..) in KINDS {
            kinds = kinds.child(
                Self::chip(
                    SharedString::from(format!("sheet-kind-{label}")),
                    sheet.kind == kind,
                    theme,
                )
                .child(label)
                .on_click(
                    cx.listener(move |screen, _, window, cx| screen.set_kind(kind, window, cx)),
                ),
            );
        }
        let scope = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(label("Belongs to"))
            .child(
                div()
                    .id("sheet-scope")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(c.fill)
                    .cursor_pointer()
                    .child(
                        div().flex_1().truncate().child(
                            sheet
                                .scope
                                .clone()
                                .unwrap_or("Shared by every binder".into()),
                        ),
                    )
                    .child(icon(IconName::ChevronDown, 12., 2.).text_color(c.muted_foreground))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|screen, event: &MouseDownEvent, _, cx| {
                            screen.toggle_menu(Menu::Scope, event.position, cx)
                        }),
                    )
                    .children(scope_menu),
            );

        let fields: Vec<AnyElement> = sheet
            .fields
            .iter()
            .enumerate()
            .map(|(i, (key, value))| {
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .w(px(128.))
                            .flex_none()
                            .text_color(c.muted_foreground)
                            .child(well(key)),
                    )
                    .child(div().flex_1().min_w_0().child(well(value)))
                    .child(remove(format!("remove-field-{i}").into(), false, i))
                    .into_any_element()
            })
            .collect();
        let relationships: Vec<AnyElement> = sheet
            .relationships
            .iter()
            .enumerate()
            .map(|(i, (to, kind))| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(well(to)))
                    .child(div().flex_1().min_w_0().child(well(kind)))
                    .child(remove(format!("remove-rel-{i}").into(), true, i))
                    .into_any_element()
            })
            .collect();

        let mut modes = crate::ui::segmented(theme);
        for (i, (mode, text)) in MATCH_MODES.iter().enumerate() {
            let mode = *mode;
            modes = modes.child(
                crate::ui::seg_button(("match-mode", i), sheet.match_mode == mode, theme)
                    .child(*text)
                    .on_click(cx.listener(move |screen, _, _, cx| {
                        if let Some(sheet) = &mut screen.sheet {
                            sheet.match_mode = mode;
                        }
                        cx.notify();
                    })),
            );
        }
        let pin_where = sheet
            .scope
            .as_ref()
            .map_or(String::new(), |b| format!(" in {b}"));
        let pinned = div()
            .id("pinned")
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .child(crate::ui::checkbox(sheet.pinned, theme))
            .child(format!(
                "Always give this sheet to the assistant{pin_where}"
            ))
            .on_click(cx.listener(|screen, _, _, cx| {
                if let Some(sheet) = &mut screen.sheet {
                    sheet.pinned = !sheet.pinned;
                }
                cx.notify();
            }));

        // Where it's named in the binder's writings, in book order.
        let appearances = sheet
            .path
            .as_ref()
            .and_then(|p| self.mentions.get(p))
            .filter(|m| !m.is_empty())
            .map(|found| {
                let rows: Vec<AnyElement> = found
                    .iter()
                    .enumerate()
                    .map(|(i, (name, n))| {
                        let name = name.clone();
                        let fill = c.fill;
                        div()
                            .id(("appearance", i))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(30.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(fill))
                            .child(
                                icon(IconName::FileText, 14., 1.6).text_color(c.muted_foreground),
                            )
                            .child(div().flex_1().truncate().child(crate::trash::label(&name)))
                            .child(div().meta(theme).child(n.to_string()))
                            .on_click(cx.listener(move |screen, _, _, cx| {
                                if screen.save(cx) {
                                    cx.emit(CodexEvent::Open(name.clone()));
                                }
                            }))
                            .into_any_element()
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(section(&format!(
                        "Mentioned in {}",
                        self.binder.as_deref().unwrap_or("")
                    )))
                    .child(div().flex().flex_col().ml(px(-8.)).children(rows))
            });

        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .max_w(px(680.))
            .child(name)
            .children(confirm)
            .children(renamed)
            .child(
                div()
                    .flex()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .flex_1()
                            .child(label("Kind"))
                            .child(kinds),
                    )
                    .child(div().flex_1().child(scope)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(label("Also known as (comma separated)"))
                    .child(well(&sheet.aliases)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(label("Summary (the assistant always sees this)"))
                    .child(well(&sheet.summary)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(section("Details"))
                    .children(fields)
                    .child(add("add-field", "Add field", false)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(section("Relationships"))
                    .children(relationships)
                    .child(add("add-relationship", "Add relationship", true)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(section("Notes"))
                    .child(well(&sheet.notes)),
            )
            .children(appearances)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(section("Assistant"))
                    .child(label("Find in writing"))
                    .child(div().flex().child(modes))
                    .child(pinned),
            )
            .into_any_element()
    }
}

/// For each entry, the writings (`(name, path)`, in book order) that name
/// it, and how often.
fn mentions(
    entries: Vec<Entry>,
    writings: Vec<(String, PathBuf)>,
) -> HashMap<String, Vec<(String, usize)>> {
    let order: Vec<String> = writings.iter().map(|(name, _)| name.clone()).collect();
    let texts: Vec<(String, String)> = writings
        .into_iter()
        .filter_map(|(name, path)| Some((name, std::fs::read_to_string(path).ok()?)))
        .collect();
    let matrix = codex::matrix(entries, texts);
    let mut found: HashMap<String, Vec<(String, usize)>> = HashMap::new();
    for name in &order {
        let Some(scene) = matrix.scenes.iter().find(|s| &s.name == name) else {
            continue;
        };
        for (path, n) in &scene.counts {
            if *n > 0 {
                found
                    .entry(path.clone())
                    .or_default()
                    .push((name.clone(), *n));
            }
        }
    }
    found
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
        let body = match &self.sheet {
            Some(sheet) => div()
                .child(self.sheet_head(&theme, cx))
                .child(self.render_sheet(sheet, &theme, cx))
                .into_any_element(),
            None => self.shelf(&theme, cx),
        };
        let menu = self
            .menu
            .filter(|m| *m != Menu::Scope)
            .and_then(|_| self.menu(&theme, cx));
        div()
            .id("codex")
            .key_context("Codex")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .lifted(&theme)
            .relative()
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(l.radius_group))
            .font_family(theme::system_ui())
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(c.foreground)
            .child(self.top_bar(&theme, cx))
            .child(
                div()
                    .id("codex-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(px(28.))
                    .pt(px(12.))
                    .pb(px(56.))
                    .child(body),
            )
            .children(menu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(fields: &[(&str, &str)]) -> Entry {
        Entry {
            path: "Codex/Characters/Ari.md".into(),
            scope: None,
            name: " Ari ".into(),
            kind: EntityKind::Character,
            aliases: vec!["the girl".into()],
            summary: String::new(),
            fields: fields
                .iter()
                .map(|(k, v)| Field {
                    key: k.to_string(),
                    value: v.to_string(),
                })
                .collect(),
            relationships: Vec::new(),
            match_mode: MatchMode::CaseSensitive,
            pinned: false,
            notes: String::new(),
        }
    }

    #[test]
    fn a_draft_drops_empty_rows_and_trims() {
        let draft = Draft::of(&entry(&[("role", " hero "), ("arc", "")]));
        assert_eq!(draft.name, "Ari");
        assert_eq!(draft.fields, vec![("role".to_string(), "hero".to_string())]);
        assert!(!draft.is_blank());
        // An empty template field doesn't make a sheet differ from its file.
        assert_eq!(draft, Draft::of(&entry(&[("role", "hero")])));
    }
}
