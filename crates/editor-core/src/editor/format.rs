//! Marks, links and what kind of block the selection is in: headings, code,
//! quotes and figures.

use super::*;

impl Editor {
    pub(super) fn covered_text_blocks(&self) -> Result<Vec<BlockId>> {
        let (from, to) = self.selection.ordered(&self.document);
        let ids = self.document.text_block_ids();
        let first = ids
            .iter()
            .position(|id| *id == from.block)
            .ok_or(EditorError::NoSuchBlock(from.block))?;
        let last = ids
            .iter()
            .position(|id| *id == to.block)
            .ok_or(EditorError::NoSuchBlock(to.block))?;
        if last < first {
            return Err(EditorError::Unsupported(
                "a selection whose ends are not in document order",
            ));
        }
        Ok(ids[first..=last].to_vec())
    }

    pub(super) fn covered_run(&self) -> Result<(Site, usize)> {
        let (from, to) = self.selection.ordered(&self.document);
        let first = self.site(from.block)?;
        let last = self.site(to.block)?;
        if !first.shares_list_with(&last) {
            return Err(EditorError::Unsupported(
                "a selection whose ends are in different containers",
            ));
        }
        if last.index < first.index {
            return Err(EditorError::Unsupported(
                "a selection whose ends are not in document order",
            ));
        }
        Ok((first, last.index))
    }

    pub(super) fn toggle_mark(&self, mark: MarkSet) -> Result<Transaction> {
        if self.selection.single_block_range().is_none() {
            return self.toggle_mark_across_blocks(mark);
        }
        let (block, start, end, content) = self.inline_target()?;
        if start == end {
            return Err(EditorError::Unsupported(
                "toggling a mark with no selection",
            ));
        }

        let on = !content.has_mark_throughout(start, end, mark);
        let mut middle = content.slice(start, end);
        if on {
            middle.apply_marks(0, middle.len(), mark, MarkSet::NONE);
        } else {
            middle.apply_marks(0, middle.len(), MarkSet::NONE, mark);
        }

        Ok(
            Transaction::new(self.selection, self.selection).with(Operation::ReplaceInline {
                block,
                start,
                end,
                content: middle,
            }),
        )
    }

    pub(super) fn toggle_mark_across_blocks(&self, mark: MarkSet) -> Result<Transaction> {
        let (from, to) = self.selection.ordered(&self.document);
        let ids = self.document.text_block_ids();
        let first = ids
            .iter()
            .position(|id| *id == from.block)
            .ok_or(EditorError::NoSuchBlock(from.block))?;
        let last = ids
            .iter()
            .position(|id| *id == to.block)
            .ok_or(EditorError::NoSuchBlock(to.block))?;
        if last <= first {
            return Err(EditorError::Unsupported(
                "a selection whose ends are not in document order",
            ));
        }

        let mut spans: Vec<(BlockId, usize, usize)> = Vec::new();
        for (offset, id) in ids[first..=last].iter().enumerate() {
            let Some(content) = self.document.block(*id).and_then(Block::content) else {
                continue;
            };
            let start = if offset == 0 { from.offset } else { 0 };
            let end = if first + offset == last {
                to.offset.min(content.len())
            } else {
                content.len()
            };
            if end > start {
                spans.push((*id, start, end));
            }
        }
        if spans.is_empty() {
            return Err(EditorError::NothingToDo);
        }

        let on = !spans.iter().all(|(id, start, end)| {
            self.document
                .block(*id)
                .and_then(Block::content)
                .map(|content| content.has_mark_throughout(*start, *end, mark))
                .unwrap_or(false)
        });

        let mut transaction = Transaction::new(self.selection, self.selection);
        for (block, start, end) in spans {
            let content = self.content_of(block)?;
            let mut middle = content.slice(start, end);
            if on {
                middle.apply_marks(0, middle.len(), mark, MarkSet::NONE);
            } else {
                middle.apply_marks(0, middle.len(), MarkSet::NONE, mark);
            }
            transaction = transaction.with(Operation::ReplaceInline {
                block,
                start,
                end,
                content: middle,
            });
        }
        Ok(transaction)
    }

