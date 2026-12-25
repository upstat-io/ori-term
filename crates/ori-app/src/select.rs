//! Selecting text with the pointer. Places are stable line numbers, so a
//! selection stays on its text while output scrolls past.

use ori_render::screen::Mark;
use ori_vt::cell::{LineSize, Row};
use ori_vt::grid::Grid;
use ori_vt::palette::{Palette, Rgb, Slot};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::{Range, RangeInclusive};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Cell,
    Word,
    Line,
    /// A rectangle of cells.
    Block,
}

/// A place between two cells: the column is that of the cell to its right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub line: u64,
    pub column: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    unit: Unit,
    /// Which signs belong to a word, if not the usual ones.
    signs: Option<Arc<str>>,
    anchor: Place,
    head: Place,
    /// Where a word was taken hold of. All of that word stays in, whichever way it grows.
    held: Option<Place>,
    /// How its lines were when they were taken in. Output that changes them ends it.
    /// A long selection costs only what is new of it, or changed.
    lines: Vec<Seen>,
    /// The grid's when they were last found unchanged.
    revision: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Seen {
    stamp: Option<u64>,
    text: u64,
}

impl Selection {
    pub fn new(unit: Unit, at: Place, grid: &Grid) -> Self {
        Self::with_signs(unit, at, grid, None)
    }

    pub fn with_signs(unit: Unit, at: Place, grid: &Grid, signs: Option<Arc<str>>) -> Self {
        let at = beside_text(at, grid);
        let mut selection = Self { unit, signs, anchor: at, head: at, held: (unit == Unit::Word).then_some(at), lines: Vec::new(), revision: None };
        selection.extend(at, grid);
        selection
    }

    pub fn extend(&mut self, to: Place, grid: &Grid) {
        let before = self.range();
        if let Some(held) = self.held {
            let row = &*grid.line(held.line).unwrap_or_default();
            let word = word(row, held.column, self.signs.as_deref().unwrap_or(SIGNS));
            self.anchor.column = if to < held { word.end } else { word.start };
        }
        self.take(before, to, grid);
    }

    fn take(&mut self, before: RangeInclusive<u64>, to: Place, grid: &Grid) {
        let known = std::mem::take(&mut self.lines);
        self.head = beside_text(to, grid);
        let now = self.range();
        // Only lines at an end are cut by it; in a block all are.
        let inside = |range: &RangeInclusive<u64>, line| line > *range.start() && line < *range.end();
        let kept = |line| self.unit != Unit::Block && inside(&before, line) && inside(&now, line);
        let seen = |line: u64| known.get(line.wrapping_sub(*before.start()) as usize).filter(|_| kept(line)).copied();
        self.lines = now.clone().map(|line| seen(line).unwrap_or_else(|| self.see(line, grid))).collect();
        self.revision = None;
    }

    pub fn unit(&self) -> Unit {
        self.unit
    }

    /// Takes in what lies between two places.
    pub fn span(&mut self, from: Place, to: Place, grid: &Grid) {
        let before = self.range();
        self.held = None;
        self.anchor = beside_text(from, grid);
        self.take(before, to, grid);
    }

    pub fn text(&self, grid: &Grid) -> String {
        self.read(self.range(), grid)
    }

    pub fn still_holds(&mut self, grid: &Grid) -> bool {
        if self.revision == Some(grid.revision()) {
            return true;
        }
        for (index, line) in self.range().enumerate() {
            if self.lines[index].stamp != grid.stamp(line) {
                let now = self.see(line, grid);
                if now.text != self.lines[index].text {
                    return false;
                }
                self.lines[index] = now;
            }
        }
        self.revision = Some(grid.revision());
        true
    }

    pub fn start(&self) -> Place {
        self.anchor.min(self.head)
    }

    fn range(&self) -> RangeInclusive<u64> {
        self.anchor.min(self.head).line..=self.anchor.max(self.head).line
    }

    fn see(&self, line: u64, grid: &Grid) -> Seen {
        let mut hasher = DefaultHasher::new();
        (self.read(line..=line, grid), self.flows(line, grid)).hash(&mut hasher);
        Seen { stamp: grid.stamp(line), text: hasher.finish() }
    }

    /// Whether a line goes on below: it was cut by the width, not by a new line.
    fn flows(&self, line: u64, grid: &Grid) -> bool {
        self.unit != Unit::Block && self.columns(line, grid).end >= grid.size().columns && grid.line(line).is_some_and(|row| row.wrapped)
    }

