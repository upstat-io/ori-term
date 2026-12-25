//! Blocks of cells that belong together, on the screen. One of several rows is not torn apart:
//! what would do that erases all of it.

use super::Grid;
use crate::cell::{Cell, LineSize, Own, Pen, Row};
use crate::line::{Bit, Block};
use std::ops::Range;
use std::sync::Arc;

impl Grid {
    /// Writes a part of a block, whose place must be free of other tall ones.
    pub(crate) fn write_block(&mut self, (row, column): (usize, usize), block: &Arc<Block>, (rows, columns): (Range<usize>, Range<usize>), pen: &Pen) {
        for (at, part) in (row..self.size().rows).zip(rows) {
            // It cannot be wrapped anew, so it is a line of its own.
            if block.rows() > 1 {
                self.end_line_above(at);
                self.row_mut(at).end_line();
            }
            self.row_mut(at).write_block(column, block, columns.clone(), part, pen);
        }
        self.tall |= block.rows() > 1;
    }

    /// Calls for every cell on the screen of the block that has a cell there.
    fn each_of_block(&mut self, row: usize, column: usize, mut change: impl FnMut(&mut Row, usize)) {
        let Some(bit) = self.row(row).bit(column).cloned() else { return };
        for y in 0..bit.block.rows() {
            let Some(at) = (row + y).checked_sub(bit.row as usize).filter(|&r| r < self.size().rows) else { continue };
            let line = self.row_mut(at);
            for x in 0..bit.block.columns() {
                let Some(at) = (column + x).checked_sub(bit.column as usize) else { continue };
                if line.bit(at).is_some_and(|b| bit.joins(b, x as isize - bit.column as isize, y as isize - bit.row as isize)) {
                    change(line, at);
                }
            }
            line.look_for_tall();
        }
    }

    fn erase_block(&mut self, row: usize, column: usize) {
        self.each_of_block(row, column, |line, at| line.cells[at] = Cell { bg: line.cells[at].bg, ..Cell::default() });
    }

    /// Adds a character to the text of a block.
    pub(crate) fn add_to_block(&mut self, row: usize, column: usize, c: char) {
        const MOST: usize = 4096;
        let Some(bit) = self.row(row).bit(column).filter(|b| b.block.text.len() < MOST) else { return };
        let mut block = Block::clone(&bit.block);
        block.text = (String::from(block.text) + c.encode_utf8(&mut [0; 4])).into();
        let block = Arc::new(block);
        self.each_of_block(row, column, |line, at| {
            let mut extra = line.extra(at).cloned().unwrap_or_default();
            extra.cluster = extra.cluster.map(|_| block.text.clone());
            extra.own = line.bit(at).map(|b| Box::new(Own::Block(Bit { block: block.clone(), ..*b })));
            line.cells[at].extra = line.intern(extra);
        });
    }

    /// Whether tall blocks or large letters may be on the screen, which nearly never are.
    #[inline]
    pub(crate) fn has_tall(&self) -> bool {
        self.tall
    }

    /// Erases the tall blocks that have a cell there, all of them.
    #[inline]
    pub(crate) fn make_way(&mut self, rows: Range<usize>, columns: Range<usize>) {
        if self.tall {
            self.clear_tall(rows, columns);
        }
    }

    #[cold]
    fn clear_tall(&mut self, rows: Range<usize>, columns: Range<usize>) {
        for row in rows {
            let mut column = columns.start;
            while self.row(row).is_tall() && column < columns.end {
                if self.row(row).bit(column).is_some_and(|b| b.block.rows() > 1) {
                    self.erase_block(row, column);
                }
                column += 1;
            }
        }
        self.look_for_tall();
    }

    pub(crate) fn look_for_tall(&mut self) {
        self.tall = (0..self.size().rows).any(|r| self.row(r).stands_alone());
    }

    pub(crate) fn has_large(&self) -> bool {
        self.tall && (0..self.size().rows).any(|r| self.row(r).size() != LineSize::Ordinary)
    }

    /// Makes the letters of a row as large as said, which is a line of its own then.
    pub(crate) fn size_line(&mut self, row: usize, size: LineSize) {
        if self.row(row).size() == size {
            return;
        }
        self.end_line_above(row);
        self.make_way(row..row + 1, 0..self.size().columns);
        self.row_mut(row).set_size(size);
        self.tall |= size != LineSize::Ordinary;
    }

    /// Erases the tall blocks that would be torn apart between a row and the one above.
    pub(crate) fn part_rows(&mut self, row: usize) {
        if !self.tall || row == 0 || row >= self.size().rows || !self.row(row - 1).is_tall() || !self.row(row).is_tall() {
            return;
        }
        for column in 0..self.size().columns {
            let above = self.row(row - 1).bit(column);
            if above.zip(self.row(row).bit(column)).is_some_and(|(a, b)| a.joins(b, 0, 1)) {
                self.erase_block(row, column);
            }
        }
    }

    /// Erases the tall blocks that a region tears apart that moves by itself.
    #[inline]
    pub(crate) fn part(&mut self, rows: Range<usize>, columns: Range<usize>) {
        if self.tall {
            self.part_all(rows, columns);
        }
    }

    #[cold]
    fn part_all(&mut self, rows: Range<usize>, columns: Range<usize>) {
        self.part_rows(rows.start);
        self.part_rows(rows.end);
        self.part_columns(rows.clone(), columns.start);
        self.part_columns(rows, columns.end);
    }

    /// The same between a column and the one before it.
    pub(crate) fn part_columns(&mut self, rows: Range<usize>, column: usize) {
        if !self.tall || column == 0 {
            return;
        }
        for row in rows {
            let line = self.row(row);
            if line.is_tall() && line.bit(column).is_some_and(|b| b.block.rows() > 1) && line.piece(column).start < column {
                self.erase_block(row, column);
            }
        }
    }
}
