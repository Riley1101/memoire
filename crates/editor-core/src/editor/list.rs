//! Lists: turning blocks into items and back, nesting, and task boxes.

use super::*;

impl Editor {
    pub(super) fn toggle_list(&mut self, ordered: bool) -> Result<Transaction> {
        if self.selection.single_block_range().is_none() {
            return self.list_run(ordered);
        }
        let block = self.selection.head.block;

        if let Some((list_id, _)) = self.document.list_position(block) {
            let BlockKind::List {
                ordered: was,
                start,
                tight,
                items,
            } = self
                .document
                .block(list_id)
                .expect("found above")
                .kind
                .clone()
            else {
                unreachable!("list_position only points at lists");
            };

            if was == ordered {
                let site = self.site(list_id)?;
                let blocks: Vec<Block> = items.into_iter().flat_map(|item| item.blocks).collect();
                let unwrap = self.splice(site, site.index, site.index + 1, blocks)?;
                return Ok(Transaction::new(self.selection, self.selection).with(unwrap));
            }

            let flipped = Block::new(
                list_id,
                BlockKind::List {
                    ordered,
                    start: start.filter(|_| ordered),
                    tight,
                    items,
                },
            );
            return Ok(Transaction::new(self.selection, self.selection).with(
                Operation::ReplaceBlock {
                    block: list_id,
                    with: Box::new(flipped),
                },
            ));
        }

        self.reject_container_in_cell(block, "a list inside a table cell")?;
        let site = self.site(block)?;
        let inner = self
            .document
            .block(block)
            .ok_or(EditorError::NoSuchBlock(block))?
            .clone();
        let list = self.document.new_block(BlockKind::List {
            ordered,
            start: None,
            tight: true,
            items: vec![ListItem::new(vec![inner])],
        });
        let wrap = self.splice(site, site.index, site.index + 1, vec![list])?;
        Ok(Transaction::new(self.selection, self.selection).with(wrap))
    }

    pub(super) fn list_run(&mut self, ordered: bool) -> Result<Transaction> {
        let (run, last) = self.covered_run()?;
        self.reject_container_in_cell(run.anchor, "a list inside a table cell")?;
        let items: Vec<ListItem> = self
            .sibling_run(run, last)?
            .into_iter()
            .map(|block| ListItem::new(vec![block]))
            .collect();
        let list = self.document.new_block(BlockKind::List {
            ordered,
            start: None,
            tight: true,
            items,
        });
        let wrap = self.splice(run, run.index, last + 1, vec![list])?;
        Ok(Transaction::new(self.selection, self.selection).with(wrap))
    }

    pub(super) fn indent_list_item(&mut self) -> Result<Transaction> {
        let (list_id, index) = self
            .document
            .list_position(self.selection.head.block)
            .ok_or(EditorError::Unsupported("the caret is not in a list"))?;
        if index == 0 {
            return Err(EditorError::NothingToDo);
        }

        let mut list = self.document.block(list_id).expect("found above").clone();
        let BlockKind::List { ordered, tight, .. } = list.kind else {
            unreachable!("list_position only points at lists");
        };

        let mut moving = {
            let BlockKind::List { items, .. } = &mut list.kind else {
                unreachable!("checked above");
            };
            Some(items.remove(index))
        };

        if let BlockKind::List { items, .. } = &mut list.kind
            && let Some(BlockKind::List {
                ordered: inner,
                items: nested,
                ..
            }) = items[index - 1]
                .blocks
                .last_mut()
                .map(|block| &mut block.kind)
            && *inner == ordered
        {
            nested.push(moving.take().expect("not yet taken"));
        }

        if let Some(item) = moving {
            let nested = self.document.new_block(BlockKind::List {
                ordered,
                start: None,
                tight,
                items: vec![item],
            });
            let BlockKind::List { items, .. } = &mut list.kind else {
                unreachable!("checked above");
            };
            items[index - 1].blocks.push(nested);
        }

        Ok(
            Transaction::new(self.selection, self.selection).with(Operation::ReplaceBlock {
                block: list_id,
                with: Box::new(list),
            }),
        )
    }

