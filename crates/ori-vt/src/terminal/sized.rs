//! Text of other sizes than the rest: kitty's OSC 66.

use super::Machine;
use super::words::Pairs;
use crate::block::{Align, Block};
use crate::cell::LineSize;
use crate::grid::Point;
use crate::mode::{Mode, Modes};
use crate::width::{columns, columns_of_letter};
use std::ops::Range;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

/// The longest text of one sequence, in bytes.
const MOST: usize = 4096;

/// What the keys say, each within its bounds.
#[derive(Default)]
struct Keys {
    s: Option<u8>,
    w: u8,
    n: u8,
    d: u8,
    v: u8,
    h: u8,
    x: u8,
    y: u8,
    c: u8,
    r: u8,
}

impl Keys {
    fn read(text: &str) -> Option<Self> {
        let mut keys = Self::default();
        for (key, value) in Pairs::new(text, ':').iter() {
            let within = |bounds: std::ops::RangeInclusive<u8>| value.parse().ok().filter(|v| bounds.contains(v));
            match key {
                "s" => keys.s = Some(within(1..=7)?),
                "w" => keys.w = within(0..=7)?,
                "n" => keys.n = within(0..=15)?,
                "d" => keys.d = within(0..=15)?,
                "v" => keys.v = within(0..=2)?,
                "h" => keys.h = within(0..=2)?,
                "x" => keys.x = within(0..=48)?,
                "y" => keys.y = within(0..=6)?,
                "c" => keys.c = within(0..=49)?,
                "r" => keys.r = within(0..=7)?,
                _ => {}
            }
        }
        (keys.d == 0 || keys.n < keys.d).then_some(keys)
    }

    fn block(&self, text: &str, width: u8) -> Block {
        let align = |a| [Align::Start, Align::End, Align::Middle][a as usize];
        let part = (self.n > 0 && self.d > 0).then_some((self.n, self.d));
        Block { text: text.into(), scale: self.s.unwrap_or(1), width, part, down: align(self.v), across: align(self.h) }
    }

    /// The rows and columns to draw, if it is not all of them.
    fn cut(&self) -> Option<(Range<usize>, Range<usize>)> {
        let some = (self.x, self.y, self.c, self.r) != (0, 0, 0, 0);
        let side = |start: u8, length: u8, all: usize| start as usize..if length == 0 { all } else { (start + length) as usize };
        let scale = self.s.unwrap_or(1) as usize;
        some.then(|| (side(self.y, self.r, scale), side(self.x, self.c, scale * self.w as usize)))
    }
}

impl Machine {
    pub(super) fn sized(&mut self, rest: &str) {
        let Some((keys, text)) = rest.split_once(';') else { return };
        let Some(keys) = Keys::read(keys).filter(|_| text.len() <= MOST) else { return };
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        if text.is_empty() {
            return;
        }
        if let Some((rows, columns)) = keys.cut() {
            let block = keys.block(&text, keys.w);
            if !rows.is_empty() && !columns.is_empty() && rows.end <= block.rows() && columns.end <= block.columns() {
                self.put_block(&Arc::new(block), rows, columns, true);
            }
            return;
        }
        let whole = |machine: &mut Self, block: Block| {
            let (rows, columns) = (0..block.rows(), 0..block.columns());
            machine.put_block(&Arc::new(block), rows, columns, false);
        };
        let usual = keys.s.unwrap_or(1) == 1 && keys.n == 0;
        if keys.w > 0 && !(usual && takes(&text, self.ambiguous_wide) == Some(keys.w) && !may_change(&text)) {
            return whole(self, keys.block(&text, keys.w));
        }
        for letter in text.graphemes(true) {
            match takes(letter, self.ambiguous_wide) {
                // What other text would come to is written like it.
                Some(_) if usual => letter.chars().for_each(|c| self.put(c)),
                _ => match columns_of_letter(letter, self.ambiguous_wide).min(2) as u8 {
                    0 => {}
                    width => whole(self, keys.block(letter, width)),
                },
            }
        }
        // Nor does what comes after it make a letter wider whose width the program gave.
        self.joinable &= keys.w == 0;
    }

