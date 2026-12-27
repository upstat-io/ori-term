//! Printing, cursor movement, erasing and scrolling.

use super::written::Counts;
use super::{Cursor, Machine, Screen, Terminal};
use crate::bidi::Path;
use crate::cell::{Cell, Flags, LONG, LineSize, MAX_CLUSTER, Mark, Pen, Row, Run};
use crate::charsets::{Charset, Letter};
use crate::graphics::Which;
use crate::grid::Point;
use crate::loaded::{BLOCK, Loaded, SoftSet};
use crate::mode::{Mode, Modes};
use crate::parser::{Handler, ascii_len, first_character, is_c1, letters_len};
use crate::width::{alone, columns, columns_as, columns_of_other, is_ambiguous, is_joined_picture, is_no_character, is_picture};
use std::fmt::Write;
use std::ops::Range;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

impl Terminal {
    /// Clears the scrollback, and with `screen_too` all that stands above the prompt as well.
    pub fn clear(&mut self, screen_too: bool) {
        self.state.clear(screen_too);
    }

    /// The same as with `screen_too`, but of the prompt only the row with the cursor stays, and
    /// nothing below it. For where somebody else has a copy of the screen that can keep no more.
    pub fn clear_to_row(&mut self) {
        self.state.clear_to_row();
    }
}

impl Screen {
    /// Whether nothing but text follows the rows when they move.
    fn is_bare(&self) -> bool {
        self.graphics.is_empty() & self.ruled.is_empty()
    }

    /// Scrolls text and pictures. What goes into the scrollback keeps its number,
    /// and then rows below the region, which stay in place, get others.
    fn scroll_up(&mut self, rows: Range<usize>, columns: Range<usize>, count: usize) {
        if !self.is_bare() {
            return self.scroll_up_with_pictures(rows, columns, count);
        }
        self.grid.scroll_up(rows, columns, count, &self.cursor.pen);
    }

    /// Erases the tall blocks of which something is to be erased.
    fn make_way(&mut self, rows: Range<usize>, columns: Range<usize>, selective: bool) {
        if !selective || !self.grid.has_tall() {
            return self.grid.make_way(rows, columns);
        }
        for row in rows {
            for column in columns.clone() {
                if self.grid.row(row).cells().get(column).is_some_and(|c| !c.flags.has(Flags::PROTECTED)) {
                    self.grid.make_way(row..row + 1, column..column + 1);
                }
            }
        }
    }
}

/// Stands for a letter that had no room as the last one printed. No program can print this one.
const LEFT_OUT: char = char::MAX;

/// When a character is not simply put in its cell.
const CAREFUL: Modes = Modes::of(&[Mode::Insert]).and(Modes::COPYING);

impl Machine {
    /// What erasing and scrolling leave behind.
    #[inline]
    fn blank(&self) -> Cell {
        if self.modes.get(Mode::PlainErase) { Cell::default() } else { self.screen().cursor.pen.blank() }
    }

    pub(super) fn put_ascii(&mut self, run: &[u8]) {
        if self.screen().cursor.letters.special() {
            return run.iter().for_each(|&b| self.put_byte(b));
        }
        if self.modes.any(CAREFUL) || self.screen().grid.has_tall() {
            return self.put_ascii_with_care(run);
        }
        self.write_ascii::<false>(run);
    }

    #[cold]
    fn put_ascii_with_care(&mut self, run: &[u8]) {
        if self.modes.any(CAREFUL) {
            return run.iter().for_each(|&b| self.put(b as char));
        }
        self.write_ascii::<true>(run);
    }

    /// `TALL` is whether tall blocks or large letters may be on the screen. Of those, only a row
    /// with a part of a block has to be written letter by letter.
    #[inline(always)]
    fn write_ascii<const TALL: bool>(&mut self, run: &[u8]) {
        let mut rest = run;
        while !rest.is_empty() {
            self.wrap_if_pending();
            if TALL && self.is_beside_block() {
                self.put(rest[0] as char);
                rest = &rest[1..];
                continue;
            }
            let limit = if TALL { self.right_limit() } else { self.usual_limit() };
            let screen = self.screen_mut();
            let Point { row, column } = screen.cursor.point;
            let (now, later) = rest.split_at(rest.len().min(limit - column));
            let line = screen.grid.row_for_text(row);
            line.write_ascii(column, now, &screen.cursor.pen);
            let sent = screen.cursor.sent.take();
            if line.turned && sent == Some(Point { row, column }) {
                line.place(column);
            }
            screen.cut_pictures(row..row + 1, column..column + now.len());
            self.advance_cursor(column, now.len(), limit);
            rest = later;
        }
        self.joinable = true;
        self.last_printed = run.last().map(|&b| b as char);
        self.repeatable = self.last_printed;
    }

    fn is_beside_block(&self) -> bool {
        self.screen().grid.row(self.screen().cursor.point.row).is_tall()
    }

    /// Puts text of which not all is ASCII. Characters that join nothing are written together, as
    /// far as the row goes, and all others one by one. Returns how many bytes it was, up to the
    /// first that are not whole valid UTF-8.
    pub(super) fn put_text(&mut self, text: &[u8]) -> usize {
        if self.ambiguous_wide { self.put_text_wide(text) } else { self.put_text_as::<false>(text) }
    }

    #[cold]
    fn put_text_wide(&mut self, text: &[u8]) -> usize {
        self.put_text_as::<true>(text)
    }

    /// `WIDE` is whether characters of ambiguous width take two columns.
    #[inline(always)]
    fn put_text_as<const WIDE: bool>(&mut self, text: &[u8]) -> usize {
        let plain = !self.modes.any(CAREFUL) && !self.screen().cursor.letters.special();
        let tall = self.screen().grid.has_tall();
        let mut at = 0;
        while let Some((c, length)) = first_character(&text[at..]) {
            let rest = &text[at..];
            if c.is_ascii() {
                let len = ascii_len(rest);
                let alone_after = || first_character(&rest[len..]).is_some_and(|(c, _)| alone::<WIDE>(c) > 0);
                if !plain || len >= LONG || !alone_after() {
                    self.put_ascii(&rest[..len]);
                    at += len;
                    continue;
                }
            }
            let done = if plain { self.put_run::<WIDE>(c, rest, tall) } else { 0 };
            if done > 0 {
                at += done;
                continue;
            }
            if plain && is_picture(c) {
                // Taken anew, so that nothing more has to be at hand for the text that most is.
                at += self.put_joined(c, &text[at..]);
                continue;
            }
            if !is_c1(c) {
                if plain { self.put_other(c) } else { self.print(c) }
            }
            at += length;
        }
        at
    }

    /// Puts a character that is no picture.
    #[inline(never)]
    fn put_other(&mut self, c: char) {
        let width = if self.ambiguous_wide { self.wide_columns(c) } else { columns_of_other(c) };
        self.put_as(c, width);
    }

    /// Puts the picture that a text begins with and all that is joined to it, which is set once
    /// and not again with each character. Returns how many bytes that were.
    #[inline(never)]
    fn put_joined(&mut self, c: char, text: &[u8]) -> usize {
        let length = c.len_utf8();
        if self.join(c, 2) {
            return length;
        }
        self.put_own(c, 2);
        if !self.modes.get(Mode::GraphemeClusters) || self.is_left_out() {
            return length;
        }
        let whole = joined_picture(text);
        if whole.len() > length {
            let screen = self.screen_mut();
            let Point { row, column } = screen.cursor.point;
            let line = screen.grid.row_mut(row);
            let last = if screen.cursor.pending_wrap { column } else { column.saturating_sub(1) };
            line.set_cluster(line.piece(last).start, whole);
            self.last_printed = whole.chars().next_back();
        }
        whole.len()
    }

