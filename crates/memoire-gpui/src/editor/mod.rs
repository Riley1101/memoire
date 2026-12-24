//! The editing surface: `editor-core` drawn by GPUI, in the same process.
//!
//! The engine owns the document, the selection and history; this view owns
//! only what a screen has to: where text landed on it (for clicks, arrow keys
//! and the input method's candidate window) and the input method's
//! uncommitted text. Every edit is an engine command, applied directly.

mod figure;
mod find;
mod html_paste;
mod input;
mod links;
mod mentions;
pub use links::DOC_REF_PREFIX;

mod popover;
mod prose;
mod script;
mod slash;
pub mod text;
mod typing;

use crate::ui::text_layout::{caret_origin, closest_index, range_rects};
use editor_core::{
    Block, BlockId, BlockKind, Change, Direction, Document, Editor, EditorCommand, EditorError,
    MarkSet, Position, ScriptElement, SelectionRange, markdown,
};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, Entity,
    EventEmitter, FocusHandle, Focusable, FontStyle, FontWeight, Hsla, ListAlignment, ListOffset,
    ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    ScrollHandle, StrikethroughStyle, StyledText, Subscription, TextRun, TextStyle, UnderlineStyle,
    Window, actions, canvas, div, fill, font, list, point, prelude::*, px, size,
};
use prose::Prose;
use regex::Regex;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use text::{BlockDisplay, Composition, Decoration, Span};

use crate::theme::{self, Flavour, Theme};
use crate::ui::field::{FieldEvent, TextField};
use crate::ui::{seg_button, segmented};
use editor_core::fountain;

/// List items before the first block: the title.
const HEADER: usize = 1;
/// List items after the last block: the room below the writing.
const FOOTER: usize = 1;

/// Paper's ❧, above the writing and after it.
fn ornament(theme: &Theme) -> gpui::Div {
    let size = 1.25 * theme.rem();
    div()
        .w_full()
        .text_center()
        .text_size(px(size))
        .line_height(px(size))
        .text_color(theme.colors().paper_ornament)
        .child("❧")
}

/// The empty document's placeholder (Milkdown's, `plugins/placeholder.js`).
const PLACEHOLDER: &str = "Start writing…  type / for commands";

/// The writing's first words, up to about `limit` characters, block after
/// block, for the page a tile draws.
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

/// What an unnamed writing is called (`UNTITLED` in new-writing.js).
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
        /// Back to a plain paragraph from a heading.
        BodyText,
        /// A screenplay's elements, on Final Draft's keys.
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
        /// Paste the clipboard's text without its formatting.
        PastePlain,
        Save,
        Dismiss,
        EditLink,
    ]
);

pub struct EditorView {
    editor: Editor,
    /// Where `Save` writes; `None` for a document that has no file.
    path: Option<PathBuf>,
    /// What a writing with no file is called (the web page's), if anything.
    untitled_name: Option<String>,
    focus: FocusHandle,
    composition: Option<Composition>,
    /// Each text block's layout from the last frame, for hit-testing. Filled
    /// as blocks paint, so a layout in here has always been measured.
    layouts: Rc<RefCell<HashMap<BlockId, figure::Laid>>>,
    /// Pictures' sizes, read from their files.
    image_sizes: figure::Sizes,
    /// The form editing a figure's description, while it is open.
    alt: Option<figure::AltForm>,
    /// A figure being resized by its handle, while the drag lasts.
    resize: Option<figure::Resize>,
    /// The column Up and Down aim for, kept across short lines.
    goal_x: Option<Pixels>,
    selecting: bool,
    /// Where the pointer is while drag-selecting, and the timer scrolling
    /// the page while it rests at or past the top or bottom edge.
    drag_point: Option<Point<Pixels>>,
    autoscroll: Option<gpui::Task<()>>,
    /// One item per top-level block: only what is on screen is laid out.
    list: ListState,
    /// The top-level block ids the list was last told about, to splice it
    /// where an edit adds or removes blocks.
    items: Vec<BlockId>,
    /// Set by an edit or a caret move: the next frame scrolls the caret into view.
    reveal_caret: bool,
    /// The caret's blink: whether it shows now, the timer flipping it, and
    /// the caret and text it was last restarted for. Any move or edit shows
    /// it solid again, as a native text view does.
    caret_shown: bool,
    blink: Option<gpui::Task<()>>,
    blink_for: Option<(Position, u64)>,
    /// Frames spent bringing an off-screen caret block in, so a block that
    /// never paints can't keep the window redrawing.
    reveal_frames: u8,
    /// Paper's line under the title: folder · last modified.
    byline: String,
    /// The window is at least 768px wide (the CSS's `md` breakpoint).
    wide: bool,
    /// The word count and the revision it was taken at.
    words: Cell<Option<(u64, usize)>>,
    /// A screenplay's page count and the revision it was taken at.
    pages: Cell<Option<(u64, f32)>>,
    /// Each text block's words, with the block as it was counted, so a
    /// keystroke recounts only the block it changed.
    block_words: RefCell<HashMap<BlockId, (Block, usize)>>,
    /// The selection's word count, for the revision and selection it was
    /// counted at: the toolbar asks on every frame, caret blinks included.
    selection_words: Cell<Option<(u64, SelectionRange, usize)>>,
    /// The character count and the revision it was taken at.
    chars: Cell<Option<(u64, usize)>>,
    /// What the theme decorates: quote marks (not in Paper) and manuscript
    /// indents. Set each frame, so a theme change rebuilds `decorations`.
    decorate: Cell<Decorate>,
    /// Each decorated block's decoration, at a revision and `decorate`.
    decorations: RefCell<Option<(u64, Decorate, Decorations)>>,
    /// The first and last item the list laid out last frame, overdraw included.
    drawn: Rc<Cell<Option<(usize, usize)>>>,
    saved_revision: u64,
    /// The slash menu's highlighted row, and what it's for.
    menu: Menu,
    /// What the open popover hangs from, in window coordinates: the caret, or
    /// the selection in the caret's block. Measured as that block paints.
    anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The link form, while it is open.
    link: Option<LinkForm>,
    /// Each block's misspelled words (char ranges), with the text and the
    /// checker version they were found for.
    spelled: RefCell<HashMap<BlockId, Spelled>>,
    /// The codex entries this writing's names are found in, and each text
    /// block's mentions of them.
    codex: Option<Rc<mentions::Codex>>,
    mentioned: RefCell<HashMap<BlockId, mentions::Mentioned>>,
    /// The entries the writing names, for the revision they were counted at.
    named: RefCell<Option<(u64, Vec<(memoire_core::codex::Entity, usize)>)>>,
    /// The writing's plain text, for the revision it was taken at.
    plain: RefCell<Option<(u64, Rc<str>)>>,
    /// The codex name the pointer rests on, and its card.
    hover: Option<mentions::Hover>,
    /// The spelling menu a right-click on a misspelled word opened.
    spelling: Option<Spelling>,
    /// Its name in the library, which its version history is kept under.
    library_name: Option<String>,
    /// The scene metadata in its front matter, written back on save.
    front: crate::scene::FrontMatter,
    /// Why the last save failed, until one succeeds.
    save_error: Option<String>,
    /// The window title last set, so a frame only sets a changed one.
    window_title: String,
    /// The pending autosave, and the revision it was scheduled for.
    autosave: Option<gpui::Task<()>>,
    autosave_for: u64,
    /// When this writing was last saved here.
    last_saved: Option<web_time::SystemTime>,
    /// Focus mode: every block but the caret's dimmed, the caret's line kept
    /// in the middle of the page.
    focus_mode: bool,
    /// Find in this writing: the pattern and where it matches.
    find: Option<Find>,
}

/// Saved this long after the last change.
const AUTOSAVE_DELAY: std::time::Duration = std::time::Duration::from_secs(2);
/// How long the caret stays on, then off: GTK's and macOS's default.
/// How close to the page's top or bottom edge a drag-select starts it
/// scrolling, and how often the scroll steps.
const AUTOSCROLL_EDGE: Pixels = px(32.);
const AUTOSCROLL_TICK: std::time::Duration = std::time::Duration::from_millis(16);
const CARET_BLINK: std::time::Duration = std::time::Duration::from_millis(530);

/// What the toolbar says about saving.
pub enum SaveStatus {
    /// Opened, nothing changed yet: nothing to say.
    Untouched,
    /// Changes not yet saved; the autosave is a beat behind.
    Editing,
    Saved(web_time::SystemTime),
    Failed(String),
}

/// A heading, for the scene panel's contents.
pub struct Heading {
    pub id: BlockId,
    pub level: u8,
    pub text: String,
    /// Its list item.
    item: usize,
}

/// Editing a link: the range it covers (or the caret a new one goes in), and
/// the fields asking for its address and, for a new link, its text.
struct LinkForm {
    block: BlockId,
    start: usize,
    end: usize,
    href: Entity<TextField>,
    text: Option<Entity<TextField>>,
    _subscriptions: Vec<Subscription>,
}

/// Asks the shell to open another writing, by its name in the library.
pub struct OpenWriting(pub String);

impl EventEmitter<OpenWriting> for EditorView {}

/// Asks the shell to open a codex entry, by its path in the library.
pub struct OpenCodexEntry(pub String);

impl EventEmitter<OpenCodexEntry> for EditorView {}

/// A blank writing's choice of what to be: a screenplay, or prose.
pub struct PickFormat(pub bool);

impl EventEmitter<PickFormat> for EditorView {}

/// The writing was saved, and its version recorded.
pub struct Saved;

impl EventEmitter<Saved> for EditorView {}

/// The slash menu between keystrokes. The row resets when the query changes,
/// and Escape keeps the menu shut until it does.
#[derive(Default)]
struct Menu {
    selected: usize,
    scroll: ScrollHandle,
    shown_for: Option<MenuKey>,
    dismissed: Option<MenuKey>,
}

/// One trigger: its block, where its `/` is, and the query after it.
type MenuKey = (BlockId, usize, String);

/// A block's misspelled words: the checker version, the text, the words.
type Spelled = (u64, String, Vec<Range<usize>>);

/// A misspelled word the writer right-clicked, and what it might be.
#[derive(Clone)]
struct Spelling {
    block: BlockId,
    range: Range<usize>,
    word: String,
    suggestions: Vec<String>,
}