    /// Writes a block or a part of one at the cursor. A part goes just there, whatever there
    /// is.
    fn put_block(&mut self, block: &Arc<Block>, rows: Range<usize>, columns: Range<usize>, part: bool) {
        let (width, height) = (columns.len(), rows.len());
        self.wrap_if_pending();
        if width > self.right_limit() - self.left_limit() || height > self.rows.len() {
            return;
        }
        if self.cursor().point.column + width > self.right_limit() {
            if self.modes.get(Mode::AutoWrap) {
                // The next line begins within the margins, wherever this one was.
                if width > self.columns.len() {
                    return;
                }
                self.wrap_early(self.screen().cursor.point.column, self.right_limit());
            } else {
                self.cursor().point.column = self.right_limit() - width;
            }
        }
        if !part {
            self.pass_tall(width);
        }
        // What does not fit below the cursor moves up to have room.
        let (row, region) = (self.cursor().point.row, self.rows.clone());
        let end = if row < region.end { region.end } else { self.size().rows };
        let over = (row + height).saturating_sub(end);
        if over > 0 {
            if !region.contains(&row) || !self.in_side_margins() {
                return;
            }
            self.scroll_up(over, false);
            self.cursor().point.row -= over;
        }
        // Blocks have sizes of their own.
        if self.modes.any(Modes::LARGE) {
            let row = self.cursor().point.row;
            let grid = &mut self.screen_mut().grid;
            (row..row + height).for_each(|row| grid.size_line(row, LineSize::Ordinary));
            self.look_for_large();
        }
        let limit = self.right_limit();
        let screen = self.screen_mut();
        let Point { row, column } = screen.cursor.point;
        // Drawn again in its own place, it does not take the rest of it away.
        let bits = |row: usize, column: usize| screen.grid.row(row).bit(column);
        let there = |r: usize, c: usize| bits(row + r, column + c).is_some_and(|b| (b.row as usize, b.column as usize) == (rows.start + r, columns.start + c) && b.block == *block);
        if !(part && (0..height).all(|r| (0..width).all(|c| there(r, c)))) {
            screen.grid.make_way(row..row + height, column..column + width);
        }
        screen.cut_pictures(row..row + height, column..column + width);
        screen.grid.write_block((row, column), block, (rows, columns), &screen.cursor.pen);
        self.advance_cursor(column, width, limit);
        self.joinable = false;
        self.last_printed = None;
    }

    /// Goes past the lower rows of tall blocks, which text of any kind leaves alone, to where
    /// so many columns are free of them.
    #[inline]
    pub(super) fn pass_tall(&mut self, width: usize) {
        if self.screen().grid.has_tall() && width <= self.columns.len() {
            self.pass_all(width);
        }
    }

    #[cold]
    fn pass_all(&mut self, width: usize) {
        // Every step takes the cursor on, and a row that scrolls in has none.
        for _ in 0..self.size().rows * self.size().columns {
            let (limit, Point { row, column }) = (self.right_limit(), self.cursor().point);
            let line = self.screen().grid.row(row);
            let low = |c: &usize| line.bit(*c).is_some_and(|b| b.row > 0);
            match (column..(column + width).min(limit)).rev().find(low) {
                Some(last) if line.piece(last).end + width <= limit => self.cursor().point.column = line.piece(last).end,
                None if column + width <= limit => return,
                _ => {
                    // Below the region that scrolls, there is no next row to go to.
                    let stuck = row + 1 == self.size().rows && row + 1 != self.rows.end;
                    self.wrap();
                    if stuck {
                        return;
                    }
                }
            }
        }
    }
}

/// How many cells text takes that is written as one letter of the usual size.
fn takes(text: &str, wide: bool) -> Option<u8> {
    let mut chars = text.chars();
    let first = columns_of_letter(chars.next()?.encode_utf8(&mut [0; 4]), wide);
    (first > 0 && columns_of_letter(text, wide) == first && chars.all(|c| columns(c) == 0)).then_some(first as u8)
}

