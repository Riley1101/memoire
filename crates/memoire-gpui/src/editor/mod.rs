//! The editing surface: `editor-core` drawn by GPUI, in the same process.
//!
//! The engine owns the document, the selection and history; this view owns
//! only what a screen has to: where text landed on it (for clicks, arrow keys
//! and the input method's candidate window) and the input method's
//! uncommitted text. Every edit is an engine command, applied directly.

mod commands;
mod figure;
mod find;
mod html_paste;
mod input;
mod links;
mod marks;
mod mentions;
mod motion;
mod mouse;
pub use links::DOC_REF_PREFIX;
pub use marks::MarkHit;
pub use mentions::Mention;
#[cfg(feature = "desktop")]
pub use passage::Passage;
pub use render::BookPage;
pub use scroll::{BOOK_HEADER, Runs, Scroll, Spot, new_list};

#[cfg(feature = "desktop")]
mod passage;
mod popover;
mod prose;
mod render;
mod save;
mod script;
mod scroll;
mod slash;
pub mod text;
mod typing;

use crate::ui::text_layout::{Placed, caret_origin, closest_index, line_rects, range_rects};
use editor_core::{
    Block, BlockId, BlockKind, Change, Direction, Document, Editor, EditorCommand, EditorError,
    MarkSet, Position, ScriptElement, SelectionRange, markdown,
};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, Entity,
    EventEmitter, FocusHandle, Focusable, FontStyle, FontWeight, Hsla, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollHandle,
    StrikethroughStyle, StyledText, Subscription, TextRun, TextStyle, UnderlineStyle, Window,
    actions, canvas, div, fill, list, point, prelude::*, px, size,
};
use prose::Prose;
use regex::Regex;
use render::{Decorate, Decorations};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use text::{BlockDisplay, Composition, Decoration, Span};

use crate::theme::{self, Flavour, PageWidth, Theme};
use crate::ui::field::{FieldEvent, TextField};
use crate::ui::{seg_button, segmented};
use editor_core::fountain;

const HEADER: usize = 1;
const FOOTER: usize = 1;

const PLACEHOLDER: &str = "Start writing…  type / for commands";

pub fn first_words(markdown: &str, limit: usize) -> String {
    fn walk(blocks: &[Block], out: &mut String, limit: usize) {
        for block in blocks {
            if out.chars().count() >= limit {
                return;
            }
            let lists = block.child_lists();
            if lists.is_empty() {
                if let Some(text) = text::engine_text(block) {
                    let text = text.replace('\u{FFFC}', "");
                    let text = text.trim();
                    if !text.is_empty() {
                        if !out.is_empty() {
                            out.push(' ');
                        }
                        out.push_str(text);
                    }
                }
            } else {
                for list in lists {
                    walk(list, out, limit);
                }
            }
        }
    }
    let document = editor_core::parse("", markdown);
    let mut out = String::new();
    walk(document.blocks(), &mut out, limit);
    match out.char_indices().nth(limit) {
        Some((cut, _)) => out[..cut].to_string(),
        None => out,
    }
}

const UNTITLED: &str = "Untitled";

actions!(
    editor,
    [
        Backspace,
        DeleteForward,
        DeleteWordBackward,
        Enter,
        Left,
        Right,
        Up,
        Down,
        WordLeft,
        WordRight,
        LineStart,
        LineEnd,
        DocumentStart,
        DocumentEnd,
        ParagraphUp,
        ParagraphDown,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectWordLeft,
        SelectWordRight,
        SelectLineStart,
        SelectLineEnd,
        SelectParagraphUp,
        SelectParagraphDown,
        SelectDocumentStart,
        SelectDocumentEnd,
        SelectAll,
        Undo,
        Redo,
        Bold,
        Italic,
        InlineCode,
        Heading1,
        Heading2,
        Heading3,
        BodyText,
        SceneHeading,
        ActionLine,
        CharacterCue,
        Parenthetical,
        DialogueLine,
        TransitionLine,
        CenteredLine,
        BulletedList,
        NumberedList,
        Indent,
        Outdent,
        Copy,
        Cut,
        Paste,
        PastePlain,
        Save,
        Dismiss,
        EditLink,
    ]
);

#[derive(Clone, Copy, Default)]
struct Size {
    words: usize,
    #[cfg_attr(
        not(feature = "desktop"),
        expect(dead_code, reason = "only the companion asks how long a selection is")
    )]
    bytes: usize,
}

