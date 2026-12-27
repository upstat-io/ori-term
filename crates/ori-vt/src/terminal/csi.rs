//! Control sequences: which operation each one names.

use super::window::TITLES;
use super::{CursorShape, Event, Machine, Wish};
use crate::cell::Flags;
use crate::charsets::Letter;
use crate::grid::Size;
use crate::input::event::Mods;
use crate::macros::Macros;
use crate::mode::{Mode, Space};
use crate::parser::Params;
use crate::sgr;
use crate::width::{columns, columns_as, is_no_character};
use std::ops::Range;

/// The number of this unit, which nobody gave it.
const UNIT: &str = "\x1bP!|00000000\x1b\\";

/// notcurses draws with fine blocks and compressed pictures only where it knows the name, and
/// has no other way to be told of them. It is known by asking for the unit and, in the same
/// breath, for the name. It hears the name of the terminal whose protocols these are.
const KNOWN_NAME: &str = "\x1bP>|kitty(0.47.1)\x1b\\";

/// The options of xterm for keys with modifiers, but for that of other keys, with the values
/// that say how such keys are sent here. Nothing changes them.
const MODIFIED: [(u16, u8); 6] = [(0, 0), (1, 2), (2, 2), (3, 0), (6, 0), (7, 0)];
const OTHER_KEYS: u16 = 4;

/// The largest number that DECSR gives back.
const MOST_SAID: u16 = 16383;

/// The most lines that DECSNLS takes, as xterm has it.
const MOST_LINES: usize = 255;

impl Machine {
    /// The table of what is understood. What takes more than a call has a name of its own. Here
    /// is what programs draw with, which leaves [`Self::manner`] as it is, or says so itself.
    pub(super) fn control_sequence(&mut self, p: &Params, intermediates: &[u8], action: u8) {
        if p.has_subparameters() && action != b'm' && (intermediates, action) != (b"$", b'r') && intermediates != b"> " {
            return;
        }
        let size = self.size();
        let n = p.count(0);
        match (intermediates, action) {
            (b"", b'@') => self.insert_characters(n, false),
            (b"", b'P') => self.insert_characters(n, true),
            (b"", b'L') => self.insert_lines(n, false),
            (b"", b'M') => self.insert_lines(n, true),
            (b"", b'A' | b'k') => self.move_by(-(n as isize), 0),
            (b"", b'B' | b'e') => self.move_by(n as isize, 0),
            (b"", b'C' | b'a') => self.move_by(0, n as isize),
            (b"", b'D' | b'j') => self.move_left(n),
            (b"", b'E') => self.move_by_lines(n as isize),
            (b"", b'F') => self.move_by_lines(-(n as isize)),
            (b"", b'G' | b'`') => self.move_to(self.relative_cursor().row, n - 1),
            (b"", b'd') => self.move_to(n - 1, self.relative_cursor().column),
            (b"", b'H' | b'f') => self.move_to(n - 1, p.count(1) - 1),
            (b"", b'I') => self.tab(n),
            (b"", b'Z') => self.back_tab(n),
            (b"", b'g') => self.clear_tabs(p.get(0, 0)),
            (b"", b'W') => self.control_tabs(p),
            (b"?", b'W') if p.get(0, 0) == 5 => self.tabs = super::default_tabs(0..size.columns),
            (b"" | b"?", b'J') => self.erase_display(p.get(0, 0), intermediates == b"?"),
            (b"" | b"?", b'K') => self.erase_line(p.get(0, 0), intermediates == b"?"),
            (b"", b'X') => self.erase_characters(n),
            (b"", b'S') => self.scroll_up(n, false),
            (b"?", b'S') => self.report_graphics(p),
            (b" ", b'@' | b'A') => self.shift_columns(self.columns.start, n, action == b'A'),
            (b"+", b'T') => self.scroll_back(n),
            // More parameters ask for highlight tracking of the mouse.
            (b"", b'T' | b'^') if p.groups().nth(1).is_none() => self.scroll_down(self.rows.clone(), n),
            (b"", b'b') => self.repeat_last(n),
            (b"", b'm') => sgr::apply(&mut self.cursor().pen, p),
            (b"", b'r') => self.set_top_and_bottom(p),
            (b"", b's') if self.modes.get(Mode::LeftRightMargins) => self.set_left_and_right(p),
            (b"", b's') => self.save_cursor(),
            (b"", b'u') => self.restore_cursor(),
            (b"", b'h' | b'l') => self.set_modes(Space::Ansi, p, action == b'h'),
            (b"?", b'h' | b'l') => self.set_modes(Space::Dec, p, action == b'h'),
            _ => self.other_sequence(p, intermediates, action),
        }
    }