/// What floats over the writing this frame.
enum Popover {
    Spelling(Spelling),
    Slash(slash::Trigger, Vec<&'static slash::Item>),
    Selection,
    /// The caret touches a link: where it goes, with open, edit and remove.
    Link(links::LinkRange),
    LinkForm,
    /// A figure selected whole: describe, replace, show or remove it.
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
            untitled_name: None,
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
            // Overdraw measures a screen's worth beyond the viewport, so
            // scrolling doesn't pop blocks in.
            list: ListState::new(HEADER + items.len() + FOOTER, ListAlignment::Top, px(800.)),
            items,
            reveal_caret: false,
            caret_shown: true,
            blink: None,
            blink_for: None,
            reveal_frames: 0,
            words: Cell::new(None),
            pages: Cell::new(None),
            block_words: RefCell::default(),
            selection_words: Cell::new(None),
            chars: Cell::new(None),
            decorate: Cell::new((true, false)),
            decorations: RefCell::new(None),
            byline: String::new(),
            wide: true,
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
        }
    }

    fn is_dirty(&self) -> bool {
        self.editor.revision() != self.saved_revision
    }

    /// "• Scene.md — Memoire" while there are unsaved edits.
    fn title(&self) -> String {
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or("Untitled".into(), |n| n.to_string_lossy().into_owned());
        let dirty = if self.is_dirty() { "• " } else { "" };
        format!("{dirty}{name} — Memoire")
    }

    // ----- engine ---------------------------------------------------------

    /// Applies one command. Refusals the engine reports (nothing to do, an
    /// edit it doesn't support here) leave the document as it was.
    fn apply(&mut self, command: EditorCommand, cx: &mut Context<Self>) {
        let result = self.editor.apply_at(command, Some(now_millis()));
        self.after_edit(result, cx);
    }

    /// Blinks the caret while the editor has focus, starting over, solid,
    /// whenever it moves or the text changes; still and shown otherwise.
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

    /// What follows every command: the list learns what changed, the caret
    /// is brought into view, and a changed writing is saved once typing pauses.
    fn after_edit(&mut self, result: editor_core::Result<Change>, cx: &mut Context<Self>) {
        match result {
            Ok(change) => self.sync_list(&change),
            Err(EditorError::NothingToDo) => {}
            Err(error) => eprintln!("memoire-gpui: {error}"),
        }
        self.reveal_caret = true;
        self.reveal_frames = 0;
        if self.editor.revision() != self.autosave_for {
            self.schedule_autosave(cx);
        }
        cx.notify();
    }

    /// Saves `AUTOSAVE_DELAY` after the last change; each change restarts
    /// the wait, so a save never lands mid-sentence.
    fn schedule_autosave(&mut self, cx: &mut Context<Self>) {
        self.autosave_for = self.editor.revision();
        if !self.is_dirty() {
            self.autosave = None;
            return;
        }
        self.autosave = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            let _ = view.update(cx, |view, cx| view.save_if_dirty(cx));
        }));
    }

    // ----- find -----------------------------------------------------------

    /// Searches the writing for `regex`, and selects the first match from the
    /// selection on. `None` stops searching. With `expand`, a replacement's
    /// `$1` means the pattern's first group.
    pub fn search(&mut self, regex: Option<Regex>, expand: bool, cx: &mut Context<Self>) {
        let Some(regex) = regex else {
            self.find = None;
            return cx.notify();
        };
        self.find = Some(Find {
            regex,
            expand,
            matches: Vec::new(),
            current: None,
            revision: None,
        });
        self.refresh_find();
        self.go_to_match(cx);
    }

    /// How many matches there are, and which is selected.
    pub fn find_count(&self) -> Option<FindCount> {
        self.find.as_ref().map(|find| FindCount {
            total: find.matches.len(),
            current: find.current,
            capped: find.matches.len() >= find::MAX_MATCHES,
        })
    }

    /// The next match, or the previous. From a caret moved since the last
    /// match, the nearest one in that direction.
    pub fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.refresh_find();
        let on_match = self.on_current_match();
        let (from, _) = self.editor.selection().ordered(self.editor.document());
        let rank = self.block_rank();
        let Some(find) = &mut self.find else { return };
        let total = find.matches.len();
        if total == 0 {
            return;
        }
        find.current = Some(match (on_match, find.current) {
            (true, Some(at)) if forward => (at + 1) % total,
            (true, Some(at)) => (at + total - 1) % total,
            _ => {
                let next = find::first_from(&find.matches, rank, from).unwrap_or(0);
                // The first one at or after the caret is the next one; the
                // one before it is the previous.
                if forward {
                    next
                } else {
                    (next + total - 1) % total
                }
            }
        });
        self.go_to_match(cx);
    }

    /// Replaces the selected match and selects the next. When the selection
    /// isn't on a match, selects the match it would replace instead, so
    /// nothing is replaced unseen.
    pub fn replace_current(&mut self, replacement: &str, cx: &mut Context<Self>) {
        self.refresh_find();
        if !self.on_current_match() {
            return self.find_step(true, cx);
        }
        let Some(find) = &self.find else { return };
        let Some(found) = find.current.map(|at| find.matches[at]) else {
            return;
        };
        let text = self.engine_text(found.block);
        let with = find::replacement_for(&find.regex, &text, &found, replacement, find.expand);
        self.apply_all(find::replace_commands(&[(found, with)]), cx);
        // The caret is now just past what went in, so the rescan carries on
        // from there rather than finding the replacement itself.
        self.refresh_find();
        self.go_to_match(cx);
    }

    /// Replaces every match, as one undo step. Returns how many.
    pub fn replace_all(&mut self, replacement: &str, cx: &mut Context<Self>) -> usize {
        self.refresh_find();
        let Some(find) = &self.find else { return 0 };
        let replacements: Vec<_> = find
            .matches
            .iter()
            .map(|found| {
                let text = self.engine_text(found.block);
                let with =
                    find::replacement_for(&find.regex, &text, found, replacement, find.expand);
                (*found, with)
            })
            .collect();
        if replacements.is_empty() {
            return 0;
        }
        self.apply_all(find::replace_commands(&replacements), cx);
        self.refresh_find();
        replacements.len()
    }

    /// The selected text, to search for, when it is some and on one line.
    pub fn selected_query(&self) -> Option<String> {
        let selection = self.editor.selection();
        let (start, end) = selection.ordered(self.editor.document());
        if start.block != end.block || start == end {
            return None;
        }
        let text: String = self
            .engine_text(start.block)
            .chars()
            .skip(start.offset)
            .take(end.offset - start.offset)
            .filter(|c| *c != '\u{FFFC}')
            .collect();
        (!text.trim().is_empty()).then_some(text)
    }

    /// Scans again when the writing changed since the last scan. The match
    /// selected stays the one at or after the selection.
    fn refresh_find(&mut self) {
        let revision = self.editor.revision();
        let Some(find) = &self.find else { return };
        if find.revision == Some(revision) {
            return;
        }
        let texts: Vec<_> = text_block_refs(self.editor.document())
            .into_iter()
            .map(|block| (block.id, text::engine_text(block).unwrap_or_default()))
            .collect();
        let matches = find::find_all(
            texts.iter().map(|(id, text)| (*id, text.as_str())),
            &find.regex,
        );
        let (from, _) = self.editor.selection().ordered(self.editor.document());
        let current = find::first_from(&matches, self.block_rank(), from);
        if let Some(find) = &mut self.find {
            find.matches = matches;
            find.current = current;
            find.revision = Some(revision);
        }
    }

    /// The selection is exactly the current match.
    fn on_current_match(&self) -> bool {
        let Some(find) = &self.find else { return false };
        let Some(found) = find.current.map(|at| find.matches[at]) else {
            return false;
        };
        let (start, end) = self.editor.selection().ordered(self.editor.document());
        start == Position::new(found.block, found.start)
            && end == Position::new(found.block, found.end)
    }

    /// Selects the current match, which brings it into view.
    fn go_to_match(&mut self, cx: &mut Context<Self>) {
        let found = self
            .find
            .as_ref()
            .and_then(|find| Some(find.matches[find.current?]));
        match found {
            Some(found) => self.select(
                Position::new(found.block, found.start),
                Position::new(found.block, found.end),
                cx,
            ),
            None => cx.notify(),
        }
    }

    /// Each text block's place in the writing.
    fn block_rank(&self) -> impl Fn(BlockId) -> usize + use<> {
        let order: HashMap<BlockId, usize> = text_blocks(self.editor.document())
            .into_iter()
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect();
        move |block| order.get(&block).copied().unwrap_or(usize::MAX)
    }

    /// Focus mode on or off. The room above the first line changes (so it
    /// too can sit mid-page), and the caret comes to the middle at once.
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

    /// How the last save went, for the toolbar.
    pub fn save_status(&self) -> SaveStatus {
        match (&self.save_error, self.is_dirty(), self.last_saved) {
            (Some(error), _, _) => SaveStatus::Failed(error.clone()),
            (None, true, _) => SaveStatus::Editing,
            (None, false, Some(at)) => SaveStatus::Saved(at),
            (None, false, None) => SaveStatus::Untouched,
        }
    }

    /// Tells the list what an edit did to the top-level blocks: the run that
    /// was replaced is spliced, and blocks that changed in place are measured
    /// again, since an off-screen block keeps the height it last had.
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

    /// The top-level block holding `id`.
    fn top_level_of(&self, id: BlockId) -> Option<BlockId> {
        self.editor
            .document()
            .blocks()
            .iter()
            .find(|b| b.id == id || b.find(id).is_some())
            .map(|b| b.id)
    }

    /// The list item of the top-level block holding `id`.
    fn item_of(&self, id: BlockId) -> Option<usize> {
        self.editor
            .document()
            .blocks()
            .iter()
            .position(|b| b.id == id || b.find(id).is_some())
            .map(|ix| HEADER + ix)
    }

    /// The scene metadata: synopsis, status and the rest.
    pub fn meta(&self) -> &crate::scene::Meta {
        &self.front.meta
    }

    /// Changes one key of the scene metadata and saves, as `updateMeta` does.
    pub fn set_meta(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        if self.front.meta.get(key) == value.trim() {
            return;
        }
        self.front.meta.set(key, value);
        self.save_now(cx);
    }

    /// The writing's top-level headings, in order.
    pub fn headings(&self) -> Vec<Heading> {
        self.editor
            .document()
            .blocks()
            .iter()
            .enumerate()
            .filter_map(|(ix, block)| match &block.kind {
                // A screenplay's contents are its scenes.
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

    /// The heading the writer is reading under: the last one whose top has
    /// scrolled past the upper quarter of the page.
    pub fn heading_in_view(&self, headings: &[Heading]) -> Option<usize> {
        let view = self.list.viewport_bounds();
        let threshold = view.top() + view.size.height * 0.25;
        // From the scroll position, not from what was drawn: views reading
        // this (the contents rail) render before the list lays out the frame.
        let first_shown = self.list.logical_scroll_top().item_ix;
        let mut active = None;
        for (i, heading) in headings.iter().enumerate() {
            let item = heading.item;
            let above = item < first_shown
                || self
                    .list
                    .bounds_for_item(item)
                    // Not measured yet: below the page.
                    .is_some_and(|bounds| bounds.top() <= threshold);
            if !above {
                break;
            }
            active = Some(i);
        }
        active.or((!headings.is_empty()).then_some(0))
    }

    /// Puts the caret at the end of a heading and scrolls to it.
    pub fn reveal_heading(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let end = self.engine_text(id).chars().count();
        self.collapse_to(Position::new(id, end), cx);
        if let Some(item) = self.item_of(id) {
            self.list.scroll_to(ListOffset {
                item_ix: item,
                offset_in_item: px(0.),
            });
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Whether to offer the choice of format, and which one this is now
    /// (true for a screenplay): while nothing has been written, in a writing
    /// with a file, with screenplays turned on.
    pub fn format_choice(&self, cx: &App) -> Option<bool> {
        let on = cx
            .try_global::<crate::store::Store>()
            .is_some_and(|store| store.screenplays());
        (on && self.path.is_some() && fountain::is_untouched(self.editor.document()))
            .then(|| self.is_screenplay())
    }

    /// The choice, drawn under the blank page.
    fn render_format_choice(
        &self,
        screenplay: bool,
        theme: &Theme,
        view: &Entity<EditorView>,
    ) -> AnyElement {
        let mut choice = segmented(theme);
        for (id, name, script) in [
            ("format-prose", "Writing", false),
            ("format-screenplay", "Screenplay", true),
        ] {
            let view = view.clone();
            choice = choice.child(
                seg_button(id, script == screenplay, theme)
                    .child(name)
                    // Not a click on the page: the caret stays where it is.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        if script != screenplay {
                            view.update(cx, |_, cx| cx.emit(PickFormat(script)));
                        }
                    }),
            );
        }
        div()
            .flex()
            .justify_center()
            .pt(px(theme.rem()))
            .child(choice)
            .into_any_element()
    }

    pub fn set_library_name(&mut self, name: String) {
        self.library_name = Some(name);
    }

    /// The writing's name in the library: its content-relative path.
    pub fn library_name(&self) -> Option<&str> {
        self.library_name.as_deref()
    }

    /// The binder or folder the writing is in, content-relative; none for a
    /// writing at the top of the library.
    pub fn folder(&self) -> Option<&str> {
        self.library_name
            .as_deref()?
            .rsplit_once('/')
            .map(|(dir, _)| dir)
    }

    pub fn set_byline(&mut self, byline: String) {
        self.byline = byline;
    }

    /// The writing's title: its file name, as `formatFileName` shows it.
    pub fn name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| {
                let n = n.to_string_lossy();
                n.strip_suffix(".md").unwrap_or(&n).trim().to_string()
            })
            .or_else(|| self.untitled_name.clone())
            .unwrap_or_default()
    }

    /// Names a writing that has no file, for its title.
    pub fn set_name(&mut self, name: String, cx: &mut Context<Self>) {
        self.untitled_name = Some(name.trim().to_string()).filter(|n| !n.is_empty());
        cx.notify();
    }

    /// Words in the writing, counted once per revision.
    /// A screenplay's element at the caret and its length in pages; `None`
    /// for any other writing.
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
        // Only the blocks still in the writing are kept.
        *self.block_words.borrow_mut() = counted;
        self.words.set(Some((revision, count)));
        count
    }

    /// Characters other than whitespace, as the Svelte stats count them.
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

    /// Words in the selection; 0 with none.
    pub fn selection_word_count(&self) -> usize {
        // A picture's description isn't counted in the writing's words.
        let selection = self.editor.selection();
        if selection.is_collapsed() || self.selected_figure().is_some() {
            return 0;
        }
        let revision = self.editor.revision();
        if let Some((at, of, count)) = self.selection_words.get()
            && at == revision
            && of == selection
        {
            return count;
        }
        let count = self
            .editor
            .copy()
            .map_or(0, |fragment| text::word_count(&fragment.to_plain_text()));
        self.selection_words.set(Some((revision, selection, count)));
        count
    }

    fn select(&mut self, anchor: Position, head: Position, cx: &mut Context<Self>) {
        self.apply(
            EditorCommand::SetSelection(SelectionRange::new(anchor, head)),
            cx,
        );
    }

    fn collapse_to(&mut self, at: Position, cx: &mut Context<Self>) {
        self.select(at, at, cx);
    }

    fn block(&self, id: BlockId) -> Option<&Block> {
        self.editor.document().block(id)
    }

    /// The block as drawn, with the composition if the caret is in it.
    fn display_of(&self, id: BlockId) -> Option<BlockDisplay> {
        self.display_for(self.block(id)?)
    }

    /// `display_of` for a block already in hand, which saves searching the
    /// document for it: drawing does this for every block on screen.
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

    /// The block's engine text: one char per offset.
    fn engine_text(&self, id: BlockId) -> String {
        self.block(id)
            .and_then(text::engine_text)
            .unwrap_or_default()
    }

    /// Text CSS draws around blocks: the typography plugin's curly quotes
    /// around a blockquote's first and last paragraphs, and a manuscript
    /// paragraph's indent, except after a heading or at the start.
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
            // Not after a heading or a picture, which start a run of prose
            // the way a page's first paragraph does.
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

    // ----- caret movement -------------------------------------------------

    /// One step left or right from `at`, by grapheme or by word, crossing into
    /// the neighbouring text block at either end.
    fn step(&self, at: Position, forward: bool, by_word: bool) -> Position {
        let text = self.engine_text(at.block);
        let len = text.chars().count();
        let order = text_blocks(self.editor.document());
        let index = order.iter().position(|id| *id == at.block);
        if forward {
            if at.offset >= len {
                return match index.and_then(|i| order.get(i + 1)) {
                    Some(next) => Position::new(*next, 0),
                    None => at,
                };
            }
            let offset = if by_word {
                text::next_word(&text, at.offset)
            } else {
                text::next_grapheme(&text, at.offset)
            };
            Position::new(at.block, offset)
        } else {
            if at.offset == 0 {
                return match index.filter(|i| *i > 0).map(|i| order[i - 1]) {
                    Some(prev) => Position::new(prev, self.engine_text(prev).chars().count()),
                    None => at,
                };
            }
            let offset = if by_word {
                text::previous_word(&text, at.offset)
            } else {
                text::previous_grapheme(&text, at.offset)
            };
            Position::new(at.block, offset)
        }
    }

    fn horizontal(&mut self, forward: bool, by_word: bool, extend: bool, cx: &mut Context<Self>) {
        self.goal_x = None;
        let selection = self.editor.selection();
        if !extend && !selection.is_collapsed() {
            // An arrow on a selection lands on the side it points to.
            let (start, end) = selection.ordered(self.editor.document());
            return self.collapse_to(if forward { end } else { start }, cx);
        }
        let head = self.step(selection.head, forward, by_word);
        if extend {
            self.select(selection.anchor, head, cx);
        } else {
            self.collapse_to(head, cx);
        }
    }

    /// The caret's top-left in window coordinates, and its line height.
    fn caret_point(&self, at: Position) -> Option<(Point<Pixels>, Pixels)> {
        let layouts = self.layouts.borrow();
        let layout = match layouts.get(&at.block)? {
            figure::Laid::Text(layout) => layout,
            // Either side of the picture, as tall as it.
            figure::Laid::Figure(bounds) => {
                let x = if at.offset == 0 {
                    bounds.left()
                } else {
                    bounds.right()
                };
                return Some((point(x, bounds.top()), bounds.size.height));
            }
        };
        let display = self.display_of(at.block)?;
        let byte = text::char_to_byte(&display.text, display.display_offset(at.offset));
        let origin = caret_origin(layout, byte).unwrap_or(layout.bounds().origin);
        Some((origin, layout.line_height()))
    }

    /// The text position nearest a window point. A point between blocks goes
    /// to the nearest one; `towards` breaks the tie for Up and Down, which
    /// must leave the block they started in.
    fn position_at(&self, at: Point<Pixels>, towards: Option<(BlockId, bool)>) -> Option<Position> {
        let layouts = self.layouts.borrow();
        let order = text_blocks(self.editor.document());
        // Only what painted last frame has a layout: a screenful, not the
        // whole writing.
        let laid_out = order
            .iter()
            .enumerate()
            .filter_map(|(i, id)| Some((i, *id, layouts.get(id)?)));
        let candidates = laid_out.clone().map(|(_, id, layout)| (id, layout));
        let (id, layout) = match towards {
            // Moving vertically: the first block in that direction whose
            // lines reach the target height, or failing that the next one.
            Some((from, down)) => {
                let from_index = order.iter().position(|id| *id == from)?;
                let mut ahead: Vec<_> = laid_out
                    .filter(|(i, _, _)| {
                        if down {
                            *i > from_index
                        } else {
                            *i < from_index
                        }
                    })
                    .map(|(_, id, layout)| (id, layout))
                    .collect();
                if !down {
                    ahead.reverse();
                }
                // The nearest block reaching past the target height in the
                // direction of travel, then the nearest across: table cells
                // in a row sit side by side, with padding between rows.
                let across = |l: &figure::Laid| {
                    let b = l.bounds();
                    f32::from((b.left() - at.x).max(at.x - b.right()).max(px(0.)))
                };
                let away = |l: &figure::Laid| {
                    let b = l.bounds();
                    f32::from((b.top() - at.y).max(at.y - b.bottom()).max(px(0.)))
                };
                let nearest = ahead
                    .iter()
                    .filter(|(_, l)| {
                        let b = l.bounds();
                        if down {
                            b.bottom() > at.y
                        } else {
                            b.top() < at.y
                        }
                    })
                    .min_by(|(_, a), (_, b)| {
                        away(a)
                            .total_cmp(&away(b))
                            .then(across(a).total_cmp(&across(b)))
                    });
                *nearest.or(ahead.first())?
            }
            None => candidates.min_by(|(_, a), (_, b)| {
                let distance = |l: &figure::Laid| {
                    let b = l.bounds();
                    if at.y < b.top() {
                        b.top() - at.y
                    } else if at.y > b.bottom() {
                        at.y - b.bottom()
                    } else {
                        px(0.)
                    }
                };
                // Then across, for table cells side by side in a row.
                let across = |l: &figure::Laid| {
                    let b = l.bounds();
                    (b.left() - at.x).max(at.x - b.right()).max(px(0.))
                };
                f32::from(distance(a))
                    .total_cmp(&f32::from(distance(b)))
                    .then(f32::from(across(a)).total_cmp(&f32::from(across(b))))
            })?,
        };
        let layout = match layout {
            figure::Laid::Text(layout) => layout,
            // Before the picture or after it, by which half.
            figure::Laid::Figure(bounds) => {
                return Some(Position::new(id, usize::from(at.x > bounds.center().x)));
            }
        };
        let display = self.display_of(id)?;
        let byte = closest_index(layout, at);
        let offset = display.engine_offset(text::byte_to_char(&display.text, byte));
        let len = self.engine_text(id).chars().count();
        Some(Position::new(id, offset.min(len)))
    }

    fn vertical(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        let selection = self.editor.selection();
        if !extend && !selection.is_collapsed() {
            let (start, end) = selection.ordered(self.editor.document());
            self.goal_x = None;
            return self.collapse_to(if down { end } else { start }, cx);
        }
        let head = selection.head;
        let Some((caret, line_height)) = self.caret_point(head) else {
            return;
        };
        let x = *self.goal_x.get_or_insert(caret.x);
        // A figure is one tall line: the next block is just past its edge.
        let figure = match self.layouts.borrow().get(&head.block) {
            Some(figure::Laid::Figure(bounds)) => Some(*bounds),
            _ => None,
        };
        let target = point(
            x,
            match (figure, down) {
                (Some(b), true) => b.bottom() + px(1.),
                (Some(b), false) => b.top() - px(1.),
                (None, true) => caret.y + line_height * 1.5,
                (None, false) => caret.y - line_height * 0.5,
            },
        );
        // Still inside the caret's own block: another of its wrapped lines.
        let in_block = figure.is_none()
            && self.layouts.borrow().get(&head.block).is_some_and(|l| {
                let b = l.bounds();
                target.y >= b.top() && target.y < b.bottom()
            });
        let next = if in_block {
            self.position_at(target, None)
        } else {
            self.position_at(target, Some((head.block, down)))
        }
        .unwrap_or_else(|| {
            // The next block that way isn't on screen yet: step into it. The
            // caret's reveal scrolls it in, and the next press finds it laid out.
            let len = self.engine_text(head.block).chars().count();
            let edge = Position::new(head.block, if down { len } else { 0 });
            let step = self.step(edge, down, false);
            if step.block != head.block {
                step
            } else if down {
                self.document_end()
            } else {
                self.document_start()
            }
        });
        if extend {
            self.select(selection.anchor, next, cx);
        } else {
            self.collapse_to(next, cx);
        }
        // `select` clears nothing, but keep the column for the next press.
        self.goal_x = Some(x);
    }

    /// The start or end of the visual line the caret is on.
    fn line_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        self.goal_x = None;
        let selection = self.editor.selection();
        let head = selection.head;
        let edge = (|| {
            let (caret, line_height) = self.caret_point(head)?;
            let bounds = self.layouts.borrow().get(&head.block)?.bounds();
            let x = if end {
                bounds.right() + px(1000.)
            } else {
                bounds.left() - px(1000.)
            };
            let mut at = self.position_at(point(x, caret.y + line_height / 2.), None)?;
            // Only this block: a short line's edge is still in it.
            at.block = head.block;
            Some(at)
        })()
        .unwrap_or(head);
        if extend {
            self.select(selection.anchor, edge, cx);
        } else {
            self.collapse_to(edge, cx);
        }
    }

    fn document_start(&self) -> Position {
        let first = text_blocks(self.editor.document()).first().copied();
        first.map_or(self.editor.selection().head, |id| Position::new(id, 0))
    }

    fn document_end(&self) -> Position {
        let last = text_blocks(self.editor.document()).last().copied();
        last.map_or(self.editor.selection().head, |id| {
            Position::new(id, self.engine_text(id).chars().count())
        })
    }

    // ----- actions --------------------------------------------------------

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(commands) = self.with_typing_context(cx, typing::backspace_through_pair) {
            return self.apply_all(commands, cx);
        }
        let selection = self.editor.selection();
        if selection.is_collapsed() && selection.head.offset > 0 {
            // A whole grapheme, not the last code point of it.
            let previous = self.step(selection.head, false, false);
            if selection.head.offset - previous.offset > 1 {
                self.select(previous, selection.head, cx);
            }
        }
        self.apply(EditorCommand::Delete(Direction::Backward), cx);
    }

    fn delete_forward(&mut self, _: &DeleteForward, _: &mut Window, cx: &mut Context<Self>) {
        let selection = self.editor.selection();
        let len = self.engine_text(selection.head.block).chars().count();
        if selection.is_collapsed() && selection.head.offset < len {
            let next = self.step(selection.head, true, false);
            if next.offset - selection.head.offset > 1 {
                self.select(selection.head, next, cx);
            }
        }
        self.apply(EditorCommand::Delete(Direction::Forward), cx);
    }

    fn delete_word_backward(
        &mut self,
        _: &DeleteWordBackward,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = self.editor.selection();
        if selection.is_collapsed() {
            let start = self.step(selection.head, false, true);
            if start.block == selection.head.block {
                self.select(start, selection.head, cx);
            }
        }
        self.apply(EditorCommand::Delete(Direction::Backward), cx);
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pick(window, cx) {
            self.apply(EditorCommand::SplitBlock, cx);
        }
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(false, false, false, cx);
    }
    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(true, false, false, cx);
    }
    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(false, true, false, cx);
    }
    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(true, true, false, cx);
    }
    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(false, false, true, cx);
    }
    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(true, false, true, cx);
    }
    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(false, true, true, cx);
    }
    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(true, true, true, cx);
    }
    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if !self.step_menu(false, cx) {
            self.vertical(false, false, cx);
        }
    }
    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if !self.step_menu(true, cx) {
            self.vertical(true, false, cx);
        }
    }
    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(false, true, cx);
    }
    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(true, true, cx);
    }
    fn line_start(&mut self, _: &LineStart, _: &mut Window, cx: &mut Context<Self>) {
        self.line_edge(false, false, cx);
    }
    fn line_end(&mut self, _: &LineEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.line_edge(true, false, cx);
    }
    fn select_line_start(&mut self, _: &SelectLineStart, _: &mut Window, cx: &mut Context<Self>) {
        self.line_edge(false, true, cx);
    }
    fn select_line_end(&mut self, _: &SelectLineEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.line_edge(true, true, cx);
    }
    fn document_start_action(&mut self, _: &DocumentStart, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let at = self.document_start();
        self.collapse_to(at, cx);
    }
    /// Puts the caret at the end of the writing: where a new screenplay is
    /// begun, on its empty scene heading.
    pub fn caret_to_end(&mut self, cx: &mut Context<Self>) {
        let at = self.document_end();
        self.collapse_to(at, cx);
        // A page just begun is all on screen: leave its title in view.
        self.reveal_caret = false;
    }

    fn document_end_action(&mut self, _: &DocumentEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let at = self.document_end();
        self.collapse_to(at, cx);
    }
    fn select_document_start(
        &mut self,
        _: &SelectDocumentStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goal_x = None;
        let (anchor, at) = (self.editor.selection().anchor, self.document_start());
        self.select(anchor, at, cx);
    }
    fn select_document_end(
        &mut self,
        _: &SelectDocumentEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goal_x = None;
        let (anchor, at) = (self.editor.selection().anchor, self.document_end());
        self.select(anchor, at, cx);
    }
    fn paragraph_up(&mut self, _: &ParagraphUp, _: &mut Window, cx: &mut Context<Self>) {
        self.paragraph(false, false, cx);
    }
    fn paragraph_down(&mut self, _: &ParagraphDown, _: &mut Window, cx: &mut Context<Self>) {
        self.paragraph(true, false, cx);
    }
    fn select_paragraph_up(
        &mut self,
        _: &SelectParagraphUp,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paragraph(false, true, cx);
    }
    fn select_paragraph_down(
        &mut self,
        _: &SelectParagraphDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paragraph(true, true, cx);
    }
    /// Ctrl+↑ and Ctrl+↓ (⌥ on a Mac), as word processors move: up to the
    /// start of this paragraph, or of the one before when already there;
    /// down to the start of the next, or the end of the last.
    fn paragraph(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        self.goal_x = None;
        let selection = self.editor.selection();
        let head = selection.head;
        let blocks = text_blocks(self.editor.document());
        let Some(ix) = blocks.iter().position(|id| *id == head.block) else {
            return;
        };
        let at = if down {
            match blocks.get(ix + 1) {
                Some(next) => Position::new(*next, 0),
                None => self.document_end(),
            }
        } else if head.offset > 0 || ix == 0 {
            Position::new(head.block, 0)
        } else {
            Position::new(blocks[ix - 1], 0)
        };
        if extend {
            self.select(selection.anchor, at, cx);
        } else {
            self.collapse_to(at, cx);
        }
    }
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        let (start, end) = (self.document_start(), self.document_end());
        self.select(start, end, cx);
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.step_history(false, cx);
    }
    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.step_history(true, cx);
    }
    /// Undo, or redo, from outside the writing too: the find bar's ⌘Z
    /// undoes a Replace all without leaving the bar.
    pub fn step_history(&mut self, redo: bool, cx: &mut Context<Self>) {
        let command = if redo {
            EditorCommand::Redo
        } else {
            EditorCommand::Undo
        };
        self.apply(command, cx);
    }
    fn bold(&mut self, _: &Bold, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::ToggleMark(MarkSet::BOLD), cx);
    }
    fn italic(&mut self, _: &Italic, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::ToggleMark(MarkSet::ITALIC), cx);
    }
    fn inline_code(&mut self, _: &InlineCode, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::ToggleMark(MarkSet::CODE), cx);
    }
    fn script_scene_heading(&mut self, _: &SceneHeading, _: &mut Window, cx: &mut Context<Self>) {
        self.set_script_element(ScriptElement::SceneHeading, cx);
    }
    fn script_action(&mut self, _: &ActionLine, _: &mut Window, cx: &mut Context<Self>) {
        self.set_script_element(ScriptElement::Action, cx);
    }
    fn script_character(&mut self, _: &CharacterCue, _: &mut Window, cx: &mut Context<Self>) {
        self.set_script_element(ScriptElement::Character, cx);
    }
    fn script_parenthetical(&mut self, _: &Parenthetical, _: &mut Window, cx: &mut Context<Self>) {
        self.set_script_element(ScriptElement::Parenthetical, cx);
    }
    fn script_dialogue(&mut self, _: &DialogueLine, _: &mut Window, cx: &mut Context<Self>) {
        self.set_script_element(ScriptElement::Dialogue, cx);
    }
    fn script_transition(&mut self, _: &TransitionLine, _: &mut Window, cx: &mut Context<Self>) {
        self.set_script_element(ScriptElement::Transition, cx);
    }
    fn script_centered(&mut self, _: &CenteredLine, _: &mut Window, cx: &mut Context<Self>) {
        self.set_script_element(ScriptElement::Centered, cx);
    }
    fn heading_1(&mut self, _: &Heading1, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::SetHeadingLevel(1), cx);
    }
    fn heading_2(&mut self, _: &Heading2, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::SetHeadingLevel(2), cx);
    }
    fn heading_3(&mut self, _: &Heading3, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::SetHeadingLevel(3), cx);
    }
    fn body_text(&mut self, _: &BodyText, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::SetHeadingLevel(0), cx);
    }
    fn bulleted_list(&mut self, _: &BulletedList, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::ToggleList { ordered: false }, cx);
    }
    fn numbered_list(&mut self, _: &NumberedList, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::ToggleList { ordered: true }, cx);
    }
    fn indent(&mut self, _: &Indent, window: &mut Window, cx: &mut Context<Self>) {
        if self.pick(window, cx) {
            return;
        }
        // On a blank page Tab takes the other format on offer.
        if self.format_choice(cx) == Some(false) {
            cx.emit(PickFormat(true));
            return;
        }
        // In a screenplay Tab moves between elements, as in every
        // screenwriting program.
        if let Some(element) = self.script_element() {
            self.apply(EditorCommand::SetScriptElement(element.tab()), cx);
            return;
        }
        self.apply(EditorCommand::IndentListItem, cx);
    }

    /// The screenplay element the caret is in, if it's in one.
    pub fn script_element(&self) -> Option<ScriptElement> {
        let head = self.editor.selection().head.block;
        self.editor.document().block(head)?.kind.script_element()
    }

    /// Whether this writing is a screenplay.
    pub fn is_screenplay(&self) -> bool {
        editor_core::fountain::is_screenplay(self.editor.document())
    }

    /// Makes the caret's block (or the selected ones) a screenplay element.
    pub fn set_script_element(&mut self, element: ScriptElement, cx: &mut Context<Self>) {
        if self.is_screenplay() {
            self.apply(EditorCommand::SetScriptElement(element), cx);
        }
    }

    /// Escape: shuts the slash menu, or else lets go of the selection.
    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        if self.link.take().is_some() {
            cx.notify();
        } else if let Some(Popover::Slash(trigger, _)) = self.popover() {
            self.menu.dismissed = Some(self.menu_key(&trigger));
            cx.notify();
        } else if !self.editor.selection().is_collapsed() {
            let head = self.editor.selection().head;
            self.collapse_to(head, cx);
        } else {
            cx.propagate();
        }
    }

    // ----- typing rules ---------------------------------------------------

    /// What typing `character` means beyond inserting it: a Markdown
    /// shortcut, smart punctuation, a bracket pair. `None` to just insert it.
    fn typing_rule(&self, character: char, cx: &App) -> Option<Vec<EditorCommand>> {
        self.with_typing_context(cx, |context| typing::for_character(character, context))
    }

    /// Runs a typing rule on what's around the caret. Never in code, where
    /// every character means itself, nor across blocks.
    fn with_typing_context(
        &self,
        cx: &App,
        rule: impl FnOnce(&typing::Context) -> Option<Vec<EditorCommand>>,
    ) -> Option<Vec<EditorCommand>> {
        let selection = self.editor.selection();
        if selection.anchor.block != selection.head.block
            || self.block(selection.head.block)?.kind.code().is_some()
            || self.editor.active_marks().contains(MarkSet::CODE)
        {
            return None;
        }
        // Tauri's writing preferences, both on unless turned off.
        let store = cx.try_global::<crate::store::Store>();
        let pref = |key: &str| store.is_none_or(|store| store.writing_flag(key, true));
        let text = self.engine_text(selection.head.block);
        let (start, end) = (
            selection.anchor.offset.min(selection.head.offset),
            selection.anchor.offset.max(selection.head.offset),
        );
        rule(&typing::Context {
            block: selection.head.block,
            start,
            end,
            text: &text,
            smart_punctuation: pref("smartPunctuation"),
            auto_pair: pref("autoPair"),
            screenplay: self
                .editor
                .document()
                .block(selection.head.block)
                .and_then(|b| b.kind.script_element())
                .is_some(),
        })
    }

    // ----- popovers -------------------------------------------------------

    /// The popover the editor shows now, if any. The slash menu answers a
    /// `/` the caret sits after in a paragraph or heading; the formatting
    /// pill, a selection the writer has finished making.
    fn popover(&self) -> Option<Popover> {
        if self.link.is_some() {
            return Some(Popover::LinkForm);
        }
        if self.alt.is_some() {
            return Some(Popover::AltForm);
        }
        if let Some(block) = self.selected_figure() {
            return (!self.selecting && self.resize.is_none()).then_some(Popover::Image(block));
        }
        let selection = self.editor.selection();
        if let Some(spelling) = &self.spelling
            && selection.anchor == Position::new(spelling.block, spelling.range.start)
            && selection.head == Position::new(spelling.block, spelling.range.end)
        {
            return Some(Popover::Spelling(spelling.clone()));
        }
        if !selection.is_collapsed() {
            return (!self.selecting).then_some(Popover::Selection);
        }
        if self.composition.is_some() {
            return None;
        }
        let head = selection.head;
        let block = self.block(head.block)?;
        if !matches!(
            block.kind,
            BlockKind::Paragraph { .. } | BlockKind::Heading { .. }
        ) {
            return None;
        }
        let link = || links::link_at(block, head.offset).map(Popover::Link);
        let Some(trigger) = slash::trigger(&self.engine_text(head.block), head.offset) else {
            return link();
        };
        if self.menu.dismissed.as_ref() == Some(&self.menu_key(&trigger)) {
            return link();
        }
        let items = slash::filter(&trigger.query);
        if items.is_empty() {
            return link();
        }
        Some(Popover::Slash(trigger, items))
    }

    fn menu_key(&self, trigger: &slash::Trigger) -> MenuKey {
        let block = self.editor.selection().head.block;
        (block, trigger.start, trigger.query.clone())
    }

    /// ↑ and ↓ while the slash menu is open move its highlight, wrapping.
    fn step_menu(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let Some(Popover::Slash(_, items)) = self.popover() else {
            return false;
        };
        let n = items.len();
        self.menu.selected = if down {
            (self.menu.selected + 1) % n
        } else {
            (self.menu.selected + n - 1) % n
        };
        self.menu.scroll.scroll_to_item(self.menu.selected);
        cx.notify();
        true
    }

    /// Enter and Tab while the slash menu is open run the highlighted item.
    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(Popover::Slash(_, items)) = self.popover() else {
            return false;
        };
        let ix = self.menu.selected.min(items.len() - 1);
        self.run_item(ix, window, cx);
        true
    }

    /// Runs the menu's `ix`th item: the `/query` goes, then the command, as
    /// one edit, so one undo takes back both the typing and what it became.
    fn run_item(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Popover::Slash(trigger, items)) = self.popover() else {
            return;
        };
        let Some(item) = items.get(ix) else { return };
        let head = self.editor.selection().head;
        let mut commands = vec![
            select(head.block, trigger.start, head.offset),
            EditorCommand::Delete(Direction::Forward),
        ];
        match item.action {
            slash::Action::Run(command) => {
                commands.push(command());
                self.apply_all(commands, cx);
            }
            // `/link` goes, and the form opens at the caret it leaves,
            // asking for the link's text and address.
            slash::Action::Link => {
                self.apply_all(commands, cx);
                self.edit_link(true, window, cx);
            }
            // `/image` goes, and the pictures chosen go in where it was.
            slash::Action::Image => {
                self.apply_all(commands, cx);
                self.pick_images(cx);
            }
        }
    }

    /// Several commands as one edit: one undo takes them all back.
    fn apply_all(&mut self, commands: Vec<EditorCommand>, cx: &mut Context<Self>) {
        let result = self.editor.apply_all(commands, Some(now_millis()));
        self.after_edit(result, cx);
    }

    // ----- links ----------------------------------------------------------

    /// ⌘K: the link editor on the selection or the link the caret is in. With
    /// neither, the key goes on to the command menu.
    fn edit_link_action(&mut self, _: &EditLink, window: &mut Window, cx: &mut Context<Self>) {
        if !self.edit_link(false, window, cx) {
            cx.propagate();
        }
    }

    /// Opens the link form on the selection, the link under the caret, or,
    /// with `insert`, a new link at a bare caret. Whether there was one.
    fn edit_link(&mut self, insert: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let selection = self.editor.selection();
        let (anchor, head) = (selection.anchor, selection.head);
        // A link lives inside one block's text.
        if anchor.block != head.block {
            return false;
        }
        let Some(block) = self.block(head.block) else {
            return false;
        };
        let (start, end, href, needs_text) = if anchor.offset != head.offset {
            let (start, end) = (
                anchor.offset.min(head.offset),
                anchor.offset.max(head.offset),
            );
            (start, end, links::href_within(block, start, end), false)
        } else if let Some(link) = links::link_at(block, head.offset) {
            (link.start, link.end, link.href, false)
        } else if insert {
            (head.offset, head.offset, String::new(), true)
        } else {
            return false;
        };
        let block = head.block;
        let field = |placeholder: &'static str, cx: &mut Context<Self>| {
            cx.new(|cx| TextField::new(placeholder, cx))
        };
        let href_field = field("Paste or type a link", cx);
        href_field.update(cx, |f, cx| f.set_text(&href, cx));
        let text_field = needs_text.then(|| field("Text", cx));
        let mut subscriptions = Vec::new();
        for f in text_field.iter().chain([&href_field]) {
            subscriptions.push(cx.subscribe_in(f, window, Self::link_field_event));
            subscriptions.push(cx.on_blur(&f.focus_handle(cx), window, |view, window, cx| {
                // Focus left the form for somewhere else: let it go.
                let inside = view.link.as_ref().is_some_and(|form| {
                    form.text
                        .iter()
                        .chain([&form.href])
                        .any(|f| f.focus_handle(cx).is_focused(window))
                });
                if !inside && view.link.take().is_some() {
                    cx.notify();
                }
            }));
        }
        let first = text_field.clone().unwrap_or_else(|| href_field.clone());
        self.link = Some(LinkForm {
            block,
            start,
            end,
            href: href_field,
            text: text_field,
            _subscriptions: subscriptions,
        });
        first.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    fn link_field_event(
        &mut self,
        field: &Entity<TextField>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Submit => self.apply_link(window, cx),
            FieldEvent::Cancel => {
                self.link = None;
                window.focus(&self.focus, cx);
                cx.notify();
            }
            FieldEvent::Next => {
                let Some(form) = &self.link else { return };
                let other = if field == &form.href {
                    form.text.clone()
                } else {
                    Some(form.href.clone())
                };
                if let Some(other) = other {
                    other.focus_handle(cx).focus(window, cx);
                }
            }
            _ => {}
        }
    }

    /// Enter in the form: links the range, or inserts the new link's text and
    /// links it. An empty address removes the link.
    fn apply_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.link.take() else { return };
        let url = links::normalize_href(form.href.read(cx).text());
        let (block, start, end) = (form.block, form.start, form.end);
        let commands = if let Some(text) = &form.text {
            let typed = text.read(cx).text().trim().to_string();
            let text = if typed.is_empty() { url.clone() } else { typed };
            if text.is_empty() {
                window.focus(&self.focus, cx);
                cx.notify();
                return;
            }
            let stop = start + text.chars().count();
            let mut commands = vec![select(block, start, start), EditorCommand::InsertText(text)];
            if !url.is_empty() {
                commands.push(select(block, start, stop));
                commands.push(EditorCommand::SetLink { url: Some(url) });
            }
            // Typing right after the link shouldn't extend it.
            commands.push(select(block, stop, stop));
            commands
        } else {
            vec![
                select(block, start, end),
                EditorCommand::SetLink {
                    url: (!url.is_empty()).then_some(url),
                },
                select(block, end, end),
            ]
        };
        self.apply_all(commands, cx);
        window.focus(&self.focus, cx);
    }

    /// Takes the link off the text it covers.
    fn remove_link(&mut self, link: links::LinkRange, cx: &mut Context<Self>) {
        let block = self.editor.selection().head.block;
        self.apply_all(
            vec![
                select(block, link.start, link.end),
                EditorCommand::SetLink { url: None },
                select(block, link.end, link.end),
            ],
            cx,
        );
    }

    /// A link to another writing opens it here; a web or mail address, in
    /// the system's handler for it. Anything else (a file, a script, a
    /// relative path) isn't handed to the system to run.
    fn open_link(&mut self, href: &str, cx: &mut Context<Self>) {
        if let Some(name) = href.strip_prefix(links::DOC_REF_PREFIX) {
            cx.emit(OpenWriting(links::percent_decode(name)));
        } else if links::is_web_or_mail(href) {
            cx.open_url(href);
        }
    }

    /// The pill's buttons: a mark over the selection.
    fn toggle_mark(&mut self, mark: MarkSet, cx: &mut Context<Self>) {
        self.apply(EditorCommand::ToggleMark(mark), cx);
    }
    fn outdent(&mut self, _: &Outdent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(element) = self.script_element() {
            self.apply(EditorCommand::SetScriptElement(element.back_tab()), cx);
            return;
        }
        self.apply(EditorCommand::OutdentListItem, cx);
    }

    /// Copies the selection as Markdown, which is what this editor and any
    /// other Markdown one reads back with its formatting.
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Ok(fragment) = self.editor.copy() {
            // Out of a screenplay, Fountain: what a paste into one reads.
            let text = if self.is_screenplay() {
                fragment.to_fountain()
            } else {
                fragment.to_markdown()
            };
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.selection().is_collapsed() {
            return;
        }
        self.copy(&Copy, window, cx);
        self.apply(EditorCommand::Delete(Direction::Backward), cx);
    }
    /// Pastes rich text (a web page, Word, Google Docs) as the Markdown of
    /// its headings, lists, emphasis and links, plain text as it is. GPUI's
    /// clipboard only gives plain text, so the HTML is asked for apart, off
    /// the main thread: when this app owns the clipboard, it has to answer.
    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let item = cx.read_from_clipboard();
        self.paste_item(item, cx);
    }

    /// Pastes what was copied: a picture as a figure, text as Markdown (or
    /// the system clipboard's HTML, converted, when it has some).
    pub(super) fn paste_item(&mut self, item: Option<ClipboardItem>, cx: &mut Context<Self>) {
        // A picture with no text alongside: a screenshot, a copied image.
        let picture = item.as_ref().and_then(|item| {
            item.entries().iter().find_map(|entry| match entry {
                gpui::ClipboardEntry::Image(image) => Some(image.bytes.clone()),
                _ => None,
            })
        });
        if let Some(bytes) = picture {
            return self.paste_image(&bytes, cx);
        }
        let plain = item.and_then(|item| item.text()).unwrap_or_default();
        cx.spawn(async move |editor, cx| {
            // The system clipboard's HTML, which GPUI doesn't read. In the
            // browser a paste arrives as the page's paste event, its text.
            #[cfg(feature = "desktop")]
            let html = cx
                .background_executor()
                .spawn(async { arboard::Clipboard::new().ok()?.get().html().ok() })
                .await;
            #[cfg(not(feature = "desktop"))]
            let html: Option<String> = None;
            let markdown = html_paste::pasted_markdown(&plain, html.as_deref());
            if !markdown.is_empty() {
                editor
                    .update(cx, |editor, cx| {
                        editor.apply(EditorCommand::InsertMarkdown(markdown), cx);
                    })
                    .ok();
            }
        })
        .detach();
    }

    /// The clipboard's text as it is, its formatting left behind and never
    /// read as Markdown: each line a paragraph of its own, blank lines
    /// between them dropped. In a code block every line is kept.
    fn paste_plain(&mut self, _: &PastePlain, _: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let head = self.editor.selection().head.block;
        let in_code = self
            .editor
            .document()
            .block(head)
            .is_some_and(|block| block.kind.code().is_some());
        let mut commands = Vec::new();
        let lines = text
            .lines()
            .filter(|line| in_code || !line.trim().is_empty());
        for (ix, line) in lines.enumerate() {
            if ix > 0 {
                commands.push(EditorCommand::SplitBlock);
            }
            if !line.is_empty() {
                commands.push(EditorCommand::InsertText(line.to_string()));
            }
        }
        if !commands.is_empty() {
            self.apply_all(commands, cx);
        }
    }

    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        self.save_now(cx);
    }

    /// The writing as its file holds it: the body as the engine writes it,
    /// under the front matter as the scene panel last left it.
    pub fn file_text(&self) -> String {
        let document = self.editor.document();
        let full = markdown::to_markdown(document);
        let read = document
            .metadata
            .frontmatter
            .as_ref()
            .map_or("", |f| f.raw.as_str());
        let body = full.strip_prefix(read).unwrap_or(&full);
        format!("{}{body}", self.front.to_text())
    }

    /// Goes up with every change to the writing, and only then.
    pub fn revision(&self) -> u64 {
        self.editor.revision()
    }

    /// Writes the writing out if it has changes, before it is closed.
    /// Whether it is safely on disk.
    pub fn save_if_dirty(&mut self, cx: &mut Context<Self>) -> bool {
        !self.is_dirty() || self.save_now(cx)
    }

    /// Writes the writing and records the version. Whether it worked; if
    /// not, the error stays on show until a save does.
    fn save_now(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(path) = &self.path else { return true };
        let text = self.file_text();
        // `save_writing`: the file, then a version of it, as the Tauri app
        // saves. Its reads prefer the version history over the file.
        match memoire_core::fs::write_atomic(path, &text) {
            Ok(()) => {
                self.saved_revision = self.editor.revision();
                self.save_error = None;
                self.autosave = None;
                self.last_saved = Some(web_time::SystemTime::now());
                self.front.saved();
                if let Some(name) = &self.library_name {
                    use gpui::BorrowAppContext;
                    cx.update_global::<crate::versions::Versions, _>(|versions, _| {
                        versions.record(name, &text)
                    });
                }
                cx.emit(Saved);
                cx.notify();
                true
            }
            Err(error) => {
                eprintln!("memoire-gpui: can't save {}: {error}", path.display());
                self.save_error = Some(save_problem(&error));
                cx.notify();
                false
            }
        }
    }

    // ----- mouse ----------------------------------------------------------

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.hover = None;
        self.link = None;
        self.spelling = None;
        window.focus(&self.focus, cx);
        self.commit_composition(cx);
        self.goal_x = None;
        self.alt = None;
        let Some(at) = self.position_at(event.position, None) else {
            return;
        };
        // A click on a picture selects it; a double-click describes it.
        let on_picture = matches!(
            self.layouts.borrow().get(&at.block),
            Some(figure::Laid::Figure(bounds)) if bounds.contains(&event.position)
        );
        if on_picture && !event.modifiers.shift {
            self.select(Position::new(at.block, 0), Position::new(at.block, 1), cx);
            // Once the click is done with: the editor takes focus for it.
            if event.click_count == 2 {
                let block = at.block;
                cx.defer_in(window, move |view, window, cx| {
                    view.edit_description(block, window, cx)
                });
            }
            return;
        }
        // ⌘-click (Ctrl elsewhere) follows a link rather than editing it.
        if event.modifiers.secondary(cx)
            && let Some(link) = self
                .block(at.block)
                .and_then(|b| links::link_at(b, at.offset))
        {
            self.open_link(&link.href, cx);
            return;
        }
        // …and opens a codex entry a name it's on belongs to.
        if event.modifiers.secondary(cx)
            && cx
                .global::<crate::store::Store>()
                .writing_flag("codexHighlight", false)
            && let Some(path) = self
                .block(at.block)
                .and_then(|b| self.mention_at(b, at.offset))
                .map(|entity| entity.path.clone())
        {
            cx.emit(OpenCodexEntry(path));
            return;
        }
        if event.click_count == 2 {
            let word = text::word_at(&self.engine_text(at.block), at.offset);
            self.select(
                Position::new(at.block, word.start),
                Position::new(at.block, word.end),
                cx,
            );
        } else if event.click_count >= 3 {
            let len = self.engine_text(at.block).chars().count();
            self.select(Position::new(at.block, 0), Position::new(at.block, len), cx);
        } else if event.modifiers.shift {
            let anchor = self.editor.selection().anchor;
            self.select(anchor, at, cx);
        } else {
            self.collapse_to(at, cx);
        }
        self.selecting = true;
        // The writer put the caret where they're looking: in focus mode the
        // page stays put rather than jump the clicked line to the middle.
        if self.focus_mode {
            self.reveal_caret = false;
        }
    }

    /// Seen anywhere in the window, so a drag that leaves the page keeps
    /// selecting.
    fn mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.resize.is_some() {
            return self.resize_move(event, cx);
        }
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        self.drag_point = Some(event.position);
        self.extend_drag(cx);
        if self.autoscroll.is_none() && self.edge_overshoot() != 0. {
            self.autoscroll = Some(cx.spawn(async move |editor, cx| {
                loop {
                    cx.background_executor().timer(AUTOSCROLL_TICK).await;
                    let going = editor.update(cx, |editor, cx| editor.autoscroll_step(cx));
                    if !matches!(going, Ok(true)) {
                        break;
                    }
                }
            }));
        }
    }

    /// How far past the band at the page's top (negative) or bottom
    /// (positive) edge the dragging pointer is; 0 inside.
    fn edge_overshoot(&self) -> f32 {
        let Some(at) = self.drag_point else { return 0. };
        let view = self.list.viewport_bounds();
        let (top, bottom) = (
            view.top() + AUTOSCROLL_EDGE,
            view.bottom() - AUTOSCROLL_EDGE,
        );
        if at.y > bottom {
            f32::from(at.y - bottom)
        } else if at.y < top {
            f32::from(at.y - top)
        } else {
            0.
        }
    }

    /// One step of scrolling while the drag rests near an edge: faster the
    /// further out the pointer is. False once there's nothing to do.
    fn autoscroll_step(&mut self, cx: &mut Context<Self>) -> bool {
        let overshoot = self.edge_overshoot();
        if !self.selecting || overshoot == 0. {
            self.autoscroll = None;
            return false;
        }
        let step = (overshoot.abs() * 0.4).clamp(2., 48.);
        self.list.scroll_by(px(step.copysign(overshoot)));
        self.extend_drag(cx);
        cx.notify();
        true
    }

    /// Moves the selection's head to the dragging pointer, held inside the
    /// page so what it hits is laid out.
    fn extend_drag(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.drag_point else { return };
        let view = self.list.viewport_bounds();
        let at = point(
            at.x,
            at.y.clamp(view.top() + px(1.), view.bottom() - px(1.)),
        );
        if let Some(at) = self.position_at(at, None) {
            let anchor = self.editor.selection().anchor;
            if at != self.editor.selection().head {
                self.select(anchor, at, cx);
                // The drag decides the scroll, not the caret.
                self.reveal_caret = false;
            }
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.finish_resize(cx);
        if self.selecting {
            self.selecting = false;
            self.drag_point = None;
            self.autoscroll = None;
            // A finished selection brings up the formatting pill.
            cx.notify();
        }
    }

    /// A right-click on a misspelled word selects it and offers corrections.
    fn right_click(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.link = None;
        self.spelling = None;
        window.focus(&self.focus, cx);
        self.commit_composition(cx);
        let Some(checker) = crate::spell::checker(cx) else {
            return;
        };
        let Some(at) = self.position_at(event.position, None) else {
            return;
        };
        let Some(block) = self.block(at.block).cloned() else {
            return;
        };
        let Some(range) = self
            .misspelled_in(&block, &checker)
            .into_iter()
            .find(|word| word.start <= at.offset && at.offset <= word.end)
        else {
            return;
        };
        let word: String = self
            .engine_text(at.block)
            .chars()
            .skip(range.start)
            .take(range.len())
            .collect();
        self.spelling = Some(Spelling {
            block: at.block,
            range: range.clone(),
            suggestions: checker.suggest(&word),
            word,
        });
        self.select(
            Position::new(at.block, range.start),
            Position::new(at.block, range.end),
            cx,
        );
        cx.stop_propagation();
    }

    /// The block's misspelled words, as char ranges in its engine text;
    /// worked out again only when its text or the checker changes.
    fn misspelled_in(&self, block: &Block, checker: &crate::spell::Checker) -> Vec<Range<usize>> {
        let text = text::engine_text(block).unwrap_or_default();
        if let Some((version, seen, found)) = self.spelled.borrow().get(&block.id)
            && *version == checker.version
            && *seen == text
        {
            return found.clone();
        }
        let found = checker.misspelled(&text, &text::unchecked(block));
        self.spelled
            .borrow_mut()
            .insert(block.id, (checker.version, text, found.clone()));
        found
    }

    /// Puts a correction in place of the word the spelling menu is for.
    fn correct_spelling(&mut self, with: String, cx: &mut Context<Self>) {
        if self.spelling.take().is_some() {
            self.apply(EditorCommand::InsertText(with), cx);
        }
    }

    /// Learns the word the spelling menu is for.
    fn learn_spelling(&mut self, cx: &mut Context<Self>) {
        if let Some(spelling) = self.spelling.take() {
            crate::spell::add_word(&spelling.word, cx);
            let end = Position::new(spelling.block, spelling.range.end);
            self.collapse_to(end, cx);
        }
    }

    /// Sends what the input method was composing to the engine, as if typed.
    fn commit_composition(&mut self, cx: &mut Context<Self>) {
        if let Some(composition) = self.composition.take()
            && !composition.text.is_empty()
        {
            self.apply(EditorCommand::InsertText(composition.text), cx);
        }
    }

    // ----- drawing --------------------------------------------------------

    /// `.writing-area`: the title above the body (an input in the web app;
    /// renaming comes with the library).
    fn render_header(&self, theme: &Theme, viewport: Pixels) -> AnyElement {
        let colors = theme.colors();
        let layout = theme.layout();
        let paper = theme.flavour == Flavour::Paper;
        let name = self.name();
        // `--writer-title-size-md` from 768px wide, as the media query.
        let size = if self.wide {
            layout.writer_title_size_md
        } else {
            layout.writer_title_size
        };
        let family = theme.title_family();
        let (color, text) = match (name.is_empty(), paper) {
            (false, true) => (colors.paper_ink.into(), name),
            (false, false) => (colors.foreground.into(), name),
            (true, true) => (Hsla::from(colors.paper_meta).opacity(0.5), UNTITLED.into()),
            (true, false) => (
                Hsla::from(colors.muted_foreground).opacity(0.35),
                UNTITLED.into(),
            ),
        };
        let mut title = div()
            .w_full()
            .font_family(family)
            .text_size(px(size))
            .line_height(px(size * 1.2))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color)
            .child(text);
        if paper {
            title = title.text_center();
        }
        let rem = theme.rem();
        let mut header = div()
            .flex()
            .flex_col()
            // The surface's own top padding.
            .pt(px(layout.writer_padding_y))
            // `.writing-area__body`'s margin, then the editor's own top
            // padding: in focus mode `40vh`, so the first line can sit mid-page.
            .pb(if self.focus_mode {
                px(layout.writer_gap_title) + viewport * 0.4
            } else {
                px(layout.writer_gap_title + layout.writer_editor_pt)
            })
            .child(title);
        if paper {
            header = header
                .child(
                    div()
                        .mt(px(0.75 * rem))
                        .text_center()
                        .font_family(theme::SERIF)
                        .italic()
                        .text_size(px(0.95 * rem))
                        .line_height(px(0.95 * rem * 1.4))
                        .text_color(colors.paper_meta)
                        .child(self.byline.clone()),
                )
                .child(ornament(theme).mt(px(2.25 * rem)).mb(px(1.5 * rem)));
        }
        header.into_any_element()
    }

    /// Room below the writing: Paper's closing ornament, the editor's
    /// `--writer-editor-pb: 50vh`, then the surface's `pb-24`.
    fn render_footer(&self, theme: &Theme, viewport: Pixels) -> AnyElement {
        let mut footer = div().flex().flex_col();
        if theme.flavour == Flavour::Paper {
            footer = footer.child(ornament(theme).mt(px(2.5 * theme.rem())));
        }
        footer
            .child(div().h(viewport * 0.5 + px(96.)))
            .into_any_element()
    }

    /// The only block, empty: the placeholder drawn over it, as the web
    /// editor's `::before` does.
    fn render_placeholder(&self, block: &Block, frame: &Frame, theme: &Theme) -> AnyElement {
        let colors = theme.colors();
        let paper = theme.flavour == Flavour::Paper;
        let color = if paper {
            colors.writer_placeholder_color
        } else {
            colors.placeholder
        };
        let mut hint = div()
            .absolute()
            .top_0()
            .left_0()
            .text_size(px(frame.prose.size))
            .line_height(px(frame.prose.size * frame.prose.leading))
            .text_color(color)
            .child(PLACEHOLDER);
        if paper {
            hint = hint.italic();
        }
        div()
            .relative()
            .child(hint)
            .child(self.render_block(block, frame, Around::body(&frame.prose)))
            .into_any_element()
    }

    /// A block and its children, set as `.markdown` sets them. Its own
    /// margins aren't drawn: whatever holds it collapses them with its
    /// neighbours' (see [`margins`]).
    fn render_block(&self, block: &Block, frame: &Frame, around: Around) -> AnyElement {
        let prose = &frame.prose;
        let em = around.size;
        match &block.kind {
            BlockKind::Paragraph { .. } => match block.figure() {
                Some(image) => self.render_figure(block, image, frame, em),
                None => self
                    .editable(block, frame, around.text(em * prose.leading))
                    .into_any_element(),
            },
            BlockKind::Heading { level, .. } => {
                let heading = prose.heading(*level);
                let size = em * heading.scale;
                let look = Look {
                    size,
                    line_height: size * heading.line_height,
                    family: heading.family,
                    weight: heading.weight,
                    color: heading.color,
                    ..around.text(0.)
                };
                self.editable(block, frame, look).into_any_element()
            }
            BlockKind::CodeBlock { .. } => {
                let pre = em * prose::PRE_SCALE;
                // The text is `pre > code`: inline code inside the block,
                // with inline code's tint behind every line.
                let look = Look {
                    size: pre * prose.code_scale,
                    line_height: pre * prose::PRE_LEADING,
                    family: theme::MONO,
                    weight: FontWeight::NORMAL,
                    italic: false,
                    color: prose.pre_text,
                    code: true,
                };
                div()
                    .p(px(pre * prose::PRE_PAD))
                    .rounded(px(prose::PRE_RADIUS))
                    .border_1()
                    .border_color(prose.pre_border)
                    .bg(prose.pre_bg)
                    .child(self.editable(block, frame, look))
                    .into_any_element()
            }
            BlockKind::Quote { blocks } => {
                let quote = &prose.quote;
                let size = em * quote.scale;
                let inner = Around {
                    size,
                    color: quote.color,
                    italic: quote.italic,
                    weight: FontWeight::MEDIUM,
                };
                let paper = prose.paper();
                // Paper's quote drops its paragraphs' outer margins.
                let (top, bottom, body) = self.stack(blocks, frame, inner, Nest::Quote);
                let is_paragraph = |b: Option<&Block>| {
                    b.is_some_and(|b| matches!(b.kind, BlockKind::Paragraph { .. }))
                };
                let top = if paper && is_paragraph(blocks.first()) {
                    0.
                } else {
                    top
                };
                let bottom = if paper && is_paragraph(blocks.last()) {
                    0.
                } else {
                    bottom
                };
                let mut el = div()
                    .relative()
                    .py(px(size * quote.pad_y))
                    .pl(px(size * quote.pad_left))
                    .child(div().pt(px(top)).pb(px(bottom)).child(body));
                if let Some((width, color)) = quote.rule {
                    el = el.border_l(px(width)).border_color(color);
                }
                if let Some(bg) = quote.background {
                    el = el.bg(bg);
                }
                if paper {
                    // `blockquote::before`: a large opening quote hung in the
                    // margin, 2.5em with `line-height: 0`, so centred on its
                    // `top: 0.3em`.
                    let mark = size * 2.5;
                    el = el.child(
                        div()
                            .absolute()
                            .left(px(-0.6 * mark))
                            .top(px(0.3 * mark - mark / 2.))
                            .font_family(theme::DISPLAY)
                            .font_weight(FontWeight::NORMAL)
                            .not_italic()
                            .text_size(px(mark))
                            .line_height(px(mark))
                            .text_color(prose.ornament.opacity(0.7))
                            .child("\u{201C}"),
                    );
                }
                el.into_any_element()
            }
            BlockKind::List {
                ordered,
                start,
                items,
                ..
            } => {
                let first = start.unwrap_or(1);
                let mut column = div().flex().flex_col().pl(px(em * prose::LIST_INDENT));
                let mut previous: Option<f32> = None;
                for (index, item) in items.iter().enumerate() {
                    // An item's margins collapse with its neighbours'; the
                    // first's and last's with the list's (see `margins`).
                    let (top, bottom, body) = self.stack(&item.blocks, frame, around, Nest::Item);
                    let top = top.max(em * prose::ITEM_GAP);
                    let gap = previous.map_or(0., |p: f32| p.max(top));
                    previous = Some(bottom.max(em * prose::ITEM_GAP));
                    let line = em * prose.leading;
                    let marker = match item.checked {
                        Some(checked) => checkbox(checked, em, prose),
                        None if *ordered => div()
                            .text_color(prose.counter)
                            .font_weight(FontWeight::NORMAL)
                            .not_italic()
                            .child(format!("{}.", first + index as u64))
                            .into_any_element(),
                        // The browser's disc: a 0.35em dot a little above the
                        // line's middle, 0.75em clear of the item.
                        None => div()
                            .mr(px(em * 0.5))
                            .mb(px(em * 0.2))
                            .size(px(em * 0.35))
                            .rounded_full()
                            .bg(prose.bullet)
                            .into_any_element(),
                    };
                    // `::marker`, outside: right-aligned against the item, a
                    // space's width clear of it.
                    let marker = div()
                        .absolute()
                        .top_0()
                        .left(px(-em * prose::LIST_INDENT))
                        .w(px(em * prose::LIST_INDENT))
                        .h(px(line))
                        .pr(px(em * 0.25))
                        .flex()
                        .items_center()
                        .justify_end()
                        .text_size(px(em))
                        .line_height(px(line))
                        .child(marker);
                    column = column.child(
                        div()
                            .mt(px(gap))
                            .relative()
                            .pl(px(em * prose::ITEM_PAD))
                            .child(marker)
                            .child(body),
                    );
                }
                column.into_any_element()
            }
            BlockKind::ThematicBreak => div().h(px(1.)).bg(prose.rule).into_any_element(),
            BlockKind::Table { table } => {
                // `.markdown table`: 0.95em, bordered cells padded 0.6em by
                // 0.875em, the header row bold on a muted ground. Columns
                // share the width evenly; GPUI has no table layout.
                let size = em * 0.95;
                let columns = table.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
                let mut grid = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .border_1()
                    .border_color(prose.rule);
                for (index, row) in table.rows.iter().enumerate() {
                    let head = index == 0;
                    let inner = Around {
                        size,
                        weight: if head {
                            FontWeight::SEMIBOLD
                        } else {
                            around.weight
                        },
                        ..around
                    };
                    let mut line = div().flex().w_full();
                    if head {
                        line = line.bg(prose.code_bg).border_b_2().border_color(prose.rule);
                    } else if index + 1 < table.rows.len() {
                        line = line.border_b_1().border_color(prose.rule);
                    }
                    for column in 0..columns {
                        let mut cell = div()
                            .flex_1()
                            .min_w_0()
                            .px(px(size * 0.875))
                            .py(px(size * 0.6));
                        if column + 1 < columns {
                            cell = cell.border_r_1().border_color(prose.rule);
                        }
                        if let Some(content) = row.cells.get(column) {
                            let (_, _, body) =
                                self.stack(&content.blocks, frame, inner, Nest::Item);
                            cell = cell.child(body);
                        }
                        line = line.child(cell);
                    }
                    grid = grid.child(line);
                }
                grid.into_any_element()
            }
            BlockKind::Script { element, .. } => self.render_script(block, *element, frame, around),
            // Raw HTML gets a real view later.
            other => div()
                .text_color(prose.counter)
                .child(format!("[{}]", other.name()))
                .into_any_element(),
        }
    }

    /// A screenplay element, set where it sits on a script page: Courier at
    /// the writing's size, sixty characters to the line, and each element at
    /// its own indent — a name 3.7 inches from the paper's edge, a speech
    /// between 2.5 and 6, a transition against the right margin. The page's
    /// 6-inch column is the writing's column, narrowed to sixty characters
    /// when it is wider, so the indents are in sixths of it.
    fn render_script(
        &self,
        block: &Block,
        element: ScriptElement,
        frame: &Frame,
        around: Around,
    ) -> AnyElement {
        let em = around.size;
        let column = frame.measure.min(script::COLUMN_EMS * em);
        let inch = column / 6.;
        // What Fountain has and a script page doesn't print (a section, a
        // synopsis, a note, the boneyard) is kept as action, drawn quieter.
        let aside = element == ScriptElement::Action
            && text::engine_text(block).is_some_and(|text| script::is_aside(&text));
        let look = Look {
            family: theme::COURIER,
            color: if aside {
                frame.prose.counter
            } else {
                around.color
            },
            ..around.text(em * script::LEADING)
        };
        let empty = block.content().is_some_and(|c| c.is_empty());
        let caret_here = frame.focused && frame.head.block == block.id;
        let mut text = div()
            .relative()
            .min_w(px(em * 0.6))
            .max_w_full()
            .child(self.editable(block, frame, look));
        // An empty element says what it is, where the caret is.
        if empty && caret_here {
            text = text.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .whitespace_nowrap()
                    .font_family(theme::COURIER)
                    .text_size(px(em))
                    .line_height(px(em * script::LEADING))
                    .text_color(frame.prose.counter)
                    .child(script::hint(element)),
            );
        }
        let (left, width) = script::indent(element);
        let mut line = div().flex().w(px(column)).mx_auto();
        line = match element {
            ScriptElement::Transition => line.justify_end().child(text),
            ScriptElement::Centered => line.justify_center().child(text),
            _ => line.child(
                div()
                    .ml(px(left * inch))
                    .w(px(width.map_or(column - left * inch, |w| w * inch).max(em)))
                    .child(text),
            ),
        };
        line.into_any_element()
    }

    /// Sibling blocks, their margins collapsed between them. Returns the
    /// first one's top margin and the last one's bottom margin, which collapse
    /// with whatever holds them.
    fn stack(
        &self,
        blocks: &[Block],
        frame: &Frame,
        around: Around,
        nest: Nest,
    ) -> (f32, f32, gpui::Div) {
        let mut column = div().flex().flex_col();
        let mut first = 0.;
        let mut previous: Option<f32> = None;
        for block in blocks {
            let (top, bottom) = margins(block, &frame.prose, around.size, nest);
            match previous {
                None => first = top,
                Some(p) => column = column.child(div().h(px(p.max(top)))),
            }
            previous = Some(bottom);
            column = column.child(self.render_block(block, frame, around));
        }
        (first, previous.unwrap_or(0.), column)
    }

    /// A block of text the caret can go in: the shaped text, with a canvas
    /// under it for the selection and caret. The canvas also hands the block's
    /// layout back for hit-testing, and in the caret's block registers the
    /// platform input handler there, so the IME candidate window follows it.
    fn editable(&self, block: &Block, frame: &Frame, look: Look) -> impl IntoElement {
        let display = self.display_for(block).expect("a text block");
        let length = text::engine_text(block).unwrap_or_default().chars().count();
        let selected = frame.selected_in(block.id, length);
        let selected_bytes = selected.map(|range| {
            text::char_to_byte(&display.text, display.display_offset(range.start))
                ..text::char_to_byte(&display.text, display.display_offset(range.end))
        });
        let to_bytes = |range: Range<usize>| {
            text::char_to_byte(&display.text, display.display_offset(range.start))
                ..text::char_to_byte(&display.text, display.display_offset(range.end))
        };
        let found: Vec<(Range<usize>, bool)> = self.find.as_ref().map_or_else(Vec::new, |find| {
            find.matches
                .iter()
                .enumerate()
                .filter(|(_, m)| m.block == block.id)
                .map(|(at, m)| (to_bytes(m.start..m.end), find.current == Some(at)))
                .collect()
        });
        let misspelled: Vec<Range<usize>> = frame.spell.as_ref().map_or_else(Vec::new, |checker| {
            let caret =
                (frame.focused && frame.head.block == block.id).then_some(frame.head.offset);
            self.misspelled_in(block, checker)
                .into_iter()
                // The word being typed isn't judged until it's left.
                .filter(|word| caret != Some(word.end))
                .map(to_bytes)
                .collect()
        });
        let mentioned: Vec<Range<usize>> = if frame.mentions {
            self.mentions_in(block)
                .into_iter()
                .map(|(range, _)| to_bytes(range))
                .collect()
        } else {
            Vec::new()
        };
        let mention_color = look.color;
        let squiggle = frame.prose.misspelled;
        let runs = runs(&display, &look, &frame.prose, selected_bytes.clone());
        let styled = StyledText::new(display.text.clone()).with_runs(runs);
        let layout = styled.layout().clone();
        let (font_size, line_height) = (look.size, look.line_height);
        let has_caret = frame.head.block == block.id;
        let caret_byte = has_caret.then(|| {
            let mut chars = display.display_offset(frame.head.offset);
            if let (Some(range), Some(composition)) = (&display.composition, &self.composition) {
                chars = range.start
                    + composition
                        .selected
                        .as_ref()
                        .map_or(range.len(), |s| s.end.min(range.len()));
            }
            text::char_to_byte(&display.text, chars)
        });

        let id = block.id;
        let layouts = self.layouts.clone();
        let entity = frame.entity.clone();
        let focus = self.focus.clone();
        let caret_on = frame.focused && frame.caret_shown;
        let reveal = frame.reveal_caret && has_caret;
        let typewriter = frame.lit.is_some();
        let list_state = self.list.clone();
        let selection = frame.prose.selection;
        let (found_color, found_current) = (frame.prose.found, frame.prose.found_current);
        let caret_color = frame.caret;
        let anchor = (has_caret && frame.popover).then(|| self.anchor.clone());

        div()
            .relative()
            .min_h(px(line_height))
            .text_size(px(font_size))
            .line_height(px(line_height))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        layouts
                            .borrow_mut()
                            .insert(id, figure::Laid::Text(layout.clone()));
                        let line_height = layout.line_height();
                        for range in &mentioned {
                            mentions::paint(
                                window,
                                &layout,
                                range.clone(),
                                bounds,
                                font_size,
                                mention_color,
                            );
                        }
                        for (range, current) in &found {
                            let color = if *current { found_current } else { found_color };
                            for rect in range_rects(&layout, range.clone(), bounds, line_height) {
                                window.paint_quad(fill(rect, color).corner_radii(px(2.)));
                            }
                        }
                        for range in &misspelled {
                            for rect in range_rects(&layout, range.clone(), bounds, line_height) {
                                let y = rect.center().y + px(font_size * 0.45);
                                window.paint_underline(
                                    point(rect.left(), y),
                                    rect.size.width,
                                    &UnderlineStyle {
                                        color: Some(squiggle),
                                        thickness: px(1.),
                                        wavy: true,
                                    },
                                );
                            }
                        }
                        let rects = selected_bytes.map_or_else(Vec::new, |range| {
                            range_rects(&layout, range, bounds, line_height)
                        });
                        for rect in &rects {
                            window.paint_quad(fill(*rect, selection));
                        }
                        let Some(byte) = caret_byte else { return };
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                        let origin = caret_origin(&layout, byte).unwrap_or(bounds.origin);
                        let caret = Bounds::new(
                            point(origin.x - px(0.75), origin.y),
                            size(px(1.5), line_height),
                        );
                        if caret_on {
                            window.paint_quad(fill(caret, caret_color));
                        }
                        // The popover hangs from what is drawn; when that has
                        // moved since it was placed, place it again.
                        if let Some(anchor) = &anchor {
                            let target = rects
                                .iter()
                                .copied()
                                .reduce(|a, b| a.union(&b))
                                .unwrap_or(caret);
                            if anchor.replace(Some(target)) != Some(target) {
                                entity.update(cx, |_, cx| cx.notify());
                            }
                        }
                        if reveal {
                            if typewriter {
                                centre_in(&list_state, caret, window);
                            } else {
                                reveal_in(&list_state, caret, window);
                            }
                            entity.update(cx, |view, _| view.reveal_caret = false);
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(styled)
    }
}