    /// Writes the characters at the start of a text that join nothing, up to the end of the row.
    /// Returns how many bytes that were. `tall` is whether tall blocks or large letters may be on
    /// the screen: beside a block, nothing is written so.
    fn put_run<const WIDE: bool>(&mut self, first: char, text: &[u8], tall: bool) -> usize {
        // What was printed last may join even those, if it is no such character itself.
        if alone::<WIDE>(first) == 0 || self.joinable && self.last_printed.is_some_and(|c| alone::<WIDE>(c) == 0 && may_join(c, first)) {
            return 0;
        }
        self.wrap_if_pending();
        if tall && self.is_beside_block() {
            return 0;
        }
        let limit = if tall { self.right_limit() } else { self.usual_limit() };
        let screen = self.screen_mut();
        let Point { row, column } = screen.cursor.point;
        if column + alone::<WIDE>(first) > limit {
            return 0;
        }
        let line = screen.grid.row_for_text(row);
        let Run { columns, bytes, last } = line.write_alone::<WIDE>(column..limit, text, &screen.cursor.pen);
        let sent = screen.cursor.sent.take();
        if line.turned && sent == Some(Point { row, column }) {
            line.place(column);
        }
        screen.cut_pictures(row..row + 1, column..column + columns);
        self.advance_cursor(column, columns, limit);
        self.joinable = true;
        self.last_printed = Some(last);
        self.repeatable = self.last_printed;
        if WIDE {
            self.repeats_narrow = false;
        }
        bytes
    }

    /// Puts what a byte stands for in the sets that are in force.
    pub(super) fn put_byte(&mut self, byte: u8) {
        // Controls of one byte are no characters.
        if (0x80..0xa0).contains(&byte) {
            return;
        }
        let national = self.modes.get(Mode::NationalSets);
        match self.cursor().letters.letter(byte, national) {
            // An accent that waits keeps what comes from joining what was before it.
            Letter::Nothing => self.joinable &= byte == 0x7f,
            Letter::One(c) => self.put_narrow(c),
            Letter::Loaded(set, byte) => self.put_from_set(set, byte),
            Letter::Accented(c, accents) => {
                self.put_narrow(c);
                self.put_accents(accents);
            }
        }
    }

    /// A character while a set is in force. The sets have no say in what is not ASCII, as that
    /// is the same letter in all of them.
    #[cold]
    pub(super) fn put_translated(&mut self, c: char) {
        if c.is_ascii() {
            return self.put_byte(c as u8);
        }
        let accents = self.cursor().letters.passed();
        self.put(c);
        self.put_accents(accents);
    }

    fn put_accents(&mut self, accents: [char; 2]) {
        accents.into_iter().filter(|a| *a != '\0').for_each(|a| self.put(a));
    }

    /// Designates a set, by what stands between ESC and the final byte.
    pub(super) fn designate(&mut self, between: &[u8], end: u8) {
        let (two_bytes, between) = between.strip_prefix(b"$").map_or((false, between), |rest| (true, rest));
        let (slot, wide, before) = match between {
            [] => (0, false, None),
            [slot @ b'('..=b'+', before @ ..] => (slot - b'(', false, Some(before)),
            [slot @ b'-'..=b'/', before @ ..] => (slot - b',', true, Some(before)),
            _ => return,
        };
        let set = match before.unwrap_or_default() {
            [] if end == b'<' => Some(self.preferred),
            [] => Charset::named(None, end, wide),
            [before] => Charset::named(Some(*before), end, wide),
            _ => None,
        };
        // A font that a program loads may take the name of a set, but not of those that all
        // programs rely on, or it could leave the next one with its letters.
        let usual = matches!((before.unwrap_or_default(), end), ([], b'0' | b'<' | b'>' | b'A' | b'B') | (b"%", b'5'));
        let loaded = || self.loaded.as_ref()?.set_named(before.unwrap_or_default(), end, wide).map(|set| Charset::soft(set, wide));
        let set = if usual { set } else { loaded().or(set) };
        // A set that is not known is ASCII, and so is one of two bytes: its pairs show as two
        // letters, which take the room that the one character would.
        let set = set.filter(|_| !two_bytes).unwrap_or_default();
        self.cursor().letters.designate(slot.into(), set);
    }

    /// DECAUPSS
    pub(super) fn prefer(&mut self, wide: bool, name: &[u8]) {
        let set = match name {
            [end] => Charset::named(None, *end, wide),
            [before, end] => Charset::named(Some(*before), *end, wide),
            _ => None,
        };
        self.preferred = set.unwrap_or(self.preferred);
    }

    pub(super) fn put(&mut self, c: char) {
        let width = if self.ambiguous_wide { self.wide_columns(c) } else { columns(c) };
        self.put_as(c, width);
    }

    /// A character of the last plane, which a program may have loaded.
    #[cold]
    fn put_far(&mut self, c: char) {
        match self.loaded.as_ref().and_then(|store| store.at(c)).cloned() {
            Some(loaded) => self.put_loaded(c, loaded),
            None => self.put_unloaded(c),
        }
    }

    /// The character at a place of a set that a program loaded.
    #[cold]
    fn put_from_set(&mut self, set: SoftSet, byte: u8) {
        match self.loaded.as_ref().and_then(|store| store.in_set(set, byte)).cloned() {
            // No letter would say what is seen, so it is one that means nothing.
            Some(loaded) => self.put_loaded(char::from_u32(0xef00 | u32::from(byte)).unwrap_or_default(), loaded),
            None => self.put_narrow(char::REPLACEMENT_CHARACTER),
        }
    }

    /// As if nothing was loaded.
    fn put_unloaded(&mut self, c: char) {
        let store = self.loaded.take();
        self.put_as(c, columns(c));
        self.loaded = store;
    }

    pub(super) fn put_loaded(&mut self, c: char, loaded: Arc<Loaded>) {
        // It joins nothing before it, so it gets a cell.
        self.joinable = false;
        self.put_unloaded(c);
        let screen = self.screen_mut();
        let Point { row, column } = screen.cursor.point;
        let at = if screen.cursor.pending_wrap { column } else { column.saturating_sub(1) };
        screen.grid.row_mut(row).show(at, loaded);
    }

    /// What the last letter shows, if a program loaded that.
    fn loaded_before(&self, c: char) -> Option<Arc<Loaded>> {
        let Cursor { point, pending_wrap, .. } = &self.screen().cursor;
        let row = self.screen().grid.row(point.row);
        let at = if *pending_wrap { point.column } else { point.column.checked_sub(1)? };
        row.loaded(at).filter(|_| row.cells()[at].ch == c).cloned()
    }

    #[cold]
    fn wide_columns(&mut self, c: char) -> usize {
        self.repeats_narrow = false;
        columns_as::<true>(c)
    }

    /// Every letter of a set takes one column, frames too: who asks for a set counts so.
    fn put_narrow(&mut self, c: char) {
        self.put_as(c, columns(c));
        self.repeats_narrow = true;
    }

    fn put_as(&mut self, c: char, width: usize) {
        if width == 0 || !c.is_ascii() {
            if c >= *BLOCK.start() && self.loaded.is_some() {
                return self.put_far(c);
            }
            if is_no_character(c) || self.join(c, width) {
                return;
            }
        }
        // A combining character with nothing before it has no cell to go in.
        if width > 0 {
            self.put_own(c, width);
        }
    }

    /// Puts a character that joins nothing before it.
    #[inline(always)]
    fn put_own(&mut self, c: char, width: usize) {
        self.wrap_if_pending();
        let mut limit = self.right_limit();
        if width == 2 && self.cursor().point.column + 2 > limit {
            if limit - self.left_limit() < 2 || !self.modes.get(Mode::AutoWrap) {
                return self.leave_out(c);
            }
            self.wrap_early(self.screen().cursor.point.column, limit);
        }
        self.pass_tall(width);
        limit = self.right_limit();
        let careful = self.modes.any(CAREFUL);
        let insert = careful && self.modes.get(Mode::Insert);
        let blank = self.blank();
        let screen = self.screen_mut();
        let Point { row, column } = screen.cursor.point;
        screen.grid.make_way(row..row + 1, column..if insert { limit } else { column + width });
        let line = screen.grid.row_mut(row);
        if insert {
            line.insert(column, limit, width, blank);
        }
        line.write(column, c, width == 2, &screen.cursor.pen);
        let sent = screen.cursor.sent.take();
        if line.turned && sent == Some(Point { row, column }) {
            line.place(column);
        }
        screen.cut_pictures(row..row + 1, column..if insert { limit } else { column + width });
        self.advance_cursor(column, width, limit);
        self.joinable = true;
        self.last_printed = Some(c);
        self.repeatable = Some(c);
        if careful {
            self.copies(c);
        }
    }

