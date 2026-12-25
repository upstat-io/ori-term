//! A terminal handed over: all that it is, as bytes that bring a new one there, so that the
//! programs in it can go on with whoever has it next.

use super::direction;
use super::locator::Locator;
use super::osc::marks::INPUT;
use super::written::{Counts, WAITS, looks, open_link, protect, write_text};
use super::{Cursor, CursorShape, Event, Machine, Screen, Terminal, default_tabs};
use crate::bidi::Path;
use crate::cell::{Flags, Pen};
use crate::charsets::Charset;
use crate::grid::Point;
use crate::mode::{Mode, Modes, Space};
use crate::sgr;
use std::fmt::Write;
use std::ops::Range;


impl Terminal {
    /// Bytes that bring a new terminal of the same size into the state of this one, with at
    /// most so many lines above the screen, and within the sequence that has begun if one has. Pictures
    /// stay behind.
    pub fn again(&mut self, most: usize) -> Vec<u8> {
        // Lines that still wait for that are not counted as held.
        while self.rewrap_more(usize::MAX) {}
        let state = &mut self.state;
        let joinable = state.joinable;
        let writes_status = state.leave_status();
        let mut out = state.again(Some(most));
        if writes_status {
            state.enter_status();
            state.joinable = joinable;
            state.status_goes_on(&mut out);
        }
        let mut out = out.into_bytes();
        out.extend(self.parser.unfinished());
        out
    }

    /// The same without any text, or where the cursor is in it: how it takes what is printed, and how it tells of input.
    pub fn manner(&self) -> Vec<u8> {
        self.state.again(None).into_bytes()
    }

    /// Changes whenever [`Self::manner`] does in a way that outlives a picture on the screen,
    /// and is cheap to ask for. Characters and macros that a program loaded are in neither, as they
    /// may be large and this is written down with each change.
    pub fn manner_key(&self) -> u128 {
        let mut modes = self.state.modes;
        modes.set(Mode::Synchronized, false);
        modes.set(Mode::CursorVisible, true);
        // Of the sets nothing is told: programs change them back and forth as they draw.
        modes.bits() | (self.state.eight_bit as u128) << 64 | self.state.drops_key() << 65 | (self.state.ambiguous_wide as u128) << 104 | (self.state.key_changes as u128) << 105 | self.state.drags_key() << 113 | (self.state.wants_shift as u128) << 100 | (self.state.hides_pointer.map_or(0, |when| when + 1) as u128) << 101 | (self.state.path.leftwards as u128) << (121 - Locator::BITS) | (self.state.on_alternate as u128) << 127 | (self.keyboard_flags() as u128) << 122 | (self.state.locator.bits() as u128) << (122 - Locator::BITS)
    }

    /// Whether a command runs of which the shell told, be it one that the shell does itself.
    pub fn runs_command(&self) -> bool {
        self.state.before.is_some()
    }

    /// Goes on as another left off, with what that one gave. Nobody is told of what happened
    /// there, only of what still holds, and nothing is answered again.
    pub fn go_on(&mut self, again: &[u8]) {
        self.state.printing_again = true;
        self.state.ambiguous_wide = false;
        self.state.keeps_width = false;
        self.advance(again);
        self.state.printing_again = false;
        self.state.mind_status_line();
        self.state.told = None;
        for event in self.take_events() {
            if matches!(&event, Event::Drag(drag) if drag.is_lasting()) {
                self.state.events.push(event);
            }
        }
        self.take_replies();
    }
}