/// Whether a selector that comes later would make a letter wider or narrower.
fn may_change(letter: &str) -> bool {
    let columns = |end: &str| columns_of_letter(&format!("{letter}{end}"), false);
    ["\u{fe0e}", "\u{fe0f}"].iter().any(|selector| columns(selector) != columns(""))
}

#[cfg(test)]
mod tests {
    use crate::Terminal;
    use crate::cell::Flags;
    use crate::grid::Size;

    fn screen(rows: usize, columns: usize, bytes: &str) -> Terminal {
        let mut terminal = Terminal::new(Size { rows, columns }, 100);
        terminal.advance(bytes.replace("{", "\x1b]66;").replace("}", "\x07").as_bytes());
        terminal
    }

    /// Every cell of the screen: a letter for one of a block, with the row and column of it
    /// that it is for tall ones, and what other cells hold.
    fn cells(terminal: &Terminal) -> Vec<String> {
        let grid = terminal.grid();
        let show = |row: usize, column: usize| {
            let line = grid.row(row);
            match line.bit(column) {
                Some(b) if b.block.rows() > 1 => char::from(b"abcdefghijklmnopqrstuvwxyz"[b.row as usize * b.block.columns() + b.column as usize]).to_string(),
                Some(b) => b.column.to_string(),
                None => line.cells()[column].ch.to_string(),
            }
        };
        (0..grid.size().rows).map(|r| (0..grid.size().columns).map(|c| show(r, c)).collect::<String>().trim_end().to_string()).collect()
    }

    fn check(size: (usize, usize), bytes: &str, wanted: &[&str]) {
        let terminal = screen(size.0, size.1, bytes);
        assert_eq!(cells(&terminal), wanted, "{bytes:?}");
    }

    fn at(terminal: &Terminal) -> (usize, usize) {
        (terminal.cursor().row, terminal.cursor().column)
    }

    #[test]
    fn a_program_finds_out_that_sizes_are_known() {
        let mut terminal = screen(5, 20, "\r\x1b[6n{w=2; }\x1b[6n{s=2; }\x1b[6n\r\x1b[6n{w=2:c=1; }\x1b[6n");
        assert_eq!(String::from_utf8(terminal.take_replies()).unwrap(), "\x1b[1;1R\x1b[1;3R\x1b[1;5R\x1b[1;1R\x1b[1;2R");
    }

    #[test]
    fn text_takes_a_block_of_cells() {
        check((4, 10), "x{s=2;AB}y", &["xababy", " cdcd", "", ""]);
        check((4, 10), "{s=2:w=2;long}", &["abcd", "efgh", "", ""]);
        check((4, 10), "{s=2;日}", &["abcd", "efgh", "", ""]);
        check((2, 10), "{n=1:d=2:w=1;ab}{n=1:d=2:w=1;cd}", &["00", ""]);
        assert_eq!(at(&screen(4, 10, "{s=3;A}")), (0, 3));
        // What is no other size is no block.
        check((2, 10), "{w=2;日}{w=1;a}{;bc}", &["日 abc", ""]);
        assert!(screen(2, 10, "{w=2;日}").grid().row(0).cells()[0].flags.has(Flags::WIDE));
        check((2, 10), "{w=1;日}{w=2;a}", &["001", ""]);
        // A letter of several characters is one.
        check((2, 10), "{s=2;e\u{301}x}", &["abab", "cdcd"]);
    }

    #[test]
    fn what_is_out_of_bounds_is_passed_over() {
        for bad in ["s=0", "s=8", "w=8", "n=2:d=2", "n=1:d=16", "v=3", "s=-1", "s=x", "x=1", "w=2:x=2", "w=1:c=2", "s=2:w=1:y=1:r=2"] {
            check((2, 10), &format!("{{{bad};A}}"), &["", ""]);
        }
        check((2, 10), &format!("{{w=2;{}}}", "x".repeat(4097)), &["", ""]);
        check((2, 10), "{s=3;A}{s=2:w=6;B}", &["", ""]);
        check((2, 10), "{new=1:w=2;A}", &["01", ""]);
    }

