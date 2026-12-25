//! Text that runs from right to left: where each cell of a row is shown.
//!
//! What is stored keeps the order in which it was printed, as programs, searches and copies
//! count on that. Only what is drawn, and what the pointer meets, goes by [`Order`].

use crate::cell::{Cell, Flags, Row};
pub use crate::line::Path;
use std::borrow::Borrow;
use unicode_bidi::{BidiClass, Level, ParagraphBidiInfo, bidi_class};

impl Path {
    /// Whether a paragraph with this text runs from right to left.
    pub fn runs_leftwards(self, text: impl IntoIterator<Item = char>) -> bool {
        let first = |c| match bidi_class(c) {
            BidiClass::L => Some(false),
            BidiClass::R | BidiClass::AL => Some(true),
            _ => None,
        };
        let guess = if self.guessed && !self.explicit { text.into_iter().find_map(first) } else { None };
        guess.unwrap_or(self.leftwards)
    }
}

/// How a row is shown that is not simply from left to right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    /// Where each stored column is shown.
    shown: Vec<u16>,
    /// What is stored for each column on show.
    stored: Vec<u16>,
    /// Whether the text of each stored column runs from right to left.
    leftwards: Vec<bool>,
    mirrored: bool,
}

/// Stands for a frame line in the text that is looked at, where no other tab comes in.
const FRAME: char = '\t';

