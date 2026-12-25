//! Where a step of the keyboard leads in the text: by cells, words, lines, prompts and
//! views. Lines that are put away are stepped over.

use crate::marks;
use crate::select::Place;
use ori_render::folds::Folds;
use ori_vt::cell::{Flags, Row};
use ori_vt::grid::Grid;
use serde::Deserialize;
use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    WordEnd,
    LongLeft,
    LongRight,
    LongEnd,
    LineStart,
    LineText,
    LineEnd,
    ParagraphUp,
    ParagraphDown,
    PromptUp,
    PromptDown,
    Bracket,
    HalfUp,
    HalfDown,
    PageUp,
    PageDown,
    ViewTop,
    ViewMiddle,
    ViewBottom,
    Top,
    Bottom,
}

pub const STEPS: [&str; 27] = [
    "left", "right", "up", "down", "word_left", "word_right", "word_end", "long_left", "long_right", "long_end", "line_start", "line_text", "line_end", "paragraph_up", "paragraph_down", "prompt_up",
    "prompt_down", "bracket", "half_up", "half_down", "page_up", "page_down", "view_top", "view_middle", "view_bottom", "top", "bottom",
];

/// What the text is seen through.
#[derive(Clone, Copy)]
pub struct Sight<'a> {
    pub grid: &'a Grid,
    pub folds: &'a Folds,
    /// The first line of the view.
    pub first: u64,
    /// The last line that a program has written to, or stands on.
    pub last: u64,
}

/// The kind of a cell: what follows one of its own kind is of the same word.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Blank,
    Word,
    Sign,
}

/// Goes over cells one by one, and keeps the row it is in.
struct Walk<'a> {
    sight: Sight<'a>,
    row: Cow<'a, Row>,
    at: Place,
    /// Whether signs count as letters.
    long: bool,
}

impl<'a> Walk<'a> {
    fn new(sight: Sight<'a>, at: Place, long: bool) -> Self {
        Self { sight, row: sight.grid.line(at.line).unwrap_or_default(), at, long }
    }

    fn class(&self) -> Class {
        // All cells of a character are what the first is.
        match self.row.letter(self.at.column) {
            ' ' | '\0' => Class::Blank,
            c if self.long || c.is_alphanumeric() || c == '_' => Class::Word,
            _ => Class::Sign,
        }
    }

    fn put(&mut self, line: u64, column: usize) {
        if line != self.at.line {
            self.row = self.sight.grid.line(line).unwrap_or_default();
        }
        self.at = Place { line, column };
    }

    /// One cell on or back. False at the end of all text. Says too whether the line has
    /// ended in between, which ends a word.
    fn go(&mut self, on: bool) -> Option<bool> {
        let Sight { grid, folds, last, .. } = self.sight;
        if on {
            if self.at.column + 1 < length(&self.row) {
                self.at.column += 1;
                return Some(false);
            }
            let next = folds.down(self.at.line, 1);
            let cut = grid.goes_on(self.at.line);
            (next <= last).then(|| self.put(next, 0))?;
            Some(!cut)
        } else {
            if self.at.column > 0 {
                self.at.column -= 1;
                return Some(false);
            }
            let before = folds.up(self.at.line, 1);
            (before < self.at.line && before >= grid.numbers().start).then(|| self.put(before, 0))?;
            self.at.column = length(&self.row).saturating_sub(1);
            Some(!grid.goes_on(before))
        }
    }
}

/// How many cells of a row have something in them, or stand before one that has. Those that
/// large letters leave no room for do not count.
fn length(row: &Row) -> usize {
    row.cells()[..row.size().columns(row.len()).min(row.len())].iter().rposition(|c| !matches!(c.ch, ' ' | '\0') || c.flags.has(Flags::SPACER)).map_or(0, |c| c + 1)
}

/// To where the next word begins.
fn word_right(mut walk: Walk) -> Place {
    let class = walk.class();
    let mut left = class == Class::Blank;
    while let Some(ended) = walk.go(true) {
        left |= ended || walk.class() != class;
        if left && walk.class() != Class::Blank {
            break;
        }
    }
    walk.at
}