    /// The rest of the table: whatever is not certain to leave alone how the terminal is set.
    fn other_sequence(&mut self, p: &Params, intermediates: &[u8], action: u8) {
        self.manner = None;
        let n = p.count(0);
        match (intermediates, action) {
            (b"'", b'}') => self.shift_columns(self.screen().cursor.point.column, n, true),
            (b"'", b'~') => self.shift_columns(self.screen().cursor.point.column, n, false),
            (b"'", b'z' | b'{' | b'w' | b'|') => self.locator_sequence(p, action),
            (b"!", b'p') => self.soft_reset(),
            (b"\"", b'p') if matches!(p.get(0, 0), 61..=65) => self.set_level(p),
            (b"\"", b'q') => self.cursor().pen.flags.set(Flags::PROTECTED, p.get(0, 0) == 1),
            (b",", b'~') => self.play_notes(p),
            (b" ", b't') => self.set_bell_volume(p.get(0, 0)),
            (b"", b']') => self.set_bell_tone(p),
            (b",", b'r' | b's') => self.rule(p, action == b'r'),
            (b",", b't') => self.erase_ruled(p),
            (b",", b'|') => self.assign_colours(p),
            (b" ", b'q') => self.shape_cursor(p.get(0, 0)),
            (b"$", b'z') => self.rectangle(p, 0, |m, rows, columns| m.erase_rectangle(rows, columns, false)),
            (b"$", b'{') => self.rectangle(p, 0, |m, rows, columns| m.erase_rectangle(rows, columns, true)),
            (b"$", b'r') => self.change_attributes(p),
            (b"$", b't') => self.reverse_attributes(p),
            (b"*", b'x') if p.get(0, 0) <= 2 => self.exact = p.get(0, 0) == 2,
            (b"#", b'|') => self.rectangle(p, 0, |m, rows, columns| m.report_common(rows, columns)),
            // Without a page it is about all of them, but what programs ask for then is what they see.
            (b"*", b'y') => {
                let page = p.count(1) - 1;
                self.visit(if p.get(1, 0) == 0 { self.page() } else { page }, |m| m.rectangle(p, 2, |m, rows, columns| m.report_checksum(p.get(0, 0), rows, columns)));
            }
            (b"#", b'y') => self.sum = p.get(0, 0),
            (b"$", b'x') => self.fill_asked(p),
            (b"$", b'v') => self.copy_asked(p),
            // Lines from top to bottom, or from the bottom up, are not shown so.
            (b" ", b'k') if p.get(0, 0) <= 2 => self.turn(p.get(0, 0) == 2),
            (b" ", b'S') if matches!(p.get(0, 0), 0 | 3) => self.turn(p.get(0, 0) == 3),
            (b"?", b's') => self.save_modes(p),
            (b"?", b'r') => self.restore_modes(p),
            (b"$", b'p') => self.report_mode(Space::Ansi, p.get(0, 0)),
            (b"?$", b'p') => self.report_mode(Space::Dec, p.get(0, 0)),
            (b"", b'c') if p.get(0, 0) == 0 => self.report_attributes(),
            (b">", b'c') if p.get(0, 0) == 0 => self.reply("\x1b[>1;1;0c"),
            (b"=", b'c') if p.get(0, 0) == 0 => self.reply(UNIT),
            (b"> ", b'q') => self.further_cursors(p),
            (b">", b'q') if p.get(0, 0) == 0 => self.tell_name(),
            (b"", b'n') => self.report_status(p.get(0, 0)),
            (b"?", b'n') => self.report_dec_status(p.get(0, 0), p.get(1, 0)),
            (b"", b'x') if p.get(0, 0) <= 1 => self.report_line(p.get(0, 0)),
            (b"*", b'z') => self.call_macro(p.get(0, 0)),
            (b"&", b'u') => self.report_preferred(),
            (b"$", b'w') => self.report_presentation(p.get(0, 0)),
            (b"$", b'u') if p.get(0, 0) == 2 => self.report_color_table(p.get(1, 0)),
            (b"+", b'p') => self.reset_and_say(p),
            (b"", b't') => self.on_page(|m| m.window_operation(p)),
            (b"$", b'|') => self.on_page(|m| m.wish_columns(p.get(0, 0))),
            (b"*", b'|') if p.count(0) <= MOST_LINES => self.on_page(|m| m.wish_rows(n)),
            (b"", b'U') => self.turn_pages(n as isize),
            (b"", b'V') => self.turn_pages(-(n as isize)),
            (b" ", b'P') => self.go_to_page(n - 1),
            (b" ", b'Q') => self.go_to_page(self.page() + n),
            (b" ", b'R') => self.go_to_page(self.page().saturating_sub(n)),
            (b"\"", b'v') => self.report_view(),
            (b"$", b'~') => self.set_status_line(p.get(0, 0)),
            (b"$", b'}') => self.select_display(p.get(0, 0)),
            (b"?", b'u') => self.report_keyboard(),
            (b"#", what @ (b'P' | b'Q' | b'R')) => self.saved_colors(p.get(0, 0), what),
            (b">", b's') if p.get(0, 0) <= 1 => self.wants_shift = p.get(0, 0) == 1,
            // Without a number it is as the person has it.
            (b">", b'p') if p.is_empty() => self.hides_pointer = None,
            (b">", b'p') if p.get(0, 1) <= 3 => self.hides_pointer = Some(p.get(0, 1) as u8),
            (b">", b'u') => self.push_keyboard(p.get(0, 0)),
            (b"<", b'u') => self.pop_keyboard(p.get(0, 1)),
            (b"=", b'u') => self.set_keyboard(p.get(0, 0), p.get(1, 1)),
            (b"#", b'{' | b'p') => self.push_style(p),
            (b"#", b'}' | b'q') => self.pop_style(),
            (b"#", b'S') => self.reply(format!("\x1b[{};{TITLES}#S", self.titles.len())),
            // A return goes to the left margin, and nothing changes that.
            (b"?", b'e') if p.is_empty() => self.reply("\x1b[>0;1e"),
            (b">", b'm') if p.get(0, OTHER_KEYS) == OTHER_KEYS => self.set_other_keys(p),
            // Without a number it means the function keys.
            (b">", b'n') if p.get(0, 2) == OTHER_KEYS => self.modify_other_keys.level = 0,
            (b"?", b'm') => self.report_key_option(p.get(0, 0)),
            (b">", b'g') => self.report_key_format(p.get(0, 0)),
            (b">", b'f') if p.get(0, OTHER_KEYS) == OTHER_KEYS => self.modify_other_keys.short = p.get(1, 0) == 1,
            (b"?", b'f') if p.get(0, 0) == 4 => self.reply(format!("\x1b[>4;{}f", self.modify_other_keys.short as u8)),
            _ => {}
        }
    }

