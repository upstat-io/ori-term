//! Attributes changed where text already stands, and what a program can learn of it: DECCARA,
//! DECRARA, DECRQCRA and XTREPORTSGR.

use super::Machine;
use crate::cell::{Color, Extra, Flags, Pen, Row, Underline};
use crate::parser::Params;
use crate::sgr;
use std::ops::Range;

/// What XTCHECKSUM changes of a sum, by its bits. The fourth leaves out cells that were never
/// written to, which here are the same as blank ones.
struct Sum;

impl Sum {
    const POSITIVE: u16 = 1;
    const TEXT_ONLY: u16 = 1 << 1;
    const BLANKS: u16 = 1 << 2;
    const WHOLE: u16 = 1 << 4;
    /// What each attribute adds, as the VT520 has it.
    const OF: [(Flags, u32); 5] = [(Flags::PROTECTED, 0x4), (Flags::HIDDEN, 0x8), (Flags::REVERSE, 0x20), (Flags::BLINK, 0x40), (Flags::BOLD, 0x80)];
}

/// How many parameters say where, before those that say what.
const CORNERS: usize = 4;

impl Machine {
    /// Every attribute and colour can be set so, as in kitty, and not only the four of DEC.
    pub(super) fn change_attributes(&mut self, p: &Params) {
        let looks = p.after(CORNERS);
        self.restyle(p, |pen| sgr::apply(pen, &looks));
    }

    pub(super) fn reverse_attributes(&mut self, p: &Params) {
        let (mut turned, mut underline) = (Flags::default(), false);
        let mut codes = p.groups().skip(CORNERS).filter(|g| g.len() == 1).map(|g| g[0].unwrap_or(0)).peekable();
        let all = codes.peek().is_none();
        for code in codes.chain(all.then_some(0)) {
            let flags = match code {
                0 => Flags::BOLD.with(Flags::BLINK).with(Flags::REVERSE),
                1 => Flags::BOLD,
                5 => Flags::BLINK,
                7 => Flags::REVERSE,
                8 => Flags::HIDDEN,
                _ => Flags::default(),
            };
            // Named twice, it is turned twice.
            turned.0 ^= flags.0;
            underline ^= matches!(code, 0 | 4);
        }
        self.restyle(p, |pen| {
            pen.flags.0 ^= turned.0;
            if underline {
                let lined = pen.flags.underline() != Underline::None;
                pen.flags.set_underline(if lined { Underline::None } else { Underline::Single });
            }
        });
    }

    /// XTREPORTSGR: what all cells of a rectangle have in common, as the numbers that would
    /// make it so. What only some have is left out.
    pub(super) fn report_common(&mut self, rows: Range<usize>, columns: Range<usize>) {
        let grid = &self.screen().grid;
        let looks = rows.flat_map(|row| columns.clone().map(move |column| grid.row(row).pen(column)));
        let common = looks.reduce(|all, one| {
            let both = |a: Color, b: Color| if a == b { a } else { Color::DEFAULT };
            let mut flags = Flags(all.flags.0 & one.flags.0);
            // The kind of line is a number and no set of bits.
            let line = if all.flags.underline() == one.flags.underline() { all.flags.underline() } else { Underline::None };
            flags.set_underline(line);
            Pen { fg: both(all.fg, one.fg), bg: both(all.bg, one.bg), underline_color: both(all.underline_color, one.underline_color), flags, rare: all.rare.common(one.rare), link: None }
        });
        self.reply(format!("\x1b[{}m", sgr::describe(&common.unwrap_or_default())));
    }