pub struct EditorView {
    editor: Editor,
    path: Option<PathBuf>,
    focus: FocusHandle,
    composition: Option<Composition>,
    layouts: Rc<RefCell<HashMap<BlockId, figure::Laid>>>,
    image_sizes: figure::Sizes,
    alt: Option<figure::AltForm>,
    resize: Option<figure::Resize>,
    goal_x: Option<Pixels>,
    selecting: bool,
    drag_point: Option<Point<Pixels>>,
    autoscroll: Option<gpui::Task<()>>,
    list: Scroll,
    items: Vec<BlockId>,
    reveal_caret: bool,
    caret_shown: bool,
    blink: Option<gpui::Task<()>>,
    blink_for: Option<(Position, u64)>,
    reveal_frames: u8,
    byline: String,
    wide: bool,
    page_width: PageWidth,
    words: Cell<Option<(u64, usize)>>,
    pages: Cell<Option<(u64, f32)>>,
    block_words: RefCell<HashMap<BlockId, (Block, usize)>>,
    selection_size: Cell<Option<(u64, SelectionRange, Size)>>,
    chars: Cell<Option<(u64, usize)>>,
    decorate: Cell<Decorate>,
    decorations: RefCell<Option<(u64, Decorate, Decorations)>>,
    drawn: Rc<Cell<Option<(usize, usize)>>>,
    saved_revision: u64,
    menu: Menu,
    anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    link: Option<LinkForm>,
    spelled: RefCell<HashMap<BlockId, Spelled>>,
    codex: Option<Rc<mentions::Codex>>,
    mentioned: RefCell<HashMap<BlockId, mentions::Mentioned>>,
    named: RefCell<Option<(u64, NamedEntries)>>,
    plain: RefCell<Option<(u64, Rc<str>)>>,
    hover: Option<mentions::Hover>,
    spelling: Option<Spelling>,
    library_name: Option<String>,
    front: crate::scene::FrontMatter,
    save_error: Option<String>,
    window_title: String,
    autosave: Option<gpui::Task<()>>,
    autosave_for: u64,
    last_saved: Option<web_time::SystemTime>,
    focus_mode: bool,
    find: Option<Find>,
    marks: marks::Marks,
    popped: Option<Popover>,
}

const FOLD_BLOCKS: usize = 3;
const FOLD_WORDS: usize = 60;
const FOLD_MOST_BLOCKS: usize = 8;
const FOLD_MOST_WORDS: usize = 200;
const FOLD_WORTH: usize = 30;
const AUTOSAVE_DELAY: std::time::Duration = std::time::Duration::from_secs(2);
const AUTOSCROLL_EDGE: Pixels = px(32.);
const AUTOSCROLL_TICK: std::time::Duration = std::time::Duration::from_millis(16);
const CARET_BLINK: std::time::Duration = std::time::Duration::from_millis(530);

type NamedEntries = Rc<[(memoire_core::codex::Entity, usize)]>;

pub enum SaveStatus {
    Untouched,
    Editing,
    Saved(web_time::SystemTime),
    Failed(String),
}

pub struct Heading {
    pub id: BlockId,
    pub level: u8,
    pub text: String,
    item: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaretPlace {
    pub block: usize,
    pub offset: usize,
}

struct LinkForm {
    block: BlockId,
    start: usize,
    end: usize,
    href: Entity<TextField>,
    text: Option<Entity<TextField>>,
    _subscriptions: Vec<Subscription>,
}

pub struct OpenWriting(pub String);

impl EventEmitter<OpenWriting> for EditorView {}

pub struct OpenCodexEntry(pub String);

impl EventEmitter<OpenCodexEntry> for EditorView {}

pub struct PickFormat(pub bool);

impl EventEmitter<PickFormat> for EditorView {}

pub struct Edge {
    pub forward: bool,
    pub x: Option<Pixels>,
}

impl EventEmitter<Edge> for EditorView {}

pub struct Saved;

impl EventEmitter<Saved> for EditorView {}

#[derive(Default)]
struct Menu {
    selected: usize,
    scroll: ScrollHandle,
    shown_for: Option<MenuKey>,
    dismissed: Option<MenuKey>,
}

type MenuKey = (BlockId, usize, String);

type Spelled = (u64, String, Vec<Range<usize>>);

#[derive(Clone)]
struct Spelling {
    block: BlockId,
    range: Range<usize>,
    word: String,
    suggestions: Vec<String>,
}

enum Popover {
    Spelling(Spelling),
    Slash(slash::Trigger, Vec<&'static slash::Item>),
    Selection,
    Link(links::LinkRange),
    LinkForm,
    Image(BlockId),
    AltForm,
}

impl EditorView {
    pub fn new(document: Document, path: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut editor = Editor::new(document);
        if let Some(first) = text_blocks(editor.document()).first() {
            let _ = editor.apply(EditorCommand::SetSelection(SelectionRange::collapsed(
                Position::new(*first, 0),
            )));
        }
        let saved_revision = editor.revision();
        let front = crate::scene::FrontMatter::parse(
            editor
                .document()
                .metadata
                .frontmatter
                .as_ref()
                .map(|f| f.raw.as_str()),
        );
        let items: Vec<BlockId> = editor.document().blocks().iter().map(|b| b.id).collect();
        Self {
            editor,
            path,
            focus: cx.focus_handle(),
            composition: None,
            layouts: Rc::default(),
            image_sizes: Default::default(),
            alt: None,
            resize: None,
            goal_x: None,
            selecting: false,
            drag_point: None,
            autoscroll: None,
            list: Scroll::alone(HEADER + items.len() + FOOTER),
            items,
            reveal_caret: false,
            caret_shown: true,
            blink: None,
            blink_for: None,
            reveal_frames: 0,
            words: Cell::new(None),
            pages: Cell::new(None),
            block_words: RefCell::default(),
            selection_size: Cell::new(None),
            chars: Cell::new(None),
            decorate: Cell::new((true, false)),
            decorations: RefCell::new(None),
            byline: String::new(),
            wide: true,
            page_width: PageWidth::default(),
            drawn: Rc::default(),
            saved_revision,
            menu: Menu::default(),
            anchor: Rc::default(),
            link: None,
            spelled: RefCell::default(),
            codex: None,
            mentioned: RefCell::default(),
            named: RefCell::default(),
            plain: RefCell::default(),
            hover: None,
            spelling: None,
            library_name: None,
            front,
            save_error: None,
            window_title: String::new(),
            autosave: None,
            autosave_for: saved_revision,
            last_saved: None,
            focus_mode: false,
            find: None,
            marks: marks::Marks::default(),
            popped: None,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.editor.revision() != self.saved_revision
    }

    fn title(&self) -> String {
        let name = Some(self.name())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| UNTITLED.into());
        let dirty = if self.is_dirty() { "• " } else { "" };
        format!("{dirty}{name} — Memoire")
    }

