//! State that a program takes with it and brings back: the cursor with all that goes with it,
//! the tab stops and the table of colours. A report that is not whole changes nothing.

use super::sixel::{hls, rgb};
use super::{Event, Machine};
use crate::cell::{Flags, Underline};
use crate::grid::Point;
use crate::mode::Mode;
use crate::palette::{Rgb, Slot};

/// Answers of many times the length of their question are not given while so many bytes wait.
const MOST_WAITING: usize = 64 << 10;

/// Stops are kept up to here on a narrower screen too, as DEC's terminals did.
const LEAST_COLUMNS: usize = 132;

/// The looks of a cursor that a report has a bit for, but for the underline.
const LOOKS: [(u8, Flags); 4] = [(1, Flags::BOLD), (4, Flags::BLINK), (8, Flags::REVERSE), (16, Flags::HIDDEN)];
const UNDERLINED: u8 = 2;

const ORIGIN: u8 = 1;
const WRAPS: u8 = 8;

/// A cursor report, taken apart.
struct Told<'a> {
    row: usize,
    column: usize,
    page: usize,
    looks: u8,
    protected: bool,
    state: u8,
    left: u8,
    right: u8,
    sets: [(&'a [u8], bool); 4],
}

impl<'a> Told<'a> {
    fn read(data: &'a [u8]) -> Option<Self> {
        // The names of the sets may have any character, so they are what is left.
        let mut fields = data.splitn(10, |&b| b == b';');
        let mut next = || fields.next();
        let (row, column, page) = (place(next()?)?, place(next()?)?, place(next()?)?);
        let (looks, protected, state) = (bits(next()?)?, bits(next()?)?, bits(next()?)?);
        let mut slot = || next().and_then(number).filter(|&n| n < 4).map(|n| n as u8);
        let (left, right) = (slot()?, slot()?);
        let wide = bits(next()?)?;
        let mut names = next()?;
        let mut sets: [(&[u8], bool); 4] = [(b"", false); 4];
        for (at, set) in sets.iter_mut().enumerate() {
            let end = names.iter().position(|b| (b'0'..=b'~').contains(b)).filter(|&end| end <= 1)?;
            let (name, rest) = names.split_at(end + 1);
            (*set, names) = ((name, wide & 1 << at != 0), rest);
        }
        names.is_empty().then_some(Self { row, column, page, looks, protected: protected & 1 != 0, state, left, right, sets })
    }
}

fn number(text: &[u8]) -> Option<usize> {
    let digit = |sum: usize, b: &u8| b.is_ascii_digit().then(|| (sum * 10 + (b - b'0') as usize).min(u16::MAX.into()));
    text.iter().try_fold(0, digit)
}

/// A place that counts from 1, as one from 0.
fn place(text: &[u8]) -> Option<usize> {
    number(text).map(|n| n.saturating_sub(1))
}

/// The bits of the first character. More may follow for what has no meaning yet.
fn bits(text: &[u8]) -> Option<u8> {
    let whole = !text.is_empty() && text.iter().all(|b| (0x40..0x7f).contains(b));
    whole.then(|| text[0] & 0x1f)
}

fn sum(of: impl IntoIterator<Item = (u8, bool)>) -> char {
    char::from(of.into_iter().filter(|b| b.1).fold(0x40, |sum, b| sum | b.0))
}

/// How a table of colours counts them.
#[derive(Clone, Copy)]
enum Unit {
    /// Hue, lightness and saturation, as in a Sixel picture.
    Hls,
    /// Red, green and blue in hundredths.
    Rgb,
}

impl Unit {
    fn numbered(number: usize) -> Option<Self> {
        match number {
            0 | 1 => Some(Self::Hls),
            2 => Some(Self::Rgb),
            _ => None,
        }
    }

    fn told(self, color: Rgb) -> [usize; 3] {
        match self {
            Self::Rgb => color.map(|c| (c as usize * 100 + 127) / 255),
            Self::Hls => {
                let [r, g, b] = color.map(|c| c as f32 / 255.0);
                let (most, least) = (r.max(g).max(b), r.min(g).min(b));
                let (sum, span) = (most + least, most - least);
                if span == 0.0 {
                    return [0, (sum * 50.0).round() as usize, 0];
                }
                // Blue is where the circle begins.
                let hue = if most == b {
                    (r - g) / span
                } else if most == r {
                    2.0 + (g - b) / span
                } else {
                    4.0 + (b - r) / span
                };
                let saturation = span / if sum <= 1.0 { sum } else { 2.0 - sum };
                [(hue * 60.0).round().rem_euclid(360.0) as usize, (sum * 50.0).round() as usize, (saturation * 100.0).round() as usize]
            }
        }
    }

    fn color(self, parts: [usize; 3]) -> Option<Rgb> {
        let [a, b, c] = parts.map(|p| p as u32);
        let [r, g, b, _] = match self {
            Self::Hls if a <= 360 && b.max(c) <= 100 => hls(a, b, c),
            Self::Rgb if a.max(b).max(c) <= 100 => rgb([a, b, c]),
            _ => return None,
        };
        Some([r, g, b])
    }
}

impl Machine {
    /// DECRQPSR
    pub(super) fn report_presentation(&mut self, what: u16) {
        match what {
            1 => self.report_whole_cursor(),
            2 => self.report_tabs(),
            _ => {}
        }
    }

    /// DECRSPS
    pub(super) fn restore_presentation(&mut self, what: u16, data: &[u8]) {
        // A program may have broken its lines.
        let data: Vec<u8> = data.iter().copied().filter(|b| *b >= b' ').collect();
        match what {
            1 => self.restore_whole_cursor(&data),
            2 => self.restore_tabs(&data),
            _ => {}
        }
    }

    /// DECCIR. The place counts from the margins in origin mode, as DEC's own terminals have it.
    fn report_whole_cursor(&mut self) {
        let (at, page, origin) = (self.relative_cursor(), self.page(), self.modes.get(Mode::Origin));
        let cursor = &self.screen().cursor;
        let (flags, letters) = (cursor.pen.flags, &cursor.letters);
        let looks = sum(LOOKS.map(|(bit, flag)| (bit, flags.has(flag))).into_iter().chain([(UNDERLINED, flags.underline() != Underline::None)]));
        let protected = sum([(1, flags.has(Flags::PROTECTED))]);
        let (left, right, shift) = letters.invoked();
        let state = sum([(ORIGIN, origin), (2, shift == 2), (4, shift == 3), (WRAPS, cursor.pending_wrap)]);
        let sets = letters.told();
        let wide = sum([0, 1, 2, 3].map(|n| (1 << n, sets[n].1)));
        let names: String = sets.into_iter().map(|set| set.0).collect();
        self.reply(format!("\x1bP1$u{};{};{};{looks};{protected};{state};{left};{right};{wide};{names}\x1b\\", at.row + 1, at.column + 1, page + 1));
    }

    fn restore_whole_cursor(&mut self, data: &[u8]) {
        let Some(told) = Told::read(data) else { return };
        self.joinable = false;
        // The status line is on no page.
        if !self.writes_status() {
            self.go_to_page(told.page);
        }
        self.modes.set(Mode::Origin, told.state & ORIGIN != 0);
        self.move_to(told.row, told.column);
        // Only at an edge is there a row to go on in.
        let Point { row: _, column } = self.screen().cursor.point;
        let edge = if column < self.columns.end { self.columns.end } else { self.size().columns };
        let edge = edge.min(self.screen().edge_of_line(self.screen().cursor.point));
        for (slot, (name, wide)) in told.sets.into_iter().enumerate() {
            let (before, end) = name.split_at(name.len() - 1);
            // The first slot takes no set of 96, so there is none to name.
            let (kind, before, end) = if wide && slot == 0 { (b'(', &b""[..], b'B') } else { (if wide { b',' } else { b'(' } + slot as u8, before, end[0]) };
            self.designate(&[&[kind], before].concat(), end);
        }
        let cursor = self.cursor();
        cursor.pending_wrap = told.state & WRAPS != 0 && column + 1 == edge;
        let flags = &mut cursor.pen.flags;
        LOOKS.into_iter().for_each(|(bit, flag)| flags.set(flag, told.looks & bit != 0));
        flags.set(Flags::PROTECTED, told.protected);
        // Which kind of line it is the report does not say.
        match (told.looks & UNDERLINED != 0, flags.underline()) {
            (false, _) => flags.set_underline(Underline::None),
            (true, Underline::None) => flags.set_underline(Underline::Single),
            _ => {}
        }
        cursor.letters.invoke_left(told.left);
        cursor.letters.invoke_right(told.right);
        cursor.letters.shift(match told.state & 6 {
            0 => 0,
            2 => 2,
            _ => 3,
        });
    }

    /// DECTABSR
    fn report_tabs(&mut self) {
        if self.replies.len() > MOST_WAITING {
            return;
        }
        let stops: Vec<String> = self.tabs.range(..self.size().columns).map(|stop| (stop + 1).to_string()).collect();
        self.reply(format!("\x1bP2$u{}\x1b\\", stops.join("/")));
    }

    fn restore_tabs(&mut self, data: &[u8]) {
        let columns = self.size().columns.max(LEAST_COLUMNS);
        let stops: Option<Vec<usize>> = data.split(|&b| b == b'/').map(|stop| number(stop.trim_ascii())).collect();
        if let Some(stops) = stops {
            self.tabs = stops.into_iter().filter(|stop| (1..=columns).contains(stop)).map(|stop| stop - 1).collect();
        }
    }

    /// DECCTR
    pub(super) fn report_color_table(&mut self, unit: u16) {
        let Some(count) = Unit::numbered(unit.into()).filter(|_| self.replies.len() <= MOST_WAITING) else { return };
        let number = unit.max(1);
        let color = |n: u8| {
            let [a, b, c] = count.told(self.palette.told(Slot::Indexed(n))?);
            Some(format!("{n};{number};{a};{b};{c}"))
        };
        let colors: Vec<String> = (0..=u8::MAX).filter_map(color).collect();
        self.reply(format!("\x1bP2$s{}\x1b\\", colors.join("/")));
    }

    /// DECRSTS with a table of colours. It is coarser than they are, so one that would be told
    /// the same stays as it is, and one that is the theme's again follows the theme.
    pub(super) fn restore_color_table(&mut self, data: &[u8]) {
        let data: Vec<u8> = data.iter().copied().filter(|b| *b > b' ').collect();
        let entry = |text: &[u8]| {
            let parts: Vec<usize> = text.split(|&b| b == b';').map(number).collect::<Option<_>>()?;
            let [index, unit, a, b, c] = parts[..] else { return None };
            let unit = Unit::numbered(unit)?;
            Some((index, unit, [a, b, c], unit.color([a, b, c])?))
        };
        let Some(entries) = data.split(|&b| b == b'/').map(entry).collect::<Option<Vec<_>>>() else { return };
        let mut changed = false;
        for (index, unit, parts, color) in entries {
            let Ok(index) = u8::try_from(index) else { continue };
            let slot = Slot::Indexed(index);
            let told = |machine: &Self| machine.palette.told(slot).map(|c| unit.told(c));
            if told(self) == Some(parts) {
                continue;
            }
            self.palette.reset(slot);
            if told(self) != Some(parts) {
                self.palette.set(slot, color);
            }
            changed = true;
        }
        if changed {
            self.events.push(Event::PaletteChanged);
        }
    }
}
