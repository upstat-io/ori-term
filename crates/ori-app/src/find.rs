//! Finding text in what a terminal holds. A line that was cut by the width is one line
//! here. The scrollback is gone through once, a little at a time, and of that only the
//! number of matches in each block of rows is kept: a letter may be there a million
//! times. What is on the screen may change, so it is looked at again whenever it did.

use crate::choice::words;
use crate::select::Place;
use ori_vt::cell::{Flags, Row};
use ori_vt::grid::Grid;
use regex::{Regex, RegexBuilder};
use std::collections::VecDeque;
use std::ops::Range;
use std::time::Instant;

words! {
    /// Whether capital letters are told from small ones.
    pub enum Case {
        /// If there is a capital among what is looked for.
        Smart = "smart",
        Always = "always",
        Never = "never",
    }
}

/// Rows that are counted together.
const BLOCK: u64 = 256;

/// What was found in one of them: how much, and in which of its rows, a bit for each. What
/// stands further on in a line that is longer than the block counts for its last row.
#[derive(Debug, Clone, Copy, Default)]
struct Counted {
    count: u32,
    rows: [u64; (BLOCK / 64) as usize],
}

impl Counted {
    fn add(&mut self, row: u64) {
        let row = row.min(BLOCK - 1);
        self.count += 1;
        self.rows[(row / 64) as usize] |= 1 << (row % 64);
    }

    /// Whether something was found in some of its rows.
    fn any(&self, rows: Range<u64>) -> bool {
        self.rows.iter().zip(0..).any(|(bits, n)| {
            let (from, to) = (rows.start.saturating_sub(n * 64).min(64), rows.end.saturating_sub(n * 64).min(64));
            from < to && (bits >> from) << (64 - (to - from)) != 0
        })
    }
}

/// No line is longer than this many rows. A program can print without end and never
/// begin a new one, and what has not ended is looked at again whenever it grows.
const LONGEST: u64 = 1024;

/// What a pattern may take up when it is made ready.
const MOST_BYTES: usize = 1 << 20;

/// Where something was found: from one place between two cells to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub start: Place,
    pub end: Place,
}

impl Match {
    /// The columns it takes on a row.
    pub fn columns(&self, line: u64, width: usize) -> Range<usize> {
        if !(self.start.line..=self.end.line).contains(&line) {
            return 0..0;
        }
        (if line == self.start.line { self.start.column } else { 0 })..(if line == self.end.line { self.end.column } else { width })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// Up, to what was printed before.
    Older,
    Newer,
}

/// What a search says so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    Found(Match),
    Nothing,
    /// Not all that lies that way was looked at yet.
    Unknown,
}

/// What makes the numbers of rows mean something else when it changes.
type Ground = (bool, usize);

pub struct Find {
    pattern: Regex,
    ground: Option<Ground>,
    /// Matches in each block of rows from `first` on, by the row their line begins in.
    counts: VecDeque<Counted>,
    first: u64,
    /// The first row there was when the oldest block was counted.
    oldest: u64,
    counted: usize,
    /// Those after all blocks.
    tail: Vec<Match>,
    revision: Option<u64>,
    done: bool,
}

/// One line of text and where each of its rows begins in it.
#[derive(Default)]
pub struct Text {
    pub all: String,
    rows: Vec<(u64, usize)>,
}

fn begins(grid: &Grid, line: u64) -> bool {
    line.is_multiple_of(LONGEST) || line <= grid.numbers().start || !grid.goes_on(line - 1)
}

/// The row that the line of a row begins in.
fn head(grid: &Grid, line: u64) -> u64 {
    (0..=line).rev().find(|l| begins(grid, *l)).unwrap_or(0)
}

/// The column after `bytes` of a row's text.
fn column(row: &Row, bytes: usize) -> usize {
    let mut past = 0;
    for (column, cell) in row.cells().iter().enumerate() {
        if cell.flags.has(Flags::SPACER) || cell.flags.has(Flags::WRAP_SPACER) {
            continue;
        }
        if past >= bytes {
            return column;
        }
        past += row.extra(column).and_then(|e| e.cluster.as_deref()).map_or(cell.ch.len_utf8(), str::len);
    }
    row.len()
}