/// The search Find in this writing is running.
struct Find {
    regex: Regex,
    /// `$1` in a replacement means the pattern's first group.
    expand: bool,
    matches: Vec<find::Match>,
    /// Index into `matches` of the match being looked at.
    current: Option<usize>,
    /// The writing's revision `matches` were found in.
    revision: Option<u64>,
}

/// What the find bar counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindCount {
    pub total: usize,
    pub current: Option<usize>,
    /// The search stopped at `find::MAX_MATCHES`.
    pub capped: bool,
}

/// What every block needs to know about this frame.
struct Frame {
    entity: Entity<EditorView>,
    focused: bool,
    /// The blink's phase: off, a focused caret isn't drawn.
    caret_shown: bool,
    head: Position,
    reveal_caret: bool,
    /// The selection in document order, by index into `order`.
    start: (usize, Position),
    end: (usize, Position),
    order: HashMap<BlockId, usize>,
    prose: Prose,
    caret: Hsla,
    /// A popover is open, so the caret's block measures where it hangs.
    popover: bool,
    /// Spellcheck, when it's on and its dictionary has loaded.
    spell: Option<crate::spell::Checker>,
    /// Codex names are highlighted (`writing.codexHighlight`).
    mentions: bool,
    /// Focus mode: the top-level block holding the caret, the one not dimmed.
    lit: Option<BlockId>,
    /// The text column's width and the window's height, which a figure is
    /// fitted to.
    measure: f32,
    viewport: f32,
}

