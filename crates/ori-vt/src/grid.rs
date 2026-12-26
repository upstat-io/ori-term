//! The screen and its scrollback: storage and editing, with no knowledge of
//! escape sequences.
//!
//! Rows have stable numbers. Row `n` keeps its number as output scrolls, so
//! selections, marks and search hits need no adjustment. Only a change of width
//! renumbers, because it rewraps the lines themselves.

mod block;
mod rewrap;

use crate::cell::{Cell, Holds, Mark, Pen, Row};
use crate::line::{Facts, Path};
use crate::packed::Packed;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Size {
    pub rows: usize,
    pub columns: usize,
}

/// A place on the screen, from the top left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Point {
    pub row: usize,
    pub column: usize,
}

pub struct Grid {
    /// Reached through [`Self::kept`], [`Self::newest`] and [`Self::in_order`] only.
    history: VecDeque<Packed>,
    /// Where the oldest row stands among them. At the limit the newest takes its place, and none
    /// has to move.
    oldest: usize,
    /// Scrollback older than that, yet to be wrapped at the present width.
    waiting: VecDeque<Packed>,
    /// The most columns that any row waiting was wrapped at.
    widest: usize,
    screen: VecDeque<Row>,
    size: Size,
    limit: usize,
    /// Bytes that the scrollback holds.
    held: usize,
    /// Tall blocks or large letters may be on the screen.
    pub(crate) tall: bool,
    /// Whether any line was ever given a direction, so that nobody looks for one without.
    pub(crate) directed: bool,
    /// Whether what has left the screen stays in the scrollback when the screen grows.
    pub(crate) redrawn: bool,
    /// Whether the cursor stays on its row at another size, as far as there are lines to fill
    /// those above it.
    pub(crate) steady: bool,
    /// Where `steady` holds, after a change of size: the row that the cursor belongs to, the one
    /// it was left on, and the revision then.
    drawn_at: Option<(usize, usize, u64)>,
    /// Rows dropped from the front so far: the stable number of the oldest.
    dropped: u64,
    /// Bumped by every change, so that a renderer can skip an unchanged grid.
    /// Rows take their stamps from it. Grids start far apart, so that stamps
    /// from two of them never meet.
    revision: u64,
}

/// The first comes last. Every line that is printed does this, and turning them by any number
/// is a call of its own.
#[inline]
fn turn<T>(rows: &mut VecDeque<T>) {
    if let Some(first) = rows.pop_front() {
        rows.push_back(first);
    }
}

impl Grid {
    /// `limit` is the number of scrollback rows kept; zero for an alternate screen.
    pub fn new(size: Size, limit: usize) -> Self {
        let size = clamp(size);
        static GRIDS: AtomicU64 = AtomicU64::new(1);
        let screen = (0..size.rows).map(|_| Row::new(size.columns, Cell::default())).collect();
        let mut grid = Self { history: VecDeque::new(), oldest: 0, waiting: VecDeque::new(), widest: 0, screen, size, limit, held: 0, tall: false, directed: false, redrawn: false, steady: false, drawn_at: None, dropped: 0, revision: GRIDS.fetch_add(1, Ordering::Relaxed) << 48 };
        grid.touch(0..size.rows);
        grid
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Marks screen rows as changed.
    fn touch(&mut self, rows: Range<usize>) {
        for row in self.screen.range_mut(rows) {
            self.revision += 1;
            row.stamp = self.revision;
        }
    }

    pub fn scrollback(&self) -> usize {
        self.history.len()
    }

    /// Where a row of the scrollback stands, counted from the oldest.
    fn place(&self, index: usize) -> usize {
        let left = self.history.len() - self.oldest;
        // One that is not there must not be found by going round.
        if index < left { self.oldest + index } else if index < self.history.len() { index - left } else { index }
    }

    fn kept(&self, index: usize) -> Option<&Packed> {
        self.history.get(self.place(index))
    }

    fn kept_mut(&mut self, index: usize) -> Option<&mut Packed> {
        let place = self.place(index);
        self.history.get_mut(place)
    }

    fn newest_mut(&mut self) -> Option<&mut Packed> {
        self.kept_mut(self.history.len().checked_sub(1)?)
    }

    /// The scrollback for whoever adds or takes rows, the oldest first. Putting them in order
    /// moves no more of them than have taken the place of another since the last time.
    #[inline(always)]
    fn in_order(&mut self) -> &mut VecDeque<Packed> {
        if self.oldest > 0 {
            self.put_in_order();
        }
        &mut self.history
    }

    #[cold]
    fn put_in_order(&mut self) {
        self.history.rotate_left(std::mem::take(&mut self.oldest));
    }

    /// Rows held beside the screen, those that wait included.
    fn past(&self) -> usize {
        self.waiting.len() + self.history.len()
    }

    /// The stable numbers of every row held, but for those that still wait to be
    /// rewrapped. They come before these.
    pub fn numbers(&self) -> Range<u64> {
        self.dropped..self.dropped + (self.history.len() + self.screen.len()) as u64
    }

    /// The stable number of a screen row.
    pub fn number(&self, row: usize) -> u64 {
        self.dropped + (self.scrollback() + row) as u64
    }

    /// Any held row by stable number. Those of the scrollback are unpacked, and
    /// may be shorter than the screen, since their blank tails are not stored. Large ones are
    /// as long, as it says how much of them shows.
    pub fn line(&self, number: u64) -> Option<Cow<'_, Row>> {
        self.look(number, |packed| Cow::Owned(packed.row_within(self.size.columns)), Cow::Borrowed)
    }