    pub(super) fn set_link(&self, url: Option<String>) -> Result<Transaction> {
        let (block, start, end, content) = self.inline_target()?;
        if start == end {
            return Err(EditorError::Unsupported("linking an empty selection"));
        }
        let mut middle = content.slice(start, end);
        middle.apply_link(0, middle.len(), url.map(Link::new));

        Ok(
            Transaction::new(self.selection, self.selection).with(Operation::ReplaceInline {
                block,
                start,
                end,
                content: middle,
            }),
        )
    }

    pub(super) fn set_heading_level(&self, level: u8) -> Result<Transaction> {
        if self.selection.single_block_range().is_none() {
            return self.set_heading_level_across_blocks(level);
        }
        let block = self.selection.head.block;
        let existing = self
            .document
            .block(block)
            .ok_or(EditorError::NoSuchBlock(block))?;

        let content = match &existing.kind {
            BlockKind::Paragraph { content } | BlockKind::Heading { content, .. } => {
                content.clone()
            }
            BlockKind::CodeBlock { code, .. } => InlineContent::from_text(code.clone()),
            _ => return Err(EditorError::NotTextual(block)),
        };
        let kind = if level == 0 {
            BlockKind::Paragraph { content }
        } else {
            BlockKind::heading(level, content)
        };

        Ok(
            Transaction::new(self.selection, self.selection).with(Operation::ReplaceBlock {
                block,
                with: Box::new(Block::new(block, kind)),
            }),
        )
    }

    pub(super) fn set_heading_level_across_blocks(&self, level: u8) -> Result<Transaction> {
        let mut transaction = Transaction::new(self.selection, self.selection);
        for id in self.covered_text_blocks()? {
            let Some(content) = self.document.block(id).and_then(Block::content) else {
                continue;
            };
            let kind = if level == 0 {
                BlockKind::Paragraph {
                    content: content.clone(),
                }
            } else {
                BlockKind::heading(level, content.clone())
            };
            transaction = transaction.with(Operation::ReplaceBlock {
                block: id,
                with: Box::new(Block::new(id, kind)),
            });
        }
        if transaction.is_empty() {
            return Err(EditorError::NothingToDo);
        }
        Ok(transaction)
    }

    pub(super) fn set_code_block(&self, language: Option<String>) -> Result<Transaction> {
        let block = self.selection.head.block;
        self.reject_container_in_cell(block, "a code block inside a table cell")?;
        let existing = self
            .document
            .block(block)
            .ok_or(EditorError::NoSuchBlock(block))?;
        let code = match &existing.kind {
            BlockKind::Paragraph { content } | BlockKind::Heading { content, .. } => {
                content.plain_text()
            }
            BlockKind::CodeBlock { code, .. } => code.clone(),
            _ => return Err(EditorError::NotTextual(block)),
        };

        let caret = Position::new(block, 0);
        Ok(
            Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(
                Operation::ReplaceBlock {
                    block,
                    with: Box::new(Block::new(block, BlockKind::CodeBlock { language, code })),
                },
            ),
        )
    }

    pub(super) fn wrap_in_quote(&mut self) -> Result<Transaction> {
        if self.selection.single_block_range().is_none() {
            return self.wrap_run_in_quote();
        }
        let block = self.selection.head.block;
        self.reject_container_in_cell(block, "a quote inside a table cell")?;
        let inner = self
            .document
            .block(block)
            .ok_or(EditorError::NoSuchBlock(block))?
            .clone();
        let quote = self.document.new_block(BlockKind::Quote {
            blocks: vec![inner],
        });

        Ok(
            Transaction::new(self.selection, self.selection).with(Operation::ReplaceBlock {
                block,
                with: Box::new(quote),
            }),
        )
    }