impl Text {
    /// Reads the line that begins in a row, and says where the next one does.
    fn read(&mut self, grid: &Grid, line: u64) -> u64 {
        self.all.clear();
        self.rows.clear();
        for number in line.. {
            self.rows.push((number, self.all.len()));
            if !grid.read(number, &mut self.all).unwrap_or(false) || (number + 1).is_multiple_of(LONGEST) {
                return number + 1;
            }
        }
        line + 1
    }

    /// The whole line that a row is part of.
    pub fn around(grid: &Grid, line: u64) -> Self {
        let mut text = Self::default();
        text.read(grid, head(grid, line));
        text
    }

    /// Where a stretch of it stands.
    pub fn span(&self, grid: &Grid, bytes: Range<usize>) -> Match {
        Match { start: self.place(grid, bytes.start, false), end: self.place(grid, bytes.end, true) }
    }

    /// The row that a byte of it stands in.
    fn row(&self, byte: usize) -> u64 {
        self.rows[self.rows.partition_point(|r| r.1 <= byte).max(1) - 1].0
    }

    fn place(&self, grid: &Grid, byte: usize, end: bool) -> Place {
        // Where one row ends and the next begins, an end belongs to the first.
        let row = self.rows.partition_point(|r| if end { r.1 < byte } else { r.1 <= byte }).max(1) - 1;
        let (line, from) = self.rows[row];
        let to = self.rows.get(row + 1).map_or(self.all.len(), |r| r.1);
        let plain = self.all[from..to].is_ascii();
        // Characters beyond ASCII take more bytes or columns than one.
        let column = if plain { byte - from } else { grid.line(line).map_or(0, |r| column(&r, byte - from)) };
        Place { line, column }
    }
}

impl Find {
    /// `None` if there is nothing to look for.
    pub fn new(wanted: &str, pattern: bool, case: Case) -> Result<Option<Self>, String> {
        if wanted.is_empty() {
            return Ok(None);
        }
        let text = if pattern { wanted.to_string() } else { regex::escape(wanted) };
        let same = case == Case::Never || case == Case::Smart && !wanted.chars().any(char::is_uppercase);
        let made = RegexBuilder::new(&text).case_insensitive(same).size_limit(MOST_BYTES).dfa_size_limit(MOST_BYTES).build();
        let pattern = made.map_err(|e| match e {
            regex::Error::CompiledTooBig(_) => "The search regular expression is too complex. Try a simpler pattern.".to_string(),
            // The last line says what is wrong, those before it show where.
            e => e.to_string().lines().last().unwrap_or_default().trim_start_matches("error: ").to_string(),
        })?;
        Ok(Some(Self { pattern, ground: None, counts: VecDeque::new(), first: 0, oldest: 0, counted: 0, tail: Vec::new(), revision: None, done: false }))
    }

    /// Everything found in the lines that begin in these rows.
    fn look(&self, grid: &Grid, rows: Range<u64>, mut found: impl FnMut(&Text, Range<usize>)) {
        let mut line = rows.start.max(grid.numbers().start);
        while line < rows.end.min(grid.numbers().end) && !begins(grid, line) {
            line += 1;
        }
        let mut text = Text::default();
        while line < rows.end.min(grid.numbers().end) {
            line = text.read(grid, line);
            // A pattern may fit where there is nothing.
            self.pattern.find_iter(&text.all).filter(|m| !m.is_empty()).for_each(|m| found(&text, m.range()));
        }
    }

    fn matches(&self, grid: &Grid, rows: Range<u64>) -> Vec<Match> {
        let mut all = Vec::new();
        self.look(grid, rows, |text, m| all.push(text.span(grid, m)));
        all
    }

    fn count(&self, grid: &Grid, block: u64) -> Counted {
        let mut counted = Counted::default();
        self.look(grid, block * BLOCK..(block + 1) * BLOCK, |text, m| counted.add(text.row(m.start) - block * BLOCK));
        counted
    }

    /// Whether something that begins on these rows was found so far, without a look at them.
    pub fn any(&self, rows: Range<u64>) -> bool {
        let tail = self.tail.get(self.tail.partition_point(|m| m.start.line < rows.start));
        if rows.is_empty() || tail.is_some_and(|m| m.start.line < rows.end) {
            return !rows.is_empty();
        }
        let blocks = (rows.start / BLOCK).max(self.first)..rows.end.div_ceil(BLOCK).min(self.next());
        blocks.into_iter().any(|block| {
            let within = |line: u64| line.saturating_sub(block * BLOCK).min(BLOCK);
            self.counts[(block - self.first) as usize].any(within(rows.start)..within(rows.end))
        })
    }