impl Frame {
    /// The selected engine offsets inside one block, if any.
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
        // Empty when the selection only crosses this block's end: drawn as a
        // sliver, so a selected paragraph break is visible.
        Some(from..to.max(from))
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.title();
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        // A caret whose block wasn't on screen last frame can't measure itself
        // into view: bring its block in first, and let the paint fine-tune.
        self.refresh_find();
        let head = self.editor.selection().head;
        let drawn = self.drawn.take();
        if self.reveal_caret
            && self.reveal_frames < 4
            && !self.layouts.borrow().contains_key(&head.block)
            && let Some(ix) = self.item_of(head.block)
        {
            // Scroll just far enough for the block to paint; its caret then
            // scrolls itself fully into view. A block never laid out has no
            // height yet (one Enter just made, or one far off): within what
            // the list drew last frame it is measured this frame, so wait;
            // just past it, reveal it; far away, go to it directly.
            let view = self.list.viewport_bounds();
            let drawn_ix = |range: (usize, usize)| range.0 <= ix && ix <= range.1;
            let beside = |range: (usize, usize)| ix + 1 == range.0 || ix == range.1 + 1;
            if let Some(block) = self.list.bounds_for_item(ix) {
                if block.top() >= view.bottom() {
                    self.list.scroll_by(block.top() - view.bottom() + px(80.));
                }
            } else if drawn.is_some_and(drawn_ix) {
                // Laid out this frame: the caret's paint takes over.
            } else if drawn.is_some_and(beside) {
                self.list.scroll_to_reveal_item(ix);
            } else {
                self.list.scroll_to(ListOffset {
                    item_ix: ix,
                    offset_in_item: px(0.),
                });
            }
            // The caret's paint clears the reveal; until it does, try again.
            self.reveal_frames += 1;
            window.request_animation_frame();
        }
        // A popover hangs from the caret's block, so it shows only while that
        // block is on screen; scrolled away, it would float where it last was.
        let caret_drawn = self.layouts.borrow().contains_key(&head.block);
        // Layouts are re-registered as this frame paints.
        self.layouts.borrow_mut().clear();
        let focused = self.focus.is_focused(window);
        self.keep_blinking(focused, head, cx);
        let popover = self.popover().filter(|p| {
            matches!(p, Popover::LinkForm | Popover::AltForm) || (focused && caret_drawn)
        });
        match &popover {
            Some(Popover::Slash(trigger, _)) => {
                let key = self.menu_key(trigger);
                if self.menu.shown_for.as_ref() != Some(&key) {
                    // A new query starts at the top of its own list.
                    self.menu.selected = 0;
                    self.menu.shown_for = Some(key);
                }
            }
            Some(_) => self.menu.shown_for = None,
            None => {
                self.menu.shown_for = None;
                self.anchor.set(None);
            }
        }
        let document = self.editor.document();
        let selection = self.editor.selection();
        let order: HashMap<BlockId, usize> = text_blocks(document)
            .into_iter()
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect();
        let (start, end) = selection.ordered(document);
        let index = |p: Position| order.get(&p.block).copied().unwrap_or(0);
        let theme = theme::theme(cx);
        let colors = theme.colors();
        let layout = theme.layout();
        // `.writing-surface`: min(54rem, 100ch + 2 × padding) wide, centred.
        // `ch` is a "0" at 13px of `--font-ui`'s first available face, the
        // system's, not the Public Sans web font behind it.
        let ch = window
            .text_system()
            .ch_width(
                window.text_system().resolve_font(&font(theme::system_ui())),
                px(13.),
            )
            .unwrap_or(px(7.));
        let column = (px(54. * theme.rem())).min(ch * 100. + px(2. * layout.writer_padding_x));
        let viewport = window.viewport_size().height;
        // The text inside the column, as wide as the page allows.
        let shown = self.list.viewport_bounds().size.width;
        let page = if shown > px(0.) {
            column.min(shown)
        } else {
            column
        };
        let measure = f32::from(page) - 2. * layout.writer_padding_x;
        let frame = Rc::new(Frame {
            entity: cx.entity(),
            focused: self.focus.is_focused(window),
            caret_shown: self.caret_shown,
            head: selection.head,
            reveal_caret: self.reveal_caret,
            start: (index(start), start),
            end: (index(end), end),
            order,
            prose: Prose::new(&theme),
            caret: theme.colors().primary.into(),
            popover: popover.is_some(),
            spell: crate::spell::checker(cx),
            mentions: self.codex.is_some()
                && cx
                    .global::<crate::store::Store>()
                    .writing_flag("codexHighlight", false),
            lit: self
                .focus_mode
                .then(|| self.top_level_of(selection.head.block))
                .flatten(),
            measure: measure.max(80.),
            viewport: f32::from(viewport),
        });
        self.decorate
            .set((theme.flavour != Flavour::Paper, theme.indented));
        let body = frame.prose.body;
        let entity = cx.entity();
        let drawn = self.drawn.clone();
        self.wide = window.viewport_size().width >= px(768.);
        // `--writer-surface-shadow`'s 1px rim. Its drop shadow falls below the
        // page's end, half a screen under the writing, so isn't drawn.
        let paper = theme.flavour == Flavour::Paper;
        let card: Option<Hsla> = paper.then(|| {
            colors
                .writer_surface_shadow
                .first()
                .map_or(gpui::transparent_black(), |s| s.color.into())
        });
        let blocks = list(self.list.clone(), move |ix, _, cx| {
            drawn.set(Some(
                drawn
                    .get()
                    .map_or((ix, ix), |(a, b)| (a.min(ix), b.max(ix))),
            ));
            let view = entity.read(cx);
            let blocks = view.editor.document().blocks();
            let footer_ix = HEADER + blocks.len();
            let content = if ix < HEADER {
                view.render_header(&theme, viewport)
            } else if ix >= footer_ix {
                view.render_footer(&theme, viewport)
            } else {
                let i = ix - HEADER;
                let block = &blocks[i];
                // Margins collapse between neighbours; the first's and the
                // last's stay, inside the editor's padding.
                let prose = &frame.prose;
                let at = |i: usize| margins(&blocks[i], prose, prose.size, Nest::Top);
                let (top, bottom) = at(i);
                let top = if i == 0 { top } else { at(i - 1).1.max(top) };
                let bottom = if i + 1 == blocks.len() { bottom } else { 0. };
                let body = if blocks.len() == 1
                    && view.engine_text(block.id).is_empty()
                    && block.kind.script_element().is_none()
                {
                    view.render_placeholder(block, &frame, &theme)
                } else {
                    view.render_block(block, &frame, Around::body(prose))
                };
                let choice = (i + 1 == blocks.len())
                    .then(|| view.format_choice(cx))
                    .flatten()
                    .map(|screenplay| view.render_format_choice(screenplay, &theme, &entity));
                // Focus mode dims all but the block being written in.
                let dimmed = frame.lit.is_some_and(|lit| lit != block.id);
                div()
                    .pt(px(top))
                    .pb(px(bottom))
                    .when(dimmed, |item| item.opacity(0.3))
                    .child(body)
                    .children(choice)
                    .into_any_element()
            };
            // The column the writing is set in; the list itself spans the
            // paper so the wheel scrolls from anywhere.
            let mut page = div()
                .w(column)
                .max_w_full()
                .px(px(layout.writer_padding_x))
                .bg(colors.writer_surface_bg)
                .child(content);
            // Paper's page is one card in CSS; drawn here a piece per item:
            // its rim down both sides, its top on the first item, its bottom
            // and drop shadow on the last.
            if let Some(rim) = card {
                page = page.border_l_1().border_r_1().border_color(rim);
                if ix == 0 {
                    page = page.border_t_1().rounded_t(px(6.));
                }
                if ix == footer_ix {
                    page = page.border_b_1().rounded_b(px(6.));
                }
            }
            div()
                .w_full()
                .flex()
                .justify_center()
                .child(page)
                .into_any_element()
        })
        .size_full()
        // Paper's `.writing-surface` margins: 1.5rem above, 3rem below.
        .when(paper, |list| {
            list.pt(px(1.5 * theme.rem())).pb(px(3. * theme.rem()))
        });

