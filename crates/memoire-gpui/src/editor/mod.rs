//! The editing surface: `editor-core` drawn by GPUI, in the same process.
//!
//! The engine owns the document, the selection and history; this view owns
//! only what a screen has to: where text landed on it (for clicks, arrow keys
//! and the input method's candidate window) and the input method's
//! uncommitted text. Every edit is an engine command, applied directly.

mod input;
mod text;

use editor_core::{
    Block, BlockId, BlockKind, Change, Direction, Document, Editor, EditorCommand, EditorError,
    MarkSet, Position, SelectionRange, markdown,
};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, Entity,
    FocusHandle, Focusable, FontWeight, Hsla, KeyBinding, ListAlignment, ListOffset, ListState,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, StyledText,
    TextLayout, Window, actions, canvas, div, fill, font, list, point, prelude::*, px, rgb, size,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use text::{BlockDisplay, Composition};

use crate::theme::{self, Flavour, Theme};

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
const PLACEHOLDER: &str = "Start writing…  type : for commands";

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
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectWordLeft,
        SelectWordRight,
        SelectLineStart,
        SelectLineEnd,
        SelectAll,
        Undo,
        Redo,
        Bold,
        Italic,
        Indent,
        Outdent,
        Copy,
        Cut,
        Paste,
        Save,
    ]
);

/// Key bindings for the editor: ⌘ and ⌥ on macOS, Ctrl elsewhere, picked
/// here because `KeyBinding::new` doesn't resolve `secondary-` by itself.
pub fn bind_keys(cx: &mut App) {
    let os = |mac: &'static str, other: &'static str| {
        if cfg!(target_os = "macos") {
            mac
        } else {
            other
        }
    };
    let context = Some("Editor");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("shift-backspace", Backspace, context),
        KeyBinding::new("delete", DeleteForward, context),
        KeyBinding::new(
            os("alt-backspace", "ctrl-backspace"),
            DeleteWordBackward,
            context,
        ),
        KeyBinding::new("enter", Enter, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new(os("alt-left", "ctrl-left"), WordLeft, context),
        KeyBinding::new(os("alt-right", "ctrl-right"), WordRight, context),
        KeyBinding::new("home", LineStart, context),
        KeyBinding::new("end", LineEnd, context),
        KeyBinding::new(os("cmd-up", "ctrl-up"), DocumentStart, context),
        KeyBinding::new(os("cmd-down", "ctrl-down"), DocumentEnd, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new(
            os("alt-shift-left", "ctrl-shift-left"),
            SelectWordLeft,
            context,
        ),
        KeyBinding::new(
            os("alt-shift-right", "ctrl-shift-right"),
            SelectWordRight,
            context,
        ),
        KeyBinding::new("shift-home", SelectLineStart, context),
        KeyBinding::new("shift-end", SelectLineEnd, context),
        KeyBinding::new(os("cmd-a", "ctrl-a"), SelectAll, context),
        KeyBinding::new(os("cmd-z", "ctrl-z"), Undo, context),
        KeyBinding::new(os("cmd-shift-z", "ctrl-shift-z"), Redo, context),
        KeyBinding::new(os("cmd-y", "ctrl-y"), Redo, context),
        KeyBinding::new(os("cmd-b", "ctrl-b"), Bold, context),
        KeyBinding::new(os("cmd-i", "ctrl-i"), Italic, context),
        KeyBinding::new("tab", Indent, context),
        KeyBinding::new("shift-tab", Outdent, context),
        KeyBinding::new(os("cmd-c", "ctrl-c"), Copy, context),
        KeyBinding::new(os("cmd-x", "ctrl-x"), Cut, context),
        KeyBinding::new(os("cmd-v", "ctrl-v"), Paste, context),
        KeyBinding::new(os("cmd-s", "ctrl-s"), Save, context),
    ]);
}

