//! Text that takes a block of cells of its own size: kitty's OSC 66. Every cell of a block
//! knows which one of it it is, so that any row of it can be drawn or moved by itself.

use crate::cell::{Cell, Flags, Own, Pen, Row};
use crate::line::{LineSize, Stature};
pub use crate::line::{Align, Bit, Block};
use std::ops::Range;
use std::sync::Arc;

impl Row {
    pub fn bit(&self, column: usize) -> Option<&Bit> {
        self.cells.get(column).filter(|c| c.flags.has(Flags::SIZED))?;
        match self.extra(column)?.own.as_deref()? {
            Own::Block(bit) => Some(bit),
            Own::Loaded(_) => None,
        }
    }

    /// The columns of what a cell belongs to: one, the two of a wide character, or those of
    /// a block that are in this row.
    #[inline]
    pub fn piece(&self, column: usize) -> Range<usize> {
        let flags = self.cells.get(column).map_or(Flags(0), |c| c.flags);
        // Few rows have blocks, and nearly each that is copied is asked for its edges.
        if flags.has(Flags::SIZED) && let Some(piece) = self.piece_of_block(column) {
            return piece;
        }
        column - usize::from(column > 0 && flags.has(Flags::SPACER))..column + 1 + usize::from(flags.has(Flags::WIDE))
    }

    #[cold]
    #[inline(never)]
    fn piece_of_block(&self, column: usize) -> Option<Range<usize>> {
        let bit = self.bit(column)?;
        let same = |other: usize| self.bit(other).is_some_and(|b| bit.joins(b, other as isize - column as isize, 0));
        let start = (0..column).rev().take_while(|&c| same(c)).last().unwrap_or(column);
        Some(start..(column + 1..self.cells.len()).take_while(|&c| same(c)).last().map_or(column, |c| c) + 1)
    }

    /// The first character of what a cell belongs to.
    pub fn letter(&self, column: usize) -> char {
        match self.bit(column) {
            Some(bit) => bit.block.text.chars().next().unwrap_or(' '),
            None => self.cells.get(self.piece(column).start).map_or(' ', |c| c.ch),
        }
    }

    /// Whether any block has a cell in it.
    pub fn has_blocks(&self) -> bool {
        !self.extras.is_empty() && self.cells[..self.occupied].iter().any(|c| c.flags.has(Flags::SIZED))
    }

    /// Whether a block that is more than one row high has a cell in it.
    pub fn is_tall(&self) -> bool {
        self.tall == Stature::Blocks
    }

    /// Whether it is a line of its own, which is neither wrapped anew nor goes on.
    pub(crate) fn stands_alone(&self) -> bool {
        self.tall != Stature::Plain
    }

    /// Makes its letters as large as said. What it has stays, also where that is no longer
    /// shown, but for blocks: those have sizes of their own.
    pub fn set_size(&mut self, size: LineSize) {
        if size == self.size() {
            return;
        }
        self.end_line();
        for cell in self.cells.iter_mut().filter(|c| c.flags.has(Flags::SIZED)) {
            *cell = Cell { bg: cell.bg, ..Cell::default() };
        }
        self.tall = match size {
            LineSize::Ordinary => Stature::Plain,
            LineSize::Wide => Stature::Wide,
            LineSize::Upper => Stature::Upper,
            LineSize::Lower => Stature::Lower,
        };
    }

    /// Nothing is left of the blocks that it had.
    pub(crate) fn no_blocks(&mut self) {
        if self.is_tall() {
            self.tall = Stature::Plain;
        }
    }

    pub(crate) fn look_for_tall(&mut self) {
        if self.is_tall() && !(0..self.occupied).any(|c| self.bit(c).is_some_and(|b| b.block.rows() > 1)) {
            self.tall = Stature::Plain;
        }
    }

    /// Writes the cells of one row of a block.
    pub(crate) fn write_block(&mut self, at: usize, block: &Arc<Block>, columns: Range<usize>, row: usize, pen: &Pen) {
        let cell = self.prepare(at, at + columns.len(), ' ', pen);
        for (target, column) in (at..).zip(columns) {
            let first = (column, row) == (0, 0);
            let own = Some(Box::new(Own::Block(Bit { block: block.clone(), column: column as u8, row: row as u8 })));
            let extra = self.intern(crate::cell::Extra { own, cluster: first.then(|| block.text.clone()), ..pen.extra() });
            let flags = cell.flags.with(if first { Flags::SIZED } else { Flags::SIZED.with(Flags::SPACER) });
            let ch = if first { block.text.chars().next().unwrap_or(' ') } else { ' ' };
            self.cells[target] = Cell { ch, flags, extra, ..cell };
        }
        if block.rows() > 1 {
            self.tall = Stature::Blocks;
        }
    }
}
