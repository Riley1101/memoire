//! What the companion reads of the open writing.
//!
//! A [`Passage`] is a place to come back to: a full read goes over the same part
//! again after the writer has worked on it and the cursor is elsewhere. It counts
//! paragraphs, as their ids don't outlast the open writing, so it can be off by
//! the few added or taken out above it.

use memoire_core::codex::Entity;
use serde::{Deserialize, Serialize};

use super::{BlockId, EditorView, Position, text, text_block_refs};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passage {
    paragraph: usize,
    limit: usize,
}

const AROUND_SELECTION: usize = 1_000;

impl EditorView {
    pub fn passage(&self, limit: usize) -> Passage {
        let selection = self.editor.selection();
        let (start, end) = selection.ordered(self.editor.document());
        let blocks = self.text_blocks();
        let at = |block: BlockId| blocks.iter().position(|(id, _)| *id == block);
        let first = at(start.block).unwrap_or(0);
        let last = at(end.block).unwrap_or(first);
        if self.selection_word_count() == 0 {
            let paragraph = at(selection.head.block).unwrap_or(0);
            return Passage { paragraph, limit };
        }
        Passage {
            paragraph: usize::midpoint(first, last),
            limit: limit.min(self.selection_bytes() + AROUND_SELECTION),
        }
    }

    pub fn text_of(&self, passage: Passage) -> String {
        joined(self.blocks_around(passage.paragraph, passage.limit))
    }

    pub fn start_of(&self, passage: Passage) -> Position {
        let blocks = self.blocks_around(passage.paragraph, passage.limit);
        let first = blocks.first().map(|(id, _)| Position::new(*id, 0));
        first.unwrap_or_else(|| self.selection_start())
    }

    pub fn selected_text(&self) -> Option<String> {
        if self.selection_word_count() == 0 {
            return None;
        }
        Some(self.editor.copy().ok()?.to_plain_text())
    }

    pub fn selection_bytes(&self) -> usize {
        self.selection_size().bytes
    }

    pub fn pinned_entries(&self) -> Vec<Entity> {
        let entries = self.codex.iter().flat_map(|codex| &codex.entities);
        entries.filter(|entry| entry.pinned).cloned().collect()
    }

    pub fn selection_start(&self) -> Position {
        self.editor.selection().ordered(self.editor.document()).0
    }

    pub fn passage_start(&self, limit: usize) -> Position {
        if self.selection_word_count() > 0 {
            return self.selection_start();
        }
        let first = self.blocks_around_caret(limit).first().map(|(id, _)| *id);
        first.map_or(self.selection_start(), |block| Position::new(block, 0))
    }

    pub fn text_around_caret(&self, limit: usize) -> String {
        joined(self.blocks_around_caret(limit))
    }

    fn text_blocks(&self) -> Vec<(BlockId, String)> {
        text_block_refs(self.editor.document())
            .into_iter()
            .filter_map(|block| Some((block.id, text::engine_text(block)?)))
            .collect()
    }

    fn blocks_around_caret(&self, limit: usize) -> Vec<(BlockId, String)> {
        let caret = self.editor.selection().head.block;
        let blocks = self.text_blocks();
        let at = blocks.iter().position(|(id, _)| *id == caret);
        self.blocks_around(at.unwrap_or(0), limit)
    }

    fn blocks_around(&self, at: usize, limit: usize) -> Vec<(BlockId, String)> {
        let mut blocks = self.text_blocks();
        let Some(last) = blocks.len().checked_sub(1) else {
            return Vec::new();
        };
        let at = at.min(last);
        let size = |i: usize| blocks[i].1.len() + 2;
        let (mut start, mut end, mut used) = (at, at + 1, size(at));
        loop {
            let before = start > 0 && used + size(start - 1) <= limit;
            if before {
                start -= 1;
                used += size(start);
            }
            let after = end < blocks.len() && used + size(end) <= limit;
            if after {
                used += size(end);
                end += 1;
            }
            if !before && !after {
                break;
            }
        }
        blocks.drain(start..end).collect()
    }
}

fn joined(blocks: Vec<(BlockId, String)>) -> String {
    let texts: Vec<String> = blocks.into_iter().map(|(_, text)| text).collect();
    texts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, TestAppContext};

    #[gpui::test]
    fn the_text_around_the_caret_keeps_whole_paragraphs(cx: &mut TestAppContext) {
        let document = editor_core::parse("a", "One.\n\nTwo.\n\nThree.\n\nFour.");
        let editor = cx.new(|cx| EditorView::new(document, None, cx));
        editor.read_with(cx, |editor, _| {
            assert_eq!(
                editor.text_around_caret(1_000),
                "One.\n\nTwo.\n\nThree.\n\nFour."
            );
            assert_eq!(editor.text_around_caret(13), "One.\n\nTwo.");
            assert_eq!(editor.text_around_caret(1), "One.");
            let first = Position::new(editor.paragraphs()[0], 0);
            assert_eq!(editor.passage_start(1_000), first);
            let here = editor.passage(13);
            assert_eq!(editor.text_of(here), "One.\n\nTwo.");
            assert_eq!(editor.start_of(here), first);
            let gone = Passage {
                paragraph: 90,
                limit: 1,
            };
            assert_eq!(editor.text_of(gone), "Four.", "as near as there is");
        });
    }
}