        div()
            .id("editor")
            .key_context("Editor")
            .track_focus(&self.focus)
            // Picture files dropped on the writing go in where they land.
            .on_drop(
                cx.listener(|view, paths: &gpui::ExternalPaths, window, cx| {
                    view.drop_files(paths, window, cx)
                }),
            )
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete_forward))
            .on_action(cx.listener(Self::delete_word_backward))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::line_start))
            .on_action(cx.listener(Self::line_end))
            .on_action(cx.listener(Self::document_start_action))
            .on_action(cx.listener(Self::document_end_action))
            .on_action(cx.listener(Self::select_document_start))
            .on_action(cx.listener(Self::select_document_end))
            .on_action(cx.listener(Self::paragraph_up))
            .on_action(cx.listener(Self::paragraph_down))
            .on_action(cx.listener(Self::select_paragraph_up))
            .on_action(cx.listener(Self::select_paragraph_down))
            .on_action(cx.listener(Self::inline_code))
            .on_action(cx.listener(Self::script_scene_heading))
            .on_action(cx.listener(Self::script_action))
            .on_action(cx.listener(Self::script_character))
            .on_action(cx.listener(Self::script_parenthetical))
            .on_action(cx.listener(Self::script_dialogue))
            .on_action(cx.listener(Self::script_transition))
            .on_action(cx.listener(Self::script_centered))
            .on_action(cx.listener(Self::heading_1))
            .on_action(cx.listener(Self::heading_2))
            .on_action(cx.listener(Self::heading_3))
            .on_action(cx.listener(Self::body_text))
            .on_action(cx.listener(Self::bulleted_list))
            .on_action(cx.listener(Self::numbered_list))
            .on_action(cx.listener(Self::paste_plain))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_line_start))
            .on_action(cx.listener(Self::select_line_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::bold))
            .on_action(cx.listener(Self::italic))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::outdent))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(Self::edit_link_action))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::right_click))
            // Resting on a codex name shows its card; typing or scrolling
            // puts it away.
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button.is_none() {
                    view.hover_mentions(event.position, cx);
                }
            }))
            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                if !*hovered && view.hover.as_ref().is_some_and(|h| !h.on_card()) {
                    view.clear_hover(cx);
                }
            }))
            .on_key_down(cx.listener(|view, _: &gpui::KeyDownEvent, _, cx| view.clear_hover(cx)))
            .on_scroll(cx.listener(|view, _: &gpui::ScrollEvent, _, cx| view.clear_hover(cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .cursor(if self.resize.is_some() {
                CursorStyle::ResizeLeftRight
            } else {
                CursorStyle::IBeam
            })
            .size_full()
            // `.font-writer` compiles to the serif in every flavour (the
            // `@theme inline` value, not the flavour's `--font-writer`).
            .text_color(body)
            .font_family(theme::SERIF)
            .child(blocks)
            .when(self.selecting || self.resize.is_some(), |root| {
                // A drag-select (or resize) hears the pointer wherever it
                // goes, as the root's own listener only does over the editor.
                let entity = cx.entity();
                root.child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                                if phase == gpui::DispatchPhase::Bubble {
                                    entity.update(cx, |view, cx| view.mouse_move(event, cx));
                                }
                            });
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .children(self.render_hover_card(&theme, cx))
            .children(self.render_popover(popover, &theme, cx))
    }
}

/// A failed save, said for the writer rather than the system.
fn save_problem(error: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
            "the file can't be written to (read-only, or no permission)".into()
        }
        ErrorKind::NotFound => "its folder is gone".into(),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "the disk is full".into(),
        _ => error.to_string(),
    }
}