    fn move_by_lines(&mut self, rows: isize) {
        self.move_by(rows, 0);
        self.carriage_return();
    }

    /// CTC. Stops are those of all lines, so what it has for stops of a line or between lines
    /// means nothing here.
    fn control_tabs(&mut self, p: &Params) {
        for at in 0..p.groups().count().max(1) {
            match p.get(at, 0) {
                0 => {
                    let column = self.cursor().point.column;
                    self.tabs.insert(column);
                }
                2 => self.clear_tabs(0),
                5 => self.clear_tabs(3),
                _ => {}
            }
        }
    }

    fn clear_tabs(&mut self, which: u16) {
        match which {
            0 => {
                let column = self.cursor().point.column;
                self.tabs.remove(&column);
            }
            3 => self.tabs.clear(),
            _ => {}
        }
    }

    fn erase_line(&mut self, which: u16, selective: bool) {
        let (column, end) = (self.cursor().point.column, self.size().columns);
        let columns = match which {
            0 => column..end,
            1 => 0..column + 1,
            2 => 0..end,
            _ => return,
        };
        self.erase_in_row(columns, selective);
    }

    fn erase_characters(&mut self, count: usize) {
        let column = self.cursor().point.column;
        self.erase_in_row(column..(column + count).min(self.size().columns), false);
    }

    fn set_top_and_bottom(&mut self, p: &Params) {
        // With four numbers it is the window of SCO's console, whose first two are a corner.
        if p.groups().nth(2).is_some() {
            return;
        }
        if let Some(rows) = margin(p, self.size().rows) {
            self.rows = rows;
            self.move_to(0, 0);
        }
    }

    fn set_left_and_right(&mut self, p: &Params) {
        if let Some(columns) = margin(p, self.size().columns) {
            self.columns = columns;
            // Who takes a terminal over is told where the cursor is, which may wait for the next
            // row at a margin that is there no more.
            if !self.printing_again {
                self.move_to(0, 0);
            }
        }
    }