    /// The block after those that were counted.
    fn next(&self) -> u64 {
        self.first + self.counts.len() as u64
    }

    fn tail_rows(&self, grid: &Grid) -> Range<u64> {
        (self.next() * BLOCK).max(grid.numbers().start)..grid.numbers().end
    }

    /// Goes on until all was looked at or time is up. Says whether there is more to do.
    pub fn work(&mut self, grid: &Grid, alternate: bool, until: Instant) -> bool {
        let ground = (alternate, grid.size().columns);
        if self.ground != Some(ground) {
            // Rows are numbered anew, or are others.
            self.ground = Some(ground);
            (self.counts, self.counted, self.revision) = (VecDeque::new(), 0, None);
        }
        let start = grid.numbers().start;
        // What was in the scrollback stays as it was, up to a line that is not at its end.
        let settled = head(grid, grid.number(0)) / BLOCK;
        if self.counts.is_empty() {
            (self.first, self.oldest) = (settled, u64::MAX);
        }
        // Of the oldest block a part has gone, or a part that was still to be cut to the
        // width has come.
        if self.oldest != start && self.oldest != u64::MAX {
            while self.first * BLOCK < start.max(self.oldest)
                && let Some(count) = self.counts.pop_front()
            {
                self.counted -= count.count as usize;
                self.first += 1;
            }
            self.oldest = u64::MAX;
        }
        let mut late = false;
        let mut time = || std::mem::replace(&mut late, Instant::now() >= until);
        while self.next() < settled && !time() {
            let count = self.count(grid, self.next());
            self.counts.push_back(count);
            self.counted += count.count as usize;
        }
        let fresh = self.next() >= settled;
        if fresh && self.revision != Some(grid.revision()) {
            self.tail = self.matches(grid, self.tail_rows(grid));
            self.revision = Some(grid.revision());
        }
        while fresh && self.first * BLOCK > start && !time() {
            let count = self.count(grid, self.first - 1);
            self.counts.push_front(count);
            self.counted += count.count as usize;
            self.first -= 1;
        }
        self.done = fresh && self.first * BLOCK <= start;
        if self.done {
            self.oldest = start;
        }
        !self.done
    }

    /// How many were found, and whether that is all of them.
    pub fn found(&self) -> (usize, bool) {
        (self.counted + self.tail.len(), self.done)
    }

    /// Which one of all it is, counted from the oldest. None while that is not known.
    pub fn index(&self, grid: &Grid, of: &Match) -> Option<usize> {
        if !self.done {
            return None;
        }
        if let Some(at) = self.tail.iter().position(|m| m == of) {
            return Some(self.counted + at);
        }
        let block = (head(grid, of.start.line) / BLOCK).checked_sub(self.first)?;
        let before: usize = self.counts.range(..self.counts.len().min(block as usize)).map(|c| c.count as usize).sum();
        let block = self.first + block;
        Some(before + self.matches(grid, block * BLOCK..(block + 1) * BLOCK).iter().position(|m| m == of)?)
    }

    /// The nearest one that begins before a place, or not before it.
    pub fn from(&self, grid: &Grid, place: Place, way: Way) -> Said {
        if self.revision.is_none() {
            return Said::Unknown;
        }
        let block = |n: usize| {
            let block = self.first + n as u64;
            self.matches(grid, block * BLOCK..(block + 1) * BLOCK)
        };
        let near = (head(grid, place.line.min(grid.numbers().end - 1)) / BLOCK).saturating_sub(self.first) as usize;
        let known = self.first * BLOCK <= grid.numbers().start;
        match way {
            Way::Older => {
                if let Some(found) = self.tail.iter().rev().find(|m| m.start < place) {
                    return Said::Found(*found);
                }
                let mut blocks = (0..self.counts.len().min(near + 1)).rev().filter(|n| self.counts[*n].count > 0);
                let found = blocks.find_map(|n| block(n).into_iter().rev().find(|m| m.start < place));
                found.map_or(if known { Said::Nothing } else { Said::Unknown }, Said::Found)
            }
            Way::Newer => {
                if place.line < self.first * BLOCK && !known {
                    return Said::Unknown;
                }
                let mut blocks = (near..self.counts.len()).filter(|n| self.counts[*n].count > 0);
                let found = blocks.find_map(|n| block(n).into_iter().find(|m| m.start >= place));
                found.or_else(|| self.tail.iter().find(|m| m.start >= place).copied()).map_or(Said::Nothing, Said::Found)
            }
        }
    }

