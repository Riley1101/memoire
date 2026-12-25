//! Splitting a block at the caret and merging it with its neighbour.

use super::*;

impl Editor {
    pub(super) fn split_block(&mut self) -> Result<Transaction> {
        if self.caret_holds_code() {
            return self.insert_code("\n".to_string());
        }
        if self.selection.single_block_range().is_none() {
            return self.split_over_selection();
        }
        if let Some(split) = self.split_list_item()? {
            return Ok(split);
        }
        let (block, start, end, content) = self.inline_target_owned()?;
        let site = self.site(block)?;
        let kind = self
            .document
            .block(block)
            .expect("checked above")
            .kind
            .clone();

        if let BlockKind::Script { element, .. } = kind {
            return self.split_script(block, element, start, end, content);
        }

        let head = content.slice(0, start);
        let tail = content.slice(end, content.len());

        let first = Block::new(block, kind.with_content(head));
        let second = self
            .document
            .new_block(BlockKind::Paragraph { content: tail });

        let caret = Position::new(second.id, 0);
        let split = self.splice(site, site.index, site.index + 1, vec![first, second])?;
        Ok(Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(split))
    }

    pub(super) fn split_script(
        &mut self,
        block: BlockId,
        element: ScriptElement,
        start: usize,
        end: usize,
        content: InlineContent,
    ) -> Result<Transaction> {
        let site = self.site(block)?;
        if content.is_empty() && element != ScriptElement::Action {
            return Ok(Transaction::new(self.selection, self.selection).with(
                Operation::ReplaceBlock {
                    block,
                    with: Box::new(Block::new(
                        block,
                        BlockKind::Script {
                            element: ScriptElement::Action,
                            content,
                        },
                    )),
                },
            ));
        }
        let mut head = content.slice(0, start);
        let mut tail = content.slice(end, content.len());
        if element == ScriptElement::Parenthetical && tail.plain_text().trim() == ")" {
            head = join_content(&head, &tail);
            tail = InlineContent::empty();
        }
        let at_end = tail.is_empty();

        let mut first_element = element;
        let marked = matches!(
            element,
            ScriptElement::Action
                | ScriptElement::SceneHeading
                | ScriptElement::Character
                | ScriptElement::Transition
        );
        let forced = (at_end && start == content.len() && marked)
            .then(|| fountain::forced(&head.plain_text()))
            .flatten();
        if let Some((seen, from, to)) = forced {
            first_element = seen;
            head = head.slice(from, to);
            if seen.is_upper() && seen != ScriptElement::Character {
                head = uppercase(&head);
            }
        } else if at_end
            && start == content.len()
            && element == ScriptElement::Action
            && let Some(seen) = fountain::recognise(&head.plain_text())
        {
            first_element = seen;
            if seen.is_upper() {
                head = uppercase(&head);
            }
        }
        let second_element = if at_end {
            first_element.next()
        } else {
            first_element
        };

        let first = Block::new(
            block,
            BlockKind::Script {
                element: first_element,
                content: head,
            },
        );
        let second = self.document.new_block(BlockKind::Script {
            element: second_element,
            content: tail,
        });
        let caret = Position::new(second.id, 0);
        let split = self.splice(site, site.index, site.index + 1, vec![first, second])?;
        Ok(Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(split))
    }

    pub(super) fn set_script_element(&self, element: ScriptElement) -> Result<Transaction> {
        let ids = if self.selection.single_block_range().is_some() {
            vec![self.selection.head.block]
        } else {
            self.covered_text_blocks()?
        };
        let mut selection_after = self.selection;
        let mut transaction = Transaction::new(self.selection, self.selection);
        for id in ids {
            let Some(existing) = self.document.block(id) else {
                continue;
            };
            let Some(content) = existing.content() else {
                continue;
            };
            let mut content = if element.is_upper() {
                uppercase(content)
            } else {
                content.clone()
            };
            let was = existing.kind.script_element();
            if element == ScriptElement::Parenthetical {
                let text = content.plain_text();
                if !text.trim_start().starts_with('(') {
                    content = join_content(&InlineContent::from_text("("), &content);
                    if self.selection.is_collapsed() && self.selection.head.block == id {
                        let head = Position::new(id, self.selection.head.offset + 1);
                        selection_after = SelectionRange::collapsed(head);
                    }
                }
                if !text.trim_end().ends_with(')') {
                    content = join_content(&content, &InlineContent::from_text(")"));
                }
            } else if was == Some(ScriptElement::Parenthetical) {
                let text = content.plain_text();
                let len = content.len();
                if text.starts_with('(') && text.ends_with(')') && len >= 2 {
                    content = content.slice(1, len - 1);
                    if self.selection.is_collapsed() && self.selection.head.block == id {
                        let offset = self.selection.head.offset.clamp(1, len - 1) - 1;
                        selection_after = SelectionRange::collapsed(Position::new(id, offset));
                    }
                }
            }
            transaction = transaction.with(Operation::ReplaceBlock {
                block: id,
                with: Box::new(Block::new(id, BlockKind::Script { element, content })),
            });
        }
        if transaction.is_empty() {
            return Err(EditorError::NothingToDo);
        }
        transaction.selection_after = selection_after;
        Ok(transaction)
    }

