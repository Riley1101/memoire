//! The editor: a document, a selection, and a history, with commands as the
//! only door in.
//!
//! Every command turns into a [`Transaction`], which is applied atomically and
//! recorded with its inverse. Nothing here knows about Markdown, files
//! or any UI.
//!
//! [`Editor::relink`] is the exception. A link whose target moved isn't the
//! writer's edit, so it is changed in the history as well as the document:
//! there is nothing to undo, and undoing something else can't bring back an
//! address that no longer works. No text moves, so every offset still holds.

use crate::command::{Direction, EditorCommand, PASTE};
use crate::document::Document;
use crate::error::{EditorError, Result};
use crate::fountain;
use crate::fragment::Fragment;
use crate::history::History;
use crate::ids::{BlockId, IdGenerator};
use crate::inline::{ImageNode, Inline, InlineContent, Link, MarkSet};
use crate::markdown;
use crate::node::{
    Block, BlockKind, ColumnAlignment, ListItem, ScriptElement, TableCell, TableNode, TableRow,
};
use crate::selection::{Position, SelectionRange};
use crate::transaction::{Change, Operation, Transaction};

mod clipboard;
mod format;
mod list;
mod split;
mod table;
mod text;

const DEFAULT_COALESCE_WINDOW_MS: i64 = 700;

const TYPING: &str = "Typing";

pub struct Editor {
    document: Document,
    selection: SelectionRange,
    history: History,
    pending_marks: Option<MarkSet>,
    coalesce_window_ms: i64,
}

impl Editor {
    pub fn new(document: Document) -> Self {
        let selection = SelectionRange::collapsed(start_of_document(&document));
        Self {
            document,
            selection,
            history: History::new(),
            pending_marks: None,
            coalesce_window_ms: DEFAULT_COALESCE_WINDOW_MS,
        }
    }