    /// The columns selected on a line.
    fn columns(&self, line: u64, grid: &Grid) -> Range<usize> {
        let width = grid.size().columns;
        let (start, end) = (self.anchor.min(self.head), self.anchor.max(self.head));
        if !(start.line..=end.line).contains(&line) {
            return 0..0;
        }
        let row = &*grid.line(line).unwrap_or_default();
        let (mut from, mut to) = match self.unit {
            Unit::Block => {
                // A rectangle on the screen, where large letters are as wide as two others.
                let across = |place: Place| place.column * grid.line(place.line).map_or(1, |row| breadth(&row));
                let (anchor, head, own) = (across(self.anchor), across(self.head), breadth(row));
                (anchor.min(head) / own, anchor.max(head).div_ceil(own))
            }
            Unit::Line => (0, width),
            Unit::Cell | Unit::Word => (if line == start.line { start.column } else { 0 }, if line == end.line { end.column } else { width }),
        };
        if self.unit == Unit::Word {
            let signs = self.signs.as_deref().unwrap_or(SIGNS);
            if line == start.line {
                from = word(row, from, signs).start;
            }
            if line == end.line {
                // At a boundary, the word is the one before, unless it is empty.
                to = word(row, if (end.line, to) > (start.line, start.column) { to.saturating_sub(1) } else { to }, signs).end;
            }
        }
        // A part of a wide character cannot be selected.
        if from < to {
            from = row.piece(from).start;
            to = row.piece(to - 1).end;
        }
        from..to.min(width)
    }

    fn read(&self, lines: RangeInclusive<u64>, grid: &Grid) -> String {
        let last = *lines.end();
        let mut out = String::new();
        for line in lines {
            let Some(row) = grid.line(line) else { continue };
            let columns = self.columns(line, grid);
            let text = row.text(columns.start.min(row.len())..columns.end.min(row.len()));
            let flows = self.flows(line, grid);
            out += if flows { &text } else { text.trim_end_matches(' ') };
            if line < last && !flows {
                out.push('\n');
            }
        }
        out
    }

    /// Without colours it exchanges those of the text.
    pub fn marks(&self, lines: Range<u64>, grid: &Grid, text: Option<Rgb>, back: impl Into<Option<Rgb>>) -> Vec<Mark> {
        let back = back.into();
        let mark = |line| Mark { line, columns: self.columns(line, grid), text, back, under: None };
        lines.map(mark).filter(|m| !m.columns.is_empty()).collect()
    }
}

/// The colours of selected text and its ground. A program that lets both follow the text wants
/// them exchanged, which is what none of either stands for.
pub fn colors(palette: &Palette) -> (Option<Rgb>, Option<Rgb>) {
    let (text, back) = (palette.get(Slot::SelectionForeground), palette.get(Slot::SelectionBackground));
    if text.is_none() && palette.is_dynamic(Slot::SelectionBackground) {
        return (None, None);
    }
    (text, back.or_else(|| palette.told(Slot::Foreground)))
}

/// The place itself, or on a lower row of large text the one above it in the first row, which
/// is where the text is.
fn beside_text(at: Place, grid: &Grid) -> Place {
    let row = grid.line(at.line).unwrap_or_default();
    let below = |column: usize| row.bit(column).map(|b| b.row as u64);
    let below = below(at.column).or_else(|| below(at.column.checked_sub(1)?)).unwrap_or(0);
    let line = at.line.checked_sub(below).filter(|l| *l >= grid.numbers().start);
    Place { line: line.unwrap_or(at.line), ..at }
}

/// What paths, addresses and options are made of.
pub const SIGNS: &str = "_-./~:@%+#?&=";

/// How many cells wide its letters are.
fn breadth(row: &Row) -> usize {
    if row.size() == LineSize::Ordinary { 1 } else { 2 }
}