    #[test]
    fn a_block_that_does_not_fit_goes_to_the_next_line_or_back() {
        check((4, 5), "abcd{s=2;A}", &["abcd", "ab", "cd", ""]);
        check((4, 5), "\x1b[?7labcd{s=2;A}", &["abcab", "   cd", "", ""]);
        // At the bottom, the text above makes room.
        check((3, 5), "1\r\n2\r\n3{s=3;A}", &["3abc", " def", " ghi"]);
        let terminal = screen(3, 5, "1\r\n2\r\n3{s=2;A}");
        assert_eq!((cells(&terminal), at(&terminal)), (vec!["2".into(), "3ab".into(), " cd".into()], (1, 3)));
    }

    #[test]
    fn margins_narrower_than_a_block_do_not_get_one() {
        // From beyond the margins, the next line would begin between them.
        let terminal = screen(3, 10, "keep\x1b[?69h\x1b[2;3s\x1b[1;9H{w=4;A}");
        assert_eq!(cells(&terminal), ["keep", "", ""]);
        let terminal = screen(3, 10, "\x1b[2;1H{s=2;A}\x1b[1;1Hkeep\x1b[?69h\x1b[1;1s\x1b[3;1H日");
        assert_eq!(cells(&terminal)[0], "keep");
    }

    #[test]
    fn text_over_a_block_erases_it_or_goes_past_it() {
        check((3, 8), "{s=2;A}\rx", &["x", "", ""]);
        check((3, 8), "{s=2;A}\x1b[1;2Hx", &[" x", "", ""]);
        check((3, 8), "{s=2;A}\x1b[2;1Hxy", &["ab", "cdxy", ""]);
        check((3, 8), "{s=2;A}\x1b[2;2Hx", &["ab", "cdx", ""]);
        // A wide letter needs both columns free, and lines go on past what is in their way.
        check((3, 6), "\x1b[1;4H{s=2;A}\x1b[2;3H日", &["   ab", "   cd", "日"]);
        check((3, 4), "{s=2;AB}xy", &["abab", "cdcd", "xy"]);
        check((3, 8), "{w=3;A}\x1b[1;2Hx", &[" x", "", ""]);
        check((3, 8), "{s=2;A}{s=2;B}\r{s=2;C}", &["abab", "cdcd", ""]);
    }

    #[test]
    fn a_character_that_combines_joins_the_block() {
        let terminal = screen(3, 8, "{s=2;e}\u{301}");
        let text = |r: usize, c: usize| terminal.grid().row(r).bit(c).unwrap().block.text.to_string();
        assert_eq!([text(0, 0), text(1, 1)], ["e\u{301}", "e\u{301}"]);
        assert_eq!(terminal.grid().row(0).text(0..8), "e\u{301}");
    }

    #[test]
    fn erasing_and_moving_a_part_erases_all() {
        let one = "{s=2;A}z";
        for (edit, wanted) in [
            ("\x1b[2;1H\x1b[X", ["  z", "", "", ""]),
            ("\x1b[2;2H\x1b[K", ["  z", "", "", ""]),
            ("\x1b[2;1H\x1b[J", ["  z", "", "", ""]),
            ("\x1b[1;1H\x1b[@", ["   z", "", "", ""]),
            ("\x1b[1;2H\x1b[P", [" z", "", "", ""]),
            ("\x1b[2;1H\x1b[L", ["  z", "", "", ""]),
            ("\x1b[1;1H\x1b[L", ["", "abz", "cd", ""]),
            ("\x1b[2;1H\x1b[M", ["  z", "", "", ""]),
            ("\x1b[1;1H\x1b[M", ["", "", "", ""]),
            ("\x1b[2;3r\x1b[2;1H\x1bM", ["  z", "", "", ""]),
            ("\x1b[1;1Hx", ["x z", "", "", ""]),
            ("\x1b[2;1H\x1b[?2K", ["  z", "", "", ""]),
        ] {
            check((4, 6), &format!("{one}{edit}"), &wanted);
        }
        // One that goes off the screen by scrolling still shows the rest of it.
        check((3, 6), "{s=2;A}\x1b[3;1H\n", &["cd", "", ""]);
        check((3, 6), "\x1b[2;1H{s=2;A}\x1b[1;1H\x1bM", &["", "", "ab"]);
    }

