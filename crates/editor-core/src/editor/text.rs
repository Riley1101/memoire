//! Typing and deleting: putting text in at the selection and taking it out.

use super::*;

impl Editor {
    pub(super) fn inline_target(&self) -> Result<(BlockId, usize, usize, &InlineContent)> {
        let (block, start, end) = self
            .selection
            .single_block_range()
            .ok_or(EditorError::MultiBlockSelection)?;
        let content = self
            .document
            .block(block)
            .ok_or(EditorError::NoSuchBlock(block))?
            .content()
            .ok_or(EditorError::NotTextual(block))?;
        Ok((block, start, end, content))
    }

    pub(super) fn inline_target_owned(&self) -> Result<(BlockId, usize, usize, InlineContent)> {
        let (block, start, end, content) = self.inline_target()?;
        Ok((block, start, end, content.clone()))
    }

    pub(super) fn cased_for(&self, block: BlockId, text: String) -> String {
        let upper = self
            .document
            .block(block)
            .and_then(|b| b.kind.script_element())
            .is_some_and(ScriptElement::is_upper);
        if upper { uppercase_text(&text) } else { text }
    }

    pub(super) fn caret_holds_code(&self) -> bool {
        self.document
            .block(self.selection.head.block)
            .map(|block| block.kind.code().is_some())
            .unwrap_or(false)
    }

    pub(super) fn code_target(&self) -> Result<(BlockId, usize, usize)> {
        let (block, start, end) = self
            .selection
            .single_block_range()
            .ok_or(EditorError::MultiBlockSelection)?;
        let len = self.document.block_len(block);
        Ok((block, start.min(len), end.min(len)))
    }

    pub(super) fn content_of(&self, block: BlockId) -> Result<&InlineContent> {
        self.document
            .block(block)
            .ok_or(EditorError::NoSuchBlock(block))?
            .content()
            .ok_or(EditorError::NotTextual(block))
    }

    pub(super) fn replace_selection_ops(
        &self,
        content: InlineContent,
    ) -> Result<(Vec<Operation>, Position)> {
        if let Some((block, start, end)) = self.selection.single_block_range() {
            self.content_of(block)?;
            let caret = Position::new(block, start + content.len());
            return Ok((
                vec![Operation::ReplaceInline {
                    block,
                    start,
                    end,
                    content,
                }],
                caret,
            ));
        }

        let (from, to) = self.selection.ordered(&self.document);
        self.join_ops(from, to, content)
    }

    pub(super) fn join_ops(
        &self,
        from: Position,
        to: Position,
        content: InlineContent,
    ) -> Result<(Vec<Operation>, Position)> {
        self.guard_join(from.block, to.block)?;

        let end_holds_code = self
            .document
            .block(to.block)
            .map(|block| block.kind.code().is_some())
            .unwrap_or(false);
        let end_code_tail = end_holds_code && to.offset < self.document.block_len(to.block);

        let tail = if end_holds_code {
            InlineContent::default()
        } else {
            self.document
                .block(to.block)
                .and_then(Block::content)
                .map(|content| content.slice(to.offset, content.len()))
                .unwrap_or_default()
        };
        let caret = Position::new(from.block, from.offset + content.len());
        let mut joined: Vec<Inline> = content.pieces().to_vec();
        joined.extend(tail.pieces().iter().cloned());

        let mut operations =
            vec![self.prune_selection_op(from.block, to.block, end_code_tail, None)?];
        operations.push(Operation::ReplaceInline {
            block: from.block,
            start: from.offset,
            end: self.document.block_len(from.block),
            content: InlineContent::new(joined),
        });
        if end_code_tail {
            operations.push(Operation::ReplaceCode {
                block: to.block,
                start: 0,
                end: to.offset,
                text: String::new(),
            });
        }
        Ok((operations, caret))
    }

    pub(super) fn guard_span(&self, from: BlockId, to: BlockId) -> Result<()> {
        let first_order = self
            .document
            .order_index(from)
            .ok_or(EditorError::NoSuchBlock(from))?;
        let last_order = self
            .document
            .order_index(to)
            .ok_or(EditorError::NoSuchBlock(to))?;
        if last_order <= first_order {
            return Err(EditorError::Unsupported(
                "a selection whose ends are not in document order",
            ));
        }
        if self.document.table_position(from) != self.document.table_position(to) {
            return Err(EditorError::Unsupported(
                "a selection crossing the edge of a table",
            ));
        }
        Ok(())
    }

    pub(super) fn guard_join(&self, from: BlockId, to: BlockId) -> Result<()> {
        self.guard_span(from, to)?;
        self.content_of(from)?;
        Ok(())
    }

    pub(super) fn prune_selection_op(
        &self,
        from: BlockId,
        to: BlockId,
        keep_end: bool,
        replace_from: Option<Vec<Block>>,
    ) -> Result<Operation> {
        let first = self.site(from)?;
        let last = self.site(to)?;
        if replace_from.is_none() && first.shares_list_with(&last) && !keep_end {
            return self.splice(first, first.index + 1, last.index + 1, Vec::new());
        }

        let first_top = self
            .document
            .top_ancestor(from)
            .and_then(|id| self.document.top_index(id))
            .ok_or(EditorError::NoSuchBlock(from))?;
        let last_top = self
            .document
            .top_ancestor(to)
            .and_then(|id| self.document.top_index(id))
            .ok_or(EditorError::NoSuchBlock(to))?;

        let mut phase = Phase::Before;
        let run = self.document.blocks()[first_top..=last_top].to_vec();
        let mut pruned = prune_covered(run, from, to, keep_end, &mut phase);
        if let Some(blocks) = replace_from
            && !splice_in_tree(&mut pruned, from, blocks)
        {
            return Err(EditorError::NoSuchBlock(from));
        }

        if first_top == last_top {
            let block = pruned
                .into_iter()
                .next()
                .ok_or(EditorError::NoSuchBlock(from))?;
            return Ok(Operation::ReplaceBlock {
                block: self.document.blocks()[first_top].id,
                with: Box::new(block),
            });
        }
        Ok(Operation::ReplaceBlocks {
            start: first_top,
            end: last_top + 1,
            blocks: pruned,
        })
    }