/// A selection command over `start..end` of one block.
fn select(block: BlockId, start: usize, end: usize) -> EditorCommand {
    EditorCommand::SetSelection(SelectionRange::new(
        Position::new(block, start),
        Position::new(block, end),
    ))
}

/// Whether quotes get curly quote marks, and paragraphs a manuscript indent.
type Decorate = (bool, bool);

/// Each decorated block's decoration.
type Decorations = Rc<HashMap<BlockId, Decoration>>;

/// Where a block sits, for the rules that depend on it.
#[derive(Clone, Copy, PartialEq)]
enum Nest {
    /// Directly in the editor (`.ProseMirror > p`).
    Top,
    Quote,
    /// In a list item (`li > p` has no margins).
    Item,
}

/// What text inherits from the blocks around it.
#[derive(Clone, Copy)]
struct Around {
    size: f32,
    color: Hsla,
    italic: bool,
    weight: FontWeight,
}

impl Around {
    fn body(prose: &Prose) -> Self {
        Self {
            size: prose.size,
            color: prose.body,
            italic: false,
            weight: FontWeight::NORMAL,
        }
    }

    fn text(&self, line_height: f32) -> Look {
        Look {
            size: self.size,
            line_height,
            family: theme::SERIF,
            weight: self.weight,
            italic: self.italic,
            color: self.color,
            code: false,
        }
    }
}