    /// Those on some rows, each whole.
    pub fn on(&self, grid: &Grid, rows: Range<u64>) -> Vec<Match> {
        let mut all = self.matches(grid, head(grid, rows.start)..rows.end);
        all.retain(|m| m.end.line >= rows.start);
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::Terminal;
    use ori_vt::grid::Size;
    use std::time::Duration;

    fn terminal(rows: usize, columns: usize, limit: usize) -> Terminal {
        Terminal::new(Size { rows, columns }, limit)
    }

    fn whole(find: &mut Find, t: &Terminal) {
        while find.work(t.grid(), t.is_alternate(), Instant::now() + Duration::from_secs(1)) {}
    }

    fn find(t: &Terminal, wanted: &str, pattern: bool, case: Case) -> Find {
        let mut find = Find::new(wanted, pattern, case).unwrap().unwrap();
        whole(&mut find, t);
        find
    }

    fn text(t: &Terminal, m: &Match) -> String {
        let width = t.grid().size().columns;
        (m.start.line..=m.end.line).map(|l| t.grid().line(l).map_or(String::new(), |r| r.text(m.columns(l, width)))).collect()
    }

    fn all(t: &Terminal, find: &Find) -> Vec<Match> {
        find.on(t.grid(), t.grid().numbers())
    }

    #[test]
    fn what_large_letters_leave_no_room_for_is_not_found() {
        let mut t = terminal(4, 10, 100);
        t.advance(b"one\x1b#6\r\n one  one\x1b#6\r\none one");
        let found = all(&t, &find(&t, "one", false, Case::Smart));
        assert_eq!(found.iter().map(|m| (m.start.line, m.columns(m.start.line, 10))).collect::<Vec<_>>(), [(0, 0..3), (1, 1..4), (2, 0..3), (2, 4..7)]);
    }

    #[test]
    fn it_finds_what_the_person_means() {
        let mut t = terminal(4, 10, 100);
        t.advance("Error error\r\n漢字 naïve 👩‍💻 fin\r\na.b axb\r\nÉté été".as_bytes());
        let count = |wanted, pattern, case| find(&t, wanted, pattern, case).found().0;
        // Small letters mean both kinds, a capital means itself.
        assert_eq!((count("error", false, Case::Smart), count("Error", false, Case::Smart)), (2, 1));
        assert_eq!((count("error", false, Case::Always), count("ERROR", false, Case::Never)), (1, 2));
        assert_eq!(count("été", false, Case::Smart), 2);
        // Signs are signs, unless a pattern is asked for.
        assert_eq!((count("a.b", false, Case::Smart), count("a.b", true, Case::Smart)), (1, 2));
        assert_eq!((count("^a", true, Case::Smart), count("fin$", true, Case::Smart), count("x*", true, Case::Smart)), (1, 1, 1));
        assert!(Find::new("", false, Case::Smart).unwrap().is_none());
        assert_eq!(Find::new("(", true, Case::Smart).err().unwrap(), "unclosed group");
        assert!(Find::new("(((a{900}){900}){900})", true, Case::Smart).is_err());
    }

    #[test]
    fn what_was_cut_by_the_width_is_found_whole_and_marked_on_both_rows() {
        let mut t = terminal(3, 10, 100);
        t.advance("12345678needle x\r\n漢字漢字n漢字e\r\n".as_bytes());
        let found = all(&t, &find(&t, "needle", false, Case::Smart));
        let first = t.grid().numbers().start;
        assert_eq!(found, [Match { start: Place { line: first, column: 8 }, end: Place { line: first + 1, column: 4 } }]);
        assert_eq!((found[0].columns(first, 10), found[0].columns(first + 1, 10), text(&t, &found[0]).as_str()), (8..10, 0..4, "needle"));
        // Wide characters take two columns, and one that did not fit leaves a hole.
        let found = all(&t, &find(&t, "n漢字", false, Case::Smart));
        assert_eq!((found.len(), text(&t, &found[0]).as_str()), (1, "n漢字"));
        assert_eq!((found[0].start.column, found[0].end.column), (8, 4));
    }

    #[test]
    fn going_up_and_down_visits_each_one_and_tells_the_ends() {
        let mut t = terminal(5, 30, 5000);
        (0..3000).for_each(|n| t.advance(format!("line {n}{}\r\n", if n % 700 == 3 { " here and here" } else { "" }).as_bytes()));
        let find = find(&t, "here", false, Case::Smart);
        assert_eq!(find.found(), (10, true));
        let (mut place, mut seen) = (Place { line: u64::MAX, column: 0 }, Vec::new());
        while let Said::Found(m) = find.from(t.grid(), place, Way::Older) {
            assert_eq!((text(&t, &m).as_str(), find.index(t.grid(), &m)), ("here", Some(9 - seen.len())));
            seen.push(m);
            place = m.start;
        }
        assert_eq!((seen.len(), find.from(t.grid(), place, Way::Older)), (10, Said::Nothing));
        for m in seen.iter().rev() {
            assert_eq!(find.from(t.grid(), place, Way::Newer), Said::Found(*m));
            place = Place { column: m.start.column + 1, ..m.start };
        }
        assert_eq!(find.from(t.grid(), place, Way::Newer), Said::Nothing);
    }

    #[test]
    fn it_stays_right_while_lines_come_go_and_change() {
        let (mut t, mut find) = (terminal(4, 20, 600), Find::new("7", false, Case::Smart).unwrap().unwrap());
        let mut check = |t: &Terminal| {
            // A little at a time, with no time to spare.
            while find.work(t.grid(), t.is_alternate(), Instant::now()) {}
            let mut fresh = Find::new("7", false, Case::Smart).unwrap().unwrap();
            whole(&mut fresh, t);
            assert_eq!(find.found(), fresh.found());
            assert_eq!(find.found().0, all(t, &fresh).len());
            // The rows it says it found something in are those where it stands, or the last of
            // the block where a line that goes on after it begins.
            let settled = find.next() * BLOCK;
            let last = |line| head(t.grid(), line) / BLOCK * BLOCK + BLOCK - 1;
            let row = |line| if head(t.grid(), line) < settled { last(line).min(line) } else { line };
            let on: std::collections::BTreeSet<u64> = all(t, &fresh).iter().map(|m| row(m.start.line)).collect();
            let rows = t.grid().numbers();
            assert!(rows.clone().all(|l| find.any(l..l + 1) == on.contains(&l)));
            for span in [3, 64, 300] {
                assert!(rows.clone().step_by(41).all(|l| find.any(l..l + span) == on.range(l..l + span).next().is_some()));
            }
        };
        for n in 0..2500 {
            t.advance(format!("{n} and {}\r\n", n * 3).as_bytes());
            if n % 97 == 0 {
                check(&t);
            }
        }
        t.advance(b"\x1b[H777\x1b[K");
        check(&t);
        t.advance(b"\x1b[?1049h7 on another screen");
        check(&t);
        t.advance(b"\x1b[?1049l");
        check(&t);
        t.resize(Size { rows: 6, columns: 9 }, (8, 16));
        check(&t);
        while t.rewrap_more(50) {
            check(&t);
        }
        check(&t);
        t.advance(b"\x1b[3J");
        check(&t);
    }

    #[test]
    fn a_line_without_end_and_a_letter_that_is_everywhere_are_no_trouble() {
        let mut t = terminal(10, 100, 200_000);
        t.advance("e".repeat(2_000_000).as_bytes());
        let began = Instant::now();
        let find = find(&t, "e", false, Case::Smart);
        assert_eq!(find.found(), (2_000_000, true));
        assert!(began.elapsed() < Duration::from_secs(20));
        // It keeps numbers, not places.
        assert!(find.counts.len() < 200 && find.tail.len() < 1300 * 100);
        let end = Place { line: u64::MAX, column: 0 };
        assert!(matches!(find.from(t.grid(), end, Way::Older), Said::Found(m) if m.start.column == 99));
    }
}