    /// Changes whenever the row may have.
    pub fn stamp(&self, number: u64) -> Option<u64> {
        self.look(number, |packed| packed.stamp, Row::stamp)
    }

    fn facts(&self, number: u64) -> Option<Facts> {
        self.look(number, |packed| packed.facts, |row| row.facts)
    }

    fn facts_mut(&mut self, number: u64) -> Option<&mut Facts> {
        let index = number.checked_sub(self.dropped)? as usize;
        match index.checked_sub(self.history.len()) {
            None => self.kept_mut(index).map(|packed| &mut packed.facts),
            Some(index) => self.screen.get_mut(index).map(|row| &mut row.facts),
        }
    }

    pub fn mark(&self, number: u64) -> Option<Mark> {
        self.facts(number).map(|f| f.mark)
    }

    /// Where the person's own text begins in the line of a prompt.
    pub fn typed(&self, number: u64) -> Option<usize> {
        self.facts(number)?.typed.map(usize::from)
    }

    pub fn exit(&self, number: u64) -> Option<i32> {
        self.facts(number)?.exit
    }

    /// Whether the output that begins in a row is put away. It is only kept here, since it
    /// must stay with its row when the width changes: the row looks as before.
    pub fn is_folded(&self, number: u64) -> bool {
        self.facts(number).is_some_and(|f| f.folded && f.mark == Mark::Output)
    }

    pub(crate) fn fold(&mut self, number: u64, folded: bool) {
        if let Some(facts) = self.facts_mut(number) {
            facts.folded = folded;
        }
    }

    /// Adds the text of a row, and says whether its line goes on in the next.
    pub fn read(&self, number: u64, out: &mut String) -> Option<bool> {
        let index = number.checked_sub(self.dropped)? as usize;
        match index.checked_sub(self.history.len()) {
            None => self.kept(index).map(|packed| {
                packed.read(self.size.columns, out);
                packed.facts.wrapped
            }),
            Some(index) => self.screen.get(index).map(|row| {
                out.push_str(&row.text(0..row.len()));
                row.wrapped
            }),
        }
    }

    /// Which way a line runs, by its first row.
    pub fn path(&self, number: u64) -> Path {
        self.facts(number).unwrap_or_default().path
    }

    /// The row on the screen that the line of another begins in, or the first one.
    pub(crate) fn line_start(&self, row: usize) -> usize {
        (1..=row).rev().find(|r| !self.screen[r - 1].wrapped).unwrap_or(0)
    }

    /// Whether any line may run in another way than is usual.
    pub fn is_directed(&self) -> bool {
        self.directed
    }

    /// Whether the line of a row goes on in the next.
    pub fn goes_on(&self, number: u64) -> bool {
        self.facts(number).is_some_and(|f| f.wrapped)
    }