    fn apply(&mut self, command: EditorCommand, cx: &mut Context<Self>) {
        let result = self.editor.apply_at(command, Some(now_millis()));
        self.after_edit(result, cx);
    }

    fn keep_blinking(&mut self, focused: bool, head: Position, cx: &mut Context<Self>) {
        if !focused {
            self.blink = None;
            self.blink_for = None;
            self.caret_shown = true;
            return;
        }
        let now = (head, self.editor.revision());
        if self.blink.is_some() && self.blink_for == Some(now) {
            return;
        }
        self.blink_for = Some(now);
        self.caret_shown = true;
        self.blink = Some(cx.spawn(async move |editor, cx| {
            loop {
                cx.background_executor().timer(CARET_BLINK).await;
                let flipped = editor.update(cx, |editor, cx| {
                    editor.caret_shown = !editor.caret_shown;
                    cx.notify();
                });
                if flipped.is_err() {
                    break;
                }
            }
        }));
    }

    fn after_edit(&mut self, result: editor_core::Result<Change>, cx: &mut Context<Self>) {
        match result {
            Ok(change) => self.sync_list(&change),
            Err(EditorError::NothingToDo) => {}
            Err(error) => eprintln!("memoire-gpui: {error}"),
        }
        self.follow_marks();
        self.reveal_caret = true;
        self.reveal_frames = 0;
        if self.editor.revision() != self.autosave_for {
            self.schedule_autosave(cx);
        }
        cx.notify();
    }

    pub fn set_focus_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.focus_mode == on {
            return;
        }
        self.focus_mode = on;
        self.list.remeasure_items(0..HEADER);
        self.reveal_caret = true;
        self.reveal_frames = 0;
        cx.notify();
    }

    fn sync_list(&mut self, change: &Change) {
        let new: Vec<BlockId> = self
            .editor
            .document()
            .blocks()
            .iter()
            .map(|b| b.id)
            .collect();
        let old = &self.items;
        let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let replaced = prefix..old.len() - suffix;
        let inserted = new.len() - prefix - suffix;
        if !replaced.is_empty() || inserted > 0 {
            self.list
                .splice(HEADER + replaced.start..HEADER + replaced.end, inserted);
        }
        let changed: std::collections::HashSet<BlockId> = change.blocks.iter().copied().collect();
        for (ix, id) in new.iter().enumerate() {
            let spliced = ix >= prefix && ix < prefix + inserted;
            if !spliced && changed.contains(id) {
                self.list.remeasure_items(HEADER + ix..HEADER + ix + 1);
            }
        }
        self.items = new;
    }

    pub fn scroll(&self) -> &Scroll {
        &self.list
    }

    pub fn item_count(&self) -> usize {
        HEADER + self.items.len() + FOOTER
    }

    pub fn share_list(&mut self, scroll: Scroll, cx: &mut Context<Self>) {
        self.list = scroll;
        self.drop_hidden_selection(cx);
        self.reveal_caret = false;
    }

    pub fn fold_at(&self) -> Option<usize> {
        let blocks = self.editor.document().blocks();
        let all = self.word_count();
        let mut words = 0;
        for (i, block) in blocks.iter().enumerate() {
            words += Self::words_in(block);
            let shown = i + 1;
            let leads_on = matches!(block.kind, BlockKind::Heading { .. })
                || matches!(
                    block.kind.script_element(),
                    Some(
                        ScriptElement::SceneHeading
                            | ScriptElement::Character
                            | ScriptElement::Parenthetical
                    )
                );
            if leads_on {
                continue;
            }
            if (shown >= FOLD_BLOCKS && words >= FOLD_WORDS)
                || shown >= FOLD_MOST_BLOCKS
                || words >= FOLD_MOST_WORDS
            {
                return (shown < blocks.len() && all - words >= FOLD_WORTH).then_some(shown);
            }
        }
        None
    }