/// To the first cell of a word, or its last.
fn word_edge(mut walk: Walk, on: bool) -> Place {
    // The other cells of a wide character are none to stop at.
    if on {
        walk.at.column = walk.row.piece(walk.at.column).end - 1;
    }
    // Out of this one if it is at its edge already, then to the far edge of the next.
    let mut edge = None;
    while walk.go(on).is_some() {
        if walk.class() != Class::Blank {
            edge = Some((walk.at, walk.class()));
            break;
        }
    }
    let Some((mut at, class)) = edge else { return walk.at };
    while let Some(ended) = walk.go(on) {
        if ended || walk.class() != class {
            break;
        }
        at = walk.at;
    }
    at
}

const BRACKETS: [(char, char); 4] = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')];
/// Cells to look through for the other bracket.
const FAR: usize = 1 << 20;

/// To the bracket that belongs to the one here, or to the first that follows in the row.
fn bracket(mut walk: Walk) -> Option<Place> {
    let sign = |walk: &Walk| walk.row.cells().get(walk.at.column).map_or(' ', |c| c.ch);
    let pair = |c: char| BRACKETS.iter().find(|b| b.0 == c || b.1 == c);
    let line = walk.at.line;
    while pair(sign(&walk)).is_none() {
        walk.go(true).filter(|_| walk.at.line == line)?;
    }
    let own = sign(&walk);
    let (open, close) = *pair(own)?;
    let mut depth = 1;
    for _ in 0..FAR {
        walk.go(own == open)?;
        let here = sign(&walk);
        if here == own {
            depth += 1;
        } else if here == open || here == close {
            depth -= 1;
        }
        if depth == 0 {
            return Some(walk.at);
        }
    }
    None
}

fn is_blank(grid: &Grid, line: u64) -> bool {
    grid.line(line).is_none_or(|r| length(&r) == 0)
}

/// The next blank line after text, or the end.
fn paragraph(sight: Sight, line: u64, on: bool) -> u64 {
    let (start, mut line, mut text) = (sight.grid.numbers().start, line, !is_blank(sight.grid, line));
    loop {
        let next = if on { sight.folds.down(line, 1).min(sight.last) } else { sight.folds.up(line, 1).max(start) };
        if next == line {
            return line;
        }
        line = next;
        match (is_blank(sight.grid, line), text) {
            (true, true) => return line,
            (blank, _) => text |= !blank,
        }
    }
}