    pub(super) fn split_list_item(&mut self) -> Result<Option<Transaction>> {
        let head = self.selection.head.block;
        let Some(list_id) = self.document.parent_of(head) else {
            return Ok(None);
        };
        let Some(mut list) = self.document.block(list_id).cloned() else {
            return Ok(None);
        };
        let BlockKind::List { items, .. } = &list.kind else {
            return Ok(None);
        };
        let Some((index, at)) = items.iter().enumerate().find_map(|(i, item)| {
            let at = item.blocks.iter().position(|b| b.id == head)?;
            Some((i, at))
        }) else {
            return Ok(None);
        };
        let item = &items[index];
        if !matches!(item.blocks[at].kind, BlockKind::Paragraph { .. }) {
            return Ok(None);
        }
        let (block, start, end, content) = self.inline_target_owned()?;
        if content.is_empty() && item.blocks.len() == 1 {
            return self.outdent_list_item().map(Some);
        }

        let tail = self.document.new_block(BlockKind::Paragraph {
            content: content.slice(end, content.len()),
        });
        let caret = Position::new(tail.id, 0);
        let BlockKind::List { items, .. } = &mut list.kind else {
            unreachable!("checked above");
        };
        let item = &mut items[index];
        item.blocks[at] = Block::new(
            block,
            BlockKind::Paragraph {
                content: content.slice(0, start),
            },
        );
        let mut moved = vec![tail];
        moved.extend(item.blocks.split_off(at + 1));
        let next = ListItem {
            checked: item.checked.map(|_| false),
            blocks: moved,
        };
        items.insert(index + 1, next);

        Ok(Some(
            Transaction::new(self.selection, SelectionRange::collapsed(caret)).with(
                Operation::ReplaceBlock {
                    block: list_id,
                    with: Box::new(list),
                },
            ),
        ))
    }

    pub(super) fn split_over_selection(&mut self) -> Result<Transaction> {
        let (from, to) = self.selection.ordered(&self.document);
        self.guard_join(from.block, to.block)?;
        let content = self.content_of(from.block)?.clone();

        let (tail, keep_end) = match self.document.block(to.block) {
            Some(block) if block.kind.code().is_some() => (
                InlineContent::default(),
                to.offset < self.document.block_len(to.block),
            ),
            Some(block) => (
                block
                    .content()
                    .map(|content| content.slice(to.offset, content.len()))
                    .unwrap_or_default(),
                false,
            ),
            None => return Err(EditorError::NoSuchBlock(to.block)),
        };

        let head = content.slice(0, from.offset);
        let kind = &self.document.block(from.block).expect("checked above").kind;
        let first = Block::new(from.block, kind.with_content(head));
        let second_kind = match kind {
            BlockKind::Script { .. } => kind.with_content(tail),
            _ => BlockKind::Paragraph { content: tail },
        };
        let second = self.document.new_block(second_kind);
        let caret = Position::new(second.id, 0);

        let mut transaction = Transaction::new(self.selection, SelectionRange::collapsed(caret));
        transaction.operations.push(self.prune_selection_op(
            from.block,
            to.block,
            keep_end,
            Some(vec![first, second]),
        )?);
        if keep_end {
            transaction.operations.push(Operation::ReplaceCode {
                block: to.block,
                start: 0,
                end: to.offset,
                text: String::new(),
            });
        }
        Ok(transaction)
    }

    pub(super) fn merge_blocks(&mut self) -> Result<Transaction> {
        let (block, _, _, _) = self.inline_target()?;
        self.merge(block)
    }

    pub(super) fn merge(&self, block: BlockId) -> Result<Transaction> {
        let previous = self
            .document
            .text_block_before(block)
            .ok_or(EditorError::NothingToDo)?;
        let joins_code = [block, previous].iter().any(|id| {
            self.document
                .block(*id)
                .map(|block| block.kind.code().is_some())
                .unwrap_or(false)
        });
        if joins_code {
            return Err(EditorError::NothingToDo);
        }
        self.content_of(block)?;

        let joint = self.document.block_len(previous);
        let figure = |id: BlockId| self.document.block(id).and_then(Block::figure).is_some();
        if (figure(previous) || figure(block)) && joint > 0 && self.document.block_len(block) > 0 {
            let other = if self.selection.head.block == block {
                previous
            } else {
                block
            };
            let selection = if figure(other) {
                SelectionRange::new(Position::new(other, 0), Position::new(other, 1))
            } else if other == previous {
                SelectionRange::collapsed(Position::new(previous, joint))
            } else {
                SelectionRange::collapsed(Position::new(block, 0))
            };
            return Ok(Transaction::new(self.selection, selection));
        }
        let (operations, caret) = self.join_ops(
            Position::new(previous, joint),
            Position::new(block, 0),
            InlineContent::empty(),
        )?;
        let mut transaction = Transaction::new(self.selection, SelectionRange::collapsed(caret));
        transaction.operations = operations;
        Ok(transaction)
    }
}