/// How one text block's text is set.
struct Look {
    size: f32,
    line_height: f32,
    family: &'static str,
    weight: FontWeight,
    italic: bool,
    color: Hsla,
    /// A code block: all of it is inline code.
    code: bool,
}

/// A block's top and bottom margins in px, its children's collapsed into
/// them where CSS collapses them (no padding or border between).
fn margins(block: &Block, prose: &Prose, em: f32, nest: Nest) -> (f32, f32) {
    let both = |m: f32| (m, m);
    match &block.kind {
        // A figure stands apart from the text around it, as `.markdown img`.
        BlockKind::Paragraph { .. } if block.figure().is_some() => match nest {
            Nest::Item => both(em * 0.75),
            _ => both(em * 1.5),
        },
        BlockKind::Paragraph { .. } => match nest {
            Nest::Item => (0., 0.),
            Nest::Top if prose.indented => (0., 0.),
            _ => both(em * prose::PARAGRAPH_GAP),
        },
        BlockKind::Heading { level, .. } => {
            let heading = prose.heading(*level);
            let size = em * heading.scale;
            (size * heading.top, size * heading.bottom)
        }
        BlockKind::CodeBlock { .. } => both(em * prose::PRE_SCALE * prose::PRE_GAP),
        BlockKind::Quote { .. } => both(em * prose.quote.scale * prose::QUOTE_GAP),
        BlockKind::List { items, .. } => {
            let item = |blocks: &[Block], first: bool| {
                let edge = if first { blocks.first() } else { blocks.last() };
                let inner = edge.map_or(0., |b| {
                    let (top, bottom) = margins(b, prose, em, Nest::Item);
                    if first { top } else { bottom }
                });
                inner.max(em * prose::ITEM_GAP)
            };
            let list = em * prose::LIST_GAP;
            (
                items
                    .first()
                    .map_or(list, |i| list.max(item(&i.blocks, true))),
                items
                    .last()
                    .map_or(list, |i| list.max(item(&i.blocks, false))),
            )
        }
        BlockKind::ThematicBreak => both(em * prose::RULE_GAP),
        BlockKind::Table { .. } => both(em * 1.5),
        BlockKind::Script { element, .. } => {
            let (top, bottom) = script::lines_around(*element);
            let line = em * script::LEADING;
            (top * line, bottom * line)
        }
        _ => both(em * prose::PARAGRAPH_GAP),
    }
}

