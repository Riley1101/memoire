//! The document: the canonical state the editor works on.
//!
//! Markdown is storage, not state. Nothing in here parses or prints Markdown;
//! that lives in the (Phase 3) `markdown` module, which is the only place that
//! knows the syntax.

use crate::ids::{BlockId, DocumentId, IdGenerator};
use crate::node::{Block, BlockKind};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frontmatter {
    pub raw: String,
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frontmatter: Option<Frontmatter>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Document {
    pub id: DocumentId,
    pub metadata: DocumentMetadata,
    blocks: Vec<Block>,
    ids: IdGenerator,
    revision: u64,
    #[serde(skip)]
    found_at: FoundAt,
}

#[derive(Default)]
struct FoundAt(RefCell<HashMap<BlockId, usize>>);

impl Clone for FoundAt {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for FoundAt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FoundAt")
    }
}

impl Document {
    pub fn empty(id: impl Into<DocumentId>) -> Self {
        let mut document = Self {
            id: id.into(),
            metadata: DocumentMetadata::default(),
            blocks: Vec::new(),
            ids: IdGenerator::default(),
            revision: 0,
            found_at: FoundAt::default(),
        };
        let paragraph = document.new_block(BlockKind::paragraph(""));
        document.blocks.push(paragraph);
        document
    }

    pub fn from_kinds(id: impl Into<DocumentId>, kinds: Vec<BlockKind>) -> Self {
        let mut document = Self {
            id: id.into(),
            metadata: DocumentMetadata::default(),
            blocks: Vec::new(),
            ids: IdGenerator::default(),
            revision: 0,
            found_at: FoundAt::default(),
        };
        if let Some(max) = kinds.iter().filter_map(kind_max_id).max() {
            document.ids.reserve_above(max);
        }
        let ids = &mut document.ids;
        let blocks: Vec<Block> = kinds
            .into_iter()
            .map(|kind| document_block(ids, kind))
            .collect();
        document.blocks = blocks;
        if document.blocks.is_empty() {
            let paragraph = document.new_block(BlockKind::paragraph(""));
            document.blocks.push(paragraph);
        }
        document
    }

    pub fn from_blocks(id: impl Into<DocumentId>, blocks: Vec<Block>) -> Self {
        let mut document = Self {
            id: id.into(),
            metadata: DocumentMetadata::default(),
            blocks,
            ids: IdGenerator::default(),
            revision: 0,
            found_at: FoundAt::default(),
        };
        document.reseal_ids();
        if document.blocks.is_empty() {
            let paragraph = document.new_block(BlockKind::paragraph(""));
            document.blocks.push(paragraph);
        }
        document
    }

    pub fn new_block(&mut self, kind: BlockKind) -> Block {
        document_block(&mut self.ids, kind)
    }

    pub fn adopt(&mut self, blocks: Vec<Block>) -> Vec<Block> {
        adopt_blocks(&mut self.ids, blocks)
    }