    #[test]
    fn a_part_is_drawn_where_the_cursor_is() {
        check((3, 8), "{s=2:w=1:y=1:r=1;A}x", &["cdx", "", ""]);
        check((3, 8), "{w=2:c=1;猫}x", &["0x", "", ""]);
        // Parts that stand together are one, and go together.
        let both = "{s=2:w=1:r=1;A}\r\n{s=2:w=1:y=1:r=1;A}";
        check((3, 8), both, &["ab", "cd", ""]);
        check((3, 8), &format!("{both}\x1b[1;1Hx"), &["x", "", ""]);
        check((3, 8), &format!("{both}\r{{s=2:w=1:y=1:r=1;A}}"), &["ab", "cd", ""]);
        // Over another it takes the place of all of that.
        check((3, 8), &format!("{both}\r{{s=2:w=1:y=1:r=1;B}}"), &["", "cd", ""]);
        check((3, 8), "{s=2:w=1:r=1;A}\r\n{s=2:w=1:y=1:r=1;B}\x1b[1;1Hx", &["x", "cd", ""]);
    }

    #[test]
    fn its_text_is_there_once() {
        let mut terminal = screen(6, 20, "a{s=2;Big} b\r\n\r\nend\r\n{w=5;fit}!");
        let text = |t: &Terminal| (0..6).map(|r| t.grid().row(r).text(0..t.grid().size().columns)).collect::<Vec<_>>();
        assert_eq!(text(&terminal), ["aBig b", "", "end", "fit!", "", ""]);
        // The scrollback keeps it.
        let before = cells(&terminal)[..4].to_vec();
        terminal.advance(b"\x1b[6;1H\n\n\n\n");
        let first = terminal.grid().numbers().start;
        let line = terminal.grid().line(first).unwrap();
        assert_eq!((line.text(0..line.len()), line.bit(2).unwrap().column), ("aBig b".into(), 1));
        terminal.resize(Size { rows: 10, columns: 20 }, (8, 16));
        assert_eq!(cells(&terminal)[..4], before);
    }

    #[test]
    fn another_width_keeps_what_fits() {
        let mut terminal = screen(6, 12, "{s=2;ABC}\r\n\r\nxx{w=3;y}{w=3;z}");
        terminal.resize(Size { rows: 6, columns: 5 }, (8, 16));
        assert_eq!(cells(&terminal)[..4], ["abab", "cdcd", "xx012", "012"]);
        terminal.resize(Size { rows: 6, columns: 12 }, (8, 16));
        assert_eq!(cells(&terminal)[..3], ["abab", "cdcd", "xx012012"]);
        terminal.resize(Size { rows: 6, columns: 2 }, (8, 16));
        assert_eq!(cells(&terminal)[..3], ["ab", "cd", "xx"]);
    }

    #[test]
    fn written_down_it_prints_the_same() {
        let text = "a{s=2:n=1:d=2:v=2;Big} b\r\n\r\n{s=3:w=2;x;y}\r\n\r\n\r\n{w=5;fit}!\r\n";
        let terminal = screen(9, 20, text);
        let mut again = Terminal::new(Size { rows: 9, columns: 20 }, 100);
        again.print_again(&terminal.written(100));
        assert_eq!(cells(&again), cells(&terminal));
        assert_eq!(again.grid().row(1).bit(1).unwrap().block, terminal.grid().row(0).bit(1).unwrap().block);
    }