impl Machine {
    fn again(&self, most: Option<usize>) -> String {
        // Each field is named, so that a new one is not left out unseen. These are told below.
        let Self {
            screen: _,
            hidden: _,
            on_alternate: _,
            aside: _,
            modes: _,
            path: _,
            preferred: _,
            loaded: _,
            macros: _,
            key_texts: _,
            key_changes: _,
            eight_bit: _,
            level: _,
            single: _,
            cuts: _,
            exact: _,
            sum: _,
            saved_modes: _,
            rows: _,
            columns: _,
            tabs: _,
            palette: _,
            cursor_shape: _,
            bell: _,
            statuses: _,
            calm: _,
            ambiguous_wide: _,
            wants_shift: _,
            hides_pointer: _,
            takes_drops: _,
            gives_drags: _,
            extras: _,
            modify_other_keys: _,
            titles: _,
            styles: _,
            locator: _,
            joinable: _,
            before: _,
            // Whoever owns the next one sets these there.
            takes_key_texts: _,
            takes_status_lines: _,
            picture_memory: _,
            sums: _,
            usual: _,
            unseen: _,
            window: _,
            cell: _,
            reads: _,
            // What the shell says of itself comes again with its next prompt.
            shell: _,
            // What has only come in part is lost, and pictures stay behind.
            arriving: _,
            pieces: _,
            copying: _,
            writing: _,
            transfers: _,
            tells_drags: _,
            // These last until what was given is worked off.
            work: _,
            calls: _,
            gone: _,
            printing_again: _,
            told: _,
            events: _,
            replies: _,
            // Where the letter before the cursor still counts, it is printed last.
            last_printed: _,
            repeatable: _,
            repeats_narrow: _,
            keeps_width: _,
        } = self;
        let mut out = String::new();
        // It resets some of what follows.
        if self.level != super::LEVEL {
            let _ = write!(out, "\x1b[{}\"p", self.level);
        }
        if self.single || self.level != super::LEVEL {
            out.push_str(if self.single { "\x1b G" } else { "\x1b F" });
        }
        out.push_str(&self.key_texts.as_ref().map_or(String::new(), |k| k.again()));
        out.push_str(if self.cuts { "\x1b 6" } else { "" });
        let mut modes = Modes::default();
        // One empties the screen, one comes last, and two go with margins, which a program sets as
        // it draws.
        let skipped = |m| matches!(m, Mode::Columns132 | Mode::GraphemeClusters) || most.is_none() && matches!(m, Mode::Origin | Mode::LeftRightMargins);
        let all: Vec<Mode> = Mode::ALL.iter().map(|m| m.0).filter(|&m| !skipped(m)).collect();
        if self.saved_modes != modes {
            // Those of `CSI h` are only saved with all others, which are as usual now.
            let ansi = Mode::ALL.iter().filter(|m| m.1 == Space::Ansi && self.saved_modes.get(m.0) != m.3);
            let turned: Vec<_> = ansi.map(|&(_, _, number, on)| (number, if on { ('l', 'h') } else { ('h', 'l') })).collect();
            if !turned.is_empty() {
                out.extend(turned.iter().map(|(number, (saved, _))| format!("\x1b[{number}{saved}")));
                out.push_str("\x1b[?s");
                out.extend(turned.iter().map(|(number, (_, usual))| format!("\x1b[{number}{usual}")));
            }
            // One after the other, as some turn others off.
            for (_, _, number, on) in Mode::ALL.iter().filter(|m| m.1 == Space::Dec && self.saved_modes.get(m.0) != m.3) {
                let (saved, usual) = if *on { ('l', 'h') } else { ('h', 'l') };
                let _ = write!(out, "\x1b[?{number}{saved}\x1b[?{number}s\x1b[?{number}{usual}");
            }
        }
        if self.saved_modes.alternate() {
            out.push_str("\x1b[?47h\x1b[?47s\x1b[?47l");
        }
        if self.preferred != Charset::SUPPLEMENTAL {
            let _ = write!(out, "\x1bP{}!u{}\x1b\\", self.preferred.is_wide() as u8, self.preferred.ends());
        }
        out.push_str(if self.exact { "\x1b[2*x" } else { "" });
        if self.sum != 0 {
            let _ = write!(out, "\x1b[{}#y", self.sum);
        }
        if let Some(bell) = &self.bell {
            let volume = match bell.volume {
                0 => 1,
                1..=3 => 2,
                _ => 5,
            };
            // The lowest that counts as a tone may round to one that does not.
            let hertz = bell.hertz().map_or(0, |h| h.round().max(20.0) as u16);
            let _ = write!(out, "\x1b[{volume} t\x1b[10;{hertz}]\x1b[11;{}]", bell.sounds as u16);
        }

        // A command that runs gives these back when it ends, so they are in force when it
        // is said to begin.
        if let Some((input, keyboard)) = &self.before {
            let mut before = modes;
            INPUT.iter().zip(input).for_each(|(mode, on)| before.set(*mode, *on));
            Self::set(&mut modes, before, &INPUT, &mut out);
            keyboard.iter().for_each(|flags| {
                let _ = write!(out, "\x1b[>{flags}u");
            });
        }
        if most.is_some() {
            self.loaded_again(&mut out);
            out.push_str(&self.macros.as_ref().map_or(String::new(), |m| m.again()));
            self.status_again(&mut out);
        }
        self.first().again(most, &mut out);
        if most.is_some() {
            self.first().ruled_again(&mut out);
            self.pages_again(&mut out);
        }
        // Whether a command runs is told on the other screen, which is emptied as it is left: its
        // prompt may be out of sight, and no line here is to get a mark that it had not. The
        // lines above may have told of one that began, and nothing of its end.
        let runs = self.before.is_some();
        if runs || most.is_some() {
            let _ = write!(out, "\x1b[?1047h\x1b]133;{}\x07\x1b[?1047l", if runs { 'C' } else { 'D' });
        }
        if let Some(alternate) = self.alternate()
            && (self.on_alternate || !alternate.keyboard.is_empty() || alternate.grid.numbers().any(|n| alternate.grid.line(n).is_some_and(|r| r.used() > 0)))
        {
            out.push_str("\x1b[?47h");
            if most.is_some() {
                Cursor::default().again((0, 0), &mut out);
            }
            alternate.again(most.map(|_| usize::MAX), &mut out);
            alternate.saved_again(alternate.saved.as_ref().filter(|_| most.is_some()), &mut out);
            if most.is_some() {
                alternate.ruled_again(&mut out);
            }
            alternate.keyboard.iter().for_each(|flags| {
                let _ = write!(out, "\x1b[>{flags}u");
            });
            out.push_str("\x1b[?47l");
        }
        if self.before.as_ref().is_some_and(|b| !b.1.is_empty()) {
            out.push_str("\x1b[<99u");
        }
        self.primary().keyboard.iter().for_each(|flags| {
                let _ = write!(out, "\x1b[>{flags}u");
            });
        if self.on_alternate {
            if most.is_some() {
                self.primary().cursor.again((0, 0), &mut out);
            }
            out.push_str("\x1b[?47h");
        }

        self.titles.again(&mut out);
        self.statuses.again(&mut out);
        self.styles.again(&mut out);
        super::osc::colors::again(&self.palette, most.is_some(), &mut out);
        let other = &self.modify_other_keys;
        if *other != Default::default() {
            let _ = write!(out, "\x1b[>4;{}:{}m\x1b[>4;{}f", other.level, other.except.0, other.short as u8);
        }
        self.locator.again(&mut out);
        out.push_str(if self.wants_shift { "\x1b[>1s" } else { "" });
        if let Some(when) = self.hides_pointer {
            let _ = write!(out, "\x1b[>{when}p");
        }
        self.drops_again(&mut out);
        self.drags_again(&mut out);
        out.push_str(&self.extras.again());

        let size = self.size();
        if most.is_some() && self.tabs != default_tabs(0..size.columns) {
            out.push_str("\x1b[3g");
            self.tabs.range(..size.columns).for_each(|tab| {
                let _ = write!(out, "\x1b[{}G\x1bH", tab + 1);
            });
        }
        // It sets whether the cursor blinks, which the modes then put right.
        let _ = write!(out, "\x1b[{} q", match self.cursor_shape {
            None => 0,
            Some(CursorShape::Block) => 2,
            Some(CursorShape::Underline) => 4,
            Some(CursorShape::Bar) => 6,
        });
        modes.set(Mode::CursorBlink, false);
        let mut wanted = self.modes;
        self.calm.into_iter().for_each(|blinked| wanted.set(Mode::CursorBlink, blinked));
        Self::set(&mut modes, wanted, &all, &mut out);
        if self.calm.is_some() {
            let _ = write!(out, "\x1b[{}l", super::multiplexers::CALM);
        }
        direction::change(Path { leftwards: false, ..self.path }, self.path, &mut out);
        if most.is_some() && self.rows != (0..size.rows) {
            let _ = write!(out, "\x1b[{};{}r", self.rows.start + 1, self.rows.end);
        }
        if most.is_some() && self.columns != (0..size.columns) {
            let _ = write!(out, "\x1b[{};{}s", self.columns.start + 1, self.columns.end);
        }

        let screen = self.screen();
        if most.is_none() {
            // The text that comes before it may be another, so it goes on where that ends.
            out.push_str(&screen.cursor.letters.again());
            screen.cursor.looks(&mut out);
            self.coding(&mut out);
            return out;
        }
        let from = if self.modes.get(Mode::Origin) { (self.rows.start, self.columns.start) } else { (0, 0) };
        let insert = self.modes.get(Mode::Insert);
        // What is inserted outside the margins cannot be taken back.
        let known = !insert || screen.cursor.point.column.checked_sub(1).is_some_and(|c| self.columns.contains(&c));
        screen.place_between(&screen.cursor, from, (self.joinable && known).then_some(insert), &self.columns, &mut out);
        self.coding(&mut out);
        out
    }