/// The text runs for a block: its spans styled as `.markdown` styles them,
/// and the selection in the selection's text colour.
fn runs(
    display: &BlockDisplay,
    look: &Look,
    prose: &Prose,
    selected: Option<Range<usize>>,
) -> Vec<TextRun> {
    let base = TextStyle {
        color: look.color,
        font_family: look.family.into(),
        font_size: px(look.size).into(),
        line_height: px(look.line_height).into(),
        font_weight: look.weight,
        font_style: if look.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        ..TextStyle::default()
    };
    let mut runs = Vec::new();
    for (range, span) in &display.spans {
        let mut style = styled(&base, *span, look, prose);
        // Split the run where the selection starts and ends.
        let mut cuts = vec![range.start, range.end];
        if let Some(sel) = &selected {
            cuts.extend(
                [sel.start, sel.end]
                    .into_iter()
                    .filter(|c| range.contains(c)),
            );
        }
        cuts.sort_unstable();
        cuts.dedup();
        for piece in cuts.windows(2) {
            let inside = selected
                .as_ref()
                .is_some_and(|sel| sel.start <= piece[0] && piece[1] <= sel.end);
            let color = style.color;
            if inside {
                style.color = prose.selection_text;
            }
            runs.push(style.to_run(piece[1] - piece[0]));
            style.color = color;
        }
    }
    runs
}

fn styled(base: &TextStyle, span: Span, look: &Look, prose: &Prose) -> TextStyle {
    let mut style = base.clone();
    if span.marks.contains(MarkSet::BOLD) {
        style.font_weight = FontWeight::SEMIBOLD;
        style.color = prose.strong;
    }
    if span.marks.contains(MarkSet::ITALIC) {
        style.font_style = FontStyle::Italic;
    }
    if span.marks.contains(MarkSet::STRIKE) {
        style.strikethrough = Some(StrikethroughStyle {
            thickness: px(1.),
            color: Some(style.color),
        });
    }
    if span.link {
        style.color = prose.link;
        style.font_weight = FontWeight::MEDIUM;
        style.underline = Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(prose.link_line),
            wavy: false,
        });
    }
    // GPUI sets a line in one size, so inline code keeps the text's size
    // where CSS shrinks it to 0.9em.
    if look.code || span.marks.contains(MarkSet::CODE) {
        style.font_family = theme::MONO.into();
        style.font_weight = FontWeight::NORMAL;
        style.background_color = Some(prose.code_bg);
        if !look.code {
            style.color = prose.strong;
        }
    }
    if span.composing {
        style.underline = Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(style.color),
            wavy: false,
        });
    }
    style
}

/// A task item's box (`.markdown input[type='checkbox']`).
fn checkbox(checked: bool, em: f32, prose: &Prose) -> AnyElement {
    let side = em;
    let mut tick = div()
        .size(px(side))
        .rounded(px(0.25 * em))
        .border(px(1.5))
        .flex()
        .items_center()
        .justify_center();
    if checked {
        tick = tick
            .bg(prose.checked)
            .border_color(prose.checked)
            .text_color(prose.checkmark)
            .text_size(px(0.75 * em))
            .line_height(px(side))
            .child("✓");
    } else {
        tick = tick.border_color(prose.checkbox);
    }
    div()
        .h_full()
        .flex()
        .items_center()
        .child(tick)
        .into_any_element()
}

impl Focusable for EditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The blocks a caret can go in, in document order. Tables are skipped until
/// they are drawn as tables.
fn text_blocks(document: &Document) -> Vec<BlockId> {
    text_block_refs(document)
        .into_iter()
        .map(|b| b.id)
        .collect()
}

/// The text blocks themselves, in order. Reading a whole writing goes
/// through these rather than looking each id up: `Document::block` searches
/// the tree, so a lookup per block is quadratic in the writing's length.
fn text_block_refs(document: &Document) -> Vec<&Block> {
    fn walk<'a>(blocks: Vec<&'a Block>, out: &mut Vec<&'a Block>) {
        for block in blocks {
            if block.kind.holds_text() {
                out.push(block);
            }
            walk(block.children(), out);
        }
    }
    let mut out = Vec::new();
    walk(document.blocks().iter().collect(), &mut out);
    out
}

/// Scrolls just enough to bring `caret` inside the viewport, with a margin.
fn reveal_in(list: &ListState, caret: Bounds<Pixels>, window: &mut Window) {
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

/// Focus mode's typewriter scrolling: the caret's line mid-page.
fn centre_in(list: &ListState, caret: Bounds<Pixels>, window: &mut Window) {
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
        view.update(cx, |v, cx| v.caret_to_end(cx));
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
        // Drawing settles: a frame that asks for another every time would
        // keep the window busy forever.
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
        // The cached count against one made afresh.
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
        // A new block, and words moved out of the old one.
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

    /// The contents rail asks before the list has laid the frame out, when
    /// nothing has been drawn yet: the scroll position alone must tell.
    #[gpui::test]
    fn the_heading_in_view_follows_the_scroll_before_drawing(cx: &mut gpui::TestAppContext) {
        let section = "A line of the writing.\n\n".repeat(60);
        let markdown = format!("# One\n\n{section}# Two\n\n{section}# Three\n\n{section}");
        let document = editor_core::parse("t.md", &markdown);
        let (view, cx) = cx.add_window_view(|_, cx| super::EditorView::new(document, None, cx));
        view.update(cx, |view, _| {
            let headings = view.headings();
            assert_eq!(headings.len(), 3);
            // Scrolled to just past "Two", with nothing drawn since.
            view.list.scroll_to(gpui::ListOffset {
                item_ix: headings[1].item + 1,
                offset_in_item: gpui::px(0.),
            });
            view.drawn.set(None);
            assert_eq!(view.heading_in_view(&headings), Some(1));
        });
    }
}