    pub fn reseal_ids(&mut self) {
        let max = self
            .blocks
            .iter()
            .flat_map(Block::descendants)
            .map(|block| block.id)
            .max();
        if let Some(max) = max {
            self.ids.reserve_above(max);
        }
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub(crate) fn blocks_mut(&mut self) -> &mut Vec<Block> {
        &mut self.blocks
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn bump_revision(&mut self) {
        self.revision += 1;
    }

    pub fn all_blocks(&self) -> Vec<&Block> {
        self.blocks.iter().flat_map(Block::descendants).collect()
    }

    pub fn block(&self, id: BlockId) -> Option<&Block> {
        let hint = self.found_at.0.borrow().get(&id).copied();
        if let Some(found) = hint.and_then(|ix| self.blocks.get(ix)?.find(id)) {
            return Some(found);
        }
        let (ix, found) = self
            .blocks
            .iter()
            .enumerate()
            .find_map(|(ix, block)| Some((ix, block.find(id)?)))?;
        self.found_at.0.borrow_mut().insert(id, ix);
        Some(found)
    }

    pub fn block_mut(&mut self, id: BlockId) -> Option<&mut Block> {
        let found_at = self.found_at.0.get_mut();
        let ix = match found_at.get(&id) {
            Some(&ix) if self.blocks.get(ix).is_some_and(|b| b.find(id).is_some()) => ix,
            _ => {
                let ix = self.blocks.iter().position(|b| b.find(id).is_some())?;
                found_at.insert(id, ix);
                ix
            }
        };
        self.blocks[ix].find_mut(id)
    }

    pub(crate) fn replace_block(&mut self, id: BlockId, with: Block) -> Option<Block> {
        let slot = self.block_mut(id)?;
        Some(std::mem::replace(slot, with))
    }

    pub fn parent_of(&self, id: BlockId) -> Option<BlockId> {
        self.all_blocks()
            .into_iter()
            .find(|block| block.children().any(|child| child.id == id))
            .map(|block| block.id)
    }

    pub fn sibling_position(&self, id: BlockId) -> Option<(Option<BlockId>, BlockId, usize)> {
        if let Some(index) = self.top_index(id) {
            let first = self.blocks.first()?.id;
            return Some((None, first, index));
        }
        let parent = self.parent_of(id)?;
        let list = self.block(parent)?.child_list(id)?;
        let index = list.iter().position(|block| block.id == id)?;
        Some((Some(parent), list.first()?.id, index))
    }

    pub fn ancestors(&self, id: BlockId) -> Vec<BlockId> {
        let mut out = Vec::new();
        let mut at = id;
        while let Some(parent) = self.parent_of(at) {
            out.push(parent);
            at = parent;
        }
        out
    }

    pub fn top_ancestor(&self, id: BlockId) -> Option<BlockId> {
        if self.top_index(id).is_some() {
            return Some(id);
        }
        self.ancestors(id).into_iter().last()
    }

    pub fn order_index(&self, id: BlockId) -> Option<usize> {
        self.all_blocks().iter().position(|block| block.id == id)
    }

    pub fn list_position(&self, id: BlockId) -> Option<(BlockId, usize)> {
        let candidates = std::iter::once(id).chain(self.ancestors(id));
        for candidate in candidates {
            let Some(parent) = self.parent_of(candidate).and_then(|p| self.block(p)) else {
                continue;
            };
            if let BlockKind::List { items, .. } = &parent.kind {
                let item = items.iter().position(|item| {
                    item.blocks
                        .iter()
                        .flat_map(Block::descendants)
                        .any(|block| block.id == candidate)
                })?;
                return Some((parent.id, item));
            }
        }
        None
    }

    pub fn is_plain_item(&self, id: BlockId) -> bool {
        self.list_position(id).is_some_and(|(list, item)| {
            matches!(
                self.block(list).map(|block| &block.kind),
                Some(BlockKind::List { items, .. })
                    if items[item].checked.is_none()
                        && items[item].blocks.first().is_some_and(|first| first.id == id)
            )
        })
    }

    pub fn table_position(&self, id: BlockId) -> Option<(BlockId, usize, usize)> {
        for block in self.all_blocks() {
            let BlockKind::Table { table } = &block.kind else {
                continue;
            };
            for (row_index, row) in table.rows.iter().enumerate() {
                for (column, cell) in row.cells.iter().enumerate() {
                    let holds = cell
                        .blocks
                        .iter()
                        .flat_map(Block::descendants)
                        .any(|inner| inner.id == id);
                    if holds {
                        return Some((block.id, row_index, column));
                    }
                }
            }
        }
        None
    }

    pub fn top_index(&self, id: BlockId) -> Option<usize> {
        self.blocks.iter().position(|block| block.id == id)
    }

    pub fn text_block_ids(&self) -> Vec<BlockId> {
        self.all_blocks()
            .into_iter()
            .filter(|block| block.kind.holds_text())
            .map(|block| block.id)
            .collect()
    }

    pub fn text_block_before(&self, id: BlockId) -> Option<BlockId> {
        let ids = self.text_block_ids();
        let at = ids.iter().position(|candidate| *candidate == id)?;
        at.checked_sub(1).map(|before| ids[before])
    }

    pub fn text_block_after(&self, id: BlockId) -> Option<BlockId> {
        let ids = self.text_block_ids();
        let at = ids.iter().position(|candidate| *candidate == id)?;
        ids.get(at + 1).copied()
    }

    pub fn block_len(&self, id: BlockId) -> usize {
        let Some(block) = self.block(id) else {
            return 0;
        };
        match (block.content(), block.kind.code()) {
            (Some(content), _) => content.len(),
            (None, Some(code)) => code.chars().count(),
            _ => 0,
        }
    }

    pub fn offset_text(&self, id: BlockId) -> Option<String> {
        let block = self.block(id)?;
        match (block.content(), block.kind.code()) {
            (Some(content), _) => Some(content.offset_text()),
            (None, Some(code)) => Some(code.to_string()),
            _ => None,
        }
    }

    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for block in &self.blocks {
            push_block_text(block, &mut out);
        }
        while out.ends_with('\n') {
            out.pop();
        }
        out
    }

    pub fn word_count(&self) -> usize {
        fn count(block: &Block, total: &mut usize) {
            *total += block.own_text().split_whitespace().count();
            for child in block.children() {
                count(child, total);
            }
        }
        let mut total = 0;
        for block in &self.blocks {
            count(block, &mut total);
        }
        total
    }

    pub fn outline(&self) -> Vec<Heading> {
        self.all_blocks()
            .into_iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Heading { level, content } => Some(Heading {
                    id: block.id,
                    level: *level,
                    text: content.plain_text(),
                }),
                _ => None,
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Heading {
    pub id: BlockId,
    pub level: u8,
    pub text: String,
}

fn kind_max_id(kind: &BlockKind) -> Option<BlockId> {
    let nested: Vec<&Block> = match kind {
        BlockKind::Quote { blocks } => blocks.iter().collect(),
        BlockKind::List { items, .. } => items.iter().flat_map(|item| item.blocks.iter()).collect(),
        BlockKind::Table { table } => table
            .rows
            .iter()
            .flat_map(|row| row.cells.iter())
            .flat_map(|cell| cell.blocks.iter())
            .collect(),
        _ => Vec::new(),
    };
    nested
        .into_iter()
        .flat_map(Block::descendants)
        .map(|block| block.id)
        .max()
}

fn document_block(ids: &mut IdGenerator, kind: BlockKind) -> Block {
    Block::new(ids.next_id(), kind)
}

fn adopt_blocks(ids: &mut IdGenerator, blocks: Vec<Block>) -> Vec<Block> {
    let mut out = Vec::with_capacity(blocks.len());
    for mut block in blocks {
        block.id = ids.next_id();
        for list in block.child_lists_mut() {
            let taken = std::mem::take(list);
            *list = adopt_blocks(ids, taken);
        }
        out.push(block);
    }
    out
}

fn push_block_text(block: &Block, out: &mut String) {
    let own = block.own_text();
    if !own.is_empty() {
        out.push_str(&own);
        out.push_str("\n\n");
    }
    for child in block.children() {
        push_block_text(child, out);
    }
}
