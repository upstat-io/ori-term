//! Lines on the edges of cells, as DECterm draws them (DECDRLBR, DECERLBRP, DECERLBRA). Letters
//! are written and erased beneath them, and they move only with their row.

use super::{Machine, Screen, Terminal};
use crate::parser::Params;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::ops::Range;

const BELOW: u8 = 1;
const RIGHT: u8 = 2;
const ABOVE: u8 = 4;
const LEFT: u8 = 8;

impl Machine {
    /// Which rows and columns the numbers name after the first: column, width, row and height.
    fn ruled_place(&self, p: &Params) -> Option<(Range<usize>, Range<usize>)> {
        let size = self.size();
        let part = |at: usize, all: usize| {
            let start = p.count(at) - 1;
            start..(start + p.count(at + 1)).min(all)
        };
        let (columns, rows) = (part(1, size.columns), part(3, size.rows));
        (!rows.is_empty() && !columns.is_empty()).then_some((rows, columns))
    }

    /// Draws or erases lines on the edges of a rectangle.
    pub(super) fn rule(&mut self, p: &Params, draws: bool) {
        let Some((rows, columns)) = self.ruled_place(p) else { return };
        // An edge beyond the screen is not there, rather than at its border.
        let (last_row, last_column) = (p.count(3) + p.count(4) - 2, p.count(1) + p.count(2) - 2);
        let wanted = |edge: u8, there: bool| if there { p.get(0, 0) as u8 & edge } else { 0 };
        for row in rows.clone() {
            let across = wanted(ABOVE, row == rows.start) | wanted(BELOW, row == last_row);
            self.change_edges(row, columns.clone(), |column| {
                let edges = across | wanted(LEFT, column == columns.start) | wanted(RIGHT, column == last_column);
                if draws { (edges, 0) } else { (0, edges) }
            });
        }
    }

    pub(super) fn erase_ruled(&mut self, p: &Params) {
        match p.get(0, 0) {
            0 | 1 => self.erase_all_ruled(),
            2 => {
                if let Some((rows, columns)) = self.ruled_place(p) {
                    rows.for_each(|row| self.change_edges(row, columns.clone(), |_| (0, u8::MAX)));
                }
            }
            _ => {}
        }
    }

    pub(super) fn erase_all_ruled(&mut self) {
        let first = self.screen().grid.number(0);
        let lines: Vec<_> = self.screen().ruled.0.range(first as i64..).map(|(line, _)| *line as u64 - first).collect();
        for row in lines {
            self.change_edges(row as usize, 0..self.size().columns, |_| (0, u8::MAX));
        }
    }

    /// Adds edges to cells of a row and takes others away, as told for each column.
    fn change_edges(&mut self, row: usize, columns: Range<usize>, change: impl Fn(usize) -> (u8, u8)) {
        let screen = self.screen_mut();
        let line = screen.grid.number(row) as i64;
        let known = screen.ruled.0.get(&line);
        let mut edges = known.cloned().unwrap_or_default();
        edges.resize(edges.len().max(columns.end), 0);
        for column in columns {
            let (more, less) = change(column);
            edges[column] = (edges[column] | more) & !less;
        }
        while edges.pop_if(|e| *e == 0).is_some() {}
        if edges[..] == *known.map_or(&[][..], |k| k) {
            return;
        }
        if edges.is_empty() {
            screen.ruled.0.remove(&line);
        } else {
            screen.ruled.0.insert(line, edges);
        }
        // Whoever draws the row looks at it again.
        screen.grid.row_for_text(row);
    }
}

/// The edges of each column by the number of the line. Beside the rows, as hardly any program
/// draws some and every line that is printed would pay for them.
#[derive(Debug, Default)]
pub(super) struct Ruled(BTreeMap<i64, Vec<u8>>);

impl Ruled {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn edges(&self, line: u64) -> &[u8] {
        self.0.get(&(line as i64)).map_or(&[], |e| e)
    }

    /// The lines that have some, for whoever moves the rows.
    pub fn rows(&self) -> impl Iterator<Item = i64> {
        self.0.keys().copied()
    }

    /// Takes the same as `rows`, where they are now, and the numbers of all rows there are.
    pub fn resettle(&mut self, now: &[i64], all: Range<u64>) {
        let known = std::mem::take(&mut self.0);
        for ((_, edges), line) in known.into_iter().zip(now).filter(|(_, line)| (all.start as i64..all.end as i64).contains(line)) {
            self.0.entry(*line).or_insert(edges);
        }
    }

    /// Moves what is in some lines, and drops what then is not.
    pub fn scroll(&mut self, lines: Range<u64>, by: i64) {
        let lines = lines.start as i64..lines.end as i64;
        let moved: Vec<_> = self.0.extract_if(lines.clone(), |_, _| true).collect();
        self.0.extend(moved.into_iter().map(|(line, edges)| (line + by, edges)).filter(|(line, _)| lines.contains(line)));
    }

    /// Gives all lines from one on other numbers.
    pub fn renumber(&mut self, from: u64, by: u64) {
        let moved = self.0.split_off(&(from as i64));
        self.0.extend(moved.into_iter().map(|(line, edges)| (line + by as i64, edges)));
    }

    pub fn forget_before(&mut self, first: u64) {
        self.0 = self.0.split_off(&(first as i64));
    }
}

impl Screen {
    /// The bytes that draw the lines of the screen on another.
    pub(super) fn ruled_again(&self, out: &mut dyn Write) {
        for row in 0..self.grid.size().rows {
            let edges = self.ruled.edges(self.grid.number(row));
            for edge in [BELOW, RIGHT, ABOVE, LEFT] {
                let mut column = 0;
                while column < edges.len() {
                    let has = |at: &usize| edges[*at] & edge != 0;
                    // Only those above and below go on through several cells.
                    let most = if edge & (ABOVE | BELOW) != 0 { edges.len() } else { column + 1 };
                    let count = (column..most).take_while(has).count();
                    if count > 0 {
                        let _ = write!(out, "\x1b[{edge};{};{count};{},r", column + 1, row + 1);
                    }
                    column += count.max(1);
                }
            }
        }
    }
}

impl Terminal {
    /// The lines on the edges of the cells of a line, by column: 1 below, 2 to the right, 4
    /// above, 8 to the left. None has any beyond the last column told.
    pub fn edges(&self, line: u64) -> &[u8] {
        self.state.view().ruled.edges(line)
    }
}