    /// Prints nothing of a letter that has no room, and remembers it for what may join it.
    #[cold]
    fn leave_out(&mut self, c: char) {
        self.joinable = true;
        self.last_printed = Some(LEFT_OUT);
        self.asked.clear();
        self.asked.push(c);
    }

    #[inline]
    pub(super) fn is_left_out(&self) -> bool {
        self.last_printed == Some(LEFT_OUT) && self.joinable
    }

    /// Whether a character belongs to the letter that was left out, and so is left out too. The
    /// letter that stands before the cursor would be another one with it.
    #[cold]
    fn join_left_out(&mut self, c: char, width: usize) -> bool {
        let length = self.asked.len();
        if width > 0 && !(self.modes.get(Mode::GraphemeClusters) && self.asked.chars().next_back().is_some_and(|last| may_join(last, c))) {
            return false;
        }
        self.asked.push(c);
        let joins = width == 0 || is_one_letter(&self.asked, c);
        if !joins || self.asked.len() > MAX_CLUSTER {
            self.asked.truncate(length);
        }
        joins
    }

    /// Has a terminal that goes on as this one leave out the same letter. Its cursor is there already.
    pub(super) fn left_out_again(&self, out: &mut dyn Write) -> bool {
        if self.is_left_out() {
            // One that is only wide by choice needs that choice to have no room.
            let by_choice = self.asked.chars().next().is_some_and(|c| columns(c) < 2);
            let _ = write!(out, "{}{}{}", if by_choice { Counts::Two.told() } else { "" }, self.asked, if by_choice { Counts::One.told() } else { "" });
        }
        self.is_left_out()
    }

    /// Adds a character to the cluster before the cursor, if it belongs there.
    fn join(&mut self, c: char, width: usize) -> bool {
        if self.is_left_out() {
            return self.join_left_out(c, width);
        }
        let clusters = self.modes.get(Mode::GraphemeClusters);
        if width > 0 && !(clusters && self.joinable) {
            return false;
        }
        if width > 0 && !may_join(self.last_printed.unwrap_or(' '), c) {
            return false;
        }
        let (limit, ambiguous_wide, keeps_width) = (self.right_limit(), self.ambiguous_wide, self.keeps_width);
        let screen = self.screen_mut();
        let Point { row, column } = screen.cursor.point;
        let line = screen.grid.row(row);
        let Some(mut target) = (if screen.cursor.pending_wrap { Some(column) } else { column.checked_sub(1) }) else {
            return false;
        };
        if line.cells()[target].flags.has(Flags::SIZED) {
            return self.join_block(Point { row, column: target }, c, width);
        }
        if line.cells()[target].flags.has(Flags::SPACER) {
            target -= 1;
        }
        let cell = line.cells()[target];
        // Whatever Unicode joins to a blank is counted apart by programs.
        if width > 0 && cell.ch == ' ' {
            return false;
        }
        let mut text = std::mem::take(&mut self.asked);
        let screen = self.screen_mut();
        let line = screen.grid.row(row);
        line.cluster_with(target, c, &mut text);
        if width > 0 && !is_one_letter(&text, c) {
            self.asked = text;
            return false;
        }
        // Presentation selectors and joined emoji can change a cell's width. No other sign
        // without columns does. The table for whole texts counts a few signs otherwise than
        // `columns`, so a selector has to make a difference in that table.
        let wide = cell.flags.has(Flags::WIDE);
        let changes = match c {
            '\u{fe0e}' | '\u{fe0f}' => wide == (c == '\u{fe0e}') && text[..text.len() - c.len_utf8()].width() != text.width(),
            _ => width > 0 && !wide,
        };
        let becomes = if clusters && !keeps_width && changes { text.width() } else { 0 };
        let line = screen.grid.row_mut(row);
        line.set_cluster(target, &text);
        if !wide && becomes >= 2 {
            self.widen(target, limit);
        } else if wide && becomes == 1 && !(ambiguous_wide && is_ambiguous(cell.ch)) {
            line.narrow(target);
            self.advance_cursor(target, 1, limit);
        }
        self.asked = text;
        self.last_printed = Some(c);
        if self.modes.any(Modes::COPYING) {
            self.copies(c);
        }
        true
    }

    /// Only what takes no room of its own joins the text of a block.
    #[cold]
    fn join_block(&mut self, at: Point, c: char, width: usize) -> bool {
        if width == 0 {
            self.screen_mut().grid.add_to_block(at.row, at.column, c);
            self.copies(c);
        }
        width == 0
    }

    /// Gives a cluster its second column, on the next row if this one is full.
    fn widen(&mut self, mut column: usize, mut limit: usize) {
        if column + 2 > limit {
            if !self.modes.get(Mode::AutoWrap) || limit - self.left_limit() < 2 {
                return;
            }
            let row = self.cursor().point.row;
            let source = self.screen().grid.row(row).clone();
            self.wrap_early(column, limit);
            let to = self.cursor().point;
            let line = self.screen_mut().grid.row_mut(to.row);
            line.split_wide(to.column, to.column + 1);
            line.copy_from(&source, column..column + 1, to.column);
            (column, limit) = (to.column, self.right_limit());
        }
        let insert = self.modes.get(Mode::Insert);
        let blank = self.blank();
        let screen = self.screen_mut();
        let line = screen.grid.row_mut(screen.cursor.point.row);
        if insert {
            line.insert(column + 1, limit, 1, blank);
        }
        line.widen(column);
        self.advance_cursor(column, 2, limit);
    }

    /// Wraps before the end of the row, because a wide character needs more
    /// room than is left.
    pub(super) fn wrap_early(&mut self, column: usize, limit: usize) {
        let whole = self.wraps_whole_rows();
        let mut blank = self.blank();
        let screen = self.screen_mut();
        let row = screen.cursor.point.row;
        screen.grid.make_way(row..row + 1, column..limit);
        blank.flags.set(Flags::WRAP_SPACER, whole && !screen.grid.row(row).stands_alone());
        screen.grid.row_mut(row).fill(column, limit, blank);
        self.wrap();
    }

    pub(super) fn advance_cursor(&mut self, column: usize, width: usize, limit: usize) {
        let cursor = self.cursor();
        cursor.pending_wrap = column + width >= limit;
        cursor.point.column = (column + width).min(limit - 1);
    }

    pub(super) fn wrap_if_pending(&mut self) {
        if self.cursor().pending_wrap && self.modes.get(Mode::AutoWrap) {
            self.wrap();
        }
        self.cursor().pending_wrap = false;
    }

    /// Text wrapped inside side margins is not one line across the screen, nor
    /// is there a next row when the cursor is stuck below the scroll region.
    fn wraps_whole_rows(&self) -> bool {
        let next = self.screen().cursor.point.row + 1;
        self.columns.len() == self.size().columns && (next < self.size().rows || next == self.rows.end)
    }

    pub(super) fn wrap(&mut self) {
        let whole = self.wraps_whole_rows();
        let screen = self.screen_mut();
        let line = screen.grid.row_for_text(screen.cursor.point.row);
        if whole && !line.stands_alone() {
            line.wrapped = true;
        } else {
            line.end_line();
        }
        if self.printing_again {
            let color = std::mem::take(&mut self.cursor().pen.bg);
            self.next_row(true);
            self.cursor().pen.bg = color;
        } else {
            self.next_row(true);
        }
        self.cursor().point.column = self.columns.start;
        let screen = self.screen_mut();
        if screen.grid.has_tall() && screen.grid.row(screen.cursor.point.row).stands_alone() {
            screen.grid.end_line_above(screen.cursor.point.row);
        }
    }

    /// The column writing stops at: the right margin, or the edge outside it. Large letters
    /// reach the edge sooner.
    pub(super) fn right_limit(&self) -> usize {
        let limit = self.usual_limit();
        if self.modes.any(Modes::LARGE) { limit.min(self.screen().edge_of_line(self.screen().cursor.point)) } else { limit }
    }