/// The word, run of blanks or run of symbols around a column.
fn word(row: &Row, column: usize, signs: &str) -> Range<usize> {
    let class = |column: usize| match row.letter(column) {
        ' ' | '\0' => 0,
        c if c.is_alphanumeric() || signs.contains(c) => 1,
        _ => 2,
    };
    let kind = class(column);
    let start = (0..column).rev().take_while(|c| class(*c) == kind).last().unwrap_or(column);
    let end = (column..row.len()).take_while(|c| class(*c) == kind).last().map_or(column, |c| c + 1);
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::Terminal;
    use ori_vt::grid::Size;

    fn select(terminal: &Terminal, unit: Unit, from: (u64, usize), to: (u64, usize)) -> Selection {
        let place = |(line, column)| Place { line, column };
        let mut s = Selection::new(unit, place(from), terminal.grid());
        s.extend(place(to), terminal.grid());
        s
    }

    fn terminal(text: &str) -> Terminal {
        let mut t = Terminal::new(Size { rows: 4, columns: 12 }, 100);
        t.advance(text.as_bytes());
        t
    }

    #[test]
    fn a_selection_can_exchange_the_colours_of_its_text() {
        let of = |input: &str| colors(terminal(input).palette());
        let usual = Palette::default().get(Slot::Foreground);
        assert_eq!(of(""), (None, usual), "something shows it even without a theme");
        assert_eq!(of("\x1b]21;selection_background=#010203;selection_foreground=#040506\x07"), (Some([4, 5, 6]), Some([1, 2, 3])));
        assert_eq!(of("\x1b]21;selection_background=;selection_foreground=\x07"), (None, None));
        assert_eq!(of("\x1b]21;selection_background=#010203;selection_foreground=\x07"), (None, Some([1, 2, 3])));
        assert_eq!(of("\x1b]21;selection_background=;selection_foreground=#040506\x07"), (Some([4, 5, 6]), usual));
    }

    #[test]
    fn each_unit_takes_what_it_should() {
        let t = terminal("ls ~/a.txt  x\r\n漢字 (ok)\r\nend");
        let text = |unit, from, to| select(&t, unit, from, to).text(t.grid());
        assert_eq!(text(Unit::Cell, (0, 3), (0, 6)), "~/a");
        assert_eq!(text(Unit::Cell, (0, 6), (0, 3)), "~/a");
        assert_eq!(text(Unit::Word, (0, 5), (0, 5)), "~/a.txt");
        assert_eq!(text(Unit::Word, (0, 1), (0, 5)), "ls ~/a.txt");
        // The word where it began stays whole on the way back.
        assert_eq!(text(Unit::Word, (0, 3), (0, 1)), "ls ~/a.txt");
        assert_eq!(text(Unit::Word, (0, 5), (0, 0)), "ls ~/a.txt");
        // The first line was cut by the width and is one line still.
        assert_eq!(text(Unit::Line, (0, 5), (1, 0)), "ls ~/a.txt  x");
        assert_eq!(text(Unit::Cell, (2, 1), (2, 3)), "漢字");
        assert_eq!(text(Unit::Block, (2, 5), (3, 8)), "(ok\n");
        assert_eq!(text(Unit::Cell, (2, 5), (3, 3)), "(ok)\nend");
    }

    #[test]
    fn the_signs_of_a_word_can_be_others() {
        let t = terminal("a-b/c=d");
        let text = |signs: &str| Selection::with_signs(Unit::Word, Place { line: 0, column: 2 }, t.grid(), Some(signs.into())).text(t.grid());
        assert_eq!([text(SIGNS), text("-"), text(""), text("/-")], ["a-b/c=d", "a-b", "b", "a-b/c"]);
    }

    #[test]
    fn large_text_is_taken_by_any_of_its_rows() {
        let t = terminal("\x1b]66;s=2;Big\x07 b\r\n\r\nend");
        let text = |unit, from, to| select(&t, unit, from, to).text(t.grid());
        assert_eq!(text(Unit::Cell, (0, 1), (0, 3)), "Bi");
        assert_eq!(text(Unit::Cell, (1, 1), (1, 3)), "Bi");
        assert_eq!(text(Unit::Word, (1, 3), (1, 3)), "Big");
        assert_eq!(text(Unit::Line, (1, 0), (1, 0)), "Big b");
    }

    #[test]
    fn a_selection_follows_its_text_and_ends_when_that_changes() {
        let mut t = terminal("one\r\ntwo\r\n");
        let mut s = select(&t, Unit::Word, (0, 0), (0, 0));
        t.advance("more\r\n".repeat(9).as_bytes());
        assert!(s.still_holds(t.grid()));
        assert!(t.grid().number(0) > 0);
        let mut visible = select(&t, Unit::Word, (t.grid().number(0), 0), (t.grid().number(0), 0));
        t.advance(b"\x1b[Hless");
        assert!(!visible.still_holds(t.grid()) && s.still_holds(t.grid()));
        assert_eq!(s.marks(0..3, t.grid(), None, [1; 3]), [Mark { line: 0, columns: 0..3, text: None, back: Some([1; 3]), under: None }]);
    }

    #[test]
    fn a_long_selection_drawn_step_by_step_is_the_one_drawn_at_once() {
        let mut t = Terminal::new(Size { rows: 4, columns: 12 }, 1000);
        (0..500).for_each(|n| t.advance(format!("line {n} that goes on\r\n").as_bytes()));
        for unit in [Unit::Cell, Unit::Word, Unit::Line, Unit::Block] {
            let mut steps = select(&t, unit, (300, 3), (300, 3));
            for to in [(302, 5), (400, 2), (350, 9), (299, 1), (100, 4), (301, 7), (420, 6)] {
                steps.extend(Place { line: to.0, column: to.1 }, t.grid());
                let whole = select(&t, unit, (300, 3), to);
                assert_eq!((steps.text(t.grid()), &steps.lines), (whole.text(t.grid()), &whole.lines), "{unit:?} {to:?}");
                assert!(steps.still_holds(t.grid()));
            }
        }
    }

    #[test]
    fn a_line_written_again_the_same_keeps_the_selection() {
        let mut t = terminal("one\r\ntwo\r\n");
        let mut s = select(&t, Unit::Cell, (0, 0), (1, 3));
        t.advance(b"\x1b[Hone\r\ntwo");
        assert!(s.still_holds(t.grid()) && s.still_holds(t.grid()));
        t.advance(b"\x1b[2;1HTwo");
        assert!(!s.still_holds(t.grid()));
    }
}