/// Where a step leads. `wish` is the column that steps up and down try to keep.
pub fn step(sight: Sight, at: Place, wish: usize, step: Step) -> (Place, usize) {
    let Sight { grid, folds, first, last } = sight;
    let (rows, start) = (grid.size().rows as u64, grid.numbers().start);
    let width = grid.size().columns;
    let walk = |long| Walk::new(sight, at, long);
    let to = |line: u64| (Place { line: folds.shown(line.clamp(start, last)), column: wish }, wish);
    let set = |place: Place| (place, place.column);
    let bottom = folds.down(first, rows - 1);
    let row = grid.line(at.line).unwrap_or_default();
    match step {
        // A line that was cut by the width goes on in the next row.
        Step::Left if at.column == 0 && at.line > start && grid.goes_on(at.line - 1) => set(Place { line: at.line - 1, column: width - 1 }),
        Step::Left => {
            set(Place { column: at.column.checked_sub(1).map_or(0, |c| row.piece(c).start), ..at })
        }
        Step::Right => {
            match row.piece(at.column).end {
                column if column < width => set(Place { column, ..at }),
                _ if grid.goes_on(at.line) && at.line < last => set(Place { line: at.line + 1, column: 0 }),
                _ => set(at),
            }
        }
        Step::Up => to(folds.up(at.line, 1)),
        Step::Down => to(folds.down(at.line, 1)),
        Step::HalfUp => to(folds.up(at.line, rows / 2)),
        Step::HalfDown => to(folds.down(at.line, rows / 2)),
        Step::PageUp => to(folds.up(at.line, rows)),
        Step::PageDown => to(folds.down(at.line, rows)),
        Step::ViewTop => to(first),
        Step::ViewMiddle => to(folds.down(first, rows / 2)),
        Step::ViewBottom => to(bottom),
        Step::WordLeft => set(word_edge(walk(false), false)),
        Step::WordRight => set(word_right(walk(false))),
        Step::WordEnd => set(word_edge(walk(false), true)),
        Step::LongLeft => set(word_edge(walk(true), false)),
        Step::LongRight => set(word_right(walk(true))),
        Step::LongEnd => set(word_edge(walk(true), true)),
        Step::LineStart => set(Place { column: 0, ..at }),
        Step::LineText => set(Place { column: row.cells().iter().position(|c| !matches!(c.ch, ' ' | '\0')).unwrap_or(0), ..at }),
        // Up and down go on along the ends.
        Step::LineEnd => (Place { column: length(&row).saturating_sub(1), ..at }, usize::MAX),
        Step::ParagraphUp => set(Place { line: paragraph(sight, at.line, false), column: 0 }),
        Step::ParagraphDown => set(Place { line: paragraph(sight, at.line, true), column: 0 }),
        Step::PromptUp => set(marks::next(grid, at.line, -1).map_or(at, |line| Place { line, column: 0 })),
        Step::PromptDown => set(marks::next(grid, at.line, 1).map_or(at, |line| Place { line, column: 0 })),
        Step::Bracket => set(bracket(walk(false)).unwrap_or(at)),
        Step::Top => set(Place { line: folds.shown(start), column: 0 }),
        Step::Bottom => set(Place { line: folds.shown(last), column: 0 }),
    }
}

