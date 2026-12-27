//! What the companion reads of the open writing.

use memoire_core::codex::Entity;

use super::{BlockId, EditorView, Position, text, text_block_refs};

impl EditorView {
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
        self.blocks_around_caret(limit)
            .into_iter()
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    fn blocks_around_caret(&self, limit: usize) -> Vec<(BlockId, String)> {
        let caret = self.editor.selection().head.block;
        let mut blocks: Vec<_> = text_block_refs(self.editor.document())
            .into_iter()
            .filter_map(|block| Some((block.id, text::engine_text(block)?)))
            .collect();
        let Some(at) = blocks
            .iter()
            .position(|(id, _)| *id == caret)
            .or_else(|| (!blocks.is_empty()).then_some(0))
        else {
            return Vec::new();
        };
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
        });
    }
}