    fn look<'a, T>(&'a self, number: u64, packed: impl FnOnce(&'a Packed) -> T, row: impl FnOnce(&'a Row) -> T) -> Option<T> {
        let index = number.checked_sub(self.dropped)? as usize;
        match index.checked_sub(self.history.len()) {
            None => self.kept(index).map(packed),
            Some(index) => self.screen.get(index).map(row),
        }
    }

    pub(crate) fn set_exit(&mut self, number: u64, exit: Option<i32>) {
        let Some(index) = number.checked_sub(self.dropped).map(|n| n as usize) else { return };
        self.revision += 1;
        let stamp = self.revision;
        if let Some(packed) = self.kept_mut(index) {
            (packed.facts.exit, packed.stamp) = (exit, stamp);
        } else if let Some(row) = self.screen.get_mut(index - self.history.len()) {
            (row.facts.exit, row.stamp) = (exit, stamp);
        }
    }

    pub fn row(&self, row: usize) -> &Row {
        &self.screen[row]
    }

    pub(crate) fn row_mut(&mut self, row: usize) -> &mut Row {
        let row = self.row_for_text(row);
        row.holds = Holds::Anything;
        row
    }

    /// The same for one who only calls what writes text, which knows by itself what becomes of
    /// the row, or who changes none of its cells.
    #[inline]
    pub(crate) fn row_for_text(&mut self, row: usize) -> &mut Row {
        self.revision += 1;
        let row = &mut self.screen[row];
        row.stamp = self.revision;
        row
    }

    pub(crate) fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
        self.enforce_limit();
    }

    pub(crate) fn clear_scrollback(&mut self) {
        self.dropped += self.history.len() as u64;
        (self.history, self.oldest) = (VecDeque::new(), 0);
        self.waiting = VecDeque::new();
        self.held = 0;
        self.revision += 1;
    }

    /// Ends the line above a screen row, when that row no longer continues it.
    /// The row above the first one is the end of the scrollback.
    pub(crate) fn end_line_above(&mut self, row: usize) {
        if let Some(above) = row.checked_sub(1) {
            if self.screen.get(above).is_some_and(|r| r.wrapped) {
                self.end_line(above);
            }
        } else if self.past() > 0 {
            self.end_scrollback();
        }
    }

    // Apart, since every line in a region asks whether there is something to end, and hardly
    // ever is there.
    #[cold]
    fn end_line(&mut self, row: usize) {
        self.screen[row].end_line();
        self.touch(row..row + 1);
    }

    #[inline(never)]
    fn end_scrollback(&mut self) {
        let stamp = self.revision + 1;
        let last = if self.history.is_empty() { self.waiting.back_mut() } else { self.newest_mut() };
        if let Some(last) = last.filter(|l| l.facts.wrapped) {
            let before = last.held();
            last.end_line();
            last.stamp = stamp;
            let after = last.held();
            self.held = self.held + after - before;
            self.revision = stamp;
        }
    }

    // Every line that scrolls comes through here.
    #[inline(always)]
    fn enforce_limit(&mut self) {
        while self.past() > self.limit || self.held > self.budget() {
            self.drop_first();
            self.revision += 1;
        }
    }

    /// The most bytes that the scrollback may hold: enough for lines with a colour
    /// for each cell, but not for a link or a pile of accents in each, of which a
    /// few hundred megabytes can be printed in seconds.
    fn budget(&self) -> usize {
        self.limit.saturating_mul(self.size.columns * 32 + 1024)
    }

    fn drop_first(&mut self) -> Option<Packed> {
        if let Some(first) = self.waiting.pop_front() {
            self.held -= first.held();
            return Some(first);
        }
        let first = self.in_order().pop_front()?;
        self.held -= first.held();
        self.dropped += 1;
        Some(first)
    }

    fn keep(&mut self, row: Packed) {
        self.held += row.held();
        self.in_order().push_back(row);
    }

    fn take_last(&mut self) -> Option<Packed> {
        let last = self.in_order().pop_back()?;
        self.held -= last.held();
        Some(last)
    }

    /// Scrolls a region up. Rows leaving a full-width region at the top of the
    /// screen go to scrollback.
    pub(crate) fn scroll_up(&mut self, rows: Range<usize>, columns: Range<usize>, count: usize, pen: &Pen) {
        let count = count.min(rows.len());
        if count == 0 {
            return;
        }
        self.revision += 1;
        if rows.start > 0 || self.limit == 0 || columns != (0..self.size.columns) {
            return self.delete_rows(rows, columns, count, pen);
        }
        let blank = pen.blank();
        for _ in 0..count {
            self.keep_top();
            self.screen[0].clear(blank);
            if rows.end == self.screen.len() {
                turn(&mut self.screen);
            } else if let Some(row) = self.screen.pop_front() {
                self.screen.insert(rows.end - 1, row);
            }
            self.touch(rows.end - 1..rows.end);
        }
        self.enforce_limit();
    }

    /// Has the scrollback take the content of the top row. At the limit, the oldest row's
    /// storage holds the newest.
    #[inline(always)]
    fn keep_top(&mut self) {
        self.keep_with(|kept, screen| kept.take(&mut screen[0]));
    }

    /// Has the scrollback take a line of printable ASCII that never was on the screen.
    #[inline(always)]
    pub(crate) fn keep_line(&mut self, line: &[u8]) {
        self.revision += 1;
        let stamp = self.revision;
        self.keep_with(|kept, _| kept.take_line(line, stamp));
        self.enforce_limit();
    }

    /// Whether what leaves the top of the screen is kept.
    pub(crate) fn keeps(&self) -> bool {
        self.limit > 0
    }

    /// Whether this row is as good as new, and no block of several rows may be torn.
    pub(crate) fn is_ready_for_lines(&self, row: usize) -> bool {
        !self.tall && self.screen.get(row).is_some_and(|r| r.occupied == 0 && r.extras.is_empty() && r.facts == Facts::default())
    }

    #[inline(always)]
    fn keep_with(&mut self, fill: impl FnOnce(&mut Packed, &mut VecDeque<Row>)) {
        // Nearly every line goes this way once a program has printed a while. None waits then,
        // as those that do count too.
        if self.history.len() != self.limit || !self.waiting.is_empty() {
            return self.keep_below(fill);
        }
        let Some(kept) = self.history.get_mut(self.oldest) else { return };
        self.held -= kept.held();
        fill(kept, &mut self.screen);
        self.held += kept.held();
        self.dropped += 1;
        self.oldest = if self.oldest + 1 == self.limit { 0 } else { self.oldest + 1 };
    }

    /// The same with fewer rows than the limit, because few were printed or theirs are many bytes.
    #[inline(never)]
    fn keep_below(&mut self, fill: impl FnOnce(&mut Packed, &mut VecDeque<Row>)) {
        let full = self.past() >= self.limit || self.held > self.budget();
        if full && self.waiting.is_empty() && !self.history.is_empty() {
            turn(self.in_order());
            self.dropped += 1;
            if let Some(kept) = self.history.back_mut() {
                self.held -= kept.held();
                fill(kept, &mut self.screen);
                self.held += kept.held();
            }
            return;
        }
        if full {
            self.drop_first();
        }
        let mut kept = Packed::default();
        fill(&mut kept, &mut self.screen);
        self.keep(kept);
    }

    /// Scrolls a region up without keeping what leaves it.
    pub(crate) fn delete_rows(&mut self, rows: Range<usize>, columns: Range<usize>, count: usize, pen: &Pen) {
        let count = count.min(rows.len());
        if count == 0 {
            return;
        }
        self.revision += 1;
        let blank = pen.blank();
        if columns != (0..self.size.columns) {
            return self.shift(rows, columns, count, true, blank);
        }
        self.end_line_above(rows.start);
        for _ in 0..count {
            self.recycle(rows.start, rows.end - 1, blank);
        }
    }

    pub(crate) fn scroll_down(&mut self, rows: Range<usize>, columns: Range<usize>, count: usize, pen: &Pen) {
        let count = count.min(rows.len());
        if count == 0 {
            return;
        }
        self.revision += 1;
        let blank = pen.blank();
        if columns != (0..self.size.columns) {
            return self.shift(rows, columns, count, false, blank);
        }
        self.end_line_above(rows.start);
        for _ in 0..count {
            self.recycle(rows.end - 1, rows.start, blank);
        }
        self.end_line_above(rows.end);
    }

    /// Brings the last rows of the scrollback back to the top of the screen, where the rows
    /// before `end` make room for them. Returns how many there were.
    #[cold]
    pub(crate) fn scroll_back(&mut self, end: usize, count: usize) -> usize {
        while self.history.len() < count && self.rewrap_more(count - self.history.len()) {}
        let mut done = 0;
        while done < count && self.bring_back() {
            self.screen.make_contiguous()[end..].rotate_left(1);
            self.drop_last();
            done += 1;
        }
        if done > 0 {
            self.fit();
            self.end_line_above(end);
            self.touch(0..end);
        }
        done
    }

    /// Empties a screen row and moves it to another place.
    fn recycle(&mut self, from: usize, to: usize, blank: Cell) {
        if let Some(mut row) = self.screen.remove(from) {
            row.clear(blank);
            self.screen.insert(to, row);
            self.touch(to..to + 1);
        }
    }

    /// Scrolls between left and right margins, where rows cannot move whole.
    fn shift(&mut self, rows: Range<usize>, columns: Range<usize>, count: usize, up: bool, blank: Cell) {
        let screen = self.screen.make_contiguous();
        for step in 0..rows.len() {
            let to = if up { rows.start + step } else { rows.end - 1 - step };
            let from = if up { to + count } else { to.wrapping_sub(count) };
            if !rows.contains(&from) {
                screen[to].fill(columns.start, columns.end, blank);
                screen[to].end_line();
                continue;
            }
            let (before, after) = screen.split_at_mut(from.max(to));
            let (target, source) = if up { (&mut before[to], &after[0]) } else { (&mut after[0], &before[from]) };
            target.replace_from(source, columns.clone(), blank);
        }
        self.touch(rows);
    }
}