    pub(super) fn insert_code(&self, text: String) -> Result<Transaction> {
        let (block, start, end) = self.code_target()?;
        let caret = Position::new(block, start + text.chars().count());
        Ok(
            Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(
                Operation::ReplaceCode {
                    block,
                    start,
                    end,
                    text,
                },
            ),
        )
    }

    pub(super) fn insert_content(
        &mut self,
        content: InlineContent,
        text: String,
    ) -> Result<Transaction> {
        let at = self.selection.head;
        if self.selection.is_collapsed()
            && self
                .document
                .block(at.block)
                .and_then(Block::figure)
                .is_some()
        {
            return self.beside_figure(at, content, text);
        }
        if self.caret_holds_code()
            && content.is_empty()
            && self.selection.single_block_range().is_some()
        {
            return self.insert_code(text);
        }
        let content = if content.is_empty() {
            if text.is_empty() {
                return Err(EditorError::Unsupported("inserting nothing"));
            }
            let (start, _) = self.selection.ordered(&self.document);
            let existing = self.content_of(start.block)?;
            let text = self.cased_for(start.block, text);
            InlineContent::new(vec![Inline::Text {
                text,
                marks: self
                    .pending_marks
                    .unwrap_or_else(|| existing.marks_at(start.offset)),
                link: existing.link_spanning(start.offset).cloned(),
            }])
        } else {
            content
        };

        let (operations, caret) = self.replace_selection_ops(content)?;
        let mut transaction = Transaction::new(self.selection, SelectionRange::collapsed(caret));
        transaction.operations = operations;
        Ok(transaction)
    }

    pub(super) fn delete(&self, direction: Direction) -> Result<Transaction> {
        if self.caret_holds_code() && self.selection.single_block_range().is_some() {
            let (block, start, end) = self.code_target()?;
            let (start, end) = match (start == end, direction) {
                (false, _) => (start, end),
                (true, Direction::Backward) if start > 0 => (start - 1, start),
                (true, Direction::Forward) if end < self.document.block_len(block) => {
                    (start, end + 1)
                }
                (true, _) => return Err(EditorError::NothingToDo),
            };
            let caret = Position::new(block, start);
            return Ok(
                Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(
                    Operation::ReplaceCode {
                        block,
                        start,
                        end,
                        text: String::new(),
                    },
                ),
            );
        }

        if !self.selection.is_collapsed() {
            let (operations, caret) = self.replace_selection_ops(InlineContent::empty())?;
            let mut transaction =
                Transaction::new(self.selection, SelectionRange::collapsed(caret));
            transaction.operations = operations;
            return Ok(transaction);
        }

        let (block, start, _, content) = self.inline_target()?;
        match direction {
            Direction::Backward if start > 0 => {
                let caret = Position::new(block, start - 1);
                Ok(
                    Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(
                        Operation::ReplaceInline {
                            block,
                            start: start - 1,
                            end: start,
                            content: InlineContent::empty(),
                        },
                    ),
                )
            }
            Direction::Forward if start < content.len() => Ok(Transaction::new(
                self.selection,
                SelectionRange::collapsed(Position::new(block, start)),
            )
            .with(Operation::ReplaceInline {
                block,
                start,
                end: start + 1,
                content: InlineContent::empty(),
            })),
            Direction::Backward => self.merge(block),
            Direction::Forward => {
                let next = self
                    .document
                    .text_block_after(block)
                    .ok_or(EditorError::NothingToDo)?;
                self.merge(next)
            }
        }
    }

    pub(super) fn set_block_text(&self, text: String) -> Result<Transaction> {
        let block = self.selection.head.block;
        let before_text = self
            .document
            .offset_text(block)
            .ok_or(EditorError::NotTextual(block))?;

        let before: Vec<char> = before_text.chars().collect();
        let after: Vec<char> = text.chars().collect();

        let start = before
            .iter()
            .zip(&after)
            .take_while(|(a, b)| a == b)
            .count();
        let tail = before
            .iter()
            .rev()
            .zip(after.iter().rev())
            .take(before.len().min(after.len()) - start)
            .take_while(|(a, b)| a == b)
            .count();
        let end = before.len() - tail;
        let inserted: String = after[start..after.len() - tail].iter().collect();
        let inserted = self.cased_for(block, inserted);

        if start == end && inserted.is_empty() {
            return Err(EditorError::NothingToDo);
        }

        if self.caret_holds_code() {
            let caret = Position::new(block, start + inserted.chars().count());
            return Ok(
                Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(
                    Operation::ReplaceCode {
                        block,
                        start,
                        end,
                        text: inserted,
                    },
                ),
            );
        }
        let content = self.content_of(block)?;

        let sample = if end > start {
            (start + 1).min(end)
        } else {
            start
        };
        let replacement = if inserted.is_empty() {
            InlineContent::empty()
        } else {
            InlineContent::new(vec![Inline::Text {
                text: inserted,
                marks: self
                    .pending_marks
                    .unwrap_or_else(|| content.marks_at(sample)),
                link: content.link_spanning(sample).cloned(),
            }])
        };

        let caret = Position::new(block, start + replacement.len());
        Ok(
            Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(
                Operation::ReplaceInline {
                    block,
                    start,
                    end,
                    content: replacement,
                },
            ),
        )
    }
}