    /// The manuals disagree on how much this resets. Here the screen stays.
    fn set_level(&mut self, p: &Params) {
        self.drop_pages();
        self.soft_reset();
        self.level = p.get(0, 0);
        self.single = self.level > 61 && p.get(1, 0) != 1;
    }

    /// DECSR, which says with the number it was given that it is done.
    fn reset_and_say(&mut self, p: &Params) {
        self.reset();
        if !p.is_empty() && p.get(0, 0) <= MOST_SAID {
            self.reply(format!("\x1b[{}*q", p.get(0, 0)));
        }
    }

    fn shape_cursor(&mut self, style: u16) {
        self.cursor_shape = match style {
            // The usual one, whichever that is.
            0 | 7 => None,
            _ => match CursorShape::numbered(style) {
                None => return,
                shape => shape,
            },
        };
        self.calm = None;
        self.modes.set(Mode::CursorBlink, style < 7 && style % 2 == 1);
    }

    fn set_modes(&mut self, space: Space, p: &Params, on: bool) {
        for number in p.groups().filter_map(|g| g[0]) {
            // Programs hide the cursor and show it with each picture, and say each time that it
            // does not blink. Whether it shows, and whether a picture is under way, does not last.
            let stays = space == Space::Dec
                && match number {
                    25 | 2026 => true,
                    12 => self.modes.get(Mode::CursorBlink) == on && self.calm.is_none(),
                    _ => false,
                };
            if !stays {
                self.manner = None;
            }
            self.set_mode(space, number, on);
        }
    }

    /// DECSCPP, which leaves the text where it is.
    fn wish_columns(&mut self, columns: u16) {
        let columns = match columns {
            0 | 80 => 80,
            132 => 132,
            _ => return,
        };
        self.events.push(Event::Wish(Wish::Cells(Size { columns, ..self.size() })));
    }

    /// DECSNLS
    fn wish_rows(&mut self, rows: usize) {
        self.events.push(Event::Wish(Wish::Cells(Size { rows, ..self.size() })));
    }

    /// DECFRA. The number is a place in the sets that are in force, and in text that is UTF-8
    /// any other character too, as in xterm and Windows Terminal.
    fn fill_asked(&mut self, p: &Params) {
        let c = match p.get(0, 0) {
            0 => Some(' '),
            n @ (32..=126 | 160..=255) => {
                let national = self.modes.get(Mode::NationalSets);
                let mut letters = self.cursor().letters;
                // What was said of the next letter is for one that is printed.
                letters.passed();
                match letters.letter(n as u8, national) {
                    Letter::One(c) => Some(c),
                    _ => None,
                }
            }
            n if n > 255 && !self.eight_bit => char::from_u32(n.into()).filter(|&c| !self.ambiguous_wide || columns_as::<true>(c) == 1),
            _ => None,
        };
        if let Some(c) = c.filter(|&c| columns(c) == 1 && !is_no_character(c)) {
            self.rectangle(p, 1, |m, rows, columns| m.fill_rectangle(rows, columns, c));
        }
    }

    fn further_cursors(&mut self, p: &Params) {
        let (at, size) = (self.cursor().point, self.size());
        if let Some(answer) = self.extras.command(p, (at.row, at.column), size) {
            self.reply(answer);
        }
    }

    fn tell_name(&mut self) {
        let known = self.replies.ends_with(UNIT.as_bytes());
        self.reply(if known { KNOWN_NAME } else { concat!("\x1bP>|ori-term ", env!("CARGO_PKG_VERSION"), "\x1b\\") });
    }

    fn report_status(&mut self, what: u16) {
        match what {
            5 => self.reply("\x1b[0n"),
            6 => self.report_cursor(""),
            _ => {}
        }
    }

    fn report_dec_status(&mut self, what: u16, which: u16) {
        match what {
            6 => self.report_cursor("?"),
            // Whether programs may load texts for function keys.
            25 => {
                let open = self.takes_key_texts && !self.key_texts.as_ref().is_some_and(|k| k.locked());
                self.reply(if open { "\x1b[?20n" } else { "\x1b[?21n" });
            }
            // The room for macros, in pieces of 16 bytes, and their sum.
            62 => {
                let left = self.macros.as_ref().map_or_else(|| Macros::default().left(), |m| m.left());
                self.reply(format!("\x1b[{}*{{", left / 16));
            }
            63 => {
                let sum = self.macros.as_ref().map_or(0, |m| m.checksum());
                self.reply(format!("\x1bP{which}!~{sum:04X}\x1b\\"));
            }
            // The locator: there is one, and it is a mouse.
            55 => self.reply("\x1b[?50n"),
            56 => self.reply("\x1b[?57;1n"),
            // No printer, which language the keys are for is not told, and they are a PC's.
            15 => self.reply("\x1b[?13n"),
            26 => self.reply("\x1b[?27;0;0;5n"),
            // Nothing got lost on the way, and there are no sessions to share the line with.
            75 => self.reply("\x1b[?70n"),
            85 => self.reply("\x1b[?83n"),
            996 => self.report_color_scheme(),
            998 => self.report_visibility(),
            _ => {}
        }
    }

