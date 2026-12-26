//! Scrollback rows, packed: the text once, and the style once for each run of
//! cells that share it. Most lines are one byte a column and one style, against
//! 16 bytes for a cell on the screen.

use crate::cell::{Cell, Color, Extra, Flags, Holds, Hyperlink, LineSize, Own, Row};
use crate::line::Facts;

/// Before a character that takes two columns.
const WIDE: u8 = 1;
/// The second of those columns. Neither byte can be a cell's content, since
/// control characters are never written to one.
const SPACER: u8 = 0;

/// What tells the halves of a wide character apart, which the text says too.
const HALVES: u16 = Flags::WIDE.0 | Flags::SPACER.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Style {
    fg: Color,
    bg: Color,
    flags: Flags,
    extra: u16,
}

impl Style {
    fn of(cell: &Cell) -> Self {
        let mut flags = cell.flags;
        flags.set(Flags::WIDE.with(Flags::SPACER), false);
        Self { fg: cell.fg, bg: cell.bg, flags, extra: cell.extra }
    }
}

/// A character in UTF-8, its first byte lowest, and how many bytes that are.
#[inline(always)]
fn utf8(ch: char) -> (u64, usize) {
    let code = ch as u64;
    let last = |shift: u32| code >> shift & 0x3f | 0x80;
    match code {
        0..0x80 => (code, 1),
        0x80..0x800 => (0xc0 | code >> 6 | last(0) << 8, 2),
        0x800..0x10000 => (0xe0 | code >> 12 | last(6) << 8 | last(0) << 16, 3),
        _ => (0xf0 | code >> 18 | last(12) << 8 | last(6) << 16 | last(0) << 24, 4),
    }
}

/// The same with the mark of a wide character, whose second half has nothing but its own.
#[inline(always)]
fn marked(cell: &Cell) -> (u64, usize) {
    let (bytes, length) = utf8(cell.ch);
    match cell.flags.0 & HALVES {
        0 => (bytes, length),
        _ if cell.flags.has(Flags::WIDE) => (bytes << 8 | WIDE as u64, length + 1),
        _ => (SPACER as u64, 1),
    }
}

/// Fewer cells are not worth the start of a loop over many.
const FEW: usize = 4;

const PLAIN: Style = Style { fg: Color::DEFAULT, bg: Color::DEFAULT, flags: Flags(0), extra: 0 };

/// The bytes of what few cells have. A link that many share is counted for each
/// run of them: too much, but never too little.
fn weight(extra: &Extra) -> usize {
    let own = extra.own.as_deref().map_or(0, |own| {
        // What a program loaded has a limit of its own, whoever shows it.
        size_of::<Own>() + if let Own::Block(b) = own { size_of_val(&*b.block) + b.block.text.len() } else { 0 }
    });
    let link = extra.link.as_ref().map_or(0, |l| size_of::<Hyperlink>() + l.id.len() + l.uri.len());
    size_of::<Extra>() + extra.cluster.as_ref().map_or(0, |c| c.len()) + own + link
}

/// Holds everything of a row but its blank tail.
#[derive(Debug, Default)]
pub struct Packed {
    /// UTF-8, with the marks above.
    text: Vec<u8>,
    /// Styles with their number of cells. Empty if all cells are plain.
    runs: Vec<(Style, u32)>,
    extras: Box<[Extra]>,
    pub stamp: u64,
    len: u32,
    /// What it holds outside itself, in bytes.
    held: usize,
    pub facts: Facts,
}