/// Two columns are the least that can hold a wide character.
fn clamp(size: Size) -> Size {
    Size { rows: size.rows.max(1), columns: size.columns.max(2) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell::Flags;

    fn grid(rows: usize, columns: usize, limit: usize, text: &[&str]) -> Grid {
        let mut g = Grid::new(Size { rows, columns }, limit);
        for (r, line) in text.iter().enumerate() {
            let mut column = 0;
            for c in line.chars() {
                let wide = c > '\u{2e80}';
                g.row_mut(r).write(column, c, wide, &Pen::default());
                column += 1 + wide as usize;
            }
        }
        g
    }

    fn all(g: &Grid) -> Vec<String> {
        g.numbers().map(|n| g.line(n).unwrap().text(0..usize::MAX)).collect()
    }

    #[test]
    fn scrolling_fills_scrollback_and_keeps_row_numbers() {
        let mut g = grid(2, 4, 2, &["a", "b"]);
        let b = g.number(1);
        for _ in 0..3 {
            g.scroll_up(0..2, 0..4, 1, &Pen::default());
        }
        assert_eq!(all(&g), ["b", "", "", ""]);
        assert_eq!(g.line(b).unwrap().text(0..4), "b");
        assert_eq!(g.numbers(), 1..5);
        g.scroll_up(0..2, 0..4, 1, &Pen::default());
        assert!(g.line(b).is_none());
    }

    /// At the limit the rows stand in another order than they were printed in, which nobody
    /// may ever see.
    #[test]
    fn the_scrollback_is_in_order_whatever_was_done_at_the_limit() {
        let size = Size { rows: 2, columns: 8 };
        let (mut g, mut expected, mut printed) = (Grid::new(size, 5), vec![String::new(); 2], 0);
        for step in 0..400_usize {
            for _ in 0..step * 7 % 13 {
                let (rows, letter) = (g.size().rows, char::from(b'a' + (printed % 26) as u8));
                g.row_mut(rows - 1).write(0, letter, false, &Pen::default());
                g.scroll_up(0..rows, 0..8, 1, &Pen::default());
                *expected.last_mut().unwrap() = letter.to_string();
                expected.push(String::new());
                printed += 1;
            }
            match step % 7 {
                1 => g.set_limit(3 + step % 5),
                // Two rows come back from the scrollback, and go there again.
                2 | 3 => {
                    let rows: usize = if step % 7 == 2 { 4 } else { 2 };
                    let missing = rows.saturating_sub(g.scrollback() + g.size().rows);
                    expected.extend(vec![String::new(); missing]);
                    g.resize(Size { rows, columns: 8 }, Point { row: g.size().rows - 1, column: 0 }, None, &mut [], true, None);
                }
                4 => drop(g.resize(Size { rows: 2, columns: 6 + step % 4 }, Point { row: 1, column: 0 }, None, &mut [], true, None)),
                5 if step % 3 == 0 => g.clear_scrollback(),
                _ => {}
            }
            if g.size().columns != 8 {
                g.resize(size, Point { row: 1, column: 0 }, None, &mut [], true, None);
            }
            while g.rewrap_more(1) {}
            let now = all(&g);
            assert_eq!(now, expected[expected.len() - now.len()..], "step {step}");
            assert_eq!(g.held, g.history.iter().map(Packed::held).sum::<usize>());
            let texts = g.numbers().map(|n| {
                let mut text = String::new();
                g.read(n, &mut text).map(|_| text.trim_end().to_owned())
            });
            assert!(texts.eq(now.iter().cloned().map(Some)), "step {step}");
        }
        assert!(printed > 2000);
    }

    #[test]
    fn a_region_below_the_top_does_not_reach_scrollback() {
        let mut g = grid(4, 4, 10, &["a", "b", "c", "d"]);
        g.scroll_up(1..3, 0..4, 1, &Pen::default());
        assert_eq!(all(&g), ["a", "c", "", "d"]);
        g.scroll_down(1..4, 0..4, 1, &Pen::default());
        assert_eq!(all(&g), ["a", "", "c", ""]);
    }

    #[test]
    fn a_top_region_keeps_the_rows_below_it_in_place() {
        let mut g = grid(3, 4, 10, &["a", "b", "status"[..4].as_ref()]);
        g.scroll_up(0..2, 0..4, 1, &Pen::default());
        assert_eq!(all(&g), ["a", "b", "", "stat"]);
    }

    #[test]
    fn side_margins_scroll_only_their_columns() {
        let mut g = grid(3, 4, 10, &["abcd", "efgh", "ijkl"]);
        g.scroll_up(0..3, 1..3, 1, &Pen::default());
        assert_eq!(all(&g), ["afgd", "ejkh", "i  l"]);
        g.scroll_down(0..3, 1..3, 2, &Pen::default());
        assert_eq!(all(&g), ["a  d", "e  h", "ifgl"]);
    }

    #[test]
    fn narrowing_and_widening_restores_the_text_and_cursor() {
        let mut g = grid(4, 8, 10, &["abcdefgh", "xy"]);
        let c = g.resize(Size { rows: 4, columns: 3 }, Point { row: 0, column: 4 }, None, &mut [], true, None);
        assert_eq!(all(&g), ["abc", "def", "gh", "xy"]);
        assert_eq!(c, Point { row: 1, column: 1 });
        let c = g.resize(Size { rows: 4, columns: 8 }, c, None, &mut [], true, None);
        assert_eq!(all(&g), ["abcdefgh", "xy", "", ""]);
        assert_eq!(c, Point { row: 0, column: 4 });
    }

    #[test]
    fn a_wide_character_never_splits_across_rows() {
        let mut g = grid(3, 6, 10, &["ab\u{4e2d}\u{6587}"]);
        let c = g.resize(Size { rows: 3, columns: 3 }, Point { row: 0, column: 4 }, None, &mut [], true, None);
        assert_eq!(all(&g), ["ab", "\u{4e2d}", "\u{6587}"]);
        assert_eq!(c, Point { row: 2, column: 0 });
        g.resize(Size { rows: 3, columns: 6 }, c, None, &mut [], true, None);
        assert_eq!(all(&g)[0], "ab\u{4e2d}\u{6587}");
    }

    #[test]
    fn shrinking_height_drops_blank_rows_before_content() {
        let mut g = grid(4, 4, 10, &["a", "b"]);
        let c = g.resize(Size { rows: 2, columns: 4 }, Point { row: 1, column: 0 }, None, &mut [], true, None);
        assert_eq!((g.scrollback(), c.row), (0, 1));
        let c = g.resize(Size { rows: 1, columns: 4 }, c, None, &mut [], true, None);
        assert_eq!((g.scrollback(), c.row), (1, 0));
        let c = g.resize(Size { rows: 3, columns: 4 }, c, None, &mut [], true, None);
        assert_eq!((all(&g), c.row), (vec!["a".into(), "b".into(), String::new()], 1));
    }

    #[test]
    fn an_alternate_screen_keeps_the_cursor_row_when_it_shrinks() {
        let mut g = grid(3, 4, 0, &["a", "b", "c"]);
        let c = g.resize(Size { rows: 1, columns: 4 }, Point { row: 0, column: 0 }, None, &mut [], false, None);
        assert_eq!((all(&g), c.row), (vec!["a".to_string()], 0));
    }

    /// The text of each line, however it is wrapped.
    fn lines(g: &Grid) -> Vec<String> {
        let mut out = vec![String::new()];
        for row in g.numbers().map(|n| g.line(n).unwrap()) {
            let end = if row.wrapped { row.len() } else { row.used() };
            let last = out.last_mut().unwrap();
            last.extend(row.cells()[..end].iter().filter(|c| !c.flags.has(Flags::WRAP_SPACER) && !c.flags.has(Flags::SPACER)).map(|c| c.ch));
            if !row.wrapped {
                out.push(String::new());
            }
        }
        while out.last().is_some_and(|l| l.is_empty()) {
            out.pop();
        }
        out
    }

    /// Prints a line below the others and gives where the cursor is then.
    fn print(g: &mut Grid, text: &str, mut c: Point) -> Point {
        let size = g.size();
        let down = |g: &mut Grid, c: &mut Point| {
            if c.row + 1 == size.rows {
                g.scroll_up(0..size.rows, 0..size.columns, 1, &Pen::default());
            } else {
                c.row += 1;
            }
            c.column = 0;
        };
        for ch in text.chars() {
            if c.column == size.columns {
                g.row_mut(c.row).wrapped = true;
                down(g, &mut c);
            }
            g.row_mut(c.row).write(c.column, ch, false, &Pen::default());
            c.column += 1;
        }
        down(g, &mut c);
        c
    }

    #[test]
    fn scrollback_is_rewrapped_bit_by_bit_and_nothing_is_lost_or_moved() {
        let mut g = grid(6, 20, 100_000, &[]);
        let (mut c, mut told) = (Point::default(), Vec::new());
        let mut seed = 7u64;
        let mut next = |most: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % most
        };
        for step in 0..600 {
            for _ in 0..next(8) {
                let line = format!("{}{}", told.len(), "x".repeat(next(if step % 50 == 0 { 20_000 } else { 70 }) as usize));
                c = print(&mut g, &line, c);
                told.push(line);
            }
            let seen = g.numbers();
            if next(3) == 0 {
                let size = Size { rows: 1 + next(9) as usize, columns: 2 + next(40) as usize };
                let mut top = [seen.start as i64 + next(seen.end - seen.start) as i64];
                let first = |g: &Grid, n: i64| g.line(n as u64).unwrap().cells().first().map(|c| c.ch);
                let was = first(&g, top[0]);
                let starts = top[0] as u64 == seen.start || !g.line(top[0] as u64 - 1).unwrap().wrapped;
                let same = size.columns == g.size().columns;
                c = g.resize(size, c, None, &mut top, true, None);
                assert!(c.row < size.rows && (same || g.numbers().start >= seen.end), "numbers are used again");
                if starts && g.numbers().contains(&(top[0] as u64)) {
                    let is = first(&g, top[0]).filter(|&ch| ch != ' ');
                    assert_eq!(is, was.filter(|&ch| ch != ' '), "step {step}");
                }
            }
            let before = g.numbers();
            g.rewrap_more(next(20) as usize);
            assert!(g.numbers().start <= before.start && g.numbers().end == before.end);
        }
        while g.rewrap_more(50) {}
        assert_eq!(lines(&g), told);
        assert_eq!(g.held, g.history.iter().map(Packed::held).sum::<usize>());
    }

    #[test]
    fn a_line_without_end_is_cut_and_comes_out_as_if_it_were_not() {
        let text: String = (0..60_000).map(|n| char::from(b'a' + (n % 26) as u8)).collect();
        for (from, to) in [(10, 7), (10, 23), (31, 200), (200, 31), (80, 81), (2, 300)] {
            let mut g = grid(4, from, 100_000, &[]);
            let c = print(&mut g, &text, Point::default());
            let c = g.resize(Size { rows: 4, columns: to }, c, None, &mut [], true, None);
            assert!(g.scrollback() < g.past() && g.scrollback() * to < 60_000 / 2, "{from} to {to}: {} rows were done at once", g.scrollback());
            // It changes once more while most of it waits, and back.
            g.rewrap_more(300);
            let c = g.resize(Size { rows: 4, columns: to + 5 }, c, None, &mut [], true, None);
            g.rewrap_more(300);
            g.resize(Size { rows: 4, columns: to }, c, None, &mut [], true, None);
            while g.rewrap_more(100) {}
            assert_eq!(lines(&g), [text.as_str()]);
            let rows: Vec<_> = g.numbers().map(|n| g.line(n).unwrap().used()).take_while(|&n| n > 0).collect();
            assert!(rows[..rows.len() - 1].iter().all(|&n| n == to), "{from} to {to}: a row in the middle is short");
            assert_eq!(rows.len(), 60_000usize.div_ceil(to));
            assert_eq!(g.held, g.history.iter().map(Packed::held).sum::<usize>());
        }
    }

    #[test]
    fn a_long_line_of_wide_characters_loses_none() {
        let mut g = grid(4, 9, 100_000, &[]);
        let text: Vec<char> = (0..3000).map(|n| if n % 3 == 0 { 'x' } else { '\u{4e2d}' }).collect();
        let mut c = Point::default();
        for &ch in &text {
            let wide = ch != 'x';
            if c.column + 1 + usize::from(wide) > 9 {
                if c.column < 9 {
                    let mut spacer = Cell::default();
                    spacer.flags.set(Flags::WRAP_SPACER, true);
                    g.row_mut(c.row).fill(c.column, 9, spacer);
                }
                g.row_mut(c.row).wrapped = true;
                if c.row == 3 {
                    g.scroll_up(0..4, 0..9, 1, &Pen::default());
                } else {
                    c.row += 1;
                }
                c.column = 0;
            }
            g.row_mut(c.row).write(c.column, ch, wide, &Pen::default());
            c.column += 1 + usize::from(wide);
        }
        for columns in [4, 30, 7, 2, 11] {
            c = g.resize(Size { rows: 4, columns }, Point { column: c.column.min(g.size().columns - 1), ..c }, None, &mut [], true, None);
            g.rewrap_more(150);
        }
        while g.rewrap_more(100) {}
        let (got, meant) = (lines(&g).concat(), text.iter().collect::<String>());
        let differs = got.chars().zip(meant.chars()).position(|(a, b)| a != b);
        assert!(differs.is_none() && got.trim_end().len() == meant.len(), "differs at {differs:?}");
    }

    #[test]
    fn a_change_of_width_takes_no_longer_with_more_scrollback() {
        let mut g = grid(4, 10, 1000, &[]);
        let mut c = Point::default();
        for n in 0..900 {
            c = print(&mut g, &format!("{n} and more than ten"), c);
        }
        c = g.resize(Size { rows: 4, columns: 7 }, c, None, &mut [], true, None);
        assert!(g.scrollback() < 40 && g.past() > 900, "{} rows were done at once", g.scrollback());
        // The oldest go first at the limit, whether they wait or not.
        for n in 0..500 {
            c = print(&mut g, &format!("{n}"), c);
        }
        while g.rewrap_more(100) {}
        assert_eq!((g.scrollback(), c.row), (1000, 3));
        assert_eq!(lines(&g).last().unwrap(), "499");
        g.resize(Size { rows: 4, columns: 9 }, c, None, &mut [], true, None);
        g.clear_scrollback();
        assert!(!g.rewrap_more(1) && g.scrollback() == 0 && g.held == 0);
    }

    /// Every size change must leave a full screen and a cursor inside it.
    #[test]
    fn resizing_through_many_sizes_holds_the_invariants() {
        for limit in [0, 3, 50] {
            let mut g = grid(5, 10, limit, &["hello \u{4e2d}\u{6587}", "", "0123456789", "ab", "z"]);
            let mut c = Point { row: 4, column: 1 };
            for step in 0..400usize {
                let size = Size { rows: 1 + step * 7 % 9, columns: 2 + step * 5 % 17 };
                // At times the program draws what is below some row again.
                let drawn = (step % 2 == 0).then_some(step * 3 % (c.row + 2));
                c = g.resize(size, c, None, &mut [], limit > 0, drawn);
                assert!(c.row < size.rows && c.column < size.columns, "cursor {c:?} outside {size:?}");
                assert!(g.scrollback() <= limit);
                assert!((0..size.rows).all(|r| g.row(r).len() == size.columns));
                if step % 3 == 0 {
                    g.scroll_up(0..size.rows, 0..size.columns, 1, &Pen::default());
                }
            }
        }
    }
}