    pub fn hidden_words(&self) -> usize {
        let Some(last) = self.list.fold() else {
            return 0;
        };
        let blocks = self.editor.document().blocks();
        blocks.iter().skip(last).map(Self::words_in).sum()
    }

    fn words_in(block: &Block) -> usize {
        let mut blocks = Vec::new();
        text_blocks_in(block, &mut blocks);
        blocks
            .into_iter()
            .filter_map(text::engine_text)
            .map(|text| text::word_count(&text))
            .sum()
    }

    pub fn set_folded(&mut self, folded: bool, cx: &mut Context<Self>) {
        let last = folded.then(|| self.fold_at()).flatten();
        self.list.set_fold(last);
        self.drop_hidden_selection(cx);
        self.reveal_caret = false;
        cx.notify();
    }

    fn hides(&self, at: Position) -> bool {
        self.item_of(at.block)
            .is_some_and(|item| self.list.hides(item))
    }

    pub fn caret_hidden(&self) -> bool {
        self.hides(self.editor.selection().head)
    }

    pub fn caret_item(&self) -> Option<usize> {
        self.item_of(self.editor.selection().head.block)
    }

    fn drop_hidden_selection(&mut self, cx: &mut Context<Self>) {
        let selection = self.editor.selection();
        if !selection.is_collapsed() && (self.hides(selection.head) || self.hides(selection.anchor))
        {
            self.collapse_to(selection.head, cx);
        }
    }

    pub fn own_list(&mut self) {
        self.list = Scroll::alone(self.item_count());
        self.reveal_caret = false;
    }

    pub fn hold_still(&mut self) {
        self.reveal_caret = false;
    }

    pub fn spot(&self) -> Spot {
        self.list.spot(self.item_count())
    }

    pub fn land(&mut self, spot: Spot, cx: &mut Context<Self>) {
        let last = HEADER + self.items.len().saturating_sub(1);
        self.list.land(Spot {
            item: spot.item.min(last),
            offset: if spot.item > last {
                px(0.)
            } else {
                spot.offset
            },
        });
        self.reveal_caret = false;
        cx.notify();
    }

    pub fn scroll_to_header(&mut self, cx: &mut Context<Self>) {
        self.list.scroll_to(0, px(0.));
        self.reveal_caret = false;
        cx.notify();
    }

    pub fn caret_to_spot(&mut self, spot: Spot, cx: &mut Context<Self>) {
        let Some(top) = self.items.get(spot.item.saturating_sub(HEADER)).copied() else {
            return;
        };
        let at = self.block(top).and_then(|block| {
            let mut blocks = Vec::new();
            text_blocks_in(block, &mut blocks);
            blocks.first().map(|block| block.id)
        });
        if let Some(id) = at {
            self.collapse_to(Position::new(id, 0), cx);
            self.reveal_caret = false;
        }
    }

    pub fn caret_state(&self) -> (SelectionRange, u64) {
        (self.editor.selection(), self.editor.revision())
    }

    fn top_level_of(&self, id: BlockId) -> Option<BlockId> {
        self.editor
            .document()
            .blocks()
            .iter()
            .find(|b| b.id == id || b.find(id).is_some())
            .map(|b| b.id)
    }

    fn item_of(&self, id: BlockId) -> Option<usize> {
        self.editor
            .document()
            .blocks()
            .iter()
            .position(|b| b.id == id || b.find(id).is_some())
            .map(|ix| HEADER + ix)
    }

    pub fn meta(&self) -> &crate::scene::Meta {
        &self.front.meta
    }

    pub fn set_meta(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        if self.front.meta.get(key) == value.trim() {
            return;
        }
        self.front.meta.set(key, value);
        self.save_now(cx);
    }

    pub fn headings(&self) -> Vec<Heading> {
        self.editor
            .document()
            .blocks()
            .iter()
            .enumerate()
            .filter_map(|(ix, block)| match &block.kind {
                BlockKind::Script {
                    element: ScriptElement::SceneHeading,
                    ..
                } => Some(Heading {
                    id: block.id,
                    level: 2,
                    text: text::engine_text(block).unwrap_or_default(),
                    item: HEADER + ix,
                }),
                BlockKind::Heading { level, .. } => Some(Heading {
                    id: block.id,
                    level: *level,
                    text: text::engine_text(block)
                        .unwrap_or_default()
                        .replace('\u{FFFC}', ""),
                    item: HEADER + ix,
                }),
                _ => None,
            })
            .filter(|h| !h.text.trim().is_empty())
            .collect()
    }