    pub fn set_coalesce_window_ms(&mut self, window: i64) {
        self.coalesce_window_ms = window;
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn selection(&self) -> SelectionRange {
        self.selection
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn revision(&self) -> u64 {
        self.document.revision()
    }

    pub fn pending_marks(&self) -> Option<MarkSet> {
        self.pending_marks
    }

    pub fn active_marks(&self) -> MarkSet {
        if let Some(pending) = self.pending_marks {
            return pending;
        }
        match self.selection.single_block_range() {
            Some((block, start, end)) => {
                let Some(content) = self.document.block(block).and_then(Block::content) else {
                    return MarkSet::NONE;
                };
                if start == end {
                    return content.marks_at(start);
                }
                [
                    MarkSet::BOLD,
                    MarkSet::ITALIC,
                    MarkSet::CODE,
                    MarkSet::STRIKE,
                ]
                .into_iter()
                .filter(|mark| content.has_mark_throughout(start, end, *mark))
                .fold(MarkSet::NONE, MarkSet::with)
            }
            None => MarkSet::NONE,
        }
    }

    pub fn relink(&mut self, follow: impl Fn(&str) -> Option<String>) -> Change {
        let mut change = Change::default();
        for block in self.document.blocks_mut() {
            if block.relink(&follow) {
                change.blocks.push(block.id);
            }
        }
        self.history.relink(&follow);
        if !change.blocks.is_empty() {
            self.document.bump_revision();
        }
        change
    }

    pub fn apply(&mut self, command: EditorCommand) -> Result<Change> {
        self.apply_at(command, None)
    }

    pub fn apply_at(&mut self, command: EditorCommand, created_at: Option<i64>) -> Result<Change> {
        match command {
            EditorCommand::SetSelection(range) => {
                self.selection =
                    range.clamp_with(&self.document, || start_of_document(&self.document));
                self.pending_marks = None;
                Ok(Change::default())
            }
            EditorCommand::ToggleMark(mark) if self.selection.is_collapsed() => {
                let now = self.active_marks();
                self.pending_marks = Some(if now.contains(mark) {
                    now.without(mark)
                } else {
                    now.with(mark)
                });
                Ok(Change::default())
            }
            EditorCommand::Undo => self.step_history(true),
            EditorCommand::Redo => self.step_history(false),
            EditorCommand::InsertMarkdown(source) => self.insert_markdown(source, created_at),
            other => {
                let label = other.label();
                let transaction = self.build(other)?;
                self.commit(transaction, label, created_at)
            }
        }
    }

    pub fn apply_all(
        &mut self,
        commands: Vec<EditorCommand>,
        created_at: Option<i64>,
    ) -> Result<Change> {
        let mut change = Change::default();
        let mut entry_made = false;
        let mut done: Vec<(Transaction, Transaction)> = Vec::new();
        let mut result = Ok(());
        for command in commands {
            let records_nothing = matches!(command, EditorCommand::SetSelection(_))
                || matches!(command, EditorCommand::ToggleMark(_) if self.selection.is_collapsed());
            let commits_itself = matches!(
                command,
                EditorCommand::Undo | EditorCommand::Redo | EditorCommand::InsertMarkdown(_)
            );
            let applied = if records_nothing {
                self.apply_at(command, created_at)
            } else if commits_itself {
                self.fold_batch(std::mem::take(&mut done));
                entry_made = true;
                self.apply_at(command, created_at)
            } else if !entry_made {
                entry_made = true;
                let label = command.label();
                self.build(command)
                    .and_then(|transaction| self.commit_new(transaction, label, created_at))
            } else {
                self.build(command).and_then(|transaction| {
                    let (inverse, applied) = self.apply_unrecorded(&transaction)?;
                    done.push((inverse, transaction));
                    Ok(applied)
                })
            };
            match applied {
                Ok(applied) => change.merge(applied),
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
        }
        self.fold_batch(done);
        result.map(|()| change)
    }

    fn fold_batch(&mut self, done: Vec<(Transaction, Transaction)>) {
        let (Some(first), Some(last)) = (done.first(), done.last()) else {
            return;
        };
        let mut undo = Transaction::new(last.0.selection_before, first.0.selection_after);
        let mut redo = Transaction::new(first.1.selection_before, last.1.selection_after);
        let (inverses, transactions): (Vec<_>, Vec<_>) = done.into_iter().unzip();
        undo.operations = inverses
            .into_iter()
            .rev()
            .flat_map(|t| t.operations)
            .collect();
        redo.operations = transactions
            .into_iter()
            .flat_map(|t| t.operations)
            .collect();
        if !self.history.fold(undo.clone(), redo.clone()) {
            self.history.record(undo, redo, None, None);
        }
    }

    fn build(&mut self, command: EditorCommand) -> Result<Transaction> {
        match command {
            EditorCommand::InsertText(text) => self.insert_content(InlineContent::empty(), text),
            EditorCommand::InsertImage(image) => self.insert_content(
                InlineContent::new(vec![Inline::Image(image)]),
                String::new(),
            ),
            EditorCommand::Delete(direction) => self.delete(direction),
            EditorCommand::SetBlockText(text) => self.set_block_text(text),
            EditorCommand::SplitBlock => self.split_block(),
            EditorCommand::MergeBlocks => self.merge_blocks(),
            EditorCommand::ToggleMark(mark) => self.toggle_mark(mark),
            EditorCommand::SetHeadingLevel(level) => self.set_heading_level(level),
            EditorCommand::SetParagraph => self.set_heading_level(0),
            EditorCommand::SetScriptElement(element) => self.set_script_element(element),
            EditorCommand::SetCodeBlock { language } => self.set_code_block(language),
            EditorCommand::WrapInQuote => self.wrap_in_quote(),
            EditorCommand::ToggleList { ordered } => self.toggle_list(ordered),
            EditorCommand::ToggleTask => self.toggle_task(),
            EditorCommand::ToggleTaskAt { list, item } => self.toggle_task_at(list, item),
            EditorCommand::IndentListItem => self.indent_list_item(),
            EditorCommand::OutdentListItem => self.outdent_list_item(),
            EditorCommand::InsertTable { rows, columns } => self.insert_table(rows, columns),
            EditorCommand::InsertTableRow { before } => self.insert_table_row(before),
            EditorCommand::InsertTableColumn { before } => self.insert_table_column(before),
            EditorCommand::SetLink { url } => self.set_link(url),
            EditorCommand::InsertFigure(image) => self.insert_figure(image),
            EditorCommand::SetImage {
                block,
                offset,
                image,
            } => self.set_image(block, offset, image),
            EditorCommand::InsertParagraph => {
                self.insert_block_after_caret(BlockKind::paragraph(""), true)
            }
            EditorCommand::InsertThematicBreak => {
                self.insert_block_after_caret(BlockKind::ThematicBreak, false)
            }
            EditorCommand::SetSelection(_)
            | EditorCommand::Undo
            | EditorCommand::Redo
            | EditorCommand::InsertMarkdown(_) => {
                Err(EditorError::Unsupported("handled before build"))
            }
        }
    }

    fn apply_unrecorded(&mut self, transaction: &Transaction) -> Result<(Transaction, Change)> {
        let inverse = transaction.apply(&mut self.document)?;
        self.selection = transaction
            .selection_after
            .clamp_with(&self.document, || start_of_document(&self.document));
        self.pending_marks = None;
        Ok((inverse, transaction.change()))
    }

    fn commit_new(
        &mut self,
        transaction: Transaction,
        label: &str,
        created_at: Option<i64>,
    ) -> Result<Change> {
        let (inverse, change) = self.apply_unrecorded(&transaction)?;
        self.history
            .record(inverse, transaction, Some(label.to_string()), created_at);
        Ok(change)
    }

    fn commit(
        &mut self,
        transaction: Transaction,
        label: &str,
        created_at: Option<i64>,
    ) -> Result<Change> {
        let (inverse, change) = self.apply_unrecorded(&transaction)?;

        let coalescing = label == TYPING;
        if coalescing
            && self.history.coalesce(
                inverse.clone(),
                transaction.clone(),
                Some(label),
                created_at,
                self.coalesce_window_ms,
            )
        {
            return Ok(change);
        }
        self.history
            .record(inverse, transaction, Some(label.to_string()), created_at);
        Ok(change)
    }

    fn commit_folded(&mut self, transaction: Transaction, label: &str) -> Result<Change> {
        let inverse = transaction.apply(&mut self.document)?;
        let change = transaction.change();
        self.selection = transaction
            .selection_after
            .clamp_with(&self.document, || start_of_document(&self.document));
        self.pending_marks = None;
        if !self.history.fold(inverse.clone(), transaction.clone()) {
            self.history
                .record(inverse, transaction, Some(label.to_string()), None);
        }
        Ok(change)
    }

    fn step_history(&mut self, undo: bool) -> Result<Change> {
        let transaction = if undo {
            self.history.undo()
        } else {
            self.history.redo()
        };
        let transaction = transaction.ok_or(EditorError::NothingToDo)?;
        transaction.apply(&mut self.document)?;
        self.pending_marks = None;
        self.selection = transaction
            .selection_after
            .clamp_with(&self.document, || start_of_document(&self.document));
        Ok(transaction.change())
    }

    fn site(&self, block: BlockId) -> Result<Site> {
        let (parent, list, index) = self
            .document
            .sibling_position(block)
            .ok_or(EditorError::NoSuchBlock(block))?;
        Ok(Site {
            parent,
            list,
            anchor: block,
            index,
        })
    }

    fn splice(
        &self,
        site: Site,
        start: usize,
        end: usize,
        blocks: Vec<Block>,
    ) -> Result<Operation> {
        let Some(parent) = site.parent else {
            return Ok(Operation::ReplaceBlocks { start, end, blocks });
        };
        let mut container = self
            .document
            .block(parent)
            .ok_or(EditorError::NoSuchBlock(parent))?
            .clone();
        let list = container
            .child_list_mut(site.anchor)
            .ok_or(EditorError::NoSuchBlock(site.anchor))?;
        if start > end || end > list.len() {
            return Err(EditorError::OutOfRange {
                start,
                end,
                len: list.len(),
            });
        }
        list.splice(start..end, blocks);
        Ok(Operation::ReplaceBlock {
            block: parent,
            with: Box::new(container),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Site {
    parent: Option<BlockId>,
    list: BlockId,
    anchor: BlockId,
    index: usize,
}

impl Site {
    fn shares_list_with(&self, other: &Site) -> bool {
        self.parent == other.parent && self.list == other.list
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Before,
    Inside,
    After,
}

fn restore_edge_spaces(content: InlineContent, source: &str) -> InlineContent {
    let space = |c: char| c == ' ' || c == '\t';
    if source.contains('\n') {
        return content;
    }
    let leading: String = source.chars().take_while(|c| space(*c)).collect();
    let trailing: String = source
        .chars()
        .rev()
        .take_while(|c| space(*c))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let text = content.plain_text();
    let kept_front = text.chars().take_while(|c| space(*c)).count();
    let kept_back = text.chars().rev().take_while(|c| space(*c)).count();
    let leading: String = leading.chars().skip(kept_front).collect();
    let trailing: String = trailing.chars().skip(kept_back).collect();
    if leading.is_empty() && trailing.is_empty() {
        return content;
    }
    let mut pieces = Vec::with_capacity(content.pieces().len() + 2);
    if !leading.is_empty() {
        pieces.push(Inline::text(leading));
    }
    pieces.extend(content.pieces().iter().cloned());
    if !trailing.is_empty() {
        pieces.push(Inline::text(trailing));
    }
    InlineContent::new(pieces)
}

fn remove_descendant(block: &mut Block, id: BlockId) -> bool {
    for list in block.child_lists_mut() {
        if let Some(at) = list.iter().position(|child| child.id == id) {
            list.remove(at);
            return true;
        }
        for child in list.iter_mut() {
            if remove_descendant(child, id) {
                return true;
            }
        }
    }
    false
}

fn join_content(first: &InlineContent, second: &InlineContent) -> InlineContent {
    let mut pieces = first.pieces().to_vec();
    pieces.extend(second.pieces().iter().cloned());
    InlineContent::new(pieces)
}

fn end_of_last_text_block(blocks: &[Block]) -> Option<Position> {
    blocks
        .iter()
        .flat_map(Block::descendants)
        .rfind(|block| block.kind.holds_text())
        .map(|block| {
            let len = match (block.content(), block.kind.code()) {
                (Some(content), _) => content.len(),
                (None, Some(code)) => code.chars().count(),
                _ => 0,
            };
            Position::new(block.id, len)
        })
}

fn keep_covered(list: Vec<Block>, from: BlockId, to: BlockId, phase: &mut Phase) -> Vec<Block> {
    let mut out = Vec::new();
    for block in list {
        match phase {
            Phase::Before => {
                if block.id == from {
                    *phase = Phase::Inside;
                    out.push(block);
                } else if block.find(from).is_some() {
                    let kept = keep_children(block, from, to, phase);
                    if kept.children().next().is_some() {
                        out.push(kept);
                    }
                }
            }
            Phase::Inside => {
                if block.id == to {
                    *phase = Phase::After;
                    out.push(block);
                } else if block.find(to).is_some() {
                    let kept = keep_children(block, from, to, phase);
                    if kept.children().next().is_some() {
                        out.push(kept);
                    }
                } else {
                    out.push(block);
                }
            }
            Phase::After => {}
        }
    }
    out
}

fn keep_children(mut block: Block, from: BlockId, to: BlockId, phase: &mut Phase) -> Block {
    match &mut block.kind {
        BlockKind::Quote { blocks } => {
            let taken = std::mem::take(blocks);
            *blocks = keep_covered(taken, from, to, phase);
        }
        BlockKind::List { items, .. } => {
            let mut kept = Vec::new();
            for mut item in std::mem::take(items) {
                let taken = std::mem::take(&mut item.blocks);
                item.blocks = keep_covered(taken, from, to, phase);
                if !item.blocks.is_empty() {
                    kept.push(item);
                }
            }
            *items = kept;
        }
        _ => {}
    }
    block
}

fn trim_start(blocks: &mut [Block], id: BlockId, offset: usize) {
    trim(blocks, id, |len| (offset.min(len), len));
}

fn trim_end(blocks: &mut [Block], id: BlockId, offset: usize) {
    trim(blocks, id, |len| (0, offset.min(len)));
}

fn trim(blocks: &mut [Block], id: BlockId, bounds: impl Fn(usize) -> (usize, usize)) {
    let Some(block) = blocks.iter_mut().find_map(|block| block.find_mut(id)) else {
        return;
    };
    if let Some(content) = block.content_mut() {
        let (start, end) = bounds(content.len());
        *content = content.slice(start, end);
        return;
    }
    if let BlockKind::CodeBlock { code, .. } = &mut block.kind {
        let characters: Vec<char> = code.chars().collect();
        let (start, end) = bounds(characters.len());
        *code = characters[start..end].iter().collect();
    }
}

fn prune_covered(
    list: Vec<Block>,
    from: BlockId,
    to: BlockId,
    keep_end: bool,
    phase: &mut Phase,
) -> Vec<Block> {
    let mut out = Vec::new();
    for block in list {
        match phase {
            Phase::Before => {
                if block.id == from {
                    *phase = Phase::Inside;
                    out.push(block);
                } else if block.find(from).is_some() {
                    out.push(prune_children(block, from, to, keep_end, phase));
                } else {
                    out.push(block);
                }
            }
            Phase::Inside => {
                if block.id == to {
                    *phase = Phase::After;
                    if keep_end {
                        out.push(block);
                    }
                } else if block.find(to).is_some() {
                    let pruned = prune_children(block, from, to, keep_end, phase);
                    if pruned.children().next().is_some() {
                        out.push(pruned);
                    }
                }
            }
            Phase::After => out.push(block),
        }
    }
    out
}

fn prune_children(
    mut block: Block,
    from: BlockId,
    to: BlockId,
    keep_end: bool,
    phase: &mut Phase,
) -> Block {
    match &mut block.kind {
        BlockKind::Quote { blocks } => {
            let taken = std::mem::take(blocks);
            *blocks = prune_covered(taken, from, to, keep_end, phase);
        }
        BlockKind::List { items, .. } => {
            let mut kept = Vec::new();
            for mut item in std::mem::take(items) {
                let taken = std::mem::take(&mut item.blocks);
                item.blocks = prune_covered(taken, from, to, keep_end, phase);
                if !item.blocks.is_empty() {
                    kept.push(item);
                }
            }
            *items = kept;
        }
        _ => {}
    }
    block
}

fn splice_in_tree(list: &mut Vec<Block>, target: BlockId, blocks: Vec<Block>) -> bool {
    if let Some(index) = list.iter().position(|block| block.id == target) {
        list.splice(index..index + 1, blocks);
        return true;
    }
    for block in list.iter_mut() {
        let lists: Vec<&mut Vec<Block>> = match &mut block.kind {
            BlockKind::Quote { blocks } => vec![blocks],
            BlockKind::List { items, .. } => {
                items.iter_mut().map(|item| &mut item.blocks).collect()
            }
            BlockKind::Table { table } => table
                .rows
                .iter_mut()
                .flat_map(|row| row.cells.iter_mut())
                .map(|cell| &mut cell.blocks)
                .collect(),
            _ => Vec::new(),
        };
        for nested in lists {
            if splice_in_tree(nested, target, blocks.clone()) {
                return true;
            }
        }
    }
    false
}

fn start_of_document(document: &Document) -> Position {
    let block = document
        .text_block_ids()
        .first()
        .copied()
        .or_else(|| document.blocks().first().map(|block| block.id))
        .unwrap_or(BlockId(0));
    Position::new(block, 0)
}

fn uppercase_text(text: &str) -> String {
    text.chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(u), None) => u,
                _ => c,
            }
        })
        .collect()
}

fn uppercase(content: &InlineContent) -> InlineContent {
    InlineContent::new(
        content
            .pieces()
            .iter()
            .map(|piece| match piece {
                Inline::Text { text, marks, link } => Inline::Text {
                    text: uppercase_text(text),
                    marks: *marks,
                    link: link.clone(),
                },
                other => other.clone(),
            })
            .collect(),
    )
}