    fn report_keyboard(&mut self) {
        let flags = self.screen().keyboard.last().copied().unwrap_or(0);
        self.reply(format!("\x1b[?{flags}u"));
    }

    fn push_keyboard(&mut self, flags: u16) {
        const MAX_STACK: usize = 32;
        let stack = &mut self.screen_mut().keyboard;
        if stack.len() == MAX_STACK {
            stack.remove(0);
        }
        stack.push(flags as u8 & 0x1f);
    }

    fn pop_keyboard(&mut self, count: u16) {
        let stack = &mut self.screen_mut().keyboard;
        stack.truncate(stack.len().saturating_sub(count as usize));
    }

    fn set_keyboard(&mut self, flags: u16, how: u16) {
        let flags = flags as u8 & 0x1f;
        let stack = &mut self.screen_mut().keyboard;
        if stack.is_empty() {
            stack.push(0);
        }
        if let Some(top) = stack.last_mut() {
            *top = match how {
                2 => *top | flags,
                3 => *top & !flags,
                _ => flags,
            };
        }
    }

    fn push_style(&mut self, p: &Params) {
        let pen = std::mem::take(&mut self.cursor().pen);
        self.styles.push(p, &pen);
        self.cursor().pen = pen;
    }

    fn pop_style(&mut self) {
        let mut pen = std::mem::take(&mut self.cursor().pen);
        self.styles.pop(&mut pen);
        self.cursor().pen = pen;
    }

    fn set_other_keys(&mut self, p: &Params) {
        self.modify_other_keys.level = p.get(1, 0).min(3) as u8;
        let except = p.groups().nth(1).and_then(|g| g.get(1).copied().flatten());
        self.modify_other_keys.except = Mods(except.unwrap_or(0) & 15);
    }

    fn report_key_option(&mut self, option: u16) {
        if let Some(value) = self.key_option(option) {
            self.reply(format!("\x1b[{value}"));
        }
    }

    fn report_key_format(&mut self, option: u16) {
        if let Some(value) = self.key_format(option) {
            self.reply(format!("\x1b[{value}"));
        }
    }

    /// The end of a sequence that would set what holds.
    pub(super) fn key_option(&self, option: u16) -> Option<String> {
        let known = MODIFIED.iter().find(|o| o.0 == option).map(|o| o.1).or((option == OTHER_KEYS).then_some(self.modify_other_keys.level));
        known.map(|value| format!(">{option};{value}m"))
    }

    pub(super) fn key_format(&self, option: u16) -> Option<String> {
        match option {
            OTHER_KEYS if self.modify_other_keys.short => Some(">4;1f".into()),
            0..=4 | 6 | 7 => Some(format!(">{option}f")),
            _ => None,
        }
    }

    /// Runs an operation on the rectangle at parameters `at..at + 4`, which
    /// origin mode measures from the margins.
    fn rectangle(&mut self, p: &Params, at: usize, operation: impl FnOnce(&mut Self, Range<usize>, Range<usize>)) {
        let (rows, columns) = self.corners(p, at);
        if !rows.is_empty() && !columns.is_empty() {
            operation(self, rows, columns);
        }
    }

    pub(super) fn corners(&self, p: &Params, at: usize) -> (Range<usize>, Range<usize>) {
        let (rows, columns) = self.addressable();
        let span = |first: usize, last: usize, bounds: Range<usize>| {
            let end = match p.get(last, 0) {
                0 => bounds.end,
                n => (bounds.start + n as usize).min(bounds.end),
            };
            bounds.start + p.count(first) - 1..end
        };
        (span(at, at + 2, rows), span(at + 1, at + 3, columns))
    }
}

/// A one-based inclusive margin pair. It must span two cells at least.
fn margin(p: &Params, len: usize) -> Option<Range<usize>> {
    let start = p.count(0) - 1;
    let end = match p.get(1, 0) {
        0 => len,
        n => (n as usize).min(len),
    };
    (start + 1 < end).then_some(start..end)
}