    /// The same where no letters are large.
    fn usual_limit(&self) -> usize {
        if self.screen().cursor.point.column < self.columns.end { self.columns.end } else { self.size().columns }
    }

    pub(super) fn left_limit(&self) -> usize {
        if self.screen().cursor.point.column >= self.columns.start { self.columns.start } else { 0 }
    }

    pub(super) fn repeat_last(&mut self, count: usize) {
        let size = self.size();
        if let Some(c) = self.repeatable {
            let count = count.min(size.rows * size.columns);
            if matches!(c, ' '..='~') && !self.screen().cursor.letters.special() {
                let run = [c as u8; 256];
                (0..count).step_by(run.len()).for_each(|done| self.put_ascii(&run[..run.len().min(count - done)]));
            } else {
                if let Some(loaded) = self.loaded_before(c) {
                    return (0..count).for_each(|_| self.put_loaded(c, loaded.clone()));
                }
                let narrow = self.repeats_narrow;
                (0..count).for_each(|_| if narrow { self.put_narrow(c) } else { self.put(c) });
            }
        }
    }

    pub(super) fn in_side_margins(&self) -> bool {
        self.columns.contains(&self.screen().cursor.point.column)
    }

    pub(super) fn index(&mut self) {
        self.next_row(false);
    }

    pub(super) fn line_feed(&mut self) {
        // Every line that is printed asks this, so it is asked once for all that is rare.
        const RARE: Modes = Modes::of(&[Mode::LineFeedNewLine, Mode::PlainErase]).and(Modes::COPYING).and(Modes::TURNED).and(Modes::LARGE);
        if self.modes.any(RARE) {
            return self.line_feed_with_care();
        }
        self.step_down(false);
    }

    /// Puts the lines of a flood of plain text where they end up, as if each had been printed, and
    /// returns how many bytes that were. It is none if they are too few or it is not that simple
    /// here, and then nothing changed.
    ///
    /// Nearly all of them leave the region that scrolls before anybody can look. Those go to the
    /// scrollback at once, or nowhere if it takes none from there. The cursor waits at the top of
    /// the region for those that stay.
    // Apart, as it is seldom called from where every byte passes.
    #[inline(never)]
    pub(super) fn pass_lines(&mut self, text: &[u8]) -> usize {
        const RARE: Modes = Modes::of(&[Mode::LineFeedNewLine, Mode::PlainErase]).and(CAREFUL).and(Modes::TURNED).and(Modes::LARGE);
        let columns = self.size().columns;
        let rows = self.rows.clone();
        // A guess by the first line, so that no time is lost on what is too little.
        let first = letters_len(text);
        let stay = rows.len() - 1;
        if stay == 0 || first > columns || (first + 2) * stay >= text.len() {
            return 0;
        }
        let screen = self.screen();
        let Cursor { point, sent, pen, pending_wrap, letters } = &screen.cursor;
        let at_end = *point == Point { row: rows.end - 1, column: 0 } && !pending_wrap && sent.is_none();
        let usual = !self.modes.any(RARE) && self.columns == (0..columns) && !letters.special() && pen.is_plain();
        if !(at_end && usual && screen.is_bare() && screen.grid.is_ready_for_lines(rows.end - 1)) {
            return 0;
        }
        let keeps = rows.start == 0 && screen.grid.keeps();
        // The last lines found, in turn. Which of them stay is only known at the end.
        let mut last = vec![(0, 0); stay];
        let (mut at, mut found, mut printed) = (0, 0, None);
        loop {
            let length = letters_len(&text[at..]);
            if length > columns || text.get(at + length..at + length + 2) != Some(b"\r\n") {
                break;
            }
            let place = &mut last[found % stay];
            if found >= stay {
                if found == stay {
                    self.scroll_rows_up(stay, false);
                }
                let line = &text[place.0..place.0 + place.1];
                if keeps {
                    self.screen_mut().grid.keep_line(line);
                }
                printed = line.last().copied().or(printed);
            }
            *place = (at, length);
            found += 1;
            at += length + 2;
        }
        if found <= stay {
            return 0;
        }
        self.cursor().point.row = rows.start;
        if let Some(letter) = printed {
            self.last_printed = Some(letter as char);
            self.repeatable = self.last_printed;
        }
        last[found % stay].0
    }

    #[cold]
    fn line_feed_with_care(&mut self) {
        self.copies('\n');
        self.index();
        if self.modes.get(Mode::LineFeedNewLine) {
            self.carriage_return();
        }
    }

    fn next_row(&mut self, wrapping: bool) {
        const RARE: Modes = Modes::of(&[Mode::PlainErase]).and(Modes::TURNED).and(Modes::LARGE);
        if self.modes.any(RARE) {
            return self.next_row_with_care(wrapping);
        }
        self.step_down(wrapping);
    }

    #[cold]
    fn next_row_with_care(&mut self, wrapping: bool) {
        if self.modes.get(Mode::PlainErase) {
            self.plainly(|machine| machine.step_down(wrapping));
        } else {
            self.step_down(wrapping);
        }
        // What is wrapped is of the line before.
        if !wrapping && self.modes.any(Modes::TURNED) {
            self.give_path(self.screen().cursor.point.row, self.path);
        }
        self.mind_large();
    }

    // Every line of output comes through here, and as a call of its own it costs half a percent.
    #[inline]
    fn step_down(&mut self, wrapping: bool) {
        let end = self.rows.end;
        let screen = self.screen_mut();
        let last = screen.grid.size().rows - 1;
        let cursor = &mut screen.cursor;
        cursor.pending_wrap = false;
        if cursor.point.row + 1 == end {
            if self.in_side_margins() {
                self.scroll_rows_up(1, wrapping);
            }
        } else if cursor.point.row < last {
            cursor.point.row += 1;
        }
    }

    pub(super) fn reverse_index(&mut self) {
        let row = self.cursor().point.row;
        self.cursor().pending_wrap = false;
        if row == self.rows.start {
            if self.in_side_margins() {
                self.scroll_down(self.rows.clone(), 1);
            }
        } else if row > 0 {
            self.cursor().point.row -= 1;
            self.mind_large();
        }
    }

    pub(super) fn back_index(&mut self) {
        let column = self.cursor().point.column;
        self.cursor().pending_wrap = false;
        if column == self.columns.start {
            self.shift_columns(column, 1, true);
        } else if column > 0 {
            self.cursor().point.column -= 1;
        }
    }

    pub(super) fn forward_index(&mut self) {
        let column = self.cursor().point.column;
        if column + 1 == self.columns.end {
            self.shift_columns(self.columns.start, 1, false);
        } else if column + 1 < self.size().columns {
            self.cursor().point.column += 1;
            self.mind_large();
        }
    }

    /// `wrapping` is whether the bottom row's line goes on in the new row.
    pub(super) fn scroll_up(&mut self, count: usize, wrapping: bool) {
        if self.modes.get(Mode::PlainErase) {
            self.plainly(|machine| machine.scroll_rows_up(count, wrapping));
            return self.mind_large();
        }
        self.scroll_rows_up(count, wrapping);
        self.mind_large();
    }

    /// Does something with the usual background in place of the current one.
    #[cold]
    fn plainly(&mut self, act: impl FnOnce(&mut Self)) {
        let background = std::mem::take(&mut self.cursor().pen.bg);
        act(self);
        self.cursor().pen.bg = background;
    }

    fn scroll_rows_up(&mut self, count: usize, wrapping: bool) {
        let (rows, columns) = (self.rows.clone(), self.columns.clone());
        let below = rows.end < self.size().rows;
        let screen = self.screen_mut();
        screen.grid.part(rows.clone(), columns.clone());
        if below && !wrapping {
            screen.grid.end_line_above(rows.end);
        }
        screen.scroll_up(rows, columns, count);
    }