    /// How characters join, how wide what is ambiguous is, and what bytes above 7F are. It comes
    /// last, as each letter here is told whole and as wide as it stands, and all that is written
    /// is UTF-8.
    fn coding(&self, out: &mut String) {
        out.push_str(if self.modes.get(Mode::GraphemeClusters) { "" } else { "\x1b[?2027l" });
        out.push_str(if self.ambiguous_wide { Counts::Two.told() } else { "" });
        out.push_str(if self.eight_bit { "\x1b%@" } else { "" });
    }

    /// Sets those of `which` that differ. One of the mouse's turns the others off, so what goes
    /// on comes last.
    pub(super) fn set(now: &mut Modes, wanted: Modes, which: &[Mode], out: &mut String) {
        let was = *now;
        for on in [false, true] {
            for &(mode, space, number, _) in Mode::ALL.iter().filter(|m| which.contains(&m.0) && wanted.get(m.0) == on && was.get(m.0) != on) {
                let _ = write!(out, "\x1b[{}{number}{}", if space == Space::Dec { "?" } else { "" }, if on { 'h' } else { 'l' });
                now.set(mode, on);
            }
        }
    }
}

impl Screen {
    /// What is on it. The margins are the whole screen.
    pub(super) fn again(&self, most: Option<usize>, out: &mut String) {
        // Pictures stay behind, and the rest is told where it has its place.
        let Self { grid: _, graphics: _, ruled: _, cursor: _, saved: _, keyboard: _, shapes: _, prompt_open: _, redraws: _ } = self;
        if let Some(most) = most {
            let all = self.grid.numbers();
            let start = all.end.saturating_sub(most.saturating_add(self.grid.size().rows) as u64).max(all.start);
            out.push_str(&self.write(start..all.end, true));
        }
        if let Some(shape) = self.shapes.current() {
            let _ = write!(out, "\x1b]22;{shape}\x07");
        }
    }

