//! The cursors that a program shows beside its own, as kitty's protocol has them. They
//! belong to places on the screen and not to the text there.

use crate::grid::Size;
use crate::palette::Rgb;
use crate::parser::Params;
use std::fmt::Write;
use std::ops::Range;

/// Groups told to a program that asks which cursors are set. An answer must not be many
/// times what it cost to ask, over and over.
const MOST_TOLD: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtraShape {
    Block,
    Bar,
    Underline,
    /// That of the cursor.
    Same,
}

/// A colour that all of them share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExtraTint {
    /// As the cursor has it.
    #[default]
    Same,
    /// The colours of the cell, exchanged.
    Swapped,
    Own(Rgb),
    Indexed(u8),
}

impl ExtraTint {
    fn read(given: &[Option<u16>]) -> Option<Self> {
        let byte = |at: usize| given.get(at).copied().flatten().and_then(|v| u8::try_from(v).ok());
        Some(match byte(0)? {
            0 => Self::Same,
            1 => Self::Swapped,
            2 => Self::Own([byte(1)?, byte(2)?, byte(3)?]),
            5 => Self::Indexed(byte(1)?),
            _ => return None,
        })
    }

    fn written(self) -> String {
        match self {
            Self::Same => "0".into(),
            Self::Swapped => "1".into(),
            Self::Own([r, g, b]) => format!("2:{r}:{g}:{b}"),
            Self::Indexed(i) => format!("5:{i}"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extras {
    /// One byte for each cell, as the protocol numbers the shapes. Empty until one is set,
    /// so that a program can cover the screen as often as it likes at little cost.
    cells: Vec<u8>,
    size: Size,
    /// Of the letters under them, and of themselves.
    pub text: ExtraTint,
    pub back: ExtraTint,
}

impl Extras {
    /// Takes them all away. The colours stay.
    pub(super) fn clear(&mut self) {
        self.cells = Vec::new();
    }

    pub(super) fn resize(&mut self, size: Size) {
        if self.cells.is_empty() || self.size == size {
            return;
        }
        let was = std::mem::replace(self, Self { cells: vec![0; size.rows * size.columns], size, ..*self });
        for row in 0..size.rows.min(was.size.rows) {
            let columns = size.columns.min(was.size.columns);
            self.cells[row * size.columns..][..columns].copy_from_slice(&was.cells[row * was.size.columns..][..columns]);
        }
    }

    /// Those on a row of the screen, from the left.
    pub fn on(&self, row: usize) -> impl Iterator<Item = (usize, ExtraShape)> + '_ {
        let cells = self.cells.get(row * self.size.columns..(row + 1) * self.size.columns).unwrap_or_default();
        cells.iter().enumerate().filter_map(|(column, shape)| {
            let shape = match shape {
                1 => ExtraShape::Block,
                2 => ExtraShape::Bar,
                3 => ExtraShape::Underline,
                29 => ExtraShape::Same,
                _ => return None,
            };
            Some((column, shape))
        })
    }

    fn set(&mut self, shape: u8, rows: Range<usize>, columns: Range<usize>, size: Size) {
        let (rows, columns) = (rows.start..rows.end.min(size.rows), columns.start..columns.end.min(size.columns));
        if rows.is_empty() || columns.is_empty() || shape == 0 && self.cells.is_empty() {
            return;
        }
        if shape == 0 && (rows.len(), columns.len()) == (size.rows, size.columns) {
            return self.clear();
        }
        if self.cells.is_empty() {
            (self.cells, self.size) = (vec![0; size.rows * size.columns], size);
        }
        for row in rows {
            self.cells[row * size.columns..][columns.clone()].fill(shape);
        }
    }

    /// Does what `CSI > … SP q` asks for, with the cursor at a row and a column. Gives what
    /// has to be answered.
    pub(super) fn command(&mut self, params: &Params, at: (usize, usize), size: Size) -> Option<String> {
        let mut groups = params.groups();
        let Some(what) = groups.next().and_then(|g| g[0]) else { return Some("\x1b[>1;2;3;29;30;40;100;101 q".into()) };
        match what {
            0..=3 | 29 => {
                for group in groups {
                    let numbers: Vec<usize> = group[1..].iter().map(|v| v.unwrap_or(0) as usize).collect();
                    match group[0] {
                        Some(0) => self.set(what as u8, at.0..at.0 + 1, at.1..at.1 + 1, size),
                        Some(2) => {
                            for pair in numbers.chunks_exact(2).filter(|p| p[0] > 0 && p[1] > 0) {
                                self.set(what as u8, pair[0] - 1..pair[0], pair[1] - 1..pair[1], size);
                            }
                        }
                        Some(4) if numbers.is_empty() => self.set(what as u8, 0..size.rows, 0..size.columns, size),
                        Some(4) => {
                            for four in numbers.chunks_exact(4) {
                                self.set(what as u8, four[0].max(1) - 1..four[2], four[1].max(1) - 1..four[3], size);
                            }
                        }
                        _ => {}
                    }
                }
                None
            }
            30 | 40 => {
                if let Some(tint) = groups.next().and_then(ExtraTint::read) {
                    *(if what == 30 { &mut self.text } else { &mut self.back }) = tint;
                }
                None
            }
            100 => Some(format!("\x1b[>100{} q", self.told())),
            101 => Some(format!("\x1b[>101;30:{};40:{} q", self.text.written(), self.back.written())),
            _ => None,
        }
    }

    /// Runs of neighbours of one shape: that, the row, and the first and last column.
    fn runs(&self) -> impl Iterator<Item = (u8, usize, usize, usize)> + '_ {
        let runs = self.cells.chunks(self.size.columns.max(1)).enumerate().flat_map(|(row, cells)| {
            let mut column = 0;
            cells.chunk_by(|a, b| a == b).map(move |run| {
                column += run.len();
                (run[0], row + 1, column - run.len() + 1, column)
            })
        });
        runs.filter(|r| r.0 != 0)
    }

    /// Bytes that set them all in a terminal without any.
    pub(super) fn again(&self) -> String {
        let mut out = String::new();
        for (what, tint) in [(30, self.text), (40, self.back)].into_iter().filter(|t| t.1 != ExtraTint::Same) {
            let _ = write!(out, "\x1b[>{what};{} q", tint.written());
        }
        for (shape, row, from, to) in self.runs() {
            let _ = write!(out, "\x1b[>{shape};4:{row}:{from}:{row}:{to} q");
        }
        out
    }

    /// Where they are, neighbours of one shape as one.
    fn told(&self) -> String {
        let mut out = String::new();
        for (shape, row, from, to) in self.runs().take(MOST_TOLD) {
            let _ = if from == to { write!(out, ";{shape}:2:{row}:{from}") } else { write!(out, ";{shape}:4:{row}:{from}:{row}:{to}") };
        }
        out
    }
}