pub struct EditorView {
    editor: Editor,
    /// Where `Save` writes; `None` for a document that has no file.
    path: Option<PathBuf>,
    focus: FocusHandle,
    composition: Option<Composition>,
    /// Each text block's layout from the last frame, for hit-testing. Filled
    /// as blocks paint, so a layout in here has always been measured.
    layouts: Rc<RefCell<HashMap<BlockId, TextLayout>>>,
    /// The column Up and Down aim for, kept across short lines.
    goal_x: Option<Pixels>,
    selecting: bool,
    /// One item per top-level block: only what is on screen is laid out.
    list: ListState,
    /// The top-level block ids the list was last told about, to splice it
    /// where an edit adds or removes blocks.
    items: Vec<BlockId>,
    /// Set by an edit or a caret move: the next frame scrolls the caret into view.
    reveal_caret: bool,
    /// Frames spent bringing an off-screen caret block in, so a block that
    /// never paints can't keep the window redrawing.
    reveal_frames: u8,
    /// Paper's line under the title: folder · last modified.
    byline: String,
    /// The window is at least 768px wide (the CSS's `md` breakpoint).
    wide: bool,
    /// The word count and the revision it was taken at.
    words: Cell<Option<(u64, usize)>>,
    /// The first and last item the list laid out last frame, overdraw included.
    drawn: Rc<Cell<Option<(usize, usize)>>>,
    saved_revision: u64,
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
        let items: Vec<BlockId> = editor.document().blocks().iter().map(|b| b.id).collect();
        Self {
            editor,
            path,
            focus: cx.focus_handle(),
            composition: None,
            layouts: Rc::default(),
            goal_x: None,
            selecting: false,
            // Overdraw measures a screen's worth beyond the viewport, so
            // scrolling doesn't pop blocks in.
            list: ListState::new(HEADER + items.len() + FOOTER, ListAlignment::Top, px(800.)),
            items,
            reveal_caret: false,
            reveal_frames: 0,
            words: Cell::new(None),
            byline: String::new(),
            wide: true,
            drawn: Rc::default(),
            saved_revision,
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
        match self.editor.apply_at(command, Some(now_millis())) {
            Ok(change) => self.sync_list(&change),
            Err(EditorError::NothingToDo) => {}
            Err(error) => eprintln!("memoire-gpui: {error}"),
        }
        self.reveal_caret = true;
        self.reveal_frames = 0;
        cx.notify();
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

    /// The list item of the top-level block holding `id`.
    fn item_of(&self, id: BlockId) -> Option<usize> {
        self.editor
            .document()
            .blocks()
            .iter()
            .position(|b| b.id == id || b.find(id).is_some())
            .map(|ix| HEADER + ix)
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
            .unwrap_or_default()
    }

    /// Words in the writing, counted once per revision.
    pub fn word_count(&self) -> usize {
        let revision = self.editor.revision();
        if let Some((at, count)) = self.words.get()
            && at == revision
        {
            return count;
        }
        let count = text_blocks(self.editor.document())
            .into_iter()
            .map(|id| text::word_count(&self.engine_text(id)))
            .sum();
        self.words.set(Some((revision, count)));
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
        let head = self.editor.selection().head;
        let composition = self
            .composition
            .as_ref()
            .filter(|_| head.block == id)
            .map(|c| (head.offset, c));
        BlockDisplay::of(self.block(id)?, composition)
    }

    /// The block's engine text: one char per offset.
    fn engine_text(&self, id: BlockId) -> String {
        self.block(id)
            .and_then(|b| BlockDisplay::of(b, None))
            .map(|d| d.text)
            .unwrap_or_default()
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
        let layout = layouts.get(&at.block)?;
        let display = self.display_of(at.block)?;
        let byte = text::char_to_byte(&display.text, display.display_offset(at.offset));
        let origin = layout
            .position_for_index(byte)
            .unwrap_or(layout.bounds().origin);
        Some((origin, layout.line_height()))
    }

    /// The text position nearest a window point. A point between blocks goes
    /// to the nearest one; `towards` breaks the tie for Up and Down, which
    /// must leave the block they started in.
    fn position_at(&self, at: Point<Pixels>, towards: Option<(BlockId, bool)>) -> Option<Position> {
        let layouts = self.layouts.borrow();
        let order = text_blocks(self.editor.document());
        let candidates = order.iter().filter_map(|id| Some((*id, layouts.get(id)?)));
        let (id, layout) = match towards {
            // Moving vertically: the first block in that direction whose
            // lines reach the target height, or failing that the next one.
            Some((from, down)) => {
                let from_index = order.iter().position(|id| *id == from)?;
                let mut ahead: Vec<_> = candidates
                    .filter(|(id, _)| {
                        let i = order.iter().position(|o| o == id).unwrap_or(0);
                        if down { i > from_index } else { i < from_index }
                    })
                    .collect();
                if !down {
                    ahead.reverse();
                }
                let containing = ahead.iter().find(|(_, l)| {
                    let b = l.bounds();
                    at.y >= b.top() && at.y < b.bottom()
                });
                *containing.or(ahead.first())?
            }
            None => candidates.min_by(|(_, a), (_, b)| {
                let distance = |l: &TextLayout| {
                    let b = l.bounds();
                    if at.y < b.top() {
                        b.top() - at.y
                    } else if at.y > b.bottom() {
                        at.y - b.bottom()
                    } else {
                        px(0.)
                    }
                };
                distance(a)
                    .partial_cmp(&distance(b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })?,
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
        let target = point(
            x,
            if down {
                caret.y + line_height * 1.5
            } else {
                caret.y - line_height * 0.5
            },
        );
        // Still inside the caret's own block: another of its wrapped lines.
        let in_block = self.layouts.borrow().get(&head.block).is_some_and(|l| {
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

    fn enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::SplitBlock, cx);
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
        self.vertical(false, false, cx);
    }
    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(true, false, cx);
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
    fn document_end_action(&mut self, _: &DocumentEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        let at = self.document_end();
        self.collapse_to(at, cx);
    }
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        let (start, end) = (self.document_start(), self.document_end());
        self.select(start, end, cx);
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::Undo, cx);
    }
    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::Redo, cx);
    }
    fn bold(&mut self, _: &Bold, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::ToggleMark(MarkSet::BOLD), cx);
    }
    fn italic(&mut self, _: &Italic, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::ToggleMark(MarkSet::ITALIC), cx);
    }
    fn indent(&mut self, _: &Indent, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::IndentListItem, cx);
    }
    fn outdent(&mut self, _: &Outdent, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(EditorCommand::OutdentListItem, cx);
    }

    /// Copies the selection as Markdown, which is what this editor and any
    /// other Markdown one reads back with its formatting.
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Ok(fragment) = self.editor.copy() {
            cx.write_to_clipboard(ClipboardItem::new_string(fragment.to_markdown()));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.selection().is_collapsed() {
            return;
        }
        self.copy(&Copy, window, cx);
        self.apply(EditorCommand::Delete(Direction::Backward), cx);
    }
    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.apply(EditorCommand::InsertMarkdown(text), cx);
        }
    }

    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = &self.path else { return };
        match std::fs::write(path, markdown::to_markdown(self.editor.document())) {
            Ok(()) => {
                self.saved_revision = self.editor.revision();
                cx.notify();
            }
            Err(error) => eprintln!("memoire-gpui: can't save {}: {error}", path.display()),
        }
    }

    // ----- mouse ----------------------------------------------------------

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.commit_composition(cx);
        self.goal_x = None;
        let Some(at) = self.position_at(event.position, None) else {
            return;
        };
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
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if let Some(at) = self.position_at(event.position, None) {
            let anchor = self.editor.selection().anchor;
            if at != self.editor.selection().head {
                self.select(anchor, at, cx);
            }
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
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
    fn render_header(&self, theme: &Theme) -> AnyElement {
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
        let family = if layout.writer_heading_display {
            theme::DISPLAY
        } else if layout.writer_serif {
            theme::SERIF
        } else {
            theme::SANS
        };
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
            // `.writing-area__body`'s margin, then the editor's own top padding.
            .pb(px(layout.writer_gap_title + layout.writer_editor_pt))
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
            .text_size(px(frame.font_size))
            .line_height(px(frame.font_size * frame.leading))
            .text_color(color)
            .child(PLACEHOLDER);
        if paper {
            hint = hint.italic();
        }
        div()
            .relative()
            .child(hint)
            .child(self.render_block(block, frame))
            .into_any_element()
    }

    fn render_block(&self, block: &Block, frame: &Frame) -> AnyElement {
        match &block.kind {
            BlockKind::Paragraph { .. } => self
                .editable(
                    block,
                    frame,
                    frame.font_size,
                    frame.font_size * frame.leading,
                )
                .into_any_element(),
            BlockKind::Heading { level, .. } => {
                let size = match level {
                    1 => 32.,
                    2 => 26.,
                    3 => 22.,
                    _ => 19.,
                };
                div()
                    .pt(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.editable(block, frame, size, size * 1.3))
                    .into_any_element()
            }
            BlockKind::CodeBlock { .. } => div()
                .p(px(12.))
                .rounded(px(8.))
                .bg(rgb(0xefe9e1))
                .child(self.editable(block, frame, 14., 21.))
                .into_any_element(),
            BlockKind::Quote { blocks } => div()
                .pl(px(16.))
                .border_l_2()
                .border_color(rgb(0xc9b8a3))
                .text_color(rgb(0x6b5f55))
                .flex()
                .flex_col()
                .gap(px(10.))
                .children(blocks.iter().map(|b| self.render_block(b, frame)))
                .into_any_element(),
            BlockKind::List {
                ordered,
                start,
                items,
                ..
            } => {
                let first = start.unwrap_or(1);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children(items.iter().enumerate().map(|(index, item)| {
                        let marker = match (item.checked, ordered) {
                            (Some(true), _) => "☑".to_string(),
                            (Some(false), _) => "☐".to_string(),
                            (None, true) => format!("{}.", first + index as u64),
                            (None, false) => "•".to_string(),
                        };
                        div()
                            .flex()
                            .gap(px(10.))
                            .child(div().w(px(22.)).flex_none().child(marker))
                            .child(
                                div().flex_1().flex().flex_col().gap(px(6.)).children(
                                    item.blocks.iter().map(|b| self.render_block(b, frame)),
                                ),
                            )
                    }))
                    .into_any_element()
            }
            BlockKind::ThematicBreak => div()
                .my(px(12.))
                .h(px(1.))
                .bg(rgb(0xd8cdbf))
                .into_any_element(),
            // Tables, images and raw HTML get real views later in the spike.
            other => div()
                .text_color(rgb(0x9a8d80))
                .child(format!("[{}]", other.name()))
                .into_any_element(),
        }
    }

    /// A block of text the caret can go in: the shaped text, with a canvas
    /// under it for the selection and caret. The canvas also hands the block's
    /// layout back for hit-testing, and in the caret's block registers the
    /// platform input handler there, so the IME candidate window follows it.
    fn editable(
        &self,
        block: &Block,
        frame: &Frame,
        font_size: f32,
        line_height: f32,
    ) -> impl IntoElement {
        let display = self.display_of(block.id).expect("a text block");
        let styled =
            StyledText::new(display.text.clone()).with_highlights(display.highlights.clone());
        let layout = styled.layout().clone();

        let selected = frame.selected_in(block.id, self.engine_text(block.id).chars().count());
        let selected_bytes = selected.map(|range| {
            text::char_to_byte(&display.text, display.display_offset(range.start))
                ..text::char_to_byte(&display.text, display.display_offset(range.end))
        });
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
        let focused = frame.focused;
        let reveal = frame.reveal_caret && has_caret;
        let list_state = self.list.clone();
        let colors = frame.colors;

        div()
            .relative()
            .min_h(px(line_height))
            .text_size(px(font_size))
            .line_height(px(line_height))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        layouts.borrow_mut().insert(id, layout.clone());
                        let line_height = layout.line_height();
                        if let Some(range) = selected_bytes {
                            for rect in range_rects(&layout, range, bounds, line_height) {
                                window.paint_quad(fill(rect, colors.selection));
                            }
                        }
                        let Some(byte) = caret_byte else { return };
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                        let origin = layout.position_for_index(byte).unwrap_or(bounds.origin);
                        let caret = Bounds::new(
                            point(origin.x - px(0.75), origin.y),
                            size(px(1.5), line_height),
                        );
                        if focused {
                            window.paint_quad(fill(caret, colors.primary));
                        }
                        if reveal {
                            reveal_in(&list_state, caret, window);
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

/// What every block needs to know about this frame.
struct Frame {
    entity: Entity<EditorView>,
    focused: bool,
    head: Position,
    reveal_caret: bool,
    /// The selection in document order, by index into `order`.
    start: (usize, Position),
    end: (usize, Position),
    order: HashMap<BlockId, usize>,
    colors: &'static theme::Colors,
    /// The writing's text size and line height, as `--writer-prose-leading`.
    font_size: f32,
    leading: f32,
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
        window.set_window_title(&self.title());
        // A caret whose block wasn't on screen last frame can't measure itself
        // into view: bring its block in first, and let the paint fine-tune.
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
        // Layouts are re-registered as this frame paints.
        self.layouts.borrow_mut().clear();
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
        let frame = Rc::new(Frame {
            entity: cx.entity(),
            focused: self.focus.is_focused(window),
            head: selection.head,
            reveal_caret: self.reveal_caret,
            start: (index(start), start),
            end: (index(end), end),
            order,
            colors: theme.colors(),
            font_size: theme.font_size,
            leading: theme.layout().writer_prose_leading,
        });
        let entity = cx.entity();
        let drawn = self.drawn.clone();
        let colors = theme.colors();
        let layout = theme.layout();
        // `.writing-surface`: min(54rem, 100ch + 2 × padding) wide, centred;
        // `ch` is a "0" of the UI font at the root's text-sm.
        let ch = window
            .text_system()
            .ch_width(
                window.text_system().resolve_font(&font(theme::SANS)),
                px(13.),
            )
            .unwrap_or(px(7.));
        let column = (px(54. * theme.rem())).min(ch * 100. + px(2. * layout.writer_padding_x));
        let viewport = window.viewport_size().height;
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
                view.render_header(&theme)
            } else if ix >= footer_ix {
                view.render_footer(&theme, viewport)
            } else {
                let block = &blocks[ix - HEADER];
                if blocks.len() == 1 && view.engine_text(block.id).is_empty() {
                    view.render_placeholder(block, &frame, &theme)
                } else {
                    view.render_block(block, &frame)
                }
            };
            // The column the writing is set in; the list itself spans the
            // paper so the wheel scrolls from anywhere.
            let mut page = div()
                .w(column)
                .max_w_full()
                .px(px(layout.writer_padding_x))
                .bg(colors.writer_surface_bg)
                .child(content);
            if ix > 0 && ix < footer_ix {
                page = page.pb(px(14.));
            }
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
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .cursor(CursorStyle::IBeam)
            .size_full()
            .text_color(colors.reading_foreground)
            .font_family(if layout.writer_serif {
                theme::SERIF
            } else {
                theme::SANS
            })
            .child(blocks)
    }
}

impl Focusable for EditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The blocks a caret can go in, in document order. Tables are skipped until
/// they are drawn as tables.
fn text_blocks(document: &Document) -> Vec<BlockId> {
    fn walk(blocks: &[&Block], out: &mut Vec<BlockId>) {
        for block in blocks {
            if block.kind.holds_text() {
                out.push(block.id);
            }
            if !matches!(block.kind, BlockKind::Table { .. }) {
                walk(&block.children(), out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&document.blocks().iter().collect::<Vec<_>>(), &mut out);
    out
}

/// The byte index nearest a window point, rounding to the closer side of a
/// character the way a click should. `TextLayout::index_for_position` answers
/// "which glyph is this", which puts a click on a glyph's right half before it.
fn closest_index(layout: &TextLayout, at: Point<Pixels>) -> usize {
    let bounds = layout.bounds();
    let line_height = layout.line_height();
    let lines = layout.line_layouts();
    let mut origin = bounds.origin;
    let mut start = 0;
    for (i, line) in lines.iter().enumerate() {
        let height = line.size(line_height).height;
        if at.y < origin.y + height || i + 1 == lines.len() {
            let local = point(
                at.x - origin.x,
                (at.y - origin.y).clamp(px(0.), height - px(1.)),
            );
            return start
                + match line.closest_index_for_position(local, line_height) {
                    Ok(i) | Err(i) => i,
                };
        }
        origin.y += height;
        start += line.len() + 1;
    }
    0
}

/// Rectangles covering a byte range, one per visual line it touches.
fn range_rects(
    layout: &TextLayout,
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
) -> Vec<Bounds<Pixels>> {
    let start = layout
        .position_for_index(range.start)
        .unwrap_or(bounds.origin);
    let end = layout
        .position_for_index(range.end)
        .unwrap_or(point(bounds.right(), bounds.bottom() - line_height));
    // A selection running past this block's end shows a sliver for the break.
    let end_x = |x: Pixels| {
        if x == start.x && range.is_empty() {
            x + px(6.)
        } else {
            x
        }
    };
    if start.y == end.y {
        return vec![Bounds::from_corners(
            start,
            point(end_x(end.x), end.y + line_height),
        )];
    }
    let mut rects = vec![Bounds::from_corners(
        start,
        point(bounds.right(), start.y + line_height),
    )];
    if end.y > start.y + line_height {
        rects.push(Bounds::from_corners(
            point(bounds.left(), start.y + line_height),
            point(bounds.right(), end.y),
        ));
    }
    rects.push(Bounds::from_corners(
        point(bounds.left(), end.y),
        point(end.x, end.y + line_height),
    ));
    rects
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

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
