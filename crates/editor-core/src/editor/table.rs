//! Tables: inserting one, and adding rows and columns.

use super::*;

impl Editor {
    pub(super) fn insert_table(&mut self, rows: usize, columns: usize) -> Result<Transaction> {
        let block = self.selection.head.block;
        self.reject_container_in_cell(block, "a table inside a table cell")?;
        let site = self.site(block)?;
        let columns = columns.max(1);

        let mut table_rows = Vec::with_capacity(rows + 1);
        for _ in 0..rows + 1 {
            table_rows.push(TableRow {
                cells: (0..columns).map(|_| self.empty_cell()).collect(),
            });
        }
        let caret = table_rows[0].cells[0].blocks[0].id;
        let table = self.document.new_block(BlockKind::Table {
            table: TableNode {
                alignments: vec![ColumnAlignment::None; columns],
                rows: table_rows,
            },
        });

        let insert = self.splice(site, site.index + 1, site.index + 1, vec![table])?;
        Ok(Transaction::new(
            self.selection,
            SelectionRange::collapsed(Position::new(caret, 0)),
        )
        .with(insert))
    }

    pub(super) fn insert_table_row(&mut self, before: bool) -> Result<Transaction> {
        let (table_id, row, _) = self.table_position()?;
        let mut block = self.document.block(table_id).expect("found above").clone();
        let BlockKind::Table { table } = &mut block.kind else {
            unreachable!("table_position only points at tables");
        };

        let columns = table
            .rows
            .iter()
            .map(|row| row.cells.len())
            .max()
            .unwrap_or(1);
        let cells: Vec<TableCell> = (0..columns).map(|_| self.empty_cell()).collect();
        let caret = cells[0].blocks[0].id;
        let at = (row + usize::from(!before)).max(1);
        table
            .rows
            .insert(at.min(table.rows.len()), TableRow { cells });

        Ok(Transaction::new(
            self.selection,
            SelectionRange::collapsed(Position::new(caret, 0)),
        )
        .with(Operation::ReplaceBlock {
            block: table_id,
            with: Box::new(block),
        }))
    }

    pub(super) fn insert_table_column(&mut self, before: bool) -> Result<Transaction> {
        let (table_id, row, column) = self.table_position()?;
        let at = column + usize::from(!before);
        let mut block = self.document.block(table_id).expect("found above").clone();

        let rows = match &block.kind {
            BlockKind::Table { table } => table.rows.len(),
            _ => unreachable!("table_position only points at tables"),
        };
        let cells: Vec<TableCell> = (0..rows).map(|_| self.empty_cell()).collect();
        let caret = cells.get(row).map(|cell| cell.blocks[0].id);

        let BlockKind::Table { table } = &mut block.kind else {
            unreachable!("checked above");
        };
        for (index, cell) in cells.into_iter().enumerate() {
            let row = &mut table.rows[index];
            let at = at.min(row.cells.len());
            row.cells.insert(at, cell);
        }
        if table.alignments.len() < table.rows[0].cells.len() {
            table
                .alignments
                .insert(at.min(table.alignments.len()), ColumnAlignment::None);
        }

        let after = caret
            .map(|caret| SelectionRange::collapsed(Position::new(caret, 0)))
            .unwrap_or(self.selection);
        Ok(
            Transaction::new(self.selection, after).with(Operation::ReplaceBlock {
                block: table_id,
                with: Box::new(block),
            }),
        )
    }

    pub(super) fn table_position(&self) -> Result<(BlockId, usize, usize)> {
        self.document
            .table_position(self.selection.head.block)
            .ok_or(EditorError::Unsupported("the caret is not in a table"))
    }

    pub(super) fn empty_cell(&mut self) -> TableCell {
        TableCell {
            blocks: vec![self.document.new_block(BlockKind::paragraph(""))],
        }
    }

    pub(super) fn reject_container_in_cell(
        &self,
        block: BlockId,
        what: &'static str,
    ) -> Result<()> {
        if self.document.table_position(block).is_some() {
            return Err(EditorError::Unsupported(what));
        }
        Ok(())
    }
}