    pub(super) fn scroll_down(&mut self, rows: Range<usize>, count: usize) {
        let columns = self.columns.clone();
        let plain = self.modes.get(Mode::PlainErase).then(Pen::default);
        let screen = self.screen_mut();
        let (first, by) = (screen.grid.number(0), count.min(rows.len()) as i64);
        screen.grid.part(rows.clone(), columns.clone());
        if rows.end < screen.grid.size().rows {
            screen.grid.part_rows(rows.end - by as usize);
        }
        screen.grid.scroll_down(rows.clone(), columns.clone(), count, plain.as_ref().unwrap_or(&screen.cursor.pen));
        if !screen.is_bare() {
            screen.move_pictures(first, rows, columns, by);
        }
        self.mind_large();
    }

    /// Kitty's unscroll: rows come back from the scrollback, and blank ones once it is empty.
    #[cold]
    pub(super) fn scroll_back(&mut self, count: usize) {
        let (rows, size) = (self.rows.clone(), self.size());
        let mut done = 0;
        if rows.start == 0 && self.columns == (0..size.columns) && !self.on_alternate {
            let screen = self.screen_mut();
            screen.grid.part_rows(rows.end);
            screen.grid.part_rows(rows.end.saturating_sub(count));
            done = screen.grid.scroll_back(rows.end, count);
            if done > 0 && !screen.is_bare() {
                // What left at the bottom is gone. All of the rest keeps its number but for the
                // rows below, which now have lower ones.
                let (first, by) = (screen.grid.number(0), done as u64);
                screen.graphics.scroll(first..first + rows.end as u64 + by, 0..usize::MAX, by as i64);
                screen.graphics.renumber(first + by, by.wrapping_neg());
                screen.ruled.scroll(first..first + rows.end as u64 + by, by as i64);
                screen.ruled.renumber(first + by, by.wrapping_neg());
            }
        }
        if count > done {
            self.scroll_down(rows, count - done);
        }
        self.look_for_large();
    }

    pub(super) fn carriage_return(&mut self) {
        let left = self.left_limit();
        let cursor = self.cursor();
        cursor.pending_wrap = false;
        cursor.point.column = left;
    }

    /// CUB and BS. Reverse wrap goes on at the end of the row above, but only
    /// within one wrapped line unless it is allowed anywhere; then it also goes
    /// round from the top margin to the bottom one.
    pub(super) fn move_left(&mut self, mut count: usize) {
        let anywhere = self.modes.get(Mode::ReverseWrapAnywhere);
        if !self.modes.get(Mode::AutoWrap) || !(anywhere || self.modes.get(Mode::ReverseWrap)) {
            return self.move_by(0, -(count as isize));
        }
        let (top, bottom, right) = (self.rows.start, self.rows.end - 1, self.columns.end - 1);
        count -= std::mem::take(&mut self.cursor().pending_wrap) as usize;
        loop {
            let left = self.left_limit();
            let point = &mut self.cursor().point;
            let step = count.min(point.column - left);
            point.column -= step;
            count -= step;
            let row = point.row;
            let above = if anywhere && row == top { Some(bottom) } else { row.checked_sub(1) };
            let Some(above) = above.filter(|&r| count > 0 && (anywhere || self.screen().grid.row(r).wrapped)) else { return };
            self.cursor().point = Point { row: above, column: right };
            self.mind_large();
            count -= 1;
        }
    }

    pub(super) fn tab(&mut self, count: usize) {
        let last = self.right_limit() - 1;
        for _ in 0..count.min(last + 1) {
            let column = self.cursor().point.column;
            self.cursor().point.column = self.tabs.range(column + 1..).next().map_or(last, |&t| t.min(last));
        }
    }

    pub(super) fn back_tab(&mut self, count: usize) {
        let first = if self.modes.get(Mode::Origin) { self.left_limit() } else { 0 };
        self.cursor().pending_wrap = false;
        for _ in 0..count.min(self.size().columns) {
            let column = self.cursor().point.column;
            self.cursor().point.column = self.tabs.range(..column).next_back().map_or(first, |&t| t.max(first));
        }
    }

    /// The part of the screen that coordinates count from and stay within.
    pub(super) fn addressable(&self) -> (Range<usize>, Range<usize>) {
        if self.modes.get(Mode::Origin) {
            return (self.rows.clone(), self.columns.clone());
        }
        (0..self.size().rows, 0..self.size().columns)
    }

    /// Moves to an absolute place, relative to the margins in origin mode.
    pub(super) fn move_to(&mut self, row: usize, column: usize) {
        const RARE: Modes = Modes::of(&[Mode::Origin]).and(Modes::LARGE);
        if self.modes.any(RARE) {
            return self.move_with_care(row, column);
        }
        let size = self.size();
        self.go_to(Point { row: row.min(size.rows - 1), column: column.min(size.columns - 1) });
    }

    #[cold]
    fn move_with_care(&mut self, row: usize, column: usize) {
        let (rows, columns) = self.addressable();
        self.go_to(Point { row: (rows.start + row).min(rows.end - 1), column: (columns.start + column).min(columns.end - 1) });
        self.mind_large();
    }

    fn go_to(&mut self, point: Point) {
        let cursor = self.cursor();
        (cursor.point, cursor.sent) = (point, Some(point));
        cursor.pending_wrap = false;
    }

    /// The cursor's place as `move_to` counts it.
    pub(super) fn relative_cursor(&self) -> Point {
        let point = self.screen().cursor.point;
        if !self.modes.get(Mode::Origin) {
            return point;
        }
        Point { row: point.row.saturating_sub(self.rows.start), column: point.column.saturating_sub(self.columns.start) }
    }

    /// Relative movement stops at a margin only when starting inside it.
    pub(super) fn move_by(&mut self, rows: isize, columns: isize) {
        let size = self.size();
        let Point { row, column } = self.cursor().point;
        let clamp = |value: usize, by: isize, margin: &Range<usize>, len: usize| {
            let low = if value >= margin.start { margin.start } else { 0 };
            let high = if value < margin.end { margin.end } else { len };
            value.saturating_add_signed(by).clamp(low, high - 1)
        };
        let point = Point { row: clamp(row, rows, &self.rows, size.rows), column: clamp(column, columns, &self.columns, size.columns) };
        let cursor = self.cursor();
        cursor.point = point;
        cursor.pending_wrap = false;
        self.mind_large();
    }

    /// Has the cursor stand where letters of a line show that may be large, after it or the
    /// rows moved.
    #[inline]
    pub(super) fn mind_large(&mut self) {
        if self.modes.any(Modes::LARGE) {
            self.look_for_large();
        }
    }

    /// The same where no such line was known of.
    #[cold]
    pub(super) fn look_for_large(&mut self) {
        let screen = self.screen_mut();
        if screen.grid.has_tall() {
            screen.grid.look_for_tall();
        }
        let large = screen.grid.has_large();
        self.modes.note(Modes::LARGE, large);
        // Who takes a terminal over is told places that were good when somebody went there.
        if large && !self.printing_again {
            let screen = self.screen_mut();
            let all = screen.grid.size().columns;
            let point = &mut screen.cursor.point;
            point.column = point.column.min(screen.grid.row(point.row).size().columns(all) - 1);
        }
    }

    /// DECDHL, DECSWL and DECDWL. Side margins and large letters exclude each other, and the
    /// status line has none.
    pub(super) fn size_line(&mut self, size: LineSize) {
        if self.writes_status() || self.modes.get(Mode::LeftRightMargins) && !self.printing_again {
            return;
        }
        let screen = self.screen_mut();
        screen.grid.size_line(screen.cursor.point.row, size);
        self.look_for_large();
    }

    /// Has all rows of the screen written to be of the usual size.
    fn no_large(&mut self, rows: Range<usize>) {
        if self.modes.any(Modes::LARGE) {
            let grid = &mut self.screen_mut().grid;
            rows.for_each(|row| grid.size_line(row, LineSize::Ordinary));
            self.look_for_large();
        }
    }

    pub(super) fn save_cursor(&mut self) {
        let origin = self.modes.get(Mode::Origin);
        let screen = self.screen_mut();
        screen.saved = Some((screen.cursor.clone(), origin));
        self.note_saved_page();
    }