    /// Where the row ends that a place is in. A place beyond the end of large letters, which
    /// nobody but who takes over goes to, counts as if they were not.
    pub(super) fn edge_of_line(&self, place: Point) -> usize {
        let all = self.grid.size().columns;
        let end = self.grid.row(place.row).size().columns(all);
        if place.column < end { end } else { all }
    }

    /// Saves a cursor that was saved here.
    pub(super) fn saved_again(&self, saved: Option<&(Cursor, bool)>, out: &mut String) {
        if let Some((cursor, origin)) = saved {
            out.push_str(if *origin { "\x1b[?6h" } else { "" });
            self.place_between(cursor, (0, 0), None, &(0..self.grid.size().columns), out);
            out.push_str("\x1b7");
            out.push_str(if *origin { "\x1b[?6l" } else { "" });
            Cursor::default().again((0, 0), out);
        }
    }

    /// The same as [`Self::place`] while `columns` are between the margins, for a cursor that
    /// may have come to wait at another margin than is there now.
    pub(super) fn place_between(&self, cursor: &Cursor, from: (usize, usize), joins: Option<bool>, columns: &Range<usize>, out: &mut String) {
        let end = cursor.point.column + 1;
        let limit = if end <= columns.end { columns.end } else { self.grid.size().columns }.min(self.edge_of_line(cursor.point));
        if !cursor.pending_wrap || end >= limit {
            return self.place(cursor, from, joins, out);
        }
        cursor.again(from, out);
        out.push_str(WAITS);
    }

