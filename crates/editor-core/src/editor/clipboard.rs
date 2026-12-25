//! Copying the selection out as a fragment, and putting Markdown in at the caret.

use super::*;

impl Editor {
    pub fn copy(&self) -> Result<Fragment> {
        if self.selection.is_collapsed() {
            return Err(EditorError::NothingToDo);
        }

        if let Some((id, start, end)) = self.selection.single_block_range() {
            let block = self
                .document
                .block(id)
                .ok_or(EditorError::NoSuchBlock(id))?;

            if let Some(code) = block.kind.code() {
                let characters: Vec<char> = code.chars().collect();
                let (start, end) = (start.min(characters.len()), end.min(characters.len()));
                if start == 0 && end == characters.len() {
                    return Ok(Fragment::Blocks {
                        blocks: vec![block.clone()],
                    });
                }
                return Ok(Fragment::Text {
                    text: characters[start..end].iter().collect(),
                });
            }

            let content = block.content().ok_or(EditorError::NotTextual(id))?;
            if start == 0 && end >= content.len() {
                return Ok(Fragment::Blocks {
                    blocks: vec![block.clone()],
                });
            }
            return Ok(Fragment::Inline {
                content: content.slice(start, end),
            });
        }

        let (from, to) = self.selection.ordered(&self.document);
        self.guard_span(from.block, to.block)?;
        let first_top = self
            .document
            .top_ancestor(from.block)
            .and_then(|id| self.document.top_index(id))
            .ok_or(EditorError::NoSuchBlock(from.block))?;
        let last_top = self
            .document
            .top_ancestor(to.block)
            .and_then(|id| self.document.top_index(id))
            .ok_or(EditorError::NoSuchBlock(to.block))?;

        let run = self.document.blocks()[first_top..=last_top].to_vec();
        let mut phase = Phase::Before;
        let mut blocks = keep_covered(run, from.block, to.block, &mut phase);
        trim_start(&mut blocks, from.block, from.offset);
        trim_end(&mut blocks, to.block, to.offset);
        Ok(Fragment::Blocks { blocks })
    }

    pub(super) fn insert_markdown(
        &mut self,
        source: String,
        created_at: Option<i64>,
    ) -> Result<Change> {
        if source.is_empty() {
            return Err(EditorError::NothingToDo);
        }

        if self.caret_holds_code() && self.selection.single_block_range().is_some() {
            let transaction = self.insert_code(source)?;
            return self.commit(transaction, PASTE, created_at);
        }

        let mut ids = IdGenerator::default();
        let parsed = if fountain::is_screenplay(&self.document) {
            fountain::parse_blocks(&source, &mut ids)
        } else {
            markdown::parse_blocks(&source, &mut ids)
        };
        let blocks = self.document.adopt(parsed);

        if blocks.is_empty() {
            let transaction = self.insert_content(InlineContent::empty(), source)?;
            return self.commit(transaction, PASTE, created_at);
        }

        if let [block] = blocks.as_slice() {
            if let Some(image) = block.figure().filter(|_| self.selection.is_collapsed()) {
                let transaction = self.insert_figure(image.clone())?;
                return self.commit(transaction, PASTE, created_at);
            }
            if let BlockKind::Paragraph { content }
            | BlockKind::Script {
                element: ScriptElement::Action,
                content,
            } = &block.kind
            {
                let content = restore_edge_spaces(content.clone(), &source);
                let transaction = self.insert_content(content, String::new())?;
                return self.commit(transaction, PASTE, created_at);
            }
        }

        let mut change = Change::default();
        let deleted = if self.selection.is_collapsed() {
            false
        } else {
            let transaction = self.delete(Direction::Backward)?;
            change.merge(self.commit(transaction, PASTE, created_at)?);
            true
        };

        let transaction = self.splice_at_caret(blocks)?;
        change.merge(if deleted {
            self.commit_folded(transaction, PASTE)?
        } else {
            self.commit(transaction, PASTE, created_at)?
        });
        Ok(change)
    }

    pub(super) fn splice_at_caret(&mut self, mut blocks: Vec<Block>) -> Result<Transaction> {
        let caret_block = self.selection.head.block;
        let site = self.site(caret_block)?;
        let offset = self.selection.head.offset;
        let existing = self
            .document
            .block(caret_block)
            .ok_or(EditorError::NoSuchBlock(caret_block))?;

        let Some(content) = existing.content() else {
            let caret = end_of_last_text_block(&blocks).ok_or(EditorError::Unsupported(
                "pasting blocks with no text in them",
            ))?;
            let insert = self.splice(site, site.index + 1, site.index + 1, blocks)?;
            return Ok(
                Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(insert),
            );
        };

        let existing_kind = existing.kind.clone();
        let head = content.slice(0, offset);
        let tail = content.slice(offset, content.len());

        let mut lead = head;
        let keeps_own_kind = lead.is_empty()
            && matches!(
                blocks.first().map(|b| &b.kind),
                Some(BlockKind::Script { .. })
            );
        if !keeps_own_kind
            && matches!(
                blocks.first().map(|b| &b.kind),
                Some(BlockKind::Paragraph { .. } | BlockKind::Script { .. })
            )
            && blocks.first().and_then(Block::figure).is_none()
        {
            let first = blocks.remove(0);
            if let Some(content) = first.content() {
                lead = join_content(&lead, content);
            }
        }
        let lead_length = lead.len();
        let first =
            (lead_length > 0).then(|| Block::new(caret_block, existing_kind.with_content(lead)));

        let caret = end_of_last_text_block(&blocks)
            .or_else(|| {
                first
                    .as_ref()
                    .map(|block| Position::new(block.id, lead_length))
            })
            .unwrap_or(self.selection.head);

        if !tail.is_empty() {
            let figure = blocks.last().and_then(Block::figure).is_some();
            match blocks.last_mut().map(|block| &mut block.kind) {
                Some(BlockKind::Paragraph { content } | BlockKind::Script { content, .. })
                    if !figure =>
                {
                    *content = join_content(content, &tail);
                }
                _ => {
                    let block = self
                        .document
                        .new_block(BlockKind::Paragraph { content: tail });
                    blocks.push(block);
                }
            }
        }

        let mut list = Vec::with_capacity(blocks.len() + 1);
        list.extend(first);
        list.extend(blocks);
        let splice = self.splice(site, site.index, site.index + 1, list)?;
        Ok(Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(splice))
    }
}