impl Packed {
    /// Takes the content of a row, whose extras go with it. Its cells stay as
    /// they are, to be cleared. The storage held before is used again.
    pub fn take(&mut self, row: &mut Row) {
        debug_assert!(row.cells[..row.occupied].iter().all(|c| match row.holds {
            Holds::Anything => true,
            Holds::Plain => Style::of(c) == PLAIN,
            Holds::Ascii => Cell { ch: ' ', ..*c }.is_blank() && c.ch.is_ascii(),
        }));
        // Nearly every line that was ever printed.
        if row.holds == Holds::Ascii && row.extras.is_empty() && self.extras.is_empty() && self.runs.capacity() == 0 {
            let used = if row.wrapped { row.len() } else { row.used() };
            self.text.clear();
            self.text.extend(row.cells[..used].iter().map(|c| c.ch as u8));
            if self.text.capacity() > used * 4 + 64 {
                self.text.shrink_to_fit();
            }
            (self.stamp, self.len, self.held, self.facts) = (row.stamp, used as u32, self.text.capacity(), row.facts);
        } else {
            self.take_any(row);
        }
    }

    /// Takes a line of printable ASCII that was on no row, as if it had been.
    #[inline]
    pub fn take_line(&mut self, line: &[u8], stamp: u64) {
        let used = line.iter().rposition(|b| *b != b' ').map_or(0, |i| i + 1);
        if self.runs.capacity() > 0 || !self.extras.is_empty() {
            *self = Self::default();
        }
        self.text.clear();
        self.text.extend_from_slice(&line[..used]);
        if self.text.capacity() > used * 4 + 64 {
            self.text.shrink_to_fit();
        }
        (self.stamp, self.len, self.held, self.facts) = (stamp, used as u32, self.text.capacity(), Facts::default());
    }

    #[inline(never)]
    fn take_any(&mut self, row: &mut Row) {
        // Blanks at the end of a wrapped row stand in the middle of its line.
        let used = if row.wrapped { row.len() } else { row.used() };
        if !row.extras.is_empty() {
            row.compact();
        }
        self.text.clear();
        self.runs.clear();
        let mut rest = &row.cells[..used];
        match row.holds {
            Holds::Ascii => self.text.extend(rest.iter().map(|c| c.ch as u8)),
            Holds::Plain => self.write_marked(rest),
            Holds::Anything => {}
        }
        if row.holds != Holds::Anything {
            rest = &[];
        }
        while let Some(first) = rest.first() {
            // Most runs are one cell or very long. Long ones are compared without
            // branches, so that the compiler takes many cells at a time.
            let same = |c: &Cell| (c.fg == first.fg) & (c.bg == first.bg) & (c.flags == first.flags) & (c.extra == first.extra);
            if first.flags.0 & HALVES != 0 {
                rest = self.take_mixed(rest);
                continue;
            }
            let long = rest.len() > 1 && same(&rest[1]);
            let whole = if long { rest.chunks_exact(16).take_while(|c| c.iter().fold(true, |all, c| all & same(c))).count() * 16 } else { 0 };
            let count = whole + rest[whole..].iter().take_while(|c| same(c)).count();
            let (run, more) = rest.split_at(count);
            self.write(run);
            self.style(Style::of(first), count, more.is_empty());
            rest = more;
        }
        if matches!(self.runs[..], [(PLAIN, _)]) {
            self.runs.clear();
        }
        // One long line must not keep its room for the short ones after it.
        if self.text.capacity() > self.text.len() * 4 + 64 {
            self.text.shrink_to_fit();
        }
        if self.runs.capacity() > self.runs.len() * 4 + 4 {
            self.runs.shrink_to_fit();
        }
        if !row.extras.is_empty() || !self.extras.is_empty() {
            self.extras = std::mem::take(&mut row.extras).into_boxed_slice();
        }
        (self.stamp, self.len) = (row.stamp, used as u32);
        self.held = self.text.capacity() + self.runs.capacity() * size_of::<(Style, u32)>() + self.extras.iter().map(weight).sum::<usize>();
        self.facts = row.facts;
    }

