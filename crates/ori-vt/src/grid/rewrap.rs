//! A grid at another size: its lines wrapped anew, the scrollback bit by bit.

use super::{Grid, Point, Size, clamp};
use crate::cell::{Cell, Flags, Row};
use crate::line::{Facts, Stature};
use crate::packed::Packed;
use std::collections::VecDeque;

impl Grid {
    /// Resizes, rewrapping lines when the width changes and `reflow` is set.
    /// Returns where the cursor belongs afterwards; `saved`, another place on
    /// the screen, moves with its text too. `follow` are numbers of rows, which
    /// become those that the rows have afterwards. The program draws the rows from
    /// `drawn` on again, going by where they were: they are cut and not rewrapped.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn resize(&mut self, size: Size, cursor: Point, saved: Option<&mut Point>, follow: &mut [i64], reflow: bool, drawn: Option<usize>) -> Point {
        let size = clamp(size);
        if size == self.size {
            return cursor;
        }
        let row = self.row_drawn_at(cursor.row);
        self.revision += 1;
        let top = self.scrollback();
        let mut places = [cursor, saved.as_deref().copied().unwrap_or_default()].map(|p| Point { row: top + p.row, ..p });
        let mut first = self.numbers_after(top) as i64;
        if size.columns != self.size.columns && reflow {
            let drawn = drawn.filter(|&first| first <= cursor.row).map(|first| top + first);
            if self.redrawn {
                // Whoever draws it wraps only what is on the screen.
                self.end_line_above(0);
                let mut all = [&*follow, &[first]].concat();
                places = self.rewrap_from(size, places, &mut all, drawn);
                first = all[follow.len()];
                follow.copy_from_slice(&all[..follow.len()]);
            } else {
                places = self.rewrap_from(size, places, follow, drawn);
            }
        }
        // The screen must be filled down to the cursor.
        let steady = self.steady.then(|| row.min(size.rows - 1));
        self.in_order();
        while places[0].row < steady.unwrap_or(size.rows - 1) && !self.waiting.is_empty() {
            let more = self.rewrap_last(size.columns);
            places.iter_mut().for_each(|p| p.row += more);
        }
        let line = places[0].row;
        // Drop blank rows below the cursor before pushing content off the top.
        let count = |g: &Self| g.history.len() + g.screen.len();
        while count(self) > size.rows && count(self) - 1 > line && self.ends_blank() {
            self.drop_last();
        }
        // The cursor's row always stays on screen, even if rows below it are lost.
        while count(self) > line + size.rows {
            self.drop_last();
        }
        let mut top = count(self).saturating_sub(size.rows);
        if self.redrawn {
            top = top.max(usize::try_from(first - self.dropped as i64).unwrap_or(0));
        }
        if let Some(row) = steady {
            top = top.max(line.saturating_sub(row));
        }
        while self.history.len() > top && self.bring_back() {}
        while self.history.len() < top {
            let Some(mut row) = self.screen.pop_front() else { break };
            let mut packed = Packed::default();
            packed.take(&mut row);
            self.keep(packed);
        }
        self.screen.resize_with(size.rows, Row::default);
        self.size = size;
        let top = self.scrollback();
        self.fit();
        self.touch(0..size.rows);
        self.enforce_limit();
        let [cursor, other] = places.map(|p| Point { row: p.row.saturating_sub(top).min(size.rows - 1), column: p.column.min(size.columns - 1) });
        if let Some(saved) = saved {
            *saved = other;
        }
        self.drawn_at = self.steady.then_some((row, cursor.row, self.revision));
        cursor
    }

    /// The row of the cursor when something was last printed or the cursor last moved to another
    /// row, whatever sizes came since: a line editor goes on there once it has that size again.
    fn row_drawn_at(&self, cursor: usize) -> usize {
        // Older rows can be wrapped meanwhile, which counts the revision up as well. What is
        // printed gives a row of the screen a later stamp.
        match self.drawn_at {
            Some((row, left_at, revision)) if left_at == cursor && self.screen.iter().all(|r| r.stamp <= revision) => row,
            _ => cursor,
        }
    }

    /// Puts the last row of the scrollback before those of the screen, if there is one.
    pub(super) fn bring_back(&mut self) -> bool {
        self.take_last().map(|packed| self.screen.push_front(packed.row())).is_some()
    }

    /// Has all rows of the screen as wide as it is, whatever they were elsewhere.
    pub(super) fn fit(&mut self) {
        self.screen.iter_mut().for_each(|r| r.resize(self.size.columns));
        self.look_for_tall();
    }

    fn ends_blank(&self) -> bool {
        match self.screen.back() {
            Some(row) => row.used() == 0,
            None => self.kept(self.history.len().wrapping_sub(1)).is_some_and(Packed::is_blank),
        }
    }

    pub(super) fn drop_last(&mut self) {
        if self.screen.pop_back().is_none() {
            self.take_last();
        }
    }

    fn rewrap_from(&mut self, size: Size, places: [Point; 2], follow: &mut [i64], drawn: Option<usize>) -> [Point; 2] {
        match drawn {
            Some(first) => self.rewrap_around(size, places, follow, first),
            None => self.rewrap(size, places, follow),
        }
    }

    /// Rewraps with a blank row in place of each from `first` on, counted from the
    /// oldest that does not wait, and puts these back as they were.
    fn rewrap_around(&mut self, size: Size, places: [Point; 2], follow: &mut [i64], first: usize) -> [Point; 2] {
        let row = first - self.history.len();
        match row.checked_sub(1) {
            Some(before) => self.screen[before].wrapped = false,
            None => self.newest_mut().into_iter().for_each(|r| r.facts.wrapped = false),
        }
        let blank = Row::new(self.size.columns, Cell::default());
        let kept: Vec<Row> = self.screen.iter_mut().skip(row).map(|r| std::mem::replace(r, blank.clone())).collect();
        let mut moved = self.rewrap(size, places.map(|p| if p.row < first { p } else { Point { column: 0, ..p } }), follow);
        let begin = moved[0].row - (places[0].row - first);
        let mut held = self.held;
        for (mut row, packed) in kept.into_iter().zip(self.in_order().iter_mut().skip(begin)) {
            row.resize(size.columns);
            row.wrapped = false;
            held -= packed.held();
            let stamp = packed.stamp;
            packed.take(&mut row);
            packed.stamp = stamp;
            held += packed.held();
        }
        self.held = held;
        for (new, old) in moved.iter_mut().zip(places).filter(|(_, old)| old.row >= first) {
            new.column = old.column;
        }
        moved
    }

    /// Rewraps the last lines, screen included, into the scrollback, from which the
    /// caller fills the screen. All before them wait for [`Self::rewrap_more`]: the
    /// program stands still meanwhile, and its scrollback may be of any length.
    /// Takes and returns the cursor and the saved cursor, counted from the oldest
    /// row that does not wait.
    fn rewrap(&mut self, size: Size, places: [Point; 2], follow: &mut [i64]) -> [Point; 2] {
        let (mut history, screen) = (std::mem::take(self.in_order()), std::mem::take(&mut self.screen));
        let old_rows = history.len();
        let (old, end) = (self.dropped as i64, self.numbers_after(history.len() + screen.len()));
        let needed = follow.iter().filter_map(|n| usize::try_from(n - old).ok()).min().unwrap_or(usize::MAX);
        let (mut cut, mut lines, mut cells) = (history.len(), 0, 0);
        while cut > 0 {
            let filled = lines >= size.rows || cells > size.rows * size.columns;
            // A line may be as long as all the scrollback, and is cut then, unless
            // something in it is to be found again.
            let long = needed == usize::MAX && is_long(history.len() - cut, cells, size.columns);
            if filled && cut <= needed && (long || !history[cut - 1].facts.wrapped) {
                break;
            }
            cut -= 1;
            cells += history[cut].len();
            lines += usize::from(cut == 0 || !history[cut - 1].facts.wrapped);
        }
        self.widest = if self.waiting.is_empty() { self.size.columns } else { self.widest.max(self.size.columns) };
        self.waiting.extend(history.drain(..cut));
        self.held -= history.iter().map(Packed::held).sum::<usize>();
        if self.waiting.back().is_some_and(|r| r.facts.wrapped) {
            let ahead = columns_before(&self.waiting, size.columns);
            self.give_back(&mut history, ahead);
            // One that was split is still the first here.
            cut = old_rows - history.len();
        }
        // New numbers must not collide with the old ones that callers may hold, nor
        // run out for the rows that wait. Each will fill its columns but for one, where
        // a wide character did not fit, and a few are cut in two.
        self.dropped = end + (self.waiting.len() * (self.widest.div_ceil(size.columns - 1) + 1)) as u64;
        let places = places.map(|p| Point { row: p.row - cut, ..p });
        let mut starts = (!follow.is_empty()).then(Vec::new);
        let most = self.limit + self.size.rows + size.rows;
        let (rows, moved, removed) = rewrapped(history, &screen, size.columns, most, places, starts.as_mut(), false);
        for row in follow {
            let index = usize::try_from(*row - old - cut as i64).ok();
            let new = index.and_then(|i| starts.as_ref()?.get(i)?.checked_sub(removed));
            *row = new.map_or(i64::MIN / 2, |new| self.dropped as i64 + new as i64);
        }
        self.history = rows;
        self.history.iter_mut().for_each(|line| {
            self.held += line.held();
            self.revision += 1;
            line.stamp = self.revision;
        });
        moved
    }

    fn numbers_after(&self, rows: usize) -> u64 {
        self.dropped + rows as u64
    }

    /// Goes on where a change of width stopped, for about as many rows as given,
    /// newest first. Says whether there are more.
    pub(crate) fn rewrap_more(&mut self, rows: usize) -> bool {
        let goal = self.waiting.len().saturating_sub(rows);
        self.in_order();
        while self.waiting.len() > goal {
            self.rewrap_last(self.size.columns);
        }
        self.enforce_limit();
        !self.waiting.is_empty()
    }

    /// Puts the last line that waits before the scrollback, or the end of it if it is
    /// a long one. Returns its rows. The scrollback is in order already.
    fn rewrap_last(&mut self, columns: usize) -> usize {
        let Some(last) = self.waiting.pop_back() else { return 0 };
        if self.history.len() >= self.limit {
            // There is no room for it, nor for any before it.
            self.held -= last.held() + self.waiting.drain(..).map(|r| r.held()).sum::<usize>();
            return 0;
        }
        // Most lines fit before and after, and only move over.
        if last.fits(columns) && !self.waiting.back().is_some_and(|r| r.facts.wrapped) {
            self.put_first(last);
            if self.waiting.is_empty() {
                self.waiting = VecDeque::new();
            }
            return 1;
        }
        // The rest of a line whose end is there already.
        let goes_on = last.facts.wrapped;
        self.held -= last.held();
        let mut cells = last.len();
        let mut line = VecDeque::from([last]);
        while !is_long(line.len(), cells, columns)
            && let Some(row) = self.waiting.pop_back_if(|r| r.facts.wrapped)
        {
            self.held -= row.held();
            cells += row.len();
            line.push_front(row);
        }
        if self.waiting.back().is_some_and(|r| r.facts.wrapped) {
            // Its last row must be full where the line goes on.
            let ahead = if goes_on { cells % columns } else { columns_before(&self.waiting, columns) };
            self.give_back(&mut line, ahead);
        }
        let nowhere = Point { row: usize::MAX, column: 0 };
        let (rows, ..) = rewrapped(line, &VecDeque::new(), columns, usize::MAX, [nowhere; 2], None, goes_on);
        let count = rows.len();
        for row in rows.into_iter().rev() {
            self.held += row.held();
            self.put_first(row);
        }
        if self.waiting.is_empty() {
            self.waiting = VecDeque::new();
        }
        count
    }

    /// Puts a row before the scrollback, whose bytes are counted already.
    fn put_first(&mut self, mut row: Packed) {
        self.dropped -= 1;
        self.revision += 1;
        row.stamp = self.revision;
        debug_assert_eq!(self.oldest, 0);
        self.history.push_front(row);
    }

    /// Moves the first cells of a long line to the end of the rows that wait.
    fn give_back(&mut self, line: &mut VecDeque<Packed>, mut cells: usize) {
        while let Some(first) = line.pop_front_if(|r| r.len() <= cells && r.facts.wrapped) {
            cells -= first.len();
            self.held += first.held();
            self.waiting.push_back(first);
        }
        if let Some(first) = line.front_mut().filter(|r| cells > 0 && r.len() > cells) {
            let (left, right) = first.split(cells);
            self.held += left.held();
            self.waiting.push_back(left);
            *first = right;
        }
    }
}