    pub(super) fn outdent_list_item(&mut self) -> Result<Transaction> {
        let (list_id, index) = self
            .document
            .list_position(self.selection.head.block)
            .ok_or(EditorError::Unsupported("the caret is not in a list"))?;

        match self.document.list_position(list_id) {
            Some((outer_id, outer_index)) => {
                self.outdent_into(list_id, index, outer_id, outer_index)
            }
            None => self.outdent_out_of_list(list_id, index),
        }
    }

    pub(super) fn outdent_into(
        &mut self,
        list_id: BlockId,
        index: usize,
        outer_id: BlockId,
        outer_index: usize,
    ) -> Result<Transaction> {
        let mut outer = self.document.block(outer_id).expect("found above").clone();
        let (ordered, tight, mut lifted, trailing, emptied) = {
            let inner = outer
                .find_mut(list_id)
                .ok_or(EditorError::NoSuchBlock(list_id))?;
            let BlockKind::List {
                ordered,
                tight,
                items,
                ..
            } = &mut inner.kind
            else {
                unreachable!("list_position only points at lists");
            };
            let lifted = items.remove(index);
            let trailing = items.split_off(index);
            (*ordered, *tight, lifted, trailing, items.is_empty())
        };

        if !trailing.is_empty() {
            let below = self.document.new_block(BlockKind::List {
                ordered,
                start: None,
                tight,
                items: trailing,
            });
            lifted.blocks.push(below);
        }
        if emptied {
            remove_descendant(&mut outer, list_id);
        }

        let BlockKind::List { items, .. } = &mut outer.kind else {
            unreachable!("list_position only points at lists");
        };
        items.insert(outer_index + 1, lifted);

        Ok(
            Transaction::new(self.selection, self.selection).with(Operation::ReplaceBlock {
                block: outer_id,
                with: Box::new(outer),
            }),
        )
    }

    pub(super) fn outdent_out_of_list(
        &mut self,
        list_id: BlockId,
        index: usize,
    ) -> Result<Transaction> {
        let site = self.site(list_id)?;
        let mut above = self.document.block(list_id).expect("found above").clone();
        let BlockKind::List { ordered, tight, .. } = above.kind else {
            unreachable!("list_position only points at lists");
        };

        let (lifted, below_items) = {
            let BlockKind::List { items, .. } = &mut above.kind else {
                unreachable!("checked above");
            };
            let lifted = items.remove(index);
            let below = items.split_off(index);
            (lifted, below)
        };
        let emptied = match &above.kind {
            BlockKind::List { items, .. } => items.is_empty(),
            _ => unreachable!("checked above"),
        };

        let mut blocks = Vec::new();
        if !emptied {
            blocks.push(above);
        }
        blocks.extend(lifted.blocks);
        if !below_items.is_empty() {
            blocks.push(self.document.new_block(BlockKind::List {
                ordered,
                start: None,
                tight,
                items: below_items,
            }));
        }

        let splice = self.splice(site, site.index, site.index + 1, blocks)?;
        Ok(Transaction::new(self.selection, self.selection).with(splice))
    }

    pub(super) fn toggle_task(&self) -> Result<Transaction> {
        let (list_id, item) = self
            .document
            .list_position(self.selection.head.block)
            .ok_or(EditorError::Unsupported("the caret is not in a list"))?;
        self.toggle_task_at(list_id, item)
    }

    pub(super) fn toggle_task_at(&self, list_id: BlockId, item: usize) -> Result<Transaction> {
        let mut list = self
            .document
            .block(list_id)
            .ok_or(EditorError::NoSuchBlock(list_id))?
            .clone();
        let BlockKind::List { items, .. } = &mut list.kind else {
            return Err(EditorError::Unsupported("ticking outside a list"));
        };
        let item = items
            .get_mut(item)
            .ok_or(EditorError::Unsupported("ticking an item that is gone"))?;
        item.checked = Some(item.checked.is_some_and(|checked| !checked));

        Ok(
            Transaction::new(self.selection, self.selection).with(Operation::ReplaceBlock {
                block: list_id,
                with: Box::new(list),
            }),
        )
    }
}