    /// Takes the cells of one style that a row begins with, of which some are halves of wide
    /// characters. Those differ only in what the text says.
    fn take_mixed<'a>(&mut self, cells: &'a [Cell]) -> &'a [Cell] {
        let first = &cells[0];
        let same = |c: &Cell| (c.fg == first.fg) & (c.bg == first.bg) & ((c.flags.0 ^ first.flags.0) & !HALVES == 0) & (c.extra == first.extra);
        // Cells that have something of their own come one or two at a time.
        let mut count = 1 + cells[1..].iter().take(FEW - 1).take_while(|c| same(c)).count();
        if count < FEW {
            for cell in &cells[..count] {
                let (bytes, length) = marked(cell);
                bytes.to_le_bytes()[..length].iter().for_each(|b| self.text.push(*b));
            }
        } else {
            let whole = cells.chunks_exact(16).take_while(|c| c.iter().fold(true, |all, c| all & same(c))).count() * 16;
            count = whole + cells[whole..].iter().take_while(|c| same(c)).count();
            self.write_marked(&cells[..count]);
        }
        let more = &cells[count..];
        self.style(Style::of(first), count, more.is_empty());
        more
    }

    /// Notes the style of so many cells more.
    fn style(&mut self, style: Style, count: usize, whole: bool) {
        match self.runs.last_mut() {
            Some((last, cells)) if *last == style => *cells += count as u32,
            None if style == PLAIN && whole => {}
            _ => self.runs.push((style, count as u32)),
        }
    }

    pub fn held(&self) -> usize {
        self.held
    }

    /// Adds the text of cells of one style.
    fn write(&mut self, run: &[Cell]) {
        if run[0].flags.0 & HALVES == 0 && run.iter().fold(0, |all, c| all | c.ch as u32) < 128 {
            return self.text.extend(run.iter().map(|c| c.ch as u8));
        }
        self.write_marked(run);
    }

    /// Text in which characters of several bytes or columns may be, gathered in pieces: each
    /// character is one step then, however long it is.
    fn write_marked(&mut self, run: &[Cell]) {
        const PIECE: usize = 128;
        self.text.reserve(run.len() * 2);
        let (mut piece, mut at, mut rest) = ([0; PIECE + 8], 0, run);
        while let Some((cell, after)) = rest.split_first() {
            rest = after;
            if (cell.ch as u32) < 0x80 && cell.flags.0 & HALVES == 0 {
                piece[at] = cell.ch as u8;
                at += 1;
            } else {
                let (bytes, mut length) = marked(cell);
                // The mark of its second half is a zero, which stands there already.
                if cell.flags.has(Flags::WIDE) && let Some((other, after)) = after.split_first() && other.flags.has(Flags::SPACER) {
                    length += 1;
                    rest = after;
                }
                piece[at..at + 8].copy_from_slice(&bytes.to_le_bytes());
                at += length;
            }
            if at >= PIECE {
                self.text.extend_from_slice(&piece[..at]);
                at = 0;
            }
        }
        self.text.extend_from_slice(&piece[..at]);
    }

    /// The row as it was, without its blank tail.
    pub fn row(&self) -> Row {
        let mut row = Row::default();
        self.unpack(&mut row);
        row
    }

    pub fn unpack(&self, row: &mut Row) {
        let plain = [(PLAIN, self.len)];
        let runs = if self.runs.is_empty() { &plain[..] } else { &self.runs[..] };
        row.cells.clear();
        row.cells.reserve(self.len as usize);
        // Each cell has at least a byte, so these have one letter of ASCII each.
        if self.text.len() == self.len as usize && !self.text.contains(&SPACER) {
            let mut rest = &self.text[..];
            for &(Style { fg, bg, flags, extra }, count) in runs {
                let (run, more) = rest.split_at(rest.len().min(count as usize));
                row.cells.extend(run.iter().map(|&b| Cell { ch: b as char, fg, bg, flags, extra }));
                rest = more;
            }
        } else {
            self.unpack_marked(runs, row);
        }
        row.extras.clear();
        // Hardly any row has some, and copying none is a call for each row.
        if !self.extras.is_empty() {
            row.extras.extend_from_slice(&self.extras);
        }
        (row.occupied, row.stamp, row.holds) = (row.cells.len(), self.stamp, Holds::Anything);
        row.facts = self.facts;
    }

    /// Text in which characters of several bytes or columns may be.
    fn unpack_marked(&self, runs: &[(Style, u32)], row: &mut Row) {
        let mut styles = runs.iter().flat_map(|&(style, count)| std::iter::repeat_n(style, count as usize));
        let mut wide = false;
        let text = std::str::from_utf8(&self.text).expect("packed from characters");
        for ch in text.chars() {
            if ch == WIDE as char {
                wide = true;
                continue;
            }
            let Some(Style { fg, bg, mut flags, extra }) = styles.next() else { break };
            let spacer = ch == SPACER as char;
            flags.set(Flags::WIDE, std::mem::take(&mut wide));
            flags.set(Flags::SPACER, spacer);
            row.cells.push(Cell { ch: if spacer { ' ' } else { ch }, fg, bg, flags, extra });
        }
    }

    /// The row on a screen of so many columns. How much of large letters shows goes by those.
    pub fn row_within(&self, columns: usize) -> Row {
        let mut row = self.row();
        if row.size() != LineSize::Ordinary {
            row.resize(columns);
        }
        row
    }

    /// Adds what [`Row::text`] says of all of it. Plain text, which most is, is copied as
    /// it stands.
    pub fn read(&self, columns: usize, out: &mut String) {
        match std::str::from_utf8(&self.text) {
            Ok(text) if self.extras.is_empty() && self.text.len() == self.len as usize && self.facts.size() == LineSize::Ordinary => {
                out.push_str(if self.facts.wrapped { text } else { text.trim_end_matches(' ') });
            }
            _ => out.push_str(&self.row_within(columns).text(0..self.len())),
        }
    }

    pub fn len(&self) -> usize {
        self.len as usize
    }

    /// The cells before a column and those from there on, as two rows of one line. A
    /// wide character stays whole, in the second.
    pub fn split(&self, column: usize) -> (Self, Self) {
        let row = self.row();
        let column = row.piece(column).start;
        let part = |cells: std::ops::Range<usize>| {
            let mut part = Row::new(cells.len(), Cell::default());
            part.copy_from(&row, cells.clone(), 0);
            // Where a wide character did not fit, a copy has a blank.
            for (column, cell) in row.cells()[cells].iter().enumerate().filter(|(_, c)| c.flags.has(Flags::WRAP_SPACER)) {
                part.fill(column, column + 1, *cell);
            }
            part
        };
        let (mut first, mut second) = (part(0..column), part(column..row.len()));
        first.facts = Facts { wrapped: true, tall: first.tall, ..row.facts };
        second.wrapped = row.wrapped;
        let pack = |mut row: Row| {
            let mut packed = Self::default();
            packed.take(&mut row);
            packed
        };
        (pack(first), pack(second))
    }

    /// Whether it is a whole line that needs no more than this many columns.
    pub fn fits(&self, columns: usize) -> bool {
        !self.facts.wrapped && self.len as usize <= columns
    }

    pub fn is_blank(&self) -> bool {
        self.runs.is_empty() && self.text.iter().all(|&b| b == b' ')
    }

    /// See [`Row::end_line`].
    pub fn end_line(&mut self) {
        let mut row = self.row();
        row.end_line();
        self.take(&mut row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Terminal;
    use crate::grid::Size;
    use crate::line::Mark;
    use crate::cell::Pen;

    #[test]
    fn a_row_comes_back_as_it_was_packed() {
        let red = Pen { fg: Color::rgb(255, 0, 0), flags: Flags::BOLD, ..Pen::default() };
        let lined = Pen { underline_color: Color::indexed(3), ..Pen::default() };
        let mut packed = Packed::default();
        for wrapped in [false, true] {
            for pens in [[&red, &lined], [&Pen::default(), &red], [&Pen::default(), &Pen::default()]] {
                let mut row = Row::new(12, Cell::default());
                row.write_ascii(0, b"ab ", pens[0]);
                row.write(3, '\u{4e2d}', true, pens[1]);
                row.write(5, 'e', false, pens[1]);
                row.combine(5, '\u{301}');
                row.write(6, '\u{fc}', false, pens[0]);
                (row.wrapped, row.mark, row.exit, row.stamp) = (wrapped, Mark::Prompt, Some(1), 9);
                let (cells, text, extra) = (row.cells().to_vec(), row.text(0..12), row.extra(5).cloned());
                packed.take(&mut row);
                let back = packed.row();
                assert_eq!(back.cells(), &cells[..if wrapped { 12 } else { 7 }]);
                assert_eq!((back.text(0..12), back.extra(5).cloned()), (text, extra));
                assert_eq!((back.wrapped, back.mark, back.exit, back.stamp), (wrapped, Mark::Prompt, Some(1), 9));
            }
        }
    }

    #[test]
    fn plain_text_costs_a_byte_a_column_and_a_long_line_leaves_no_room_behind() {
        let mut row = Row::new(5000, Cell::default());
        row.write_ascii(0, &[b'x'; 5000], &Pen::default());
        let mut packed = Packed::default();
        packed.take(&mut row);
        assert_eq!((packed.text.len(), packed.runs.len()), (5000, 0));
        row.clear(Cell::default());
        row.write_ascii(0, b"short", &Pen::default());
        packed.take(&mut row);
        assert!(packed.text.capacity() < 100 && !packed.is_blank());
    }

    /// Scrolls all rows of the screen away and holds what the scrollback has of them against what
    /// they were.
    fn scroll_away(t: &mut Terminal, when: &str) {
        let rows = t.grid().size().rows;
        let shown: Vec<_> = (0..rows).map(|r| (t.grid().number(r), t.grid().row(r).cells().to_vec())).collect();
        t.advance(format!("\x1b[0m\x1b[{rows};1H{}", "\n".repeat(rows)).as_bytes());
        for (number, cells) in shown {
            let kept = t.grid().line(number).unwrap();
            assert!(number < t.grid().number(0) && kept.cells() == &cells[..kept.len()], "{when:?}, row {number}: {:?}", kept.text(0..kept.len()));
            assert!(cells[kept.len()..].iter().all(Cell::is_blank), "{when:?}, row {number}");
        }
    }

    const PLAIN_LINES: &str = "letters\r\n\u{6f22}\u{5b57} \u{fc}ber\r\n\r\nmore letters";
    /// Written to rows that hold plain text: with a style, without one, and over half of a wide
    /// character.
    const OVER: [&str; 5] = ["\x1b[1;3H\x1b[31mred\x1b[0m", "\x1b[2;1H\x1b[44m \x1b[0m", "\x1b[2;2Hx", "\x1b[3;2H\x1b[7m\u{6f22}\x1b[0m\u{fc}", "\x1b[1;2H\x1b[41m\x1b[2X\x1b[0m"];

    #[test]
    fn a_row_that_comes_back_from_the_scrollback_can_be_written_to_again() {
        for over in OVER {
            let mut t = Terminal::new(Size { rows: 4, columns: 12 }, 100);
            t.advance(PLAIN_LINES.as_bytes());
            scroll_away(&mut t, "at first");
            t.advance(b"\x1b[4+T");
            assert_eq!(t.grid().row(0).text(0..12), "letters");
            t.advance(over.as_bytes());
            scroll_away(&mut t, over);
        }
    }

    #[test]
    fn a_row_of_another_width_can_be_written_to_again() {
        for columns in [5, 9, 20] {
            for over in OVER {
                let mut t = Terminal::new(Size { rows: 4, columns: 12 }, 100);
                t.advance(PLAIN_LINES.as_bytes());
                t.resize(Size { rows: 4, columns }, (8, 16));
                t.advance(over.as_bytes());
                scroll_away(&mut t, over);
            }
        }
    }
}