/// Whether this much of a line is enough to wrap at once.
fn is_long(rows: usize, cells: usize, columns: usize) -> bool {
    rows >= 128 && cells >= 4 * columns
}

/// How many cells of what follows still belong to the last row, if the line that these
/// rows end in is wrapped from its start. Of a line longer than any screen could need
/// only the last part is counted: one of its rows is short then, and no text is lost.
fn columns_before(rows: &VecDeque<Packed>, columns: usize) -> usize {
    let cells: usize = rows.iter().rev().take(1 << 16).take_while(|r| r.facts.wrapped).map(Packed::len).sum();
    (columns - cells % columns) % columns
}

/// Wraps rows of any width at another. Gives where two places among them went, and
/// how many rows were dropped from the front because there were more than `most`,
/// which are not counted in the places. `starts` takes where each row begins, with
/// the dropped ones counted. If the last line `goes_on` elsewhere, its last row is full.
#[allow(clippy::too_many_arguments)]
fn rewrapped(history: VecDeque<Packed>, screen: &VecDeque<Row>, columns: usize, most: usize, places: [Point; 2], mut starts: Option<&mut Vec<usize>>, goes_on: bool) -> (VecDeque<Packed>, [Point; 2], usize) {
    let (packed, count) = (history.len(), history.len() + screen.len());
    let mut history = history.into_iter();
    let mut out = Rewrap { rows: VecDeque::with_capacity(count), current: Row::new(columns, Cell::default()), column: 0 };
    let mut moved = places;
    let mut removed = 0;
    let mut continues = false;
    let mut unpacked = Row::default();
    for index in 0..count {
        if let Some(starts) = &mut starts {
            starts.push(removed + out.rows.len());
        }
        let row = match history.next() {
            // Most lines fit before and after, and need no look at their cells.
            Some(row) if !continues && row.fits(columns) => {
                out.rows.push_back(row);
                continue;
            }
            Some(row) => {
                row.unpack(&mut unpacked);
                &unpacked
            }
            None => &screen[index - packed],
        };
        if row.stands_alone() {
            // Blocks and large letters keep their columns. What stands beyond the last one is lost.
            let (mut whole, mut packed) = (row.clone(), Packed::default());
            whole.resize(columns);
            packed.take(&mut whole);
            for (place, _) in moved.iter_mut().zip(places).filter(|(_, old)| old.row == index) {
                *place = Point { row: removed + out.rows.len(), column: place.column.min(columns - 1) };
            }
            out.rows.push_back(packed);
            continue;
        }
        if !continues {
            out.current.facts = Facts { wrapped: false, tall: Stature::Plain, ..row.facts };
        }
        let [cursor, saved] = places.map(|p| (p.row == index).then_some(p.column));
        // A wrapped row is full to its edge, blanks included.
        let mut end = if row.wrapped { row.len() } else { row.used() };
        // Room for the cursor, but only next to text for the saved one:
        // blanks that nobody typed should not wrap.
        for column in [cursor, saved.filter(|&c| c <= end)].into_iter().flatten() {
            end = end.max((column + 1).min(row.len()));
        }
        let mut column = 0;
        while column < end {
            let flags = row.cells()[column].flags;
            let width = match out.fitting(&row.cells()[column..end]) {
                0 if flags.has(Flags::SIZED) => row.piece(column).end - column,
                0 => 1 + flags.has(Flags::WIDE) as usize,
                several => several,
            };
            // One that no row could hold is lost.
            if !flags.has(Flags::WRAP_SPACER) && width <= columns {
                out.push(row, column, width);
            }
            for (place, at) in moved.iter_mut().zip([cursor, saved]) {
                if let Some(at) = at.filter(|at| (column..column + width).contains(at)) {
                    *place = Point { row: removed + out.rows.len(), column: (out.column + at - column).saturating_sub(width) };
                }
            }
            column += width;
        }
        if let Some(at) = saved.filter(|&at| at >= end) {
            moved[1] = Point { row: removed + out.rows.len(), column: out.column + at - end };
        }
        continues = row.wrapped && index + 1 < count;
        if !continues {
            if goes_on && index + 1 == count {
                out.fill();
            }
            out.finish();
        }
        // Narrow rows can outnumber the old ones many times over, so those that the
        // limit would drop anyway are not collected first.
        while index < places[0].row && out.rows.len() > most {
            out.rows.pop_front();
            removed += 1;
        }
    }
    (out.rows, moved.map(|p| Point { row: p.row.saturating_sub(removed), ..p }), removed)
}

struct Rewrap {
    rows: VecDeque<Packed>,
    /// The row being filled, at full width.
    current: Row,
    column: usize,
}

impl Rewrap {
    fn finish(&mut self) {
        let mut row = Packed::default();
        row.take(&mut self.current);
        self.current.clear(Cell::default());
        self.rows.push_back(row);
        self.column = 0;
    }

    /// Ends the row, but not its line.
    fn fill(&mut self) {
        let mut spacer = Cell::default();
        spacer.flags.set(Flags::WRAP_SPACER, true);
        self.current.fill(self.column, self.current.len(), spacer);
        self.current.wrapped = true;
    }

    /// How many of these cells go into one row together, all of them characters of one column.
    fn fitting(&self, cells: &[Cell]) -> usize {
        let room = match self.current.len() - self.column {
            0 => self.current.len(),
            room => room,
        };
        cells.iter().take(room).take_while(|c| !c.flags.is_part()).count()
    }

    fn push(&mut self, source: &Row, column: usize, width: usize) {
        let columns = self.current.len();
        if self.column + width > columns {
            self.fill();
            self.finish();
        }
        self.current.copy_from(source, column..column + width, self.column);
        self.column += width;
    }
}