    pub(super) fn restore_cursor(&mut self) {
        self.go_to_saved_page();
        let size = self.size();
        let (mut cursor, origin) = self.screen().saved.clone().unwrap_or((Cursor::default(), false));
        // The screen may have shrunk since the save.
        cursor.point.row = cursor.point.row.min(size.rows - 1);
        cursor.point.column = cursor.point.column.min(size.columns - 1);
        self.modes.set(Mode::Origin, origin);
        self.screen_mut().cursor = cursor;
        self.stay_in_margins();
        self.mind_large();
    }

    /// With origin mode the cursor is never outside the margins. Where they changed without
    /// it, it goes to the nearest place within.
    pub(super) fn stay_in_margins(&mut self) {
        if self.modes.get(Mode::Origin) {
            let (rows, columns) = self.addressable();
            let cursor = self.cursor();
            let column = cursor.point.column.clamp(columns.start, columns.end - 1);
            cursor.pending_wrap &= column == cursor.point.column;
            cursor.point = Point { row: cursor.point.row.clamp(rows.start, rows.end - 1), column };
        }
    }

    pub(super) fn erase_rows(&mut self, rows: Range<usize>) {
        let columns = self.size().columns;
        let (blank, path) = (self.blank(), self.path);
        let screen = self.screen_mut();
        screen.grid.directed |= path != Path::default();
        screen.cut_pictures(rows.clone(), 0..columns);
        screen.grid.make_way(rows.clone(), 0..columns);
        for row in rows {
            let line = screen.grid.row_mut(row);
            line.fill(0, columns, blank);
            line.end_line();
            line.mark = Mark::None;
            (line.exit, line.typed, line.path) = (None, None, path);
            line.set_size(LineSize::Ordinary);
        }
        self.mind_large();
    }

    pub(super) fn erase_in_row(&mut self, columns: Range<usize>, selective: bool) {
        let width = self.size().columns;
        let blank = self.blank();
        let screen = self.screen_mut();
        screen.make_way(screen.cursor.point.row..screen.cursor.point.row + 1, columns.clone(), selective);
        let line = screen.grid.row_mut(screen.cursor.point.row);
        if selective {
            line.fill_unprotected(columns.start, columns.end, blank);
        } else {
            line.fill(columns.start, columns.end, blank);
        }
        if columns.end >= width {
            line.end_line();
        }
        let row = screen.cursor.point.row;
        screen.cut_pictures(row..row + 1, columns);
        screen.cursor.pending_wrap = false;
    }

    pub(super) fn erase_display(&mut self, part: u16, selective: bool) {
        let size = self.size();
        if matches!(part, 2 | 3 | 22) {
            self.extras.clear();
        }
        let Point { row, column } = self.cursor().point;
        let (rows, partial) = match part {
            0 => (row + 1..size.rows, Some(column..size.columns)),
            1 => (0..row, Some(0..column + 1)),
            2 => (0..size.rows, None),
            3 => {
                let screen = self.screen_mut();
                screen.grid.clear_scrollback();
                return screen.forget_before(screen.grid.numbers().start);
            }
            // Kitty: clear, keeping what was on screen in scrollback.
            22 => {
                let used = (0..size.rows).rev().find(|&r| self.screen().grid.row(r).used() > 0).map_or(0, |r| r + 1);
                let scroll = |machine: &mut Self| machine.screen_mut().scroll_up(0..size.rows, 0..size.columns, used);
                if self.modes.get(Mode::PlainErase) { self.plainly(scroll) } else { scroll(self) }
                return self.mind_large();
            }
            _ => return,
        };
        // A shell that redraws a wrapped line erases from inside it, so only
        // clearing the whole screen cuts it off from the scrollback.
        if rows.start == 0 && rows.end == size.rows || part == 0 && (row, column) == (0, 0) {
            self.screen_mut().grid.end_line_above(0);
        }
        // Erasing text leaves pictures alone, but clearing the screen clears it.
        if part == 2 && !selective {
            let screen = self.screen_mut();
            screen.graphics.delete(Which::OnScreen, screen.grid.number(0)..screen.grid.numbers().end, true);
        }
        if let Some(columns) = partial {
            self.erase_in_row(columns, selective);
            if part == 0 && column == 0 && !selective {
                self.no_large(row..row + 1);
            }
        }
        if selective {
            self.erase_rectangle(rows.clone(), 0..size.columns, true);
            self.no_large(rows);
        } else {
            self.erase_rows(rows);
        }
        self.cursor().pending_wrap = false;
    }

    /// Clears for the person and not for the program, which hears nothing of it and may be
    /// printing. What is typed stays with its prompt, or else the line with the cursor, and
    /// goes to the top. Behind a full-screen program only the scrollback goes.
    pub(super) fn clear(&mut self, screen_too: bool) {
        if screen_too && !self.shows_another() {
            let grid = &self.screen.grid;
            let row = self.screen.cursor.point.row;
            // A prompt whose beginning has left the screen fills all of it.
            let from = if self.is_at_prompt() { (0..=row).rev().find(|&r| grid.row(r).mark == Mark::Prompt).unwrap_or(0) } else { row };
            let first = (0..=from).rev().find(|&r| r == 0 || !grid.row(r - 1).wrapped).unwrap_or(0);
            self.lift(first);
        }
        self.drop_scrollback();
    }

    pub(super) fn clear_to_row(&mut self) {
        let row = self.screen.cursor.point.row;
        // With nothing above it the copy is left as it is.
        if !self.shows_another() && row > 0 {
            self.lift(row);
            let rows = self.size().rows;
            self.plainly(|machine| machine.erase_rows(1..rows));
            self.screen_mut().grid.end_line_above(1);
        }
        self.drop_scrollback();
    }

    /// Moves a row to the top, and all below it along with the cursor.
    fn lift(&mut self, first: usize) {
        if first == 0 {
            return;
        }
        let size = self.size();
        self.extras.clear();
        self.plainly(|machine| machine.screen_mut().scroll_up(0..size.rows, 0..size.columns, first));
        let screen = self.screen_mut();
        let saved = screen.saved.iter_mut().map(|(cursor, _)| cursor);
        for cursor in saved.chain([&mut screen.cursor]) {
            cursor.point.row = cursor.point.row.saturating_sub(first);
            cursor.sent = None;
        }
        self.mind_large();
    }

    fn drop_scrollback(&mut self) {
        let screen = self.first_mut();
        screen.grid.clear_scrollback();
        screen.forget_before(screen.grid.numbers().start);
    }

    pub(super) fn erase_rectangle(&mut self, rows: Range<usize>, columns: Range<usize>, selective: bool) {
        let blank = self.blank();
        let screen = self.screen_mut();
        screen.cut_pictures(rows.clone(), columns.clone());
        screen.make_way(rows.clone(), columns.clone(), selective);
        for row in rows {
            let line = screen.grid.row_mut(row);
            if selective {
                line.fill_unprotected(columns.start, columns.end, blank);
            } else {
                line.fill(columns.start, columns.end, blank);
            }
        }
    }

    pub(super) fn insert_characters(&mut self, count: usize, delete: bool) {
        if !self.in_side_margins() {
            return;
        }
        let end = self.right_limit();
        let blank = self.blank();
        let screen = self.screen_mut();
        let Point { row, column } = screen.cursor.point;
        screen.grid.make_way(row..row + 1, column..end);
        screen.grid.part_columns(row..row + 1, end);
        let line = screen.grid.row_mut(row);
        if delete {
            line.delete(column, end, count, blank);
        } else {
            line.insert(column, end, count, blank);
        }
        screen.cut_pictures(row..row + 1, column..end);
        screen.cursor.pending_wrap = false;
    }