    pub fn heading_in_view(&self, headings: &[Heading]) -> Option<usize> {
        let view = self.list.viewport_bounds();
        let threshold = view.top() + view.size.height * 0.25;
        let mut active = None;
        for (i, heading) in headings.iter().enumerate() {
            let item = heading.item;
            let above = self.list.is_above(item)
                || self
                    .list
                    .bounds_for_item(item)
                    .is_some_and(|bounds| bounds.top() <= threshold);
            if !above {
                break;
            }
            active = Some(i);
        }
        active.or((!headings.is_empty()).then_some(0))
    }

    pub fn reveal_heading(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let end = self.engine_text(id).chars().count();
        self.reveal(Position::new(id, end), window, cx);
    }

    pub fn has_block(&self, id: BlockId) -> bool {
        self.block(id).is_some()
    }

    pub fn place(&self) -> CaretPlace {
        let head = self.editor.selection().head;
        let block = text_blocks(self.editor.document())
            .iter()
            .position(|id| *id == head.block)
            .unwrap_or(0);
        CaretPlace {
            block,
            offset: head.offset,
        }
    }

    pub fn return_to(&mut self, place: CaretPlace, window: &mut Window, cx: &mut Context<Self>) {
        let blocks = text_blocks(self.editor.document());
        if let Some(&block) = blocks.get(place.block) {
            let len = self.engine_text(block).chars().count();
            self.reveal(Position::new(block, place.offset.min(len)), window, cx);
        }
    }

    pub fn reveal(&mut self, at: Position, window: &mut Window, cx: &mut Context<Self>) {
        self.collapse_to(at, cx);
        if let Some(item) = self.item_of(at.block) {
            self.list.scroll_to(item, px(0.));
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn format_choice(&self, cx: &App) -> Option<bool> {
        let on = cx
            .try_global::<crate::store::Store>()
            .is_some_and(super::store::Store::screenplays);
        (on && self.path.is_some() && fountain::is_untouched(self.editor.document()))
            .then(|| self.is_screenplay())
    }

    pub fn set_library_name(&mut self, name: String) {
        self.library_name = Some(name);
    }

    pub fn library_name(&self) -> Option<&str> {
        self.library_name.as_deref()
    }

    pub fn folder(&self) -> Option<&str> {
        self.library_name
            .as_deref()?
            .rsplit_once('/')
            .map(|(dir, _)| dir)
    }

    pub fn set_byline(&mut self, byline: String) {
        self.byline = byline;
    }

    pub fn name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| {
                memoire_core::titles::shown(
                    &n.to_string_lossy(),
                    Some(self.front.meta.get("title")),
                )
            })
            .filter(|title| !memoire_core::titles::is_untitled(title))
            .unwrap_or_default()
    }

    pub fn screenplay_status(&self) -> Option<(Option<ScriptElement>, f32)> {
        if !self.is_screenplay() {
            return None;
        }
        let revision = self.editor.revision();
        let pages = match self.pages.get() {
            Some((at, pages)) if at == revision => pages,
            _ => {
                let pages = editor_core::fountain::page_estimate(self.editor.document().blocks());
                self.pages.set(Some((revision, pages)));
                pages
            }
        };
        Some((self.script_element(), pages))
    }

    pub fn word_count(&self) -> usize {
        let revision = self.editor.revision();
        if let Some((at, count)) = self.words.get()
            && at == revision
        {
            return count;
        }
        let mut known = self.block_words.take();
        let mut counted = HashMap::with_capacity(known.len());
        let mut count = 0;
        for block in text_block_refs(self.editor.document()) {
            let entry = match known.remove(&block.id) {
                Some((seen, words)) if seen == *block => (seen, words),
                _ => {
                    let words = text::engine_text(block).map_or(0, |t| text::word_count(&t));
                    (block.clone(), words)
                }
            };
            count += entry.1;
            counted.insert(block.id, entry);
        }
        *self.block_words.borrow_mut() = counted;
        self.words.set(Some((revision, count)));
        count
    }

    pub fn char_count(&self) -> usize {
        let revision = self.editor.revision();
        if let Some((at, count)) = self.chars.get()
            && at == revision
        {
            return count;
        }
        let count = text_block_refs(self.editor.document())
            .into_iter()
            .filter_map(text::engine_text)
            .map(|text| {
                text.chars()
                    .filter(|c| !c.is_whitespace() && *c != '\u{FFFC}')
                    .count()
            })
            .sum();
        self.chars.set(Some((revision, count)));
        count
    }

    pub fn selection_word_count(&self) -> usize {
        self.selection_size().words
    }

    fn selection_size(&self) -> Size {
        let selection = self.editor.selection();
        if selection.is_collapsed() || self.selected_figure().is_some() {
            return Size::default();
        }
        let revision = self.editor.revision();
        if let Some((at, of, size)) = self.selection_size.get()
            && at == revision
            && of == selection
        {
            return size;
        }
        let size = self.editor.copy().map_or(Size::default(), |fragment| {
            let text = fragment.to_plain_text();
            Size {
                words: text::word_count(&text),
                bytes: text.len(),
            }
        });
        self.selection_size.set(Some((revision, selection, size)));
        size
    }

