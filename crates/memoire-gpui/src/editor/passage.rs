//! What the companion reads of the open writing, and the way back from a
//! quote of it to its place on the page.

use super::{BlockId, EditorView, Position, text, text_block_refs};

impl EditorView {
    pub fn selected_text(&self) -> Option<String> {
        if self.selection_word_count() == 0 {
            return None;
        }
        Some(self.editor.copy().ok()?.to_plain_text())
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

    pub fn find_quote(&self, quote: &str, from: Position) -> Option<Position> {
        let line = quote.lines().map(str::trim).find(|line| !line.is_empty())?;
        let mut first = None;
        let mut reached = false;
        for block in text_block_refs(self.editor.document()) {
            let here = block.id == from.block;
            reached |= here;
            let Some(text) = text::engine_text(block) else {
                continue;
            };
            for (byte, _) in text.match_indices(line) {
                let offset = text[..byte].chars().count();
                let found = Position::new(block.id, offset);
                first.get_or_insert(found);
                if reached && (!here || offset >= from.offset) {
                    return Some(found);
                }
            }
        }
        first
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, TestAppContext};

    #[gpui::test]
    fn a_quote_is_found_from_where_it_was_read(cx: &mut TestAppContext) {
        let document = editor_core::parse("a", "Café rain. Then rain.\n\n> The rain fell.\n\nDry.");
        let editor = cx.new(|cx| EditorView::new(document, None, cx));
        editor.read_with(cx, |editor, _| {
            let blocks = editor.paragraphs();
            let start = Position::new(blocks[0], 0);
            let find = |quote: &str, from| editor.find_quote(quote, from);
            assert_eq!(find("rain", start), Some(Position::new(blocks[0], 5)));
            assert_eq!(
                find("rain", Position::new(blocks[0], 6)),
                Some(Position::new(blocks[0], 16))
            );
            assert_eq!(
                find("rain", Position::new(blocks[1], 0)),
                Some(Position::new(blocks[1], 4))
            );
            assert_eq!(
                find("Café", Position::new(blocks[1], 0)),
                Some(start),
                "nothing after it, so the first"
            );
            assert_eq!(
                find("\nDry.\nmore", start),
                Some(Position::new(blocks[2], 0))
            );
            assert_eq!(find("snow", start), None);
        });
    }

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