    pub(super) fn insert_lines(&mut self, count: usize, delete: bool) {
        let row = self.cursor().point.row;
        if !self.rows.contains(&row) || !self.in_side_margins() {
            return;
        }
        let region = row..self.rows.end;
        if delete {
            // Deleted lines are gone; only scrolling output fills scrollback.
            let columns = self.columns.clone();
            let plain = self.modes.get(Mode::PlainErase).then(Pen::default);
            let screen = self.screen_mut();
            screen.grid.make_way(row..(row + count).min(region.end), columns.clone());
            screen.grid.part(region.clone(), columns.clone());
            screen.grid.end_line_above(region.end);
            let (first, by) = (screen.grid.number(0), count.min(region.len()) as i64);
            screen.grid.delete_rows(region.clone(), columns.clone(), count, plain.as_ref().unwrap_or(&screen.cursor.pen));
            if !screen.is_bare() {
                screen.move_pictures(first, region, columns, -by);
            }
            self.mind_large();
        } else {
            self.scroll_down(region, count);
        }
        self.carriage_return();
    }

    /// Inserts or deletes columns across the scroll region (DECIC, DECDC).
    pub(super) fn shift_columns(&mut self, column: usize, count: usize, insert: bool) {
        let rows = self.rows.clone();
        if !rows.contains(&self.cursor().point.row) || !self.columns.contains(&column) {
            return;
        }
        let end = self.columns.end;
        let blank = self.blank();
        let screen = self.screen_mut();
        screen.cut_pictures(rows.clone(), column..end);
        screen.grid.make_way(rows.clone(), column..end);
        screen.grid.part_columns(rows.clone(), end);
        for row in rows {
            let end = end.min(screen.edge_of_line(Point { row, column }));
            let line = screen.grid.row_mut(row);
            if insert {
                line.insert(column, end, count, blank);
            } else {
                line.delete(column, end, count, blank);
            }
        }
    }

    /// Puts some columns of rows from elsewhere into a rectangle.
    pub(super) fn put_rectangle(&mut self, source: &[Row], columns: Range<usize>, to: Point) {
        let (to_rows, to_columns) = self.addressable();
        let to = Point { row: to_rows.start + to.row, column: to_columns.start + to.column };
        if to.column >= to_columns.end {
            return;
        }
        let screen = self.screen_mut();
        let width = columns.len().min(to_columns.end - to.column);
        screen.cut_pictures(to.row..(to.row + source.len()).min(to_rows.end), to.column..to.column + width);
        let grid = &mut screen.grid;
        grid.make_way(to.row..(to.row + source.len()).min(to_rows.end), to.column..to.column + width);
        grid.tall |= source.iter().any(Row::is_tall);
        for (offset, row) in source.iter().enumerate().take(to_rows.end.saturating_sub(to.row)) {
            let line = grid.row_mut(to.row + offset);
            line.fill(to.column, to.column + width, Cell::default());
            line.copy_from(row, columns.start..columns.start + width, to.column);
        }
    }

    pub(super) fn fill_rectangle(&mut self, rows: Range<usize>, columns: Range<usize>, c: char) {
        let screen = self.screen_mut();
        screen.cut_pictures(rows.clone(), columns.clone());
        screen.grid.make_way(rows.clone(), columns.clone());
        for row in rows {
            screen.grid.row_mut(row).write_all(columns.clone(), c, &screen.cursor.pen);
        }
    }

    pub(super) fn alignment_pattern(&mut self) {
        let size = self.size();
        self.rows = 0..size.rows;
        self.columns = 0..size.columns;
        self.cursor().pen = Default::default();
        self.no_large(0..size.rows);
        self.fill_rectangle(0..size.rows, 0..size.columns, 'E');
        self.move_to(0, 0);
    }

    pub(super) fn use_alternate(&mut self, on: bool, clear: bool) {
        if on == self.on_alternate {
            return;
        }
        // The cursor is shared: each program continues where the other was.
        let cursor = self.screen().cursor.clone();
        // What is cleared on the way in need not be kept meanwhile.
        if clear {
            let alternate = if on { self.hidden.as_deref_mut() } else { Some(&mut self.screen) };
            alternate.into_iter().for_each(|a| a.graphics.clear());
        }
        // Some programs count on that at one end, some at the other.
        if clear && !on {
            self.erase_rows(0..self.size().rows);
        }
        self.extras.clear();
        self.swap_screens();
        self.events.push(super::Event::PointerShape);
        self.screen_mut().cursor = cursor;
        self.mind_large();
        if on && clear {
            self.erase_rows(0..self.size().rows);
            self.erase_all_ruled();
        }
    }
}

/// Rules out, without looking at the whole cluster, most characters that start
/// a new one. A `true` still has to be confirmed.
fn may_join(previous: char, c: char) -> bool {
    const JOINER: char = '\u{200d}';
    let is_flag = |c| ('\u{1f1e6}'..='\u{1f1ff}').contains(&c);
    match c {
        '\0'..'\u{300}' | '\u{370}'..'\u{483}' => false,
        '\u{302e}' | '\u{302f}' | '\u{1f3fb}'..='\u{1f3ff}' => true,
        c if is_flag(c) => is_flag(previous),
        '\u{2000}'..'\u{a000}' | '\u{1f000}'..'\u{1fb00}' | '\u{20000}'..'\u{40000}' => matches!(previous, JOINER | LEFT_OUT),
        _ => true,
    }
}

/// Whether a character that takes columns of its own makes one letter with those before it. It is
/// the last of the text.
#[inline(always)]
fn is_one_letter(text: &str, c: char) -> bool {
    let before = &text[..text.len() - c.len_utf8()];
    // A sign such as ♂ counts as narrow until its selector comes, and only then
    // does the whole take two columns. Letters are joined the same way.
    let emoji = before.ends_with('\u{200d}') && !c.is_alphabetic();
    if emoji && is_joined_picture(text) || matches!(c, '\u{1f3fb}'..='\u{1f3ff}') && takes_tone(before, c) {
        return true;
    }
    // A cell pair holds no more than two columns, however Unicode joins them.
    text.graphemes(true).count() == 1 && (emoji || text.width() <= 2)
}

/// The letter that a text begins with, a picture: it and what of the text is sure to join it, as
/// long as a cell keeps that. What comes after may still join it, and is asked about by itself.
fn joined_picture(text: &[u8]) -> &str {
    let known = |end: usize| std::str::from_utf8(&text[..end]).unwrap_or_default();
    let (mut end, mut joins) = (0, true);
    while let Some((c, length)) = first_character(&text[end..]).filter(|(_, length)| end + length <= MAX_CLUSTER) {
        let fits = match c {
            '\u{200d}' | '\u{fe0f}' => !joins,
            '\u{1f3fb}'..='\u{1f3ff}' => !joins && takes_tone(known(end), c),
            _ => joins && is_picture(c),
        };
        if !fits {
            break;
        }
        joins = c == '\u{200d}';
        end += length;
    }
    known(end)
}