    /// Whatever is printed, every cell of a block stands beside those that belong to it.
    #[test]
    fn no_edit_tears_a_block_apart() {
        let edits = ["{s=2;A}", "{s=3:w=2;BC}", "{w=3;D}", "x", "日", "\x1b[@", "\x1b[2P", "\x1b[L", "\x1b[2M", "\x1b[X", "\x1b[1K", "\x1b[J", "\n", "\x1bM", "\x1b[3;6r", "\x1b[r", "\x1b[?69h\x1b[4;9s", "\x1b[?69l", "\x1b[2'}", "\x1b[2;2;4;6;1;3;3;1$v", "\x1b[4h", "\x1b[4l", "\x1b[S", "\x1b[T", "{s=2:w=1:y=1:r=1;A}"];
        let mut seed = 7u32;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) as usize % n
        };
        for _ in 0..300 {
            let mut terminal = Terminal::new(Size { rows: 8, columns: 12 }, 20);
            let mut log = String::new();
            for _ in 0..60 {
                let edit = edits[next(edits.len())];
                let edit = if edit.starts_with('{') { edit.replace('{', "\x1b]66;").replace('}', "\x07") } else { edit.into() };
                let step = format!("\x1b[{};{}H{edit}", next(8) + 1, next(12) + 1);
                log += &step;
                terminal.advance(step.as_bytes());
                if next(20) == 0 {
                    terminal.resize(Size { rows: 4 + next(8), columns: 5 + next(12) }, (8, 16));
                    log += "<resize>";
                }
                for row in 0..terminal.grid().size().rows {
                    let line = terminal.grid().row(row);
                    let mut column = 0;
                    while column < line.len() {
                        let piece = line.piece(column);
                        assert_eq!(piece.start, column, "{log:?}");
                        if let Some(b) = line.bit(column).filter(|b| b.block.rows() == 1) {
                            assert_eq!((b.column, piece.len()), (0, b.block.columns()), "{log:?}");
                        }
                        assert!(line.bit(column).is_none_or(|b| b.block.rows() == 1) || line.is_tall() && terminal.grid().has_tall() && !line.wrapped, "{log:?}");
                        assert!(line.cells()[column].flags.has(Flags::SIZED) == line.bit(column).is_some());
                        column = piece.end;
                    }
                }
            }
        }
    }

    #[test]
    fn a_cursor_that_waits_after_a_block_does_so_for_who_takes_over() {
        for block in ["{w=2;c}", "{s=2;c}", "{s=2:w=1;c}"] {
            let mut terminal = screen(4, 10, &format!("\x1b[1;9H{block}"));
            let mut next = screen(4, 10, "");
            next.go_on(&terminal.again(100));
            terminal.advance(b"x");
            next.advance(b"x");
            assert_eq!((cells(&next), next.cursor()), (cells(&terminal), terminal.cursor()), "{block:?}");
            assert!(next.grid().row(0).bit(8).is_some(), "{block:?}");
        }
    }

    #[test]
    fn text_beside_blocks_is_the_same_in_one_piece_and_letter_by_letter() {
        let text = "one two three \u{4e2d}\u{6587} f\u{fc}nf sechs\r\nseven eight nine ten eleven twelve";
        for before in ["{s=2;ab}", "{s=3;a}\x1b[2;1H", "\x1b[2;4H{s=2;ab}\x1b[1;1H", "\x1b[2;4H{s=2;ab}\x1b[2;3r\x1b[3;1H", "{s=2;a}\x1b[?69h\x1b[1;5s\x1b[1;1H"] {
            for text in [text.to_owned(), text.repeat(3)] {
                let whole = screen(6, 12, &format!("{before}{text}"));
                let mut parts = screen(6, 12, before);
                text.chars().for_each(|c| parts.advance(c.to_string().as_bytes()));
                assert_eq!((cells(&whole), whole.cursor()), (cells(&parts), parts.cursor()), "{before:?}");
            }
        }
    }
}