    pub(super) fn wrap_run_in_quote(&mut self) -> Result<Transaction> {
        let (run, last) = self.covered_run()?;
        self.reject_container_in_cell(run.anchor, "a quote inside a table cell")?;
        let inner = self.sibling_run(run, last)?;
        let quote = self.document.new_block(BlockKind::Quote { blocks: inner });
        let wrap = self.splice(run, run.index, last + 1, vec![quote])?;
        Ok(Transaction::new(self.selection, self.selection).with(wrap))
    }

    pub(super) fn sibling_run(&self, site: Site, last: usize) -> Result<Vec<Block>> {
        let list: &[Block] = match site.parent {
            None => self.document.blocks(),
            Some(parent) => self
                .document
                .block(parent)
                .and_then(|block| block.child_list(site.anchor))
                .ok_or(EditorError::NoSuchBlock(parent))?,
        };
        if last >= list.len() {
            return Err(EditorError::OutOfRange {
                start: site.index,
                end: last + 1,
                len: list.len(),
            });
        }
        Ok(list[site.index..=last].to_vec())
    }

    pub(super) fn beside_figure(
        &mut self,
        at: Position,
        content: InlineContent,
        text: String,
    ) -> Result<Transaction> {
        let content = if content.is_empty() {
            let marks = self.pending_marks.unwrap_or(MarkSet::NONE);
            if text.is_empty() {
                InlineContent::empty()
            } else {
                InlineContent::new(vec![Inline::marked(text, marks)])
            }
        } else {
            content
        };
        let length = content.len();
        let site = self.site(at.block)?;
        let index = if at.offset == 0 {
            site.index
        } else {
            site.index + 1
        };
        let paragraph = self.document.new_block(BlockKind::Paragraph { content });
        let caret = Position::new(paragraph.id, length);
        let insert = self.splice(site, index, index, vec![paragraph])?;
        Ok(Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(insert))
    }

    pub(super) fn set_image(
        &self,
        block: BlockId,
        offset: usize,
        image: ImageNode,
    ) -> Result<Transaction> {
        let content = self.content_of(block)?;
        if !matches!(
            content.slice(offset, offset + 1).pieces(),
            [Inline::Image(_)]
        ) {
            return Err(EditorError::Unsupported("no image there"));
        }
        Ok(
            Transaction::new(self.selection, self.selection).with(Operation::ReplaceInline {
                block,
                start: offset,
                end: offset + 1,
                content: InlineContent::new(vec![Inline::Image(image)]),
            }),
        )
    }

    pub(super) fn insert_figure(&mut self, image: ImageNode) -> Result<Transaction> {
        let at = self.selection.head.block;
        let block = self
            .document
            .block(at)
            .ok_or(EditorError::NoSuchBlock(at))?;
        let kind = BlockKind::Paragraph {
            content: InlineContent::new(vec![Inline::Image(image)]),
        };
        if matches!(&block.kind, BlockKind::Paragraph { content } if content.is_empty()) {
            let caret = Position::new(at, 1);
            return Ok(
                Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(
                    Operation::ReplaceBlock {
                        block: at,
                        with: Box::new(Block::new(at, kind)),
                    },
                ),
            );
        }
        let site = self.site(at)?;
        let figure = self.document.new_block(kind);
        let caret = Position::new(figure.id, 1);
        let insert = self.splice(site, site.index + 1, site.index + 1, vec![figure])?;
        Ok(Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(insert))
    }

    pub(super) fn insert_block_after_caret(
        &mut self,
        kind: BlockKind,
        move_caret: bool,
    ) -> Result<Transaction> {
        let block = self.selection.head.block;
        let site = self.site(block)?;
        let inserted = self.document.new_block(kind);
        let id = inserted.id;

        let after = if move_caret {
            SelectionRange::collapsed(Position::new(id, 0))
        } else {
            self.selection
        };
        let insert = self.splice(site, site.index + 1, site.index + 1, vec![inserted])?;
        Ok(Transaction::new(self.selection, after).with(insert))
    }
}