/// Whether a skin tone is for the picture that a text ends with. The table for whole texts counts
/// it apart where a selector that nothing needs stands further to the front.
fn takes_tone(text: &str, tone: char) -> bool {
    let Some(picture) = text.trim_end_matches('\u{fe0f}').chars().next_back() else { return false };
    let mut both = [0; 8];
    let length = picture.encode_utf8(&mut both).len();
    let end = length + tone.encode_utf8(&mut both[length..]).len();
    UnicodeWidthChar::width(picture) > Some(0) && std::str::from_utf8(&both[..end]).is_ok_and(|both| both.width() == 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Size;

    /// How far the cursor goes with a text from the start of a row.
    fn after(t: &mut Terminal, text: &str) -> usize {
        t.advance(b"\x1b[2J\x1b[H");
        t.advance(text.as_bytes());
        t.cursor().column
    }

    fn terminal() -> Terminal {
        Terminal::new(Size { rows: 2, columns: 20 }, 0)
    }

    #[test]
    fn a_sign_without_columns_moves_nothing() {
        let t = &mut terminal();
        let mut wrong = Vec::new();
        for c in ('\u{a0}'..=char::MAX).filter(|c| columns(*c) == 0) {
            if ["a", "\u{4e2d}"].map(|letter| after(t, &format!("{letter}{c}"))) != [1, 2] {
                wrong.push(c);
            }
        }
        // Those that the table for whole texts counts otherwise, each with signs behind it.
        for c in ('\u{a0}'..=char::MAX).filter(|c| columns(*c) > 0 && UnicodeWidthChar::width(*c) != Some(columns(*c))) {
            if ["\u{301}", "\u{fe0e}", "\u{fe0f}"].iter().any(|sign| after(t, &format!("{c}{sign}")) != columns(c)) {
                wrong.push(c);
            }
        }
        assert!(wrong.is_empty(), "{wrong:x?}");
    }

    #[test]
    fn clusters_keep_their_columns() {
        let t = &mut terminal();
        for (text, wide) in [
            // Flags, a half of one, and three signs.
            ("\u{1f1eb}\u{1f1f7}", 2), ("\u{1f1eb}", 1), ("\u{1f1eb}\u{1f1f7}\u{1f1eb}", 3),
            // Selectors widen and narrow, or do nothing.
            ("\u{2764}\u{fe0f}", 2), ("\u{2764}\u{fe0e}", 1), ("\u{231a}\u{fe0e}", 1), ("\u{231a}\u{fe0f}", 2), ("a\u{fe0f}", 1), ("1\u{fe0f}\u{20e3}", 2), ("\u{6f22}\u{fe00}", 2),
            // Joined emoji and skin tones.
            ("\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}", 2), ("\u{1f44d}\u{1f3fd}", 2), ("\u{1f9d4}\u{1f3ff}\u{200d}\u{2642}\u{fe0f}", 2), ("\u{1f3f4}\u{200d}\u{2620}\u{fe0f}", 2),
            // Hangul from its parts, whole and with one more.
            ("\u{1100}\u{1161}", 2), ("\u{1100}\u{1161}\u{11a8}", 2), ("\u{ac00}\u{11a8}", 2), ("\u{1100}", 2),
            // Conjuncts, vowel signs that the C library counts and others that it does not.
            ("\u{915}\u{94d}\u{937}", 2), ("\u{915}\u{94d}\u{200d}\u{937}", 2), ("\u{b95}\u{bbe}", 1), ("\u{995}\u{9be}", 1), ("\u{915}\u{93f}", 2), ("\u{915}\u{947}", 1),
            ("\u{ac00}\u{302e}", 2), ("e\u{301}\u{316}", 1), ("\u{e01}\u{e33}", 2),
        ] {
            assert_eq!(after(t, text), wide, "{}", text.escape_unicode());
        }
    }

    /// However its bytes arrive, and also where somebody else goes on in the middle of it.
    #[test]
    fn a_letter_without_room_is_left_out_whole() {
        let without_wrapping = "\x1b[?7l0123456789012345678";
        for (before, letter) in [
            (without_wrapping, "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}"), (without_wrapping, "\u{1f9d4}\u{1f3ff}\u{200d}\u{2642}\u{fe0f}"), (without_wrapping, "\u{6f22}\u{301}"),
            (without_wrapping, "\u{1f44d}\u{fe0f}\u{1f3fd}"), ("\x1b[?2027l\x1b[?7l0123456789012345678", "\u{1f468}\u{200d}"), ("\x1b]9110;2\x07\x1b[?7l0123456789012345678", "\u{24c2}\u{fe0f}"),
            // More than is remembered of it.
            (without_wrapping, &format!("\u{6f22}{}", "\u{301}".repeat(100))),
        ] {
            let mut empty = terminal();
            empty.advance(before.as_bytes());
            for cut in (0..=letter.len()).filter(|&at| letter.is_char_boundary(at)) {
                let mut t = terminal();
                t.set_ambiguous_wide(before.contains("9110"));
                t.advance(before.as_bytes());
                t.advance(&letter.as_bytes()[..cut]);
                let mut next = terminal();
                next.go_on(&t.again(0));
                for t in [&mut t, &mut next] {
                    t.advance(&letter.as_bytes()[cut..]);
                    assert_eq!((t.grid().row(0).text(0..20), t.cursor()), (empty.grid().row(0).text(0..20), empty.cursor()), "{} at {cut}", letter.escape_unicode());
                    t.advance(b"x");
                    assert!(t.grid().row(0).text(0..20).ends_with('x'), "{} at {cut}", letter.escape_unicode());
                }
            }
        }
    }

    #[test]
    fn a_picture_may_come_to_a_large_line_with_room_for_half_of_it() {
        for columns in 2..6 {
            let text = format!("\r\n\x1b#6\x1b[1;{columns}H\u{1f468}\u{200d}\u{1f469}x");
            let [whole, parts] = [text.len(), 1].map(|piece| {
                let mut t = Terminal::new(Size { rows: 3, columns }, 10);
                text.as_bytes().chunks(piece).for_each(|bytes| t.advance(bytes));
                (t.grid().numbers().map(|n| t.grid().line(n).unwrap().text(0..columns)).collect::<Vec<_>>(), t.cursor())
            });
            assert_eq!(whole, parts, "{columns} columns");
        }
    }

    /// Pictures and what joins them, in any order and wherever they meet an edge.
    #[test]
    fn letters_are_the_same_in_one_piece_and_one_by_one() {
        const PARTS: [&str; 35] = [
            "\x1b#6",
            "\u{1f468}", "\u{1f469}", "\u{1f44d}", "\u{1f525}", "\u{1f3fd}", "\u{1f3ff}", "\u{200d}", "\u{200d}", "\u{200d}", "\u{fe0f}", "\u{fe0f}", "\u{fe0e}", "\u{2642}", "\u{2764}", "\u{261d}", "\u{1f1e9}", "\u{1f1ea}", "\u{301}", "\u{94d}", "\u{915}", "\u{6f22}",
            "\u{5d0}", "a", " ", "ab", "\r\n", "\x1b[31m", "\x1b[4;58;5;3m", "\x1b[2;3H", "\x1b[?7l", "\x1b[?7h", "\x1b[?2027l", "\x1b[?2027h", "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
        ];
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut pick = |most: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 9) as usize % most
        };
        for _ in 0..20_000 {
            let size = Size { rows: 3, columns: 2 + pick(12) };
            // A few of them, so that they often meet.
            let few = [(); 5].map(|_| PARTS[pick(PARTS.len())]);
            let text: String = (0..pick(40)).map(|_| few[pick(few.len())]).collect();
            let [whole, parts] = [text.len().max(1), 1].map(|piece| {
                let mut t = Terminal::new(size, 100);
                text.as_bytes().chunks(piece).for_each(|bytes| t.advance(bytes));
                let row = |n| {
                    let row = t.grid().line(n).unwrap();
                    (row.wrapped, (0..row.len()).map(|c| (Cell { extra: 0, ..row.cells()[c] }, row.extra(c).cloned())).collect::<Vec<_>>())
                };
                (t.grid().numbers().map(row).collect::<Vec<_>>(), t.cursor(), t.state.last_printed, t.state.joinable)
            });
            assert!(whole == parts, "{} columns, {}\n{whole:?}\n{parts:?}", size.columns, text.escape_unicode());
        }
    }

    /// Unicode has no boundary before a skin tone, so what stands further to the front has no say.
    #[test]
    fn a_skin_tone_belongs_to_its_picture_wherever_that_stands() {
        for (text, wide) in [
            ("\u{1f468}\u{1f3fd}\u{fe0f}\u{200d}\u{1f44d}\u{1f3fd}", 2), ("\u{1f44d}\u{fe0f}\u{fe0f}\u{200d}\u{1f44d}\u{1f3fd}", 2), ("\u{1f44d}\u{fe0f}\u{1f3fd}", 2), ("\u{261d}\u{fe0f}\u{1f3fd}", 2), ("\u{1f3c3}\u{1f3fd}", 2),
            // What takes none has it beside it.
            ("a\u{1f3fd}", 3), ("\u{1f525}\u{1f3fd}", 4), ("\u{1f44d}\u{1f3fd}\u{1f3fd}", 4),
        ] {
            let (whole, parts) = (&mut terminal(), &mut terminal());
            whole.advance(text.as_bytes());
            text.chars().for_each(|c| parts.advance(c.to_string().as_bytes()));
            for t in [whole, parts] {
                assert_eq!(t.cursor().column, wide, "{}", text.escape_unicode());
                assert_eq!(t.grid().row(0).text(0..20), text);
            }
        }
    }
}