    fn block(&self, id: BlockId) -> Option<&Block> {
        self.editor.document().block(id)
    }

    fn display_of(&self, id: BlockId) -> Option<BlockDisplay> {
        self.display_for(self.block(id)?)
    }

    fn display_for(&self, block: &Block) -> Option<BlockDisplay> {
        let head = self.editor.selection().head;
        let composition = self
            .composition
            .as_ref()
            .filter(|_| head.block == block.id)
            .map(|c| (head.offset, c));
        let decoration = self
            .decorations()
            .get(&block.id)
            .copied()
            .unwrap_or_default();
        BlockDisplay::of(block, composition, decoration)
    }

    fn engine_text(&self, id: BlockId) -> String {
        self.block(id)
            .and_then(text::engine_text)
            .unwrap_or_default()
    }

    fn decorations(&self) -> Decorations {
        let key = self.decorate.get();
        let revision = self.editor.revision();
        if let Some((at, with, map)) = &*self.decorations.borrow()
            && *at == revision
            && *with == key
        {
            return map.clone();
        }
        let (quotes, indented) = key;
        let mut map = HashMap::new();
        fn walk(blocks: &[Block], quotes: bool, map: &mut HashMap<BlockId, Decoration>) {
            for block in blocks {
                if let BlockKind::Quote { blocks: inner } = &block.kind
                    && quotes
                {
                    let mut paragraphs = inner
                        .iter()
                        .filter(|b| matches!(b.kind, BlockKind::Paragraph { .. }));
                    if let Some(first) = paragraphs.next() {
                        map.entry(first.id).or_default().before = "\u{201C}";
                    }
                    if let Some(last) = inner
                        .iter()
                        .rev()
                        .find(|b| matches!(b.kind, BlockKind::Paragraph { .. }))
                    {
                        map.entry(last.id).or_default().after = "\u{201D}";
                    }
                }
                for list in block.child_lists() {
                    walk(list, quotes, map);
                }
            }
        }
        let blocks = self.editor.document().blocks();
        walk(blocks, quotes, &mut map);
        if indented {
            for pair in blocks.windows(2) {
                if matches!(pair[1].kind, BlockKind::Paragraph { .. })
                    && pair[1].figure().is_none()
                    && pair[0].figure().is_none()
                    && !matches!(pair[0].kind, BlockKind::Heading { .. })
                {
                    map.entry(pair[1].id).or_default().before = prose::INDENT;
                }
            }
        }
        let map = Rc::new(map);
        *self.decorations.borrow_mut() = Some((revision, key, map.clone()));
        map
    }

    pub fn is_screenplay(&self) -> bool {
        editor_core::fountain::is_screenplay(self.editor.document())
    }

    fn commit_composition(&mut self, cx: &mut Context<Self>) {
        if let Some(composition) = self.composition.take()
            && !composition.text.is_empty()
        {
            self.apply(EditorCommand::InsertText(composition.text), cx);
        }
    }
}

struct Find {
    regex: Regex,
    expand: bool,
    matches: Vec<find::Match>,
    current: Option<usize>,
    revision: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindCount {
    pub total: usize,
    pub current: Option<usize>,
    pub capped: bool,
}

fn select(block: BlockId, start: usize, end: usize) -> EditorCommand {
    EditorCommand::SetSelection(SelectionRange::new(
        Position::new(block, start),
        Position::new(block, end),
    ))
}

pub struct Frame {
    entity: Entity<EditorView>,
    focused: bool,
    caret_shown: bool,
    head: Position,
    reveal_caret: bool,
    start: (usize, Position),
    end: (usize, Position),
    order: HashMap<BlockId, usize>,
    prose: Prose,
    caret: Hsla,
    popover: bool,
    spell: Option<crate::spell::Checker>,
    mentions: bool,
    dimmed: bool,
    lit: Option<BlockId>,
    measure: f32,
    viewport: f32,
}

impl Frame {
    fn selected_in(&self, id: BlockId, len: usize) -> Option<Range<usize>> {
        let index = *self.order.get(&id)?;
        let (start_index, start) = self.start;
        let (end_index, end) = self.end;
        if index < start_index || index > end_index || start == end {
            return None;
        }
        let from = if index == start_index {
            start.offset
        } else {
            0
        };
        let to = if index == end_index { end.offset } else { len };
        Some(from..to.max(from))
    }
}

impl Focusable for EditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn text_blocks(document: &Document) -> Vec<BlockId> {
    text_block_refs(document)
        .into_iter()
        .map(|b| b.id)
        .collect()
}

fn text_blocks_in<'a>(block: &'a Block, out: &mut Vec<&'a Block>) {
    if block.kind.holds_text() {
        out.push(block);
    }
    for child in block.children() {
        text_blocks_in(child, out);
    }
}

fn text_block_refs(document: &Document) -> Vec<&Block> {
    let mut out = Vec::new();
    for block in document.blocks() {
        text_blocks_in(block, &mut out);
    }
    out
}

fn reveal_in(list: &Scroll, caret: Bounds<Pixels>, window: &mut Window) {
    let viewport = list.viewport_bounds();
    let margin = px(48.);
    let distance = if caret.bottom() + margin > viewport.bottom() {
        caret.bottom() + margin - viewport.bottom()
    } else if caret.top() - margin < viewport.top() {
        caret.top() - margin - viewport.top()
    } else {
        return;
    };
    list.scroll_by(distance);
    window.refresh();
}

fn centre_in(list: &Scroll, caret: Bounds<Pixels>, window: &mut Window) {
    let viewport = list.viewport_bounds();
    let distance = caret.center().y - viewport.center().y;
    if distance.abs() > px(1.) {
        list.scroll_by(distance);
        window.refresh();
    }
}

fn now_millis() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::first_words;