    /// DECRQCRA. By it a program reads the screen, others' text too, so it gets no answer
    /// unless the owner allows that. The sum is xterm's.
    pub(super) fn report_checksum(&mut self, id: u16, rows: Range<usize>, columns: Range<usize>) {
        if !self.sums {
            return;
        }
        let how = self.sum;
        let grid = &self.screen().grid;
        let mut sum = 0u32;
        for row in rows {
            let row = grid.row(row);
            for column in columns.clone() {
                let cell = &row.cells[column];
                if cell.is_blank() && how & Sum::BLANKS == 0 {
                    continue;
                }
                let raw = if cell.flags.has(Flags::SPACER) { 0 } else { cell.ch as u32 };
                // Beyond Latin-1 xterm counts a sign of its own, unless it is told not to.
                let mut value = if raw > 255 && how & Sum::WHOLE == 0 { 27 } else { raw };
                if how & Sum::TEXT_ONLY == 0 {
                    let lined = cell.flags.underline() != Underline::None;
                    value += Sum::OF.iter().filter(|(flag, _)| cell.flags.has(*flag)).map(|(_, worth)| worth).sum::<u32>() + u32::from(lined) * 0x10;
                }
                if value == ' ' as u32 && how & Sum::BLANKS == 0 {
                    continue;
                }
                let marks = row.extra(column).and_then(|e| e.cluster.as_deref());
                if how & (Sum::BLANKS | Sum::WHOLE) != 0 {
                    value += marks.map_or(0, |all| all.chars().skip(1).map(u32::from).sum());
                }
                sum = sum.wrapping_add(value);
            }
        }
        let sum = if how & Sum::POSITIVE == 0 { sum.wrapping_neg() } else { sum };
        self.reply(format!("\x1bP{id}!~{:04X}\x1b\\", sum as u16));
    }

    /// Changes the look of what lies between two corners: of the rectangle, or of all that
    /// is read on the way from the first to the last, as DECSACE has it.
    fn restyle(&mut self, p: &Params, change: impl Fn(&mut Pen)) {
        let (rows, columns) = self.corners(p, 0);
        let (across, exact) = (self.addressable().1, self.exact);
        if rows.is_empty() || (exact || rows.len() == 1) && columns.is_empty() {
            return;
        }
        let last = rows.end - 1;
        let grid = &mut self.screen_mut().grid;
        for row in rows.clone() {
            let start = if exact || row == rows.start { columns.start } else { across.start };
            let end = if exact || row == last { columns.end } else { across.end };
            if start < end {
                grid.row_mut(row).restyle(start..end, &change);
            }
        }
    }
}

impl Row {
    /// Changes how cells look and leaves what they hold. Both halves of a wide character
    /// look the same, so it is taken whole.
    fn restyle(&mut self, columns: Range<usize>, change: &impl Fn(&mut Pen)) {
        let (start, end) = (self.piece(columns.start).start, self.piece(columns.end - 1).end);
        // Neighbours mostly look alike, and then what became of the first holds for all.
        let mut known: Option<(Look, Look)> = None;
        for column in start..end {
            let old = self.look(column);
            let new = match &known {
                Some((from, to)) if *from == old => *to,
                _ => self.changed(column, change),
            };
            // Read once more, as making room for rare looks may have numbered them anew.
            known = Some((self.look(column), new));
            let cell = &mut self.cells[column];
            let layout = cell.flags.without(cell.flags.style());
            (cell.fg, cell.bg, cell.flags, cell.extra) = (new.0, new.1, new.2.with(layout), new.3);
        }
        self.occupied = self.occupied.max(end);
    }

    fn look(&self, column: usize) -> Look {
        let cell = &self.cells[column];
        (cell.fg, cell.bg, cell.flags.style(), cell.extra)
    }

    /// What a cell was written with, but for its link.
    fn pen(&self, column: usize) -> Pen {
        let (fg, bg, flags, _) = self.look(column);
        let (underline_color, rare) = self.extra(column).map_or_else(Default::default, |e| (e.underline_color, e.rare));
        Pen { fg, bg, flags, underline_color, rare, link: None }
    }

    fn changed(&mut self, column: usize, change: &impl Fn(&mut Pen)) -> Look {
        let extra = self.cells[column].extra;
        let rare = self.extra(column).cloned().unwrap_or_default();
        let mut pen = Pen { link: rare.link.clone(), ..self.pen(column) };
        change(&mut pen);
        let extra = if (pen.underline_color, pen.rare) == (rare.underline_color, rare.rare) {
            extra
        } else {
            let rare = Extra { underline_color: pen.underline_color, rare: pen.rare, ..rare };
            if rare == Extra::default() { 0 } else { self.intern(rare) }
        };
        (pen.fg, pen.bg, pen.flags.style(), extra)
    }
}

/// Colours, attributes, and the place of what few cells have.
type Look = (Color, Color, Flags, u16);