/// Whether a character may make text run from right to left: the letters that do, and the
/// signs that say so.
pub fn turns(c: char) -> bool {
    c >= '\u{590}'
        && matches!(c, '\u{590}'..='\u{8ff}' | '\u{200f}' | '\u{202b}' | '\u{202e}' | '\u{2067}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}' | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')
}

/// Frame lines whose left and right differ, each next to its mirror image.
const MIRRORED: &str = "┌┐┍┑┎┒┏┓└┘┕┙┖┚┗┛├┤┝┥┞┦┟┧┠┨┡┩┢┪┣┫┭┮┱┲┵┶┹┺┽┾╃╄╅╆╉╊╒╕╓╖╔╗╘╛╙╜╚╝╞╡╟╢╠╣╭╮╰╯╱╲╴╶╸╺╼╾";

/// The mirror image of a frame line, or the same character.
pub fn mirrored(c: char) -> char {
    if !matches!(c, '\u{2500}'..='\u{257f}') {
        return c;
    }
    let Some(at) = MIRRORED.chars().position(|m| m == c) else { return c };
    MIRRORED.chars().nth(at ^ 1).unwrap_or(c)
}

impl Row {
    /// Whether a program put something there that is no part of the text before it: the cursor
    /// was sent there, it looks unlike what it follows, and it begins with no letter that runs
    /// from the right. An editor that writes a part of a sentence anew does not do all of that.
    fn begins_anew(&self, column: usize) -> bool {
        let look = |c: &Cell| (c.fg, c.bg, c.flags.style());
        self.extra(column).is_some_and(|e| e.placed)
            && column.checked_sub(1).is_some_and(|before| look(&self.cells[before]) != look(&self.cells[column]))
            && !self.cells[column..].iter().find(|c| !matches!(c.ch, ' ' | '\0')).is_some_and(|c| turns(c.ch))
    }

    /// Whether its order has to be looked into at all.
    pub fn turns(&self) -> bool {
        self.cells().iter().any(|c| turns(c.ch)) || self.extras.iter().any(|e| e.cluster.as_deref().is_some_and(|c| c.chars().any(turns)))
    }

    /// The row as it is shown, with each cell in its place.
    pub fn arranged(&self, order: &Order) -> Self {
        let mut row = self.clone();
        row.resize(order.stored.len());
        let stored = row.cells.clone();
        for (cell, from) in row.cells.iter_mut().zip(&order.stored) {
            *cell = stored[*from as usize];
        }
        row.occupied = row.cells.len();
        row
    }
}

impl Order {
    /// The order of one row of a paragraph, whose rows are all given. None if it is simply
    /// from left to right.
    pub fn of(paragraph: &[impl Borrow<Row>], which: usize, columns: usize, path: Path) -> Option<Self> {
        let row: &Row = paragraph[which].borrow();
        // A block has a place of its own on more rows than one.
        let plain = !path.leftwards && (path.explicit || !if path.guessed { paragraph.iter().any(|r| r.borrow().turns()) } else { row.turns() });
        if plain || row.has_blocks() || columns == 0 || columns > u16::MAX as usize {
            return None;
        }
        let base = if path.leftwards { Level::rtl() } else { Level::ltr() };
        let mut levels = vec![base; columns];
        if !path.explicit {
            let mut text = String::new();
            // Where each letter of this row begins in the text of all.
            let mut own = Vec::new();
            let mut span = 0..0;
            let mut placed = Vec::new();
            for (at, row) in paragraph.iter().enumerate() {
                let row: &Row = row.borrow();
                let start = text.len();
                let end = if row.wrapped { row.len() } else { row.used() };
                for (column, cell) in row.cells()[..end].iter().enumerate() {
                    if cell.flags.has(Flags::SPACER) || cell.flags.has(Flags::WRAP_SPACER) {
                        continue;
                    }
                    if at == which && column < columns {
                        own.push((column, text.len()));
                    }
                    if row.begins_anew(column) {
                        placed.push(text.len());
                    }
                    match row.extra(column).and_then(|e| e.cluster.as_deref()) {
                        Some(cluster) => text.push_str(cluster),
                        None if cell.ch == '\0' => text.push(' '),
                        None if matches!(cell.ch, '\u{2500}'..='\u{259f}') => text.push(FRAME),
                        None => text.push(cell.ch),
                    }
                }
                if at == which {
                    span = start..text.len();
                }
            }
            let given = if path.runs_leftwards(text.chars()) { Level::rtl() } else { Level::ltr() };
            if !span.is_empty() {
                let mut found = vec![given; text.len()];
                let mut start = 0;
                let frames = text.match_indices(FRAME).map(|(at, _)| (at, FRAME.len_utf8()));
                let mut ends: Vec<_> = frames.chain(placed.into_iter().map(|at| (at, 0))).chain([(text.len(), 0)]).collect();
                ends.sort_unstable();
                // Each field of a table by itself, or they would change places. So with what a
                // program put over a text.
                for (end, between) in ends {
                    let field = &text[start..end];
                    let own = span.start.max(start)..span.end.min(end);
                    if !own.is_empty() && field.chars().any(|c| turns(c) || given.is_rtl()) {
                        let info = ParagraphBidiInfo::new(field, Some(given));
                        let own = own.start - start..own.end - start;
                        found[start..end][own.clone()].copy_from_slice(&info.reordered_levels(own.clone())[own]);
                    }
                    start = end + between;
                }
                levels.fill(given);
                for (column, at) in own {
                    levels[column] = found[at];
                    if row.cells()[column].flags.has(Flags::WIDE) && column + 1 < columns {
                        levels[column + 1] = found[at];
                    }
                }
            }
        }
        if levels.iter().all(|l| l.number() == 0) {
            return None;
        }
        let mut stored: Vec<u16> = (0..columns as u16).collect();
        let highest = levels.iter().map(Level::number).max().unwrap_or(0);
        for level in (1..=highest).rev() {
            // A deeper run lies within one of these, so turning it left their places as they were.
            let mut at = 0;
            while at < columns {
                let run = levels[at..].iter().take_while(|l| l.number() >= level).count();
                stored[at..at + run].reverse();
                at += run.max(1);
            }
        }
        let mut shown = vec![0u16; columns];
        stored.iter().enumerate().for_each(|(at, from)| shown[*from as usize] = at as u16);
        // A wide letter is one thing, and has its own left half on the left.
        for column in 0..columns.saturating_sub(1).min(row.len()) {
            if row.cells()[column].flags.has(Flags::WIDE) && shown[column] > shown[column + 1] {
                shown.swap(column, column + 1);
                stored.swap(shown[column] as usize, shown[column + 1] as usize);
            }
        }
        Some(Self { shown, stored, leftwards: levels.iter().map(Level::is_rtl).collect(), mirrored: path.mirrored })
    }

    /// Where a stored column is shown.
    pub fn shown(&self, column: usize) -> usize {
        self.shown.get(column).map_or(column, |c| *c as usize)
    }

    /// Which stored column is shown at one.
    pub fn stored(&self, column: usize) -> usize {
        self.stored.get(column).map_or(column, |c| *c as usize)
    }

    /// Whether the text of a stored column runs from right to left.
    pub fn is_leftwards(&self, column: usize) -> bool {
        self.leftwards.get(column).copied().unwrap_or(false)
    }

    /// Whether the frame lines of a stored column are to be mirrored.
    pub fn mirrors(&self, column: usize) -> bool {
        self.mirrored && self.is_leftwards(column)
    }
}