    #[test]
    fn first_words_run_on_across_blocks_up_to_the_limit() {
        assert_eq!(
            first_words("# Title\n\nFirst.\n\n- one\n- two\n", 100),
            "Title First. one two"
        );
        assert_eq!(first_words("Abcdef", 3), "Abc");
        assert_eq!(first_words("", 10), "");
    }

    #[gpui::test]
    fn a_screenplay_draws_and_takes_typing(cx: &mut gpui::TestAppContext) {
        use editor_core::{EditorCommand, ScriptElement};
        cx.update(|cx| {
            cx.set_global(crate::store::Store::default());
            crate::theme::refresh(cx);
        });
        let text = "---\nformat: screenplay\n---\n\nFADE IN:\n\n.\n";
        let document = editor_core::parse("s.md", text);
        let (view, cx) = cx.add_window_view(|_, cx| super::EditorView::new(document, None, cx));
        view.update(cx, super::EditorView::caret_to_end);
        let draw = |cx: &mut gpui::VisualTestContext| {
            let view = view.clone();
            cx.draw(
                gpui::point(gpui::px(0.), gpui::px(0.)),
                gpui::size(gpui::px(1200.), gpui::px(900.)),
                move |_, _| gpui::IntoElement::into_any_element(view),
            );
        };
        draw(cx);
        cx.run_until_parked();
        let notified = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = notified.clone();
        let _watch = cx.update(|_, cx| cx.observe(&view, move |_, _| count.set(count.get() + 1)));
        for _ in 0..3 {
            draw(cx);
            cx.run_until_parked();
        }
        assert!(notified.get() <= 1, "notified {} times", notified.get());
        view.update(cx, |v, cx| {
            v.apply(EditorCommand::InsertText("int. map room - day".into()), cx);
            v.apply(EditorCommand::SplitBlock, cx);
        });
        draw(cx);
        cx.run_until_parked();
        view.read_with(cx, |v, _| {
            assert_eq!(v.script_element(), Some(ScriptElement::Action));
            assert!(v.screenplay_status().is_some());
        });
    }

    struct Beside {
        editor: Option<gpui::Entity<super::EditorView>>,
        width: f32,
    }