/// A place that has a cell: up and down keep a column that not every row reaches.
pub fn within(grid: &Grid, at: Place) -> Place {
    let row = grid.line(at.line).unwrap_or_default();
    let column = at.column.min(length(&row).saturating_sub(1));
    Place { column: row.piece(column).start, ..at }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::Terminal;
    use ori_vt::grid::Size;

    #[test]
    fn the_caret_stays_on_the_large_letters_that_show() {
        let t = terminal(2, 10, "abcdefghij\x1b#6");
        assert_eq!(within(t.grid(), Place { line: 0, column: 9 }), Place { line: 0, column: 4 });
        assert_eq!(length(&Row::default()), 0);
    }

    fn terminal(rows: usize, columns: usize, text: &str) -> Terminal {
        let mut t = Terminal::new(Size { rows, columns }, 100);
        t.advance(text.as_bytes());
        t
    }

    fn sight(t: &Terminal) -> Sight<'_> {
        Sight { grid: t.grid(), folds: Folds::NONE, first: t.grid().number(0), last: t.grid().number(t.cursor().row) }
    }

    /// The places that one step after another leads to, until it leads nowhere.
    fn walk(sight: Sight, from: (u64, usize), by: Step) -> Vec<(u64, usize)> {
        let (mut at, mut wish, mut all) = (Place { line: from.0, column: from.1 }, from.1, Vec::new());
        loop {
            let (to, keeps) = step(sight, at, wish, by);
            let to = within(sight.grid, to);
            if to == at || all.len() > 50 {
                return all;
            }
            all.push((to.line, to.column));
            (at, wish) = (to, keeps);
        }
    }

    #[test]
    fn words_are_those_of_vi() {
        let t = terminal(4, 30, "ls -la  src/a_b.rs\r\n\r\n  漢字 x");
        let s = sight(&t);
        assert_eq!(walk(s, (0, 0), Step::WordRight), [(0, 3), (0, 4), (0, 8), (0, 11), (0, 12), (0, 15), (0, 16), (2, 2), (2, 7)]);
        assert_eq!(walk(s, (0, 0), Step::LongRight), [(0, 3), (0, 8), (2, 2), (2, 7)]);
        assert_eq!(walk(s, (0, 0), Step::WordEnd), [(0, 1), (0, 3), (0, 5), (0, 10), (0, 11), (0, 14), (0, 15), (0, 17), (2, 4), (2, 7)]);
        assert_eq!(walk(s, (2, 7), Step::WordLeft), [(2, 2), (0, 16), (0, 15), (0, 12), (0, 11), (0, 8), (0, 4), (0, 3), (0, 0)]);
        assert_eq!(walk(s, (2, 7), Step::LongLeft), [(2, 2), (0, 8), (0, 3), (0, 0)]);
    }

    #[test]
    fn a_large_letter_is_one_step() {
        let t = terminal(4, 20, "a\x1b]66;s=2;Big\x07 b\r\n\r\n");
        let s = sight(&t);
        assert_eq!(walk(s, (0, 0), Step::Right)[..4], [(0, 1), (0, 3), (0, 5), (0, 7)]);
        assert_eq!(walk(s, (0, 7), Step::Left), [(0, 5), (0, 3), (0, 1), (0, 0)]);
        assert_eq!(walk(s, (0, 0), Step::WordRight)[0], (0, 8));
        assert_eq!(walk(s, (1, 1), Step::Right)[..2], [(1, 3), (1, 5)]);
    }

    #[test]
    fn a_line_cut_by_the_width_is_one_line_for_words_and_cells() {
        let t = terminal(4, 5, "ab cdefg h\r\nij");
        let s = sight(&t);
        assert_eq!(walk(s, (0, 0), Step::WordRight), [(0, 3), (1, 4), (2, 0), (2, 1)]);
        assert_eq!(walk(s, (0, 3), Step::Right), [(0, 4), (1, 0), (1, 1), (1, 2), (1, 3), (1, 4)]);
        assert_eq!(walk(s, (1, 1), Step::Left)[..3], [(1, 0), (0, 4), (0, 3)]);
    }

    #[test]
    fn up_and_down_keep_their_column_and_step_over_folds() {
        let t = terminal(9, 9, "abcdef\r\nab\r\nabcd\r\n漢字漢\r\nabcdef");
        let s = sight(&t);
        assert_eq!(walk(s, (0, 5), Step::Down), [(1, 1), (2, 3), (3, 4), (4, 5)]);
        assert_eq!(walk(Sight { folds: &Folds::new(Some(1..4)), ..s }, (0, 5), Step::Down), [(1, 1), (4, 5)]);
        let (end, wish) = step(s, Place { line: 0, column: 0 }, 0, Step::LineEnd);
        assert_eq!((end.column, within(s.grid, step(s, end, wish, Step::Down).0).column), (5, 1));
    }

    #[test]
    fn brackets_paragraphs_and_ends() {
        let t = terminal(9, 20, "f(a[1], (b))\r\n{\r\n  x\r\n}\r\n\r\n\r\nend");
        let s = sight(&t);
        let one = |line, column, by| within(s.grid, step(s, Place { line, column }, column, by).0);
        assert_eq!((one(0, 0, Step::Bracket), one(0, 11, Step::Bracket)), (Place { line: 0, column: 11 }, Place { line: 0, column: 1 }));
        assert_eq!((one(0, 5, Step::Bracket), one(1, 0, Step::Bracket)), (Place { line: 0, column: 3 }, Place { line: 3, column: 0 }));
        assert_eq!(one(2, 2, Step::Bracket), Place { line: 2, column: 2 });
        assert_eq!((one(0, 3, Step::ParagraphDown).line, one(4, 0, Step::ParagraphDown).line, one(6, 0, Step::ParagraphUp).line, one(4, 0, Step::ParagraphUp).line), (4, 6, 5, 0));
        assert_eq!((one(2, 0, Step::LineText).column, one(0, 3, Step::Top), one(0, 3, Step::Bottom).line), (2, Place { line: 0, column: 0 }, 6));
    }

    #[test]
    fn every_step_has_its_name() {
        for name in STEPS {
            assert!(Step::deserialize(serde::de::value::StrDeserializer::<serde::de::value::Error>::new(name)).is_ok(), "{name}");
        }
    }
}