    /// Puts the cursor where it is. If the next letter goes to the next row, or may
    /// join the last one, that is printed once more. `joins` says whether it was inserted.
    pub(super) fn place(&self, cursor: &Cursor, from: (usize, usize), joins: Option<bool>, out: &mut String) {
        let row = self.grid.row(cursor.point.row);
        let before = if cursor.pending_wrap { Some(cursor.point.column) } else { cursor.point.column.checked_sub(1).filter(|_| joins.is_some()) };
        // Nothing joins a block, but the next letter may have to wait for the row after it.
        let letter = before.filter(|&column| cursor.pending_wrap || row.bit(column).is_none()).map(|column| row.piece(column).start).filter(|&c| c < row.len());
        let Some(column) = letter else { return cursor.again(from, out) };
        // Half of it is past the edge, since its line has become a large one.
        if cursor.pending_wrap && row.piece(column).end > cursor.point.column + 1 {
            cursor.again(from, out);
            return out.push_str(WAITS);
        }
        let (cell, extra) = (&row.cells()[column], row.extra(column));
        let mut text = String::new();
        match row.bit(column) {
            Some(bit) => text = bit.describe(row.piece(column).len()),
            None => write_text(cell, extra, true, &mut text),
        }
        // As it looked then, which may not be how the next will.
        let pen = Pen { link: extra.and_then(|e| e.link.clone()), flags: cell.flags.style(), ..looks(cell, extra) };
        // The sets would change it, or it would take what is meant for the next.
        let usual = text.is_ascii() && cursor.letters.special() || cursor.letters.waits();
        let mut there = Cursor { point: Point { column, ..cursor.point }, pen, ..cursor.clone() };
        if usual {
            there.letters = Default::default();
        }
        there.again(from, out);
        if joins == Some(true) && row.bit(column).is_none() {
            // The others make way for it once more.
            let _ = write!(out, "\x1b[{}P", row.piece(column).len());
        }
        let counts = Counts::of(cell, extra).filter(|c| *c != Counts::One && row.bit(column).is_none());
        out.push_str(counts.map_or("", Counts::told));
        out.push_str(&text);
        out.push_str(counts.map_or("", |_| Counts::One.told()));
        // No more than has to be, as the next may join it only if nothing came between.
        if usual {
            out.push_str(&cursor.letters.again());
        }
        if (Pen { link: None, ..there.pen.clone() }) != (Pen { link: None, ..cursor.pen.clone() }) {
            cursor.looks(out);
        }
        if there.pen.link != cursor.pen.link {
            cursor.link(out);
        }
    }
}

impl Cursor {
    pub(super) fn again(&self, from: (usize, usize), out: &mut String) {
        // Whether it waits at the end of a row is for `Screen::place`, which prints the last letter.
        let Self { point: _, sent: _, pen: _, pending_wrap: _, letters: _ } = self;
        let _ = write!(out, "\x1b[{};{}H", self.point.row.saturating_sub(from.0) + 1, self.point.column.saturating_sub(from.1) + 1);
        out.push_str(&self.letters.again());
        self.looks(out);
        self.link(out);
    }

    fn looks(&self, out: &mut String) {
        let _ = write!(out, "\x1b[{}m", sgr::describe(&Pen { link: None, ..self.pen.clone() }));
        out.push_str(protect(self.pen.flags.has(Flags::PROTECTED)));
    }

    fn link(&self, out: &mut String) {
        out.push_str(&self.pen.link.as_ref().map_or("\x1b]8;;\x1b\\".into(), |link| open_link(link)));
    }
}