    impl gpui::Render for Beside {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::{ParentElement, Styled};
            gpui::div()
                .w(gpui::px(self.width))
                .h_full()
                .children(self.editor.clone())
        }
    }

    #[gpui::test]
    fn the_page_is_in_place_from_the_first_frame(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        cx.update(|cx| {
            cx.set_global(crate::store::Store::default());
            crate::theme::refresh(cx);
        });
        let (host, cx) = cx.add_window_view(|_, _| Beside {
            editor: None,
            width: 0.,
        });
        cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(800.)));
        for width in [480., 528., 700., 983.] {
            let document = editor_core::parse("t.md", "The map moved.");
            let view = cx.update(|_, cx| cx.new(|cx| super::EditorView::new(document, None, cx)));
            let place = |cx: &gpui::App| {
                let view = view.read(cx);
                let first = view.editor.document().text_block_ids()[0];
                let bounds = view.layouts.borrow()[&first].bounds();
                (bounds.left(), bounds.size.width)
            };
            let first = cx.update(|window, cx| {
                host.update(cx, |host, cx| {
                    host.editor = Some(view.clone());
                    host.width = width;
                    cx.notify();
                });
                window.draw(cx).clear(cx);
                place(cx)
            });
            view.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            let settled = cx.update(|_, cx| place(cx));
            assert_eq!(first, settled, "beside panels that leave {width}");
        }
    }

    #[gpui::test]
    fn a_click_ticks_the_box_and_leaves_the_caret(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::store::Store::default());
            crate::theme::refresh(cx);
        });
        let source = "First.\n\n<br />\n\n<!-- aside -->\n\n- [ ] one\n- [x] two\n";
        let document = editor_core::parse("t.md", source);
        let (view, cx) = cx.add_window_view(|_, cx| super::EditorView::new(document, None, cx));
        cx.run_until_parked();
        let (caret, at) = view.read_with(cx, |view, _| {
            let one = view.editor.document().text_block_ids()[1];
            let bounds = view.layouts.borrow()[&one].bounds();
            let em = bounds.size.height / 2.;
            (
                view.editor.selection(),
                gpui::point(bounds.left() - em, bounds.center().y),
            )
        });
        cx.simulate_click(at, gpui::Modifiers::default());
        view.read_with(cx, |view, _| {
            assert_eq!(
                editor_core::to_markdown(view.editor.document()),
                source.replace("[ ]", "[x]")
            );
            assert_eq!(view.editor.selection(), caret);
        });
    }

    #[gpui::test]
    fn the_slash_menu_makes_a_checklist(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::store::Store::default());
            crate::theme::refresh(cx);
        });
        for (source, expected) in [
            ("Milk", "- [ ] Milk\n"),
            ("- Milk", "- [ ] Milk\n"),
            ("1. Milk", "1. [ ] Milk\n"),
            ("- [x] Milk", "- [x] Milk\n"),
        ] {
            let document = editor_core::parse("t.md", source);
            let (view, cx) = cx.add_window_view(|_, cx| super::EditorView::new(document, None, cx));
            cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    view.caret_to_end(cx);
                    view.apply(editor_core::EditorCommand::InsertText(" /check".into()), cx);
                    assert!(view.pick(window, cx), "{source:?}");
                    let text = editor_core::to_markdown(view.editor.document());
                    assert_eq!(text.replace("Milk ", "Milk"), expected);
                    view.apply(editor_core::EditorCommand::Undo, cx);
                    let text = editor_core::to_markdown(view.editor.document());
                    assert!(text.contains("/check"), "one undo: {text:?}");
                });
            });
        }
    }

    #[gpui::test]
    fn counts_reach_text_inside_quotes_lists_and_tables(cx: &mut gpui::TestAppContext) {
        let markdown = "# Two words\n\nThree more words.\n\n> Quoted here.\n\n\
                        - one\n  - nested two\n\n| a b | c |\n| --- | --- |\n| d | e f |\n";
        let document = editor_core::parse("t.md", markdown);
        let (view, cx) = cx.add_window_view(|_, cx| super::EditorView::new(document, None, cx));
        view.read_with(cx, |view, _| {
            assert_eq!(view.word_count(), 2 + 3 + 2 + 3 + 6);
            assert_eq!(
                view.char_count(),
                "Twowords".len()
                    + "Threemorewords.".len()
                    + "Quotedhere.".len()
                    + "onenestedtwo".len()
                    + "abcdef".len()
            );
        });
    }

    #[gpui::test]
    fn the_word_count_follows_edits_undo_and_redo(cx: &mut gpui::TestAppContext) {
        use editor_core::{EditorCommand, Position, SelectionRange};
        let document = editor_core::parse("t.md", "one two\n\nthree\n");
        let (view, cx) = cx.add_window_view(|_, cx| super::EditorView::new(document, None, cx));
        let check = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |v, _| {
                let fresh: usize = super::text_block_refs(v.editor.document())
                    .into_iter()
                    .filter_map(super::text::engine_text)
                    .map(|t| super::text::word_count(&t))
                    .sum();
                assert_eq!(v.word_count(), fresh);
                fresh
            })
        };
        let apply = |command, cx: &mut gpui::VisualTestContext| {
            view.update(cx, |v, cx| v.apply(command, cx));
        };
        assert_eq!(check(cx), 3);
        let first = view.read_with(cx, |v, _| v.editor.document().blocks()[0].id);
        let start = Position::new(first, 0);
        apply(
            EditorCommand::SetSelection(SelectionRange::new(start, start)),
            cx,
        );
        apply(EditorCommand::InsertText("zero ".into()), cx);
        assert_eq!(check(cx), 4);
        apply(EditorCommand::SplitBlock, cx);
        check(cx);
        apply(EditorCommand::InsertText("and ".into()), cx);
        assert_eq!(check(cx), 5);
        apply(EditorCommand::Delete(editor_core::Direction::Backward), cx);
        check(cx);
        for _ in 0..4 {
            apply(EditorCommand::Undo, cx);
            check(cx);
        }
        assert_eq!(check(cx), 3);
        apply(EditorCommand::Redo, cx);
        check(cx);
    }

    #[gpui::test]
    fn the_heading_in_view_follows_the_scroll_before_drawing(cx: &mut gpui::TestAppContext) {
        let section = "A line of the writing.\n\n".repeat(60);
        let markdown = format!("# One\n\n{section}# Two\n\n{section}# Three\n\n{section}");
        let document = editor_core::parse("t.md", &markdown);
        let (view, cx) = cx.add_window_view(|_, cx| super::EditorView::new(document, None, cx));
        view.update(cx, |view, _| {
            let headings = view.headings();
            assert_eq!(headings.len(), 3);
            view.list.scroll_to(headings[1].item + 1, gpui::px(0.));
            view.drawn.set(None);
            assert_eq!(view.heading_in_view(&headings), Some(1));
        });
    }
}
